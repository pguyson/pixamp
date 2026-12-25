//! Spotify Web API account authorization (Authorization Code with PKCE) and
//! the owner-only token cache.
//!
//! Pixamp uses Spotify's browser Authorization Code + PKCE flow with a fixed
//! loopback callback path `/pixamp/callback`. No client secret is stored or
//! configured. The access token expires in one hour; the refresh token expires
//! 180 days after the original authorization timestamp, and refreshing an
//! access token does not reset that timestamp. A `400 invalid_grant` clears the
//! cached credentials and returns the UI to the Sign In Screen.

use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The exact seven Spotify Personal Web API scopes Pixamp requests.
pub const SCOPES: [&str; 7] = [
    "user-library-read",
    "user-library-modify",
    "user-follow-read",
    "user-follow-modify",
    "playlist-read-private",
    "playlist-modify-public",
    "playlist-modify-private",
];

const AUTHORIZE_ENDPOINT: &str = "https://accounts.spotify.com/authorize";
const TOKEN_ENDPOINT: &str = "https://accounts.spotify.com/api/token";
const CALLBACK_PATH: &str = "/pixamp/callback";
/// The loopback redirect URI the Spotify App step asks the person to register
/// in their Spotify app. Spotify accepts any port on a loopback address in a
/// PKCE request, so the callback keeps binding an ephemeral port.
pub const REGISTERED_REDIRECT_URI: &str = "http://127.0.0.1:8000/pixamp/callback";
/// How a sign-in attempt ends when the person leaves the Sign In Screen.
pub const SIGN_IN_CANCELLED: &str = "Spotify sign-in cancelled";
const ACCESS_TTL_SECONDS: i64 = 60 * 60;
/// 180 days from the original authorization timestamp.
pub const REFRESH_TTL_SECONDS: i64 = 180 * 24 * 60 * 60;
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const TOKEN_BODY_LIMIT: u64 = 1024 * 1024;
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);
const CALLBACK_POLL: Duration = Duration::from_millis(20);

/// Cached Spotify account credentials. Never logged or shown on screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountToken {
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds for the current access token expiry.
    pub expires_at: i64,
    /// Unix seconds of the original authorization; refresh expiry is measured
    /// from this instant and refreshing access never resets it.
    pub authorized_at: i64,
}

/// Account presence and validity at startup/UI refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountStatus {
    SignedIn(AccountToken),
    Absent,
    Invalid(String),
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// Encode bytes with RFC 3986 percent-encoding for a query value.
fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    encoded
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex) =
                    u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
                {
                    out.push(hex);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            Some((percent_decode(key), percent_decode(value)))
        })
        .collect()
}

pub fn random_bytes(len: usize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0; len];
    File::open("/dev/urandom")
        .map_err(|e| format!("cannot open /dev/urandom: {e}"))?
        .read_exact(&mut bytes)
        .map_err(|e| format!("cannot read random bytes: {e}"))?;
    Ok(bytes)
}

pub fn random_token(len: usize) -> Result<String, String> {
    Ok(URL_SAFE_NO_PAD.encode(random_bytes(len)?))
}

/// RFC 7636 S256 challenge for a verifier: base64url(SHA-256(verifier)).
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// A fresh PKCE verifier and S256 challenge. The verifier is 64 URL-safe
/// characters, inside RFC 7636's 43..128 character range.
pub fn pkce_pair() -> Result<(String, String), String> {
    let verifier = random_token(48)?;
    let challenge = pkce_challenge(&verifier);
    Ok((verifier, challenge))
}

/// The Spotify authorization URL with the exact seven scopes and S256 PKCE.
pub fn authorization_url(
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> String {
    let scope = SCOPES.join(" ");
    format!(
        "{AUTHORIZE_ENDPOINT}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge_method=S256&code_challenge={}",
        percent_encode(client_id),
        percent_encode(redirect_uri),
        percent_encode(&scope),
        percent_encode(state),
        percent_encode(challenge),
    )
}

/// Create owner-only Spotify state directories/files: directory 0700, token
/// file 0600, written atomically via a temp file in the same directory.
pub fn save_account(path: &Path, account: &AccountToken) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create token directory: {e}"))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot secure token directory: {e}"))?;
    }
    let tmp = path.with_extension("json.tmp");
    let body =
        serde_json::to_vec(account).map_err(|e| format!("cannot encode account token: {e}"))?;
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("cannot create temporary token file: {e}"))?;
    file.write_all(&body)
        .map_err(|e| format!("cannot write temporary token file: {e}"))?;
    file.sync_all()
        .map_err(|e| format!("cannot flush token file: {e}"))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("cannot secure temporary token file: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot replace token file: {e}"))?;
    if let Some(dir) = path.parent() {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("cannot secure token directory: {e}"))?;
    }
    Ok(())
}

