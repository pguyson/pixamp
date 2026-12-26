//! Blocking HTTP transport, account refresh, Retry-After handling, quota pause
//! tracking, and bounded error classification for the Web API client.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::Value;

use super::cache::SessionCache;
use super::model::{ApiError, Scope};
use crate::spotify::auth::{self, AccountStatus, AccountToken};

const API_BASE: &str = "https://api.spotify.com/v1";
const WEB_BODY_LIMIT: u64 = 16 * 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
/// Rate-limit retry attempts including the initial request: bounded within 3-5.
const MAX_RATE_LIMIT_ATTEMPTS: u32 = 4;
const RATE_RETRY_MAX_WAIT_SECONDS: u64 = 60;
const QUOTA_DEFAULT_WAIT_SECONDS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ResponseClass {
    Ok(Value),
    Unauthorized,
    RateLimit {
        retry_after: Option<u64>,
    },
    Quota {
        retry_after: Option<u64>,
        reason: String,
    },
    SnapshotConflict,
    Notice(String),
}

#[derive(Debug)]
pub struct WebClient {
    agent: ureq::Agent,
    account_path: PathBuf,
    client_id: String,
    pub(super) token: Option<AccountToken>,
    pub(super) cache: SessionCache,
    pub(super) paused: HashMap<Scope, Instant>,
    /// Followed-artists cursor for each loaded cursor page. Cleared on logout
    /// and mutations.
    pub(super) artist_cursors: HashMap<usize, Option<String>>,
}

impl WebClient {
    /// Build a client with the initially loaded Account token, or `None` on the
    /// Sign In Screen. Token file validation/notices happen in the worker.
    pub fn new(account_path: PathBuf, client_id: String, token: Option<AccountToken>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(HTTP_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            agent,
            account_path,
            client_id,
            token,
            cache: SessionCache::new(),
            paused: HashMap::new(),
            artist_cursors: HashMap::new(),
        }
    }

    pub fn account_path(&self) -> &Path {
        &self.account_path
    }

    /// Sign in and refresh with `client_id` from now on: the one just
    /// entered on the Canvas.
    pub fn set_client_id(&mut self, client_id: String) {
        self.client_id = client_id;
    }

    pub fn token_present(&self) -> bool {
        self.token.is_some()
    }

    /// Clear all session-memory state on logout: token reference, Web cache,
    /// quota pauses, cursors. No disk data beyond credentials handled by logout.
    pub fn clear_session(&mut self) {
        self.token = None;
        self.cache.clear();
        self.paused.clear();
        self.artist_cursors.clear();
    }

    /// Install a freshly authorized Account token and start from a clean Web
    /// session-memory cache.
    pub fn set_account_token(&mut self, token: AccountToken) {
        self.clear_session();
        self.token = Some(token);
    }

    fn invalidate_account(&mut self, message: String) -> ApiError {
        let _ = auth::clear_account(&self.account_path);
        self.token = None;
        self.cache.clear();
        ApiError::AuthRevoked(message)
    }

    fn refresh_token(
        &mut self,
        account: AccountToken,
        now: i64,
        force: bool,
    ) -> Result<AccountToken, ApiError> {
        let refreshed = if force {
            auth::force_refresh_account(&self.account_path, &self.client_id, &account, now)
        } else {
            auth::refresh_account(&self.account_path, &self.client_id, &account, now)
        };
        match refreshed {
            Ok(refreshed) => {
                self.token = Some(refreshed.clone());
                Ok(refreshed)
            }
            Err(message) => {
                let account_cleared = !self.account_path.exists();
                if account_cleared || message.contains("sign in again") {
                    Err(self.invalidate_account(message))
                } else {
                    Err(ApiError::Notice(message))
                }
            }
        }
    }

    /// Ensure an access token is available, refreshing an expired access token
    /// from the refresh token. Refresh expiry stays anchored to the original
    /// authorization timestamp.
    pub(super) fn ensure_token(&mut self) -> Result<AccountToken, ApiError> {
        let now = auth::now_unix();
        if let Some(account) = self.token.clone() {
            if account.expires_at > now {
                return Ok(account);
            }
            return self.refresh_token(account, now, false);
        }
        match auth::account_status(&self.account_path, Some(&self.client_id), now) {
            AccountStatus::SignedIn(account) => {
                self.token = Some(account.clone());
                if account.expires_at > now {
                    Ok(account)
                } else {
                    self.refresh_token(account, now, false)
                }
            }
            AccountStatus::Invalid(message) => Err(self.invalidate_account(message)),
            AccountStatus::Absent => {
                Err(self.invalidate_account("Spotify account not signed in".into()))
            }
        }
    }