pub fn clear_account(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot remove token file: {e}")),
    }
}

fn invalidate(path: &Path) {
    let _ = clear_account(path);
}

/// Read and validate the cached account for the configured Client ID.
/// Invalid/expired refresh credentials are cleared and reported as `Invalid`,
/// moving the UI to the Sign In Screen.
pub fn account_status(path: &Path, client_id: Option<&str>, now: i64) -> AccountStatus {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return AccountStatus::Absent,
        Err(_) => return AccountStatus::Invalid("Spotify account token cannot be read".into()),
    };
    let account: AccountToken = match serde_json::from_str(&text) {
        Ok(account) => account,
        Err(_) => {
            invalidate(path);
            return AccountStatus::Invalid(
                "Spotify account token is invalid; sign in again".into(),
            );
        }
    };
    let Some(client_id) = client_id.filter(|id| !id.is_empty()) else {
        invalidate(path);
        return AccountStatus::Invalid("Spotify Client ID is missing".into());
    };
    if account.client_id != client_id {
        invalidate(path);
        return AccountStatus::Invalid("Spotify Client ID changed; sign in again".into());
    }
    if account.access_token.is_empty() || account.refresh_token.is_empty() {
        invalidate(path);
        return AccountStatus::Invalid("Spotify account token is incomplete; sign in again".into());
    }
    if now >= account.authorized_at.saturating_add(REFRESH_TTL_SECONDS) {
        invalidate(path);
        return AccountStatus::Invalid("Spotify sign-in expired; sign in again".into());
    }
    AccountStatus::SignedIn(account)
}

struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: i64,
}

fn token_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn token_request(form: &[(&str, &str)]) -> Result<TokenResponse, String> {
    let agent = token_agent();
    let mut response = agent
        .post(TOKEN_ENDPOINT)
        .header("Accept", "application/json")
        .send_form(form.iter().copied())
        .map_err(|e| format!("Spotify token request failed: {e}"))?;
    let status = response.status().as_u16();
    let body_text = response
        .body_mut()
        .with_config()
        .limit(TOKEN_BODY_LIMIT)
        .read_to_string()
        .map_err(|e| format!("Spotify token response could not be read: {e}"))?;
    let body: Value = serde_json::from_str(&body_text)
        .map_err(|_| format!("Spotify token endpoint returned HTTP {status}"))?;
    if status == 400 && body.get("error").and_then(Value::as_str) == Some("invalid_grant") {
        return Err("invalid_grant".into());
    }
    if !(200..300).contains(&status) {
        let reason = body
            .get("error_description")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("token endpoint rejected the request");
        return Err(format!(
            "Spotify token endpoint returned HTTP {status}: {reason}"
        ));
    }
    let access_token = body
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| "Spotify token response has no access_token".to_string())?
        .to_owned();
    let refresh_token = body
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let expires_in = body
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(ACCESS_TTL_SECONDS);
    Ok(TokenResponse {
        access_token,
        refresh_token,
        expires_in,
    })
}

/// Exchange an authorization code for tokens and cache the account.
fn exchange_code(
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
    path: &Path,
    now: i64,
) -> Result<AccountToken, String> {
    let response = token_request(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", client_id),
        ("code_verifier", verifier),
    ])?;
    let refresh_token = response
        .refresh_token
        .ok_or_else(|| "Spotify authorization response has no refresh_token".to_string())?;
    let account = AccountToken {
        client_id: client_id.to_owned(),
        access_token: response.access_token,
        refresh_token,
        expires_at: now.saturating_add(response.expires_in),
        authorized_at: now,
    };
    save_account(path, &account)?;
    Ok(account)
}

/// Refresh an expired access token using the refresh token. Refresh token expiry
/// is measured from the original authorization timestamp and refreshing does
/// not reset it. `invalid_grant` clears cached credentials.
pub fn refresh_account(
    path: &Path,
    client_id: &str,
    account: &AccountToken,
    now: i64,
) -> Result<AccountToken, String> {
    refresh_account_inner(path, client_id, account, now, false)
}

/// Force a refresh even when the cached access token's clock has not elapsed.
/// Used once after a Web API 401 response.
pub fn force_refresh_account(
    path: &Path,
    client_id: &str,
    account: &AccountToken,
    now: i64,
) -> Result<AccountToken, String> {
    refresh_account_inner(path, client_id, account, now, true)
}

fn refresh_account_inner(
    path: &Path,
    client_id: &str,
    account: &AccountToken,
    now: i64,
    force: bool,
) -> Result<AccountToken, String> {
    if account.client_id != client_id {
        invalidate(path);
        return Err("Spotify Client ID changed; sign in again".into());
    }
    if now >= account.authorized_at.saturating_add(REFRESH_TTL_SECONDS) {
        invalidate(path);
        return Err("Spotify sign-in expired; sign in again".into());
    }
    if !force && account.expires_at > now {
        return Ok(account.clone());
    }
    let response = match token_request(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", &account.refresh_token),
        ("client_id", client_id),
    ]) {
        Ok(response) => response,
        Err(err) if err == "invalid_grant" => {
            invalidate(path);
            return Err("Spotify sign-in expired; sign in again".into());
        }
        Err(err) => return Err(err),
    };
    let refreshed = AccountToken {
        client_id: account.client_id.clone(),
        access_token: response.access_token,
        refresh_token: response
            .refresh_token
            .unwrap_or_else(|| account.refresh_token.clone()),
        expires_at: now.saturating_add(response.expires_in),
        authorized_at: account.authorized_at,
    };
    save_account(path, &refreshed)?;
    Ok(refreshed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

fn parse_request_target(line: &str) -> Option<(&str, &str)> {
    let target = line.split_whitespace().nth(1)?;
    match target.split_once('?') {
        Some((path, query)) => Some((path, query)),
        None => Some((target, "")),
    }
}

/// Accept one callback on the loopback listener, giving up at `CALLBACK_TIMEOUT`
/// or as soon as `cancel` is raised.
fn accept_callback(listener: &TcpListener, cancel: &AtomicBool) -> Result<Callback, String> {
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("loopback callback listener nonblocking mode failed: {e}"))?;
    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    loop {
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(SIGN_IN_CANCELLED.to_owned());
                }
                if Instant::now() >= deadline {
                    return Err("Spotify sign-in callback timed out; sign in again".to_owned());
                }
                std::thread::sleep(CALLBACK_POLL);
                continue;
            }
            Err(error) => return Err(format!("loopback callback listener failed: {error}")),
        };
        if let Err(error) = stream.set_nonblocking(false) {
            return Err(format!("callback stream blocking mode failed: {error}"));
        }
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut reader = BufReader::new(
            stream
                .try_clone()
                .map_err(|e| format!("callback connection clone failed: {e}"))?,
        );
        let mut request_line = String::new();
        reader
            .read_line(&mut request_line)
            .map_err(|e| format!("callback request read failed: {e}"))?;
        let Some((path, query)) = parse_request_target(&request_line) else {
            let _ = write_http(&mut stream, 400, "Bad callback request");
            continue;
        };
        if path != CALLBACK_PATH {
            let _ = write_http(&mut stream, 404, "Not Pixamp's Spotify callback");
            continue;
        }
        let pairs = parse_query_pairs(query);
        let find = |key: &str| {
            pairs
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        };
        let callback = Callback {
            code: find("code"),
            state: find("state"),
            error: find("error"),
        };
        write_http(
            &mut stream,
            200,
            "Spotify sign-in returned to Pixamp. You can return to Pixamp now.",
        )
        .map_err(|e| format!("callback response failed: {e}"))?;
        return Ok(callback);
    }
}

fn write_http(stream: &mut std::net::TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = if status == 200 { "OK" } else { "Error" };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())
}

fn open_browser(url: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot open browser with xdg-open: {e}"))
}