    fn check_paused(&mut self, scope: Scope) -> Result<(), ApiError> {
        let now = Instant::now();
        if let Some(until) = self.paused.get(&scope).copied() {
            if now < until {
                let retry_after = until.duration_since(now).as_secs().max(1);
                return Err(ApiError::Quota {
                    scope,
                    retry_after: Some(retry_after),
                    reason: "QUOTA_EXCEEDED".into(),
                });
            }
            self.paused.remove(&scope);
        }
        Ok(())
    }

    fn pause_scope(&mut self, scope: Scope, retry_after: Option<u64>) {
        let seconds = retry_after.unwrap_or(QUOTA_DEFAULT_WAIT_SECONDS);
        if seconds == 0 {
            self.paused.remove(&scope);
            return;
        }
        let until = Instant::now()
            .checked_add(Duration::from_secs(seconds))
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(3600));
        self.paused.insert(scope, until);
    }

    fn query_url(path: &str, query: &[(&str, String)]) -> String {
        let mut url = format!("{API_BASE}{path}");
        if !query.is_empty() {
            url.push('?');
            for (index, (key, value)) in query.iter().enumerate() {
                if index > 0 {
                    url.push('&');
                }
                url.push_str(key);
                url.push('=');
                url.push_str(&percent_encode(value));
            }
        }
        url
    }

    fn cache_key(path: &str, query: &[(&str, String)]) -> String {
        let mut key = format!("GET {path}");
        for (name, value) in query {
            key.push('|');
            key.push_str(name);
            key.push('=');
            key.push_str(&percent_encode(value));
        }
        key
    }

    fn perform_http(
        &self,
        token: &str,
        method: HttpMethod,
        url: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Option<String>, String), ApiError> {
        let authorization = format!("Bearer {token}");
        let result = match method {
            HttpMethod::Get => self
                .agent
                .get(url)
                .header("Authorization", &authorization)
                .header("Accept", "application/json")
                .call(),
            HttpMethod::Delete => {
                let request = self
                    .agent
                    .delete(url)
                    .header("Authorization", &authorization)
                    .header("Accept", "application/json");
                if let Some(body) = body {
                    request
                        .force_send_body()
                        .header("Accept", "application/json")
                        .send_json(body)
                } else {
                    request.call()
                }
            }
            HttpMethod::Post => {
                let request = self
                    .agent
                    .post(url)
                    .header("Authorization", &authorization)
                    .header("Accept", "application/json");
                if let Some(body) = body {
                    request.send_json(body)
                } else {
                    request.send_empty()
                }
            }
            HttpMethod::Put => {
                let request = self
                    .agent
                    .put(url)
                    .header("Authorization", &authorization)
                    .header("Accept", "application/json");
                if let Some(body) = body {
                    request.send_json(body)
                } else {
                    request.send_empty()
                }
            }
        };
        let mut response =
            result.map_err(|e| ApiError::Notice(format!("Spotify Web API network error: {e}")))?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|header| header.to_str().ok())
            .map(str::to_owned);
        let body_text = response
            .body_mut()
            .with_config()
            .limit(WEB_BODY_LIMIT)
            .read_to_string()
            .map_err(|e| {
                ApiError::Notice(format!("Spotify Web API response could not be read: {e}"))
            })?;
        Ok((status, retry_after, body_text))
    }

    /// Authenticated request with transparent one-time access refresh on 401,
    /// bounded Retry-After retries for non-quota 429s, quota pause tracking,
    /// snapshot-conflict classification, and no automatic retry for network or
    /// mutation errors.
    pub(super) fn request_json(
        &mut self,
        method: HttpMethod,
        scope: Scope,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<Value, ApiError> {
        let mut token = self.ensure_token()?;
        let mut auth_refreshed = false;
        let mut rate_attempts: u32 = 0;
        let url = Self::query_url(path, query);
        loop {
            self.check_paused(scope)?;
            let (status, retry_header, body_text) =
                self.perform_http(&token.access_token, method, &url, body)?;
            match classify_response(status, retry_header.as_deref(), &body_text, scope) {
                ResponseClass::Ok(value) => return Ok(value),
                ResponseClass::Unauthorized => {
                    if !auth_refreshed {
                        auth_refreshed = true;
                        token = self.refresh_token(token.clone(), auth::now_unix(), true)?;
                        continue;
                    }
                    return Err(self.invalidate_account(
                        "Spotify authorization expired; sign in again".into(),
                    ));
                }
                ResponseClass::RateLimit { retry_after } => {
                    if rate_attempts + 1 < MAX_RATE_LIMIT_ATTEMPTS {
                        rate_attempts += 1;
                        std::thread::sleep(retry_delay(retry_after));
                        continue;
                    }
                    return Err(ApiError::Notice(format!(
                        "Spotify rate limit exceeded; try again after {} seconds",
                        retry_after.unwrap_or(1)
                    )));
                }
                ResponseClass::Quota {
                    retry_after,
                    reason,
                } => {
                    self.pause_scope(scope, retry_after);
                    return Err(ApiError::Quota {
                        scope,
                        retry_after,
                        reason,
                    });
                }
                ResponseClass::SnapshotConflict => return Err(ApiError::SnapshotConflict),
                ResponseClass::Notice(message) => return Err(ApiError::Notice(message)),
            }
        }
    }

    /// Cache a successful authenticated GET in session memory (5 min TTL, 256
    /// entries). Quota pause is checked before cache reads so paused endpoints
    /// surface the unavailable Notice without silently serving stale data.
    pub(super) fn get_json(
        &mut self,
        scope: Scope,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Value, ApiError> {
        self.check_paused(scope)?;
        let key = Self::cache_key(path, query);
        if let Some(value) = self.cache.get(&key) {
            return Ok(value);
        }
        let value = self.request_json(HttpMethod::Get, scope, path, query, None)?;
        self.cache.put(key, value.clone());
        Ok(value)
    }

    pub(super) fn get_json_uncached(
        &mut self,
        scope: Scope,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Value, ApiError> {
        self.request_json(HttpMethod::Get, scope, path, query, None)
    }
}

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

pub(super) fn parse_retry_after(header: Option<&str>) -> Option<u64> {
    header?.trim().parse::<u64>().ok()
}

pub(super) fn retry_delay(retry_after: Option<u64>) -> Duration {
    Duration::from_secs(retry_after.unwrap_or(1).min(RATE_RETRY_MAX_WAIT_SECONDS))
}

fn truncate_message(message: &str) -> String {
    message.chars().take(200).collect()
}

fn response_json(body_text: &str) -> Option<Value> {
    let trimmed = body_text.trim();
    if trimmed.is_empty() {
        None
    } else {
        serde_json::from_str(trimmed).ok()
    }
}

fn error_message(body: &Option<Value>) -> Option<String> {
    let error = body.as_ref()?.get("error")?;
    if let Some(message) = error.get("message").and_then(Value::as_str) {
        return Some(message.to_owned());
    }
    if let Some(message) = error.as_str() {
        return Some(message.to_owned());
    }
    if let Some(description) = error.get("error_description").and_then(Value::as_str) {
        return Some(description.to_owned());
    }
    None
}

fn quota_reason(body: &Option<Value>) -> Option<String> {
    body.as_ref()?
        .get("error")?
        .get("reason")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Pure HTTP status/body classification, independent of transport/auth retries.
pub(super) fn classify_response(
    status: u16,
    retry_header: Option<&str>,
    body_text: &str,
    _scope: Scope,
) -> ResponseClass {
    if (200..300).contains(&status) {
        let trimmed = body_text.trim();
        if trimmed.is_empty() {
            return ResponseClass::Ok(Value::Null);
        }
        return match serde_json::from_str::<Value>(trimmed) {
            Ok(value) => ResponseClass::Ok(value),
            Err(_) => ResponseClass::Notice("Spotify Web API returned invalid JSON".into()),
        };
    }
    if status == 401 {
        return ResponseClass::Unauthorized;
    }
    let body = response_json(body_text);
    if status == 429 {
        let retry_after = parse_retry_after(retry_header);
        if quota_reason(&body).as_deref() == Some("QUOTA_EXCEEDED") {
            return ResponseClass::Quota {
                retry_after,
                reason: "QUOTA_EXCEEDED".into(),
            };
        }
        return ResponseClass::RateLimit { retry_after };
    }
    let message = error_message(&body).map(|message| truncate_message(&message));
    if status == 409
        || message
            .as_ref()
            .is_some_and(|message| message.to_ascii_lowercase().contains("snapshot"))
    {
        return ResponseClass::SnapshotConflict;
    }
    let notice = match status {
        403 => match message {
            Some(message) if !message.is_empty() => format!("Spotify rejected the request (HTTP 403): {message}"),
            _ => "Spotify rejected the request (HTTP 403); check account scopes, playlist ownership and collaborative settings".into(),
        },
        404 => "Spotify item not found (HTTP 404)".into(),
        500..=599 => format!("Spotify Web API unavailable (HTTP {status})"),
        _ => match message {
            Some(message) if !message.is_empty() => {
                format!("Spotify Web API request failed (HTTP {status}): {message}")
            }
            _ => format!("Spotify Web API request failed (HTTP {status})"),
        },
    };
    ResponseClass::Notice(notice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retry_after_header_and_bounded_delay() {
        assert_eq!(parse_retry_after(Some(" 12 ")), Some(12));
        assert_eq!(
            parse_retry_after(Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            None
        );
        assert_eq!(parse_retry_after(None), None);
        assert_eq!(retry_delay(Some(3)), Duration::from_secs(3));
        assert_eq!(retry_delay(Some(600)), Duration::from_secs(60));
        assert_eq!(retry_delay(None), Duration::from_secs(1));
    }

    #[test]
    fn response_classification_handles_success_auth_and_errors() {
        assert_eq!(
            classify_response(200, None, r#"{"ok":true}"#, Scope::Search),
            ResponseClass::Ok(json!({"ok": true}))
        );
        assert_eq!(
            classify_response(204, None, "", Scope::Library),
            ResponseClass::Ok(Value::Null)
        );
        assert_eq!(
            classify_response(401, None, "", Scope::Profile),
            ResponseClass::Unauthorized
        );
        assert_eq!(
            classify_response(200, None, "not json", Scope::Search),
            ResponseClass::Notice("Spotify Web API returned invalid JSON".into())
        );
        assert!(matches!(
            classify_response(403, None, r#"{"error":{"message":"not owner"}}"#, Scope::Playlists),
            ResponseClass::Notice(message) if message.contains("not owner") && message.contains("403")
        ));
        assert!(matches!(
            classify_response(404, None, "", Scope::Catalog),
            ResponseClass::Notice(message) if message.contains("404")
        ));
        assert!(matches!(
            classify_response(503, None, "", Scope::Search),
            ResponseClass::Notice(message) if message.contains("unavailable") && message.contains("503")
        ));
    }

    #[test]
    fn quota_and_rate_limit_429_are_distinguished() {
        let quota_body = r#"{"error":{"reason":"QUOTA_EXCEEDED","message":"quota"}}"#;
        assert_eq!(
            classify_response(429, Some("30"), quota_body, Scope::Search),
            ResponseClass::Quota {
                retry_after: Some(30),
                reason: "QUOTA_EXCEEDED".into(),
            }
        );
        assert_eq!(
            classify_response(
                429,
                Some("7"),
                r#"{"error":{"message":"rate"}}"#,
                Scope::Library
            ),
            ResponseClass::RateLimit {
                retry_after: Some(7)
            }
        );
    }

    #[test]
    fn snapshot_conflicts_are_detected_by_status_or_message() {
        assert_eq!(
            classify_response(409, None, "", Scope::Playlists),
            ResponseClass::SnapshotConflict
        );
        let stale = r#"{"error":{"message":"Snapshot id is invalid"}}"#;
        assert_eq!(
            classify_response(400, None, stale, Scope::Playlists),
            ResponseClass::SnapshotConflict
        );
        assert_eq!(
            classify_response(
                400,
                None,
                r#"{"error":{"message":"bad name"}}"#,
                Scope::Playlists
            ),
            ResponseClass::Notice("Spotify Web API request failed (HTTP 400): bad name".into())
        );
    }

    #[test]
    fn query_url_percent_encodes_tag_and_query_values() {
        let url = WebClient::query_url(
            "/search",
            &[
                ("q", "love tag:new".into()),
                ("type", "track".into()),
                ("limit", "5".into()),
            ],
        );
        assert_eq!(
            url,
            "https://api.spotify.com/v1/search?q=love%20tag%3Anew&type=track&limit=5"
        );
        assert_eq!(
            WebClient::cache_key("/search", &[("q", "love tag:new".into())]),
            "GET /search|q=love%20tag%3Anew"
        );
    }

    #[test]
    fn clearing_session_drops_cache_token_pauses_and_cursors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("account.json");
        let token = AccountToken {
            client_id: "cid".into(),
            access_token: "access".into(),
            refresh_token: "refresh".into(),
            expires_at: 2000,
            authorized_at: 50,
        };
        std::fs::write(&path, serde_json::to_vec(&token).unwrap()).unwrap();
        let mut client = WebClient::new(path, "cid".into(), Some(token));
        client.cache.put("k".into(), json!(1));
        client
            .paused
            .insert(Scope::Search, Instant::now() + Duration::from_secs(30));
        client.artist_cursors.insert(1, None);
        client.clear_session();
        assert!(client.cache.get("k").is_none());
        assert!(client.paused.is_empty());
        assert!(client.artist_cursors.is_empty());
        assert!(!client.token_present());
    }
}