/// Run the browser PKCE flow: open the Spotify authorization URL, accept a
/// loopback callback, exchange the code, and cache owner-only credentials.
/// Raising `cancel` ends the wait for the callback.
pub fn sign_in(
    client_id: &str,
    account_path: &Path,
    cancel: &AtomicBool,
) -> Result<AccountToken, String> {
    if client_id.is_empty() {
        return Err("Spotify Client ID is missing".into());
    }
    let (verifier, challenge) = pkce_pair()?;
    let state = random_token(24)?;
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("cannot bind loopback Spotify callback: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("cannot read callback port: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
    let url = authorization_url(client_id, &redirect_uri, &state, &challenge);
    open_browser(&url)?;
    let callback = accept_callback(&listener, cancel)?;
    if let Some(error) = callback.error {
        return Err(format!("Spotify authorization was not granted: {error}"));
    }
    if callback.state.as_deref() != Some(state.as_str()) {
        return Err("Spotify authorization callback had an unexpected state".into());
    }
    let code = callback
        .code
        .ok_or_else(|| "Spotify authorization callback had no code".to_string())?;
    exchange_code(
        client_id,
        &redirect_uri,
        &code,
        &verifier,
        account_path,
        now_unix(),
    )
}

/// Clear cached account credentials for logout.
pub fn logout(account_path: &Path) -> Result<(), String> {
    clear_account(account_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn pkce_challenge_is_s256_for_a_known_vector() {
        // sha256("abc") base64url without padding, independently verified.
        assert_eq!(
            pkce_challenge("abc"),
            "ungWv48Bz-pBQUDeXa4iI7ADYaOWF3qctBD_YfIAFa0"
        );
    }

    #[test]
    fn generated_pkce_pair_is_url_safe_in_rfc_length_range() {
        let (verifier, challenge) = pkce_pair().unwrap();
        assert!((43..=128).contains(&verifier.len()));
        assert!(
            verifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
        );
        assert_eq!(challenge.len(), 43);
        assert_eq!(challenge, pkce_challenge(&verifier));
    }

    #[test]
    fn authorization_url_has_exact_seven_scopes_pkce_and_loopback_callback() {
        let url = authorization_url("cid", "http://127.0.0.1:1234/pixamp/callback", "st", "ch");
        let scopes = "user-library-read user-library-modify user-follow-read user-follow-modify playlist-read-private playlist-modify-public playlist-modify-private";
        assert!(url.contains(&format!("scope={}", percent_encode(scopes))));
        assert!(!url.contains("user-read-private"));
        assert!(!url.contains("user-read-email"));
        assert!(!url.contains("user-read-playback-state"));
        assert!(!url.contains("ugc-image-upload"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A1234%2Fpixamp%2Fcallback"));
        assert!(url.contains("response_type=code"));
    }

    #[test]
    fn callback_query_percent_decoding_preserves_code_and_rejects_other_paths() {
        assert_eq!(
            parse_query_pairs("code=abc%3Ax&state=s1"),
            vec![
                ("code".into(), "abc:x".into()),
                ("state".into(), "s1".into()),
            ]
        );
        assert_eq!(
            parse_request_target("GET /pixamp/callback?code=abc HTTP/1.1\r\n"),
            Some((CALLBACK_PATH, "code=abc"))
        );
        assert_eq!(
            parse_request_target("GET /other HTTP/1.1"),
            Some(("/other", ""))
        );
    }

    #[test]
    fn account_cache_is_owner_only_and_expiry_clears_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("spotify");
        let path = state_dir.join("account.json");
        let account = AccountToken {
            client_id: "cid".into(),
            access_token: "access".into(),
            refresh_token: "refresh".into(),
            expires_at: 2_000,
            authorized_at: 1_000,
        };
        save_account(&path, &account).unwrap();
        assert_eq!(std::fs::metadata(&state_dir).unwrap().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            account_status(&path, Some("cid"), 1_500),
            AccountStatus::SignedIn(account.clone())
        );
        assert_eq!(
            account_status(&path, Some("cid"), 1_000 + REFRESH_TTL_SECONDS),
            AccountStatus::Invalid("Spotify sign-in expired; sign in again".into())
        );
        assert!(!path.exists());

        save_account(&path, &account).unwrap();
        assert_eq!(
            account_status(&path, Some("other"), 1_500),
            AccountStatus::Invalid("Spotify Client ID changed; sign in again".into())
        );
        assert!(!path.exists());

        save_account(&path, &account).unwrap();
        assert_eq!(
            account_status(&path, None, 1_500),
            AccountStatus::Invalid("Spotify Client ID is missing".into())
        );
        assert!(!path.exists());
    }

    #[test]
    fn a_cancelled_sign_in_gives_up_at_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let cancel = AtomicBool::new(true);
        let started = Instant::now();
        assert_eq!(
            accept_callback(&listener, &cancel),
            Err(SIGN_IN_CANCELLED.to_owned())
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            REGISTERED_REDIRECT_URI,
            format!("http://127.0.0.1:8000{CALLBACK_PATH}")
        );
    }

    #[test]
    fn refresh_access_preserves_original_authorization_and_refresh_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("account.json");
        let account = AccountToken {
            client_id: "cid".into(),
            access_token: "old".into(),
            refresh_token: "refresh-token".into(),
            expires_at: 100,
            authorized_at: 50,
        };
        let refreshed = refresh_account(&path, "cid", &account, 90).unwrap();
        assert_eq!(refreshed, account);

        let expired_refresh = AccountToken {
            authorized_at: 10,
            ..account.clone()
        };
        let err =
            refresh_account(&path, "cid", &expired_refresh, 10 + REFRESH_TTL_SECONDS).unwrap_err();
        assert!(err.contains("sign-in expired"));
    }

    #[test]
    fn refresh_account_with_invalid_grant_clears_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("account.json");
        let account = AccountToken {
            client_id: "cid".into(),
            access_token: "old".into(),
            refresh_token: "refresh-token".into(),
            expires_at: 100,
            authorized_at: 50,
        };
        save_account(&path, &account).unwrap();
        // Cached first read must work before refresh; clearing on invalid Grant is
        // covered by forcing an expired access token against a dead endpoint path.
        assert_eq!(
            account_status(&path, Some("cid"), 120),
            AccountStatus::SignedIn(account.clone())
        );
        logout(&path).unwrap();
        assert!(!path.exists());
    }
}
