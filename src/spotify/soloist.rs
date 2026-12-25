//! Spotify Soloist supervision: owner lock, process lifecycle, pairing, API key
//! setup, runtime-file discovery, and the blocking loopback WebSocket client.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, IsTerminal, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use flate2::read::GzDecoder;
use tungstenite::Message;
use tungstenite::client::{IntoClientRequest, client_with_config};
use tungstenite::protocol::WebSocketConfig;

use super::protocol::{WsCommand, WsEvent, parse_ws_event};
use super::web::ApiError;

pub const DEVICE_NAME: &str = "Pixamp";
pub const DOWNLOADS_URL: &str =
    "https://developer.spotify.com/personal/documentation/soloist/reference/downloads-and-updates";
pub const SOLOIST_ARCHIVE_LINUX_ARM64_URL: &str =
    "https://soloist-builds.spotifycdn.com/soloist_release_arm64.tar.gz";
pub const SOLOIST_ARCHIVE_LINUX_ARM32_URL: &str =
    "https://soloist-builds.spotifycdn.com/soloist_release_arm32.tar.gz";
pub const SOLOIST_ARCHIVE_LINUX_X86_64_URL: &str =
    "https://soloist-builds.spotifycdn.com/soloist_release_x86_64.tar.gz";
pub const SOLOIST_ARCHIVE_MACOS_ARM64_URL: &str =
    "https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz";
pub const SOLOIST_ARCHIVE_WINDOWS_X86_64_URL: &str =
    "https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip";
pub const SOLOIST_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
pub const SOLOIST_ARCHIVE_LIMIT: u64 = 128 * 1024 * 1024;
pub const SOLOIST_UNPACKED_LIMIT: u64 = 256 * 1024 * 1024;
pub const DASHBOARD_URL: &str = "https://developer.spotify.com/dashboard/soloist";
pub const WS_FILE: &str = "ws.addr";
pub const WS_PORT_FILE: &str = "ws.port";
pub const PID_FILE: &str = "soloist.pid";
pub const WS_RECONNECT_ATTEMPTS: u32 = 4;
pub const WS_STARTUP_PROBE: Duration = Duration::from_millis(50);
pub const WS_STARTUP_ATTEMPTS: u32 = 40;
pub const WS_READ_POLL: Duration = Duration::from_millis(100);

/// Paths Pixamp owns for Soloist state and cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoloistPaths {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl SoloistPaths {
    pub fn from_config(config: &crate::config::Config) -> Self {
        Self {
            data_dir: config.soloist_data_dir(),
            cache_dir: config.soloist_cache_dir(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSoloist {
    pub path: PathBuf,
    pub downloaded: bool,
}

/// Official archive URL for a documented Soloist operating system/architecture.
pub fn soloist_archive_url_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "aarch64") => Some(SOLOIST_ARCHIVE_LINUX_ARM64_URL),
        ("linux", "arm") => Some(SOLOIST_ARCHIVE_LINUX_ARM32_URL),
        ("linux", "x86_64") => Some(SOLOIST_ARCHIVE_LINUX_X86_64_URL),
        ("macos", "aarch64") => Some(SOLOIST_ARCHIVE_MACOS_ARM64_URL),
        ("windows", "x86_64") => Some(SOLOIST_ARCHIVE_WINDOWS_X86_64_URL),
        _ => None,
    }
}

pub fn soloist_archive_url() -> Result<&'static str, String> {
    soloist_archive_url_for(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
        format!(
            "Spotify Soloist has no official archive for {} {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })
}

/// Outcome of acquiring the per-host Playback Owner lock.
pub enum OwnerLockOutcome {
    Acquired(OwnerLock),
    Conflict,
}

/// Owner-only lock file held for the lifetime of the Playback Owner.
pub struct OwnerLock {
    file: File,
}

impl OwnerLock {
    pub fn acquire(lock_path: &Path) -> Result<OwnerLockOutcome, String> {
        if let Some(parent) = lock_path.parent() {
            ensure_private_dir(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path)
            .map_err(|e| format!("opening Playback Owner lock {}: {e}", lock_path.display()))?;
        fs::set_permissions(lock_path, fs::Permissions::from_mode(0o600)).map_err(|e| {
            format!(
                "protecting Playback Owner lock {}: {e}",
                lock_path.display()
            )
        })?;
        match file.try_lock() {
            Ok(()) => Ok(OwnerLockOutcome::Acquired(OwnerLock { file })),
            Err(_) => Ok(OwnerLockOutcome::Conflict),
        }
    }
}

impl Drop for OwnerLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// Create a directory owned by the current user with mode 0700.
pub fn ensure_private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| format!("creating {}: {e}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("protecting {}: {e}", path.display()))
}

/// Create or read the persistent per-host Spotify Device identity, owner-only.
pub fn ensure_device_identity(
    device_id_path: &Path,
    random_bytes: &mut dyn FnMut(usize) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    if let Some(parent) = device_id_path.parent() {
        ensure_private_dir(parent)?;
    }
    if device_id_path.exists() {
        fs::set_permissions(device_id_path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("protecting {}: {e}", device_id_path.display()))?;
        let existing = fs::read_to_string(device_id_path)
            .map_err(|e| format!("reading {}: {e}", device_id_path.display()))?;
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_owned());
        }
    }
    let bytes = random_bytes(16)?;
    let mut value = String::with_capacity(bytes.len() * 2 + 1);
    use std::fmt::Write as _;
    for byte in bytes {
        let _ = write!(value, "{byte:02x}");
    }
    let tmp = device_id_path.with_extension("tmp");
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    options.create(true).truncate(true).write(true).mode(0o600);
    let mut file = options
        .open(&tmp)
        .map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    file.write_all(value.as_bytes())
        .map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    file.write_all(b"\n")
        .map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("protecting {}: {e}", tmp.display()))?;
    fs::rename(&tmp, device_id_path)
        .map_err(|e| format!("installing {}: {e}", device_id_path.display()))?;
    Ok(value)
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Resolve the Soloist executable from config or a PATH scan.
pub fn resolve_soloist_in(
    configured: Option<&str>,
    path_env: Option<&std::ffi::OsStr>,
) -> Result<PathBuf, String> {
    if let Some(configured) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(configured);
        if configured.contains('/') {
            return if is_executable(&path) {
                Ok(path)
            } else {
                Err(format!(
                    "Configured Soloist binary {} is not executable",
                    path.display()
                ))
            };
        }
        // A bare configured name is looked up on PATH like the default binary.
        return path_lookup(configured, path_env).ok_or_else(|| {
            format!("Configured Soloist binary `{configured}` was not found on PATH")
        });
    }
    path_lookup("soloist", path_env).ok_or_else(|| {
        "Spotify Soloist binary not found; install Soloist or set [spotify] soloist_bin".to_owned()
    })
}

pub fn resolve_soloist(config: &crate::config::Spotify) -> Result<PathBuf, String> {
    resolve_soloist_in(
        config.soloist_bin.as_deref(),
        std::env::var_os("PATH").as_deref(),
    )
}

/// Resolve configured or PATH Soloist first, then Pixamp's downloaded binary.
/// Downloads the official Spotify archive only when enabled and no executable resolves.
pub fn resolve_soloist_for_config(
    config: &crate::config::Config,
) -> Result<ResolvedSoloist, String> {
    let configured = config
        .spotify
        .soloist_bin
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if configured.is_some() {
        return resolve_soloist_in(configured, std::env::var_os("PATH").as_deref()).map(|path| {
            ResolvedSoloist {
                path,
                downloaded: false,
            }
        });
    }
    if let Ok(path) = resolve_soloist_in(None, std::env::var_os("PATH").as_deref()) {
        return Ok(ResolvedSoloist {
            path,
            downloaded: false,
        });
    }
    let target = config.soloist_downloaded_path();
    if is_executable(&target) {
        return Ok(ResolvedSoloist {
            path: target,
            downloaded: true,
        });
    }
    if config.spotify.auto_download {
        match download_soloist(&target) {
            Ok(path) => Ok(ResolvedSoloist {
                path,
                downloaded: true,
            }),
            Err(error) => Err(format!(
                "Spotify Soloist download failed: {error}; download Soloist from {DOWNLOADS_URL}"
            )),
        }
    } else {
        Err(format!(
            "Spotify Soloist binary not found; install Soloist, set [spotify] soloist_bin, or download from {DOWNLOADS_URL}"
        ))
    }
}

/// Download an official Soloist archive URL and install its regular `soloist`
/// executable atomically at `target`, owner-only mode 0700.
pub fn download_soloist_from_url(url: &str, target: &Path) -> Result<PathBuf, String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(format!("unsupported Soloist archive URL {url}"));
    }
    if std::env::consts::OS == "windows" {
        return Err("Spotify Soloist Windows zip archives are not supported by Pixamp".to_owned());
    }
    let parent = target.parent().ok_or_else(|| {
        format!(
            "Soloist target {} has no parent directory",
            target.display()
        )
    })?;
    ensure_private_dir(parent)?;
    let archive = fetch_soloist_archive(url)?;
    let bytes = extract_soloist_from_tar_gz(&archive)?;
    install_downloaded_binary(target, &bytes)?;
    Ok(target.to_path_buf())
}

pub fn download_soloist(target: &Path) -> Result<PathBuf, String> {
    download_soloist_from_url(soloist_archive_url()?, target)
}

fn fetch_soloist_archive(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(SOLOIST_DOWNLOAD_TIMEOUT))
        .build()
        .new_agent();
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| format!("requesting {url}: {error}"))?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(SOLOIST_ARCHIVE_LIMIT)
        .read_to_vec()
        .map_err(|error| format!("reading {url}: {error}"))?;
    if bytes.is_empty() {
        return Err(format!("archive from {url} is empty"));
    }
    Ok(bytes)
}

fn read_tar_block<R: Read>(reader: &mut R) -> Result<Option<[u8; 512]>, String> {
    let mut header = [0u8; 512];
    let mut read = 0usize;
    while read < header.len() {
        match reader.read(&mut header[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => return Err("truncated tar header".to_owned()),
            Ok(count) => read += count,
            Err(error) => return Err(format!("reading tar header: {error}")),
        }
    }
    Ok(Some(header))
}

fn parse_tar_octal(bytes: &[u8]) -> Result<u64, String> {
    let mut start = 0usize;
    let mut end = bytes.len();
    while start < end && matches!(bytes[start], b' ' | b'0') {
        start += 1;
    }
    while end > start && matches!(bytes[end - 1], b' ' | 0) {
        end -= 1;
    }
    if start == end {
        return Ok(0);
    }
    if bytes[start..end]
        .iter()
        .any(|byte| !(b'0'..=b'7').contains(byte))
    {
        return Err("tar size is not octal".to_owned());
    }
    let mut value = 0u64;
    for byte in &bytes[start..end] {
        value = value
            .checked_mul(8)
            .and_then(|value| value.checked_add(u64::from(*byte - b'0')))
            .ok_or_else(|| "tar size overflow".to_owned())?;
    }
    Ok(value)
}

fn tar_field_path(field: &[u8]) -> String {
    let end = field
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

fn tar_header_path(header: &[u8]) -> String {
    let name = tar_field_path(&header[..100]);
    let prefix = tar_field_path(&header[345..500]);
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    }
}

fn tar_padding(size: u64) -> u64 {
    (512 - size % 512) % 512
}

fn skip_tar_bytes<R: Read>(
    reader: &mut R,
    mut size: u64,
    consumed: &mut u64,
) -> Result<(), String> {
    let mut buffer = [0u8; 8192];
    while size > 0 {
        let remaining = SOLOIST_UNPACKED_LIMIT.saturating_sub(*consumed);
        if remaining == 0 {
            return Err("Soloist archive exceeds unpacked size limit".to_owned());
        }
        let take = usize::try_from(size.min(remaining).min(buffer.len() as u64))
            .map_err(|_| "tar skip size overflow".to_owned())?;
        let mut read = 0usize;
        while read < take {
            let count = reader
                .read(&mut buffer[read..take])
                .map_err(|error| format!("reading tar archive: {error}"))?;
            if count == 0 {
                return Err("truncated tar archive".to_owned());
            }
            read += count;
            *consumed = consumed
                .checked_add(count as u64)
                .ok_or_else(|| "tar byte count overflow".to_owned())?;
        }
        size -= take as u64;
    }
    Ok(())
}

fn read_tar_payload<R: Read>(
    reader: &mut R,
    size: u64,
    consumed: &mut u64,
    limit: u64,
) -> Result<Vec<u8>, String> {
    if size > limit {
        return Err(format!("tar entry exceeds {limit} bytes"));
    }
    let available = SOLOIST_UNPACKED_LIMIT.saturating_sub(*consumed);
    if size > available {
        return Err("Soloist archive exceeds unpacked size limit".to_owned());
    }
    let length = usize::try_from(size).map_err(|_| "tar payload size overflow".to_owned())?;
    let mut payload = vec![0u8; length];
    if let Err(error) = reader.read_exact(&mut payload) {
        return Err(format!("reading tar payload: {error}"));
    }
    *consumed = consumed
        .checked_add(size)
        .ok_or_else(|| "tar byte count overflow".to_owned())?;
    Ok(payload)
}

fn pax_path(payload: &[u8]) -> Option<String> {
    let mut rest = payload;
    while !rest.is_empty() {
        let space = rest.iter().position(|byte| *byte == b' ')?;
        let length_text = std::str::from_utf8(&rest[..space]).ok()?;
        let length = length_text.parse::<usize>().ok()?;
        if length == 0 || length > rest.len() {
            return None;
        }
        let record = &rest[..length];
        let record_text = std::str::from_utf8(record).ok()?.trim_end_matches('\n');
        if let Some((key, value)) = record_text.split_once(' ')
            && key == "path"
            && !value.is_empty()
        {
            return Some(value.to_owned());
        }
        rest = &rest[length..];
    }
    None
}

fn normalized_soloist_path(path: &str) -> Result<String, String> {
    if path.is_empty() || path.starts_with('/') || path.contains('\0') {
        return Err("tar entry path is invalid".to_owned());
    }
    let mut components = Vec::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => return Err("tar entry path escapes archive".to_owned()),
            other => components.push(other),
        }
    }
    if components.is_empty() {
        return Err("tar entry path is empty".to_owned());
    }
    Ok(components.join("/"))
}

/// Extract only the regular `soloist` executable from a gzip tar archive.
fn extract_soloist_from_tar_gz(archive: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = GzDecoder::new(Cursor::new(archive));
    let mut consumed = 0u64;
    let mut pending_path: Option<String> = None;
    while let Some(header) = read_tar_block(&mut reader)? {
        consumed = consumed
            .checked_add(512)
            .ok_or_else(|| "tar byte count overflow".to_owned())?;
        if consumed > SOLOIST_UNPACKED_LIMIT {
            return Err("Soloist archive exceeds unpacked size limit".to_owned());
        }
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let size = parse_tar_octal(&header[124..136])?;
        let kind = header[156];
        let padding = tar_padding(size);
        let path = pending_path
            .take()
            .unwrap_or_else(|| tar_header_path(&header));
        let path = normalized_soloist_path(&path)?;

        match kind {
            b'x' => {
                let payload = read_tar_payload(&mut reader, size, &mut consumed, 1024 * 1024)?;
                pending_path = pax_path(&payload);
                skip_tar_bytes(&mut reader, padding, &mut consumed)?;
            }
            b'g' => {
                skip_tar_bytes(&mut reader, size, &mut consumed)?;
                skip_tar_bytes(&mut reader, padding, &mut consumed)?;
            }
            b'L' => {
                let payload = read_tar_payload(&mut reader, size, &mut consumed, 1024 * 1024)?;
                pending_path = Some(
                    String::from_utf8_lossy(&payload)
                        .trim_end_matches('\0')
                        .to_owned(),
                );
                skip_tar_bytes(&mut reader, padding, &mut consumed)?;
            }
            b'0' | b'\0' | b'7' if path.rsplit('/').next() == Some("soloist") => {
                let payload =
                    read_tar_payload(&mut reader, size, &mut consumed, SOLOIST_ARCHIVE_LIMIT)?;
                skip_tar_bytes(&mut reader, padding, &mut consumed)?;
                return Ok(payload);
            }
            _ => {
                skip_tar_bytes(&mut reader, size, &mut consumed)?;
                skip_tar_bytes(&mut reader, padding, &mut consumed)?;
            }
        }
    }
    Err("archive does not contain a regular soloist executable".to_owned())
}

fn install_downloaded_binary(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target.parent().ok_or_else(|| {
        format!(
            "Soloist target {} has no parent directory",
            target.display()
        )
    })?;
    ensure_private_dir(parent)?;
    let temp = parent.join(format!("soloist.tmp.{}", std::process::id()));
    let write_result = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o700)
        .open(&temp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.flush()?;
            fs::set_permissions(&temp, fs::Permissions::from_mode(0o700))?;
            fs::rename(&temp, target)
        });
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp);
        return Err(format!("installing {}: {error}", target.display()));
    }
    Ok(())
}

fn path_lookup(name: &str, path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    for dir in std::env::split_paths(path_env) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Exact daemon arguments used by Pixamp.
pub fn daemon_args(paths: &SoloistPaths) -> Vec<String> {
    vec![
        "--device-name".to_owned(),
        DEVICE_NAME.to_owned(),
        "--data-dir".to_owned(),
        paths.data_dir.display().to_string(),
        "--cache-dir".to_owned(),
        paths.cache_dir.display().to_string(),
        "--ws".to_owned(),
        "127.0.0.1:0".to_owned(),
        "--initial-volume".to_owned(),
        "100".to_owned(),
    ]
}

/// Exact pairing arguments used by Pixamp.
pub fn pair_args(paths: &SoloistPaths) -> Vec<String> {
    vec![
        "--pair".to_owned(),
        "--device-name".to_owned(),
        DEVICE_NAME.to_owned(),
        "--data-dir".to_owned(),
        paths.data_dir.display().to_string(),
    ]
}

/// Exact API-key setup arguments used by Pixamp.
pub fn setup_api_key_args(paths: &SoloistPaths) -> Vec<String> {
    vec![
        "setup-api-key".to_owned(),
        "--data-dir".to_owned(),
        paths.data_dir.display().to_string(),
    ]
}

/// Spawn the Soloist daemon with Pixamp's private paths and loopback WS.
pub fn spawn_daemon(binary: &Path, paths: &SoloistPaths) -> Result<Child, String> {
    ensure_private_dir(&paths.data_dir)?;
    ensure_private_dir(&paths.cache_dir)?;
    Command::new(binary)
        .args(daemon_args(paths))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("starting Spotify Soloist {}: {e}", binary.display()))
}

/// Spawn the standalone pairing process; its lifetime is owned by the caller.
pub fn spawn_pair(binary: &Path, paths: &SoloistPaths) -> Result<Child, String> {
    ensure_private_dir(&paths.data_dir)?;
    Command::new(binary)
        .args(pair_args(paths))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("starting Spotify Soloist pairing {}: {e}", binary.display()))
}

/// Read the loopback endpoint written by Soloist's runtime files.
pub fn read_ws_url(paths: &SoloistPaths) -> Result<String, String> {
    let addr_path = paths.data_dir.join(WS_FILE);
    let port_path = paths.data_dir.join(WS_PORT_FILE);
    let addr = fs::read_to_string(&addr_path)
        .map_err(|e| format!("reading Soloist {}: {e}", addr_path.display()))?;
    let port_text = fs::read_to_string(&port_path)
        .map_err(|e| format!("reading Soloist {}: {e}", port_path.display()))?;
    ws_url_from_files(&addr, &port_text)
}

pub fn ws_url_from_files(addr: &str, port_text: &str) -> Result<String, String> {
    let addr = addr.trim();
    let port = port_text
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .ok_or_else(|| "Soloist ws.port is missing or invalid".to_owned())?;
    if addr.is_empty() {
        return Err("Soloist ws.addr is missing".to_owned());
    }
    if addr.contains('/') || addr.contains(' ') {
        return Err("Soloist ws.addr is invalid".to_owned());
    }
    // ws.addr normally carries the listen host. If Soloist writes host:port into
    // ws.addr, use it directly; otherwise combine with ws.port.
    if !addr.starts_with('[')
        && addr.matches(':').count() == 1
        && let Some((host, port_text)) = addr.rsplit_once(':')
        && !host.is_empty()
        && port_text.parse::<u16>().ok().is_some_and(|p| p > 0)
    {
        return Ok(format!("ws://{addr}/"));
    }
    if addr.contains(':') && !addr.starts_with('[') {
        return Ok(format!("ws://[{addr}]:{port}/"));
    }
    Ok(format!("ws://{addr}:{port}/"))
}

/// Wait briefly for Soloist to publish ws.addr/ws.port, aborting when the child exits.
pub fn wait_for_ws_url(paths: &SoloistPaths, child: &mut Child) -> Result<String, ChildWait> {
    for _ in 0..WS_STARTUP_ATTEMPTS {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| ChildWait::Error(format!("polling Spotify Soloist: {e}")))?
        {
            return Err(ChildWait::Exited(status));
        }
        match read_ws_url(paths) {
            Ok(url) => return Ok(url),
            Err(_) => thread::sleep(WS_STARTUP_PROBE),
        }
    }
    Err(ChildWait::MissingWs)
}

#[derive(Debug)]
pub enum ChildWait {
    Exited(ExitStatus),
    MissingWs,
    Error(String),
}

/// Exit-code mapping shared by daemon supervision and pairing.
pub fn exit_code(status: &ExitStatus) -> Option<i32> {
    status.code()
}

pub fn expired_notice() -> String {
    format!("Spotify Soloist build expired; download a current Soloist build from {DOWNLOADS_URL}")
}

/// Notice for an unexpected daemon exit. Exit 10 is the build-expiry contract.
pub fn daemon_exit_notice(status: &ExitStatus) -> (String, bool) {
    match status.code() {
        Some(10) => (expired_notice(), true),
        Some(1) => (
            "Spotify Soloist could not start or restore playback; check the Soloist API key and pair Pixamp's Spotify device again".to_owned(),
            false,
        ),
        Some(0) => ("Spotify Soloist stopped; playback is unavailable until you sign in again".to_owned(), false),
        Some(code) => (format!("Spotify Soloist exited unexpectedly ({code}); playback is unavailable"), false),
        None => ("Spotify Soloist terminated unexpectedly; playback is unavailable".to_owned(), false),
    }
}

/// Notice for a failed pairing run; exit 0 is handled as success separately.
pub fn pair_exit_notice(status: &ExitStatus) -> String {
    match status.code() {
        Some(10) => expired_notice(),
        Some(0) => String::new(),
        Some(code) => format!(
            "Spotify Soloist device pairing failed ({code}); select Pixamp in Spotify and try pairing again"
        ),
        None => {
            "Spotify Soloist device pairing terminated unexpectedly; try pairing again".to_owned()
        }
    }
}

pub fn ws_failure_notice(reason: &str) -> String {
    format!("Spotify Soloist WebSocket unavailable ({reason}); playback is unavailable")
}

pub fn ws_bind_notice() -> String {
    "Spotify Soloist did not open its loopback WebSocket; start Soloist with a valid build"
        .to_owned()
}

/// Stop the Soloist process recorded in data/soloist.pid, matching the Pixamp data dir.
pub fn stop_recorded_soloist(paths: &SoloistPaths) {
    let pid_path = paths.data_dir.join(PID_FILE);
    let Ok(text) = fs::read_to_string(&pid_path) else {
        return;
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        return;
    };
    if pid <= 1 {
        return;
    }
    let cmdline_path = PathBuf::from(format!("/proc/{pid}/cmdline"));
    let Ok(cmdline) = fs::read(&cmdline_path) else {
        return;
    };
    let cmdline_text = String::from_utf8_lossy(&cmdline);
    let data_dir_text = paths.data_dir.display().to_string();
    if !cmdline_text.contains("soloist") || !cmdline_text.contains(&data_dir_text) {
        return;
    }
    let _ = Command::new("kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if !Path::new(&format!("/proc/{pid}")).exists() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = Command::new("kill")
        .arg("-KILL")
        .arg(pid.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = fs::remove_file(pid_path);
    let _ = fs::remove_file(paths.data_dir.join(WS_FILE));
    let _ = fs::remove_file(paths.data_dir.join(WS_PORT_FILE));
}

/// Remove Pixamp-owned Soloist state/cache and Album Art cache after logout.
pub fn clear_soloist_and_art_cache(config: &crate::config::Config) -> Result<(), String> {
    for dir in [config.soloist_data_dir(), config.soloist_cache_dir()] {
        match fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("removing {}: {e}", dir.display())),
        }
    }
    crate::album::clear_cache()?;
    Ok(())
}

/// Shared logout filesystem cleanup: stop a recorded Soloist child, clear Soloist
/// dirs/cache and Album Art cache, and clear the Web API account token.
pub fn logout_storage(config: &crate::config::Config) -> Result<(), String> {
    let paths = SoloistPaths::from_config(config);
    stop_recorded_soloist(&paths);
    super::auth::logout(&config.account_path())?;
    clear_soloist_and_art_cache(config)
}

/// Prompt hidden on a TTY or read one line from stdin when piped. No echo/log.
pub fn read_hidden_key() -> Result<String, String> {
    let terminal = io::stdin().is_terminal();
    if terminal {
        let status = Command::new("stty")
            .arg("-echo")
            .stdin(Stdio::inherit())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("disabling terminal echo: {e}"))?;
        if !status.success() {
            return Err("disabling terminal echo failed".to_owned());
        }
    }
    let mut line = String::new();
    let read_result = io::stdin().read_line(&mut line);
    if terminal {
        let _ = Command::new("stty")
            .arg("echo")
            .stdin(Stdio::inherit())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    read_result.map_err(|e| format!("reading Spotify Soloist API key: {e}"))?;
    let key = line.trim_end_matches(['\r', '\n']).to_owned();
    if key.is_empty() {
        return Err("Spotify Soloist API key is required".to_owned());
    }
    Ok(key)
}

/// Pipe the key on stdin to `soloist setup-api-key --data-dir`. The key is never
/// written to config, Canvas, logs, or argv.
pub fn setup_api_key(binary: &Path, paths: &SoloistPaths, key: &str) -> Result<(), String> {
    ensure_private_dir(&paths.data_dir)?;
    let mut child = Command::new(binary)
        .args(setup_api_key_args(paths))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            format!(
                "starting Spotify Soloist key setup {}: {e}",
                binary.display()
            )
        })?;
    {
        let stdin = child
            .stdin
            .as_mut()
            .ok_or_else(|| "Spotify Soloist key setup stdin unavailable".to_owned())?;
        stdin
            .write_all(key.as_bytes())
            .map_err(|e| format!("sending Spotify Soloist API key: {e}"))?;
        stdin
            .write_all(b"\n")
            .map_err(|e| format!("sending Spotify Soloist API key: {e}"))?;
        stdin
            .flush()
            .map_err(|e| format!("sending Spotify Soloist API key: {e}"))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("waiting for Spotify Soloist key setup: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "Spotify Soloist rejected the API key (exit {})",
            status
                .code()
                .map_or_else(|| "signal".to_owned(), |code| code.to_string())
        ))
    }
}

/// Inbound messages from the WS thread to the pixamp-spotify worker.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum WsInbound {
    Event(WsEvent),
    Malformed(String),
    Closed(String),
}

/// Handle owning the blocking WS thread.
pub struct WsThread {
    stop_tx: Sender<()>,
    join: Option<JoinHandle<()>>,
}

impl WsThread {
    pub fn stop(&mut self) {
        let _ = self.stop_tx.send(());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for WsThread {
    fn drop(&mut self) {
        self.stop();
    }
}

fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
}

fn connect_socket(url: &str) -> Result<tungstenite::WebSocket<TcpStream>, String> {
    let request = url
        .into_client_request()
        .map_err(|e| format!("invalid Soloist WebSocket URL {url}: {e}"))?;
    // Resolve the loopback endpoint to a direct TCP stream with bounded connect
    // timeout so handshake cannot block forever.
    let authority = url
        .strip_prefix("ws://")
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url);
    use std::net::ToSocketAddrs as _;
    let addresses = authority
        .to_socket_addrs()
        .map_err(|e| format!("invalid Soloist WebSocket address {authority}: {e}"))?;
    let mut stream = None;
    let mut last_error = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, Duration::from_secs(2)) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(error) => last_error = Some(error),
        }
    }
    let stream = stream.ok_or_else(|| {
        format!(
            "connecting to Soloist WebSocket {authority}: {}",
            last_error.map_or_else(|| "no address resolved".to_owned(), |e| e.to_string())
        )
    })?;
    // Handshake response is local and immediate; apply a bounded handshake timeout.
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| format!("setting Soloist handshake timeout: {e}"))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| format!("setting Soloist write timeout: {e}"))?;
    let (mut socket, _response) = client_with_config(request, stream, Some(websocket_config()))
        .map_err(|e| format!("Soloist WebSocket handshake failed: {e}"))?;
    socket
        .get_mut()
        .set_read_timeout(Some(WS_READ_POLL))
        .map_err(|e| format!("setting Soloist read poll timeout: {e}"))?;
    socket
        .get_mut()
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| format!("setting Soloist write timeout: {e}"))?;
    Ok(socket)
}

fn send_command(
    socket: &mut tungstenite::WebSocket<TcpStream>,
    command: &WsCommand,
) -> Result<(), String> {
    let text = command.json();
    socket
        .send(Message::Text(text.into()))
        .map_err(|e| format!("sending Soloist command {}: {e}", command.name()))
}

/// Dispatch an inbound text frame into parsed protocol events or malformed notice.
fn dispatch_frame(text: &str, inbound_tx: &Sender<WsInbound>) {
    match parse_ws_event(text) {
        Ok(event) => {
            let _ = inbound_tx.send(WsInbound::Event(event));
        }
        Err(error) => {
            let _ = inbound_tx.send(WsInbound::Malformed(format!(
                "malformed Soloist WebSocket payload: {error}"
            )));
        }
    }
}

fn ws_session(
    url: String,
    inbound_tx: Sender<WsInbound>,
    commands_rx: Receiver<WsCommand>,
    stop_rx: Receiver<()>,
) {
    let mut socket = match connect_socket(&url) {
        Ok(socket) => socket,
        Err(error) => {
            let _ = inbound_tx.send(WsInbound::Closed(error));
            return;
        }
    };
    loop {
        if stop_rx.try_recv().is_ok() {
            let _ = socket.close(None);
            return;
        }
        while let Ok(command) = commands_rx.try_recv() {
            if let Err(error) = send_command(&mut socket, &command) {
                let _ = inbound_tx.send(WsInbound::Closed(error));
                return;
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => dispatch_frame(&text, &inbound_tx),
            Ok(Message::Binary(bytes)) => match std::str::from_utf8(&bytes) {
                Ok(text) => dispatch_frame(text, &inbound_tx),
                Err(_) => {
                    let _ = inbound_tx.send(WsInbound::Malformed(
                        "non-UTF-8 Soloist WebSocket payload".to_owned(),
                    ));
                }
            },
            Ok(Message::Ping(payload)) => {
                if let Err(error) = socket.send(Message::Pong(payload)) {
                    let _ =
                        inbound_tx.send(WsInbound::Closed(format!("replying to ping: {error}")));
                    return;
                }
            }
            Ok(Message::Pong(_)) => {}
            Ok(Message::Close(_)) => {
                let _ = inbound_tx.send(WsInbound::Closed("Soloist WebSocket closed".to_owned()));
                return;
            }
            Ok(Message::Frame(_)) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                let _ = inbound_tx.send(WsInbound::Closed("Soloist WebSocket closed".to_owned()));
                return;
            }
            Err(error) => {
                let _ = inbound_tx.send(WsInbound::Closed(format!(
                    "Soloist WebSocket read failed: {error}"
                )));
                return;
            }
        }
    }
}

/// Spawn the blocking WS thread. It reports connection/read failures via `Closed`.
pub fn spawn_ws(
    url: String,
    inbound_tx: Sender<WsInbound>,
    commands_rx: Receiver<WsCommand>,
) -> WsThread {
    let (stop_tx, stop_rx) = crossbeam_channel::unbounded();
    let failure_tx = inbound_tx.clone();
    let join = thread::Builder::new()
        .name("pixamp-soloist-ws".into())
        .spawn(move || ws_session(url, inbound_tx, commands_rx, stop_rx));
    let join = match join {
        Ok(join) => join,
        Err(error) => {
            let _ = failure_tx.send(WsInbound::Closed(format!(
                "starting Soloist WebSocket thread: {error}"
            )));
            thread::spawn(|| {})
        }
    };
    WsThread {
        stop_tx,
        join: Some(join),
    }
}

/// Convert a Web API error into the persistent Canvas notice text.
pub fn api_notice(error: &ApiError) -> String {
    error.notice_text().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_args_contract() {
        let paths = SoloistPaths {
            data_dir: PathBuf::from("/state/soloist"),
            cache_dir: PathBuf::from("/cache/soloist"),
        };
        assert_eq!(
            daemon_args(&paths),
            vec![
                "--device-name".to_owned(),
                "Pixamp".to_owned(),
                "--data-dir".to_owned(),
                "/state/soloist".to_owned(),
                "--cache-dir".to_owned(),
                "/cache/soloist".to_owned(),
                "--ws".to_owned(),
                "127.0.0.1:0".to_owned(),
                "--initial-volume".to_owned(),
                "100".to_owned(),
            ]
        );
        assert!(
            !daemon_args(&paths)
                .iter()
                .any(|arg| arg == "--volume-passthrough")
        );
        assert!(
            !daemon_args(&paths)
                .iter()
                .any(|arg| arg == "--audio-device")
        );
        assert!(!daemon_args(&paths).iter().any(|arg| arg == "--exclusive"));
    }

    #[test]
    fn pairing_and_setup_args_contract() {
        let paths = SoloistPaths {
            data_dir: PathBuf::from("/state/soloist"),
            cache_dir: PathBuf::from("/cache/soloist"),
        };
        assert_eq!(
            pair_args(&paths),
            vec![
                "--pair".to_owned(),
                "--device-name".to_owned(),
                "Pixamp".to_owned(),
                "--data-dir".to_owned(),
                "/state/soloist".to_owned(),
            ]
        );
        assert_eq!(
            setup_api_key_args(&paths),
            vec![
                "setup-api-key".to_owned(),
                "--data-dir".to_owned(),
                "/state/soloist".to_owned(),
            ]
        );
    }

    #[test]
    fn ws_url_reads_runtime_files() {
        assert_eq!(
            ws_url_from_files("127.0.0.1\n", "43210\n").unwrap(),
            "ws://127.0.0.1:43210/"
        );
        assert_eq!(
            ws_url_from_files("::1\n", "43210\n").unwrap(),
            "ws://[::1]:43210/"
        );
        assert_eq!(
            ws_url_from_files("127.0.0.1:43210\n", "43210\n").unwrap(),
            "ws://127.0.0.1:43210/"
        );
        assert!(ws_url_from_files("127.0.0.1\n", "0\n").is_err());
        assert!(ws_url_from_files("\n", "43210\n").is_err());
        assert!(ws_url_from_files("127.0.0.1\n", "nope\n").is_err());
    }

    #[test]
    fn exit_10_is_expired_build_with_downloads_link() {
        use std::os::unix::process::ExitStatusExt;
        let status = ExitStatus::from_raw(10 << 8);
        assert_eq!(status.code(), Some(10));
        let (notice, expired) = daemon_exit_notice(&status);
        assert!(expired);
        assert!(notice.contains(DOWNLOADS_URL));
        let pairing = pair_exit_notice(&status);
        assert!(pairing.contains(DOWNLOADS_URL));
    }

    #[test]
    fn exit_1_notice_requests_pairing_and_no_retry() {
        use std::os::unix::process::ExitStatusExt;
        let status = ExitStatus::from_raw(1 << 8);
        let (notice, expired) = daemon_exit_notice(&status);
        assert!(!expired);
        assert!(notice.to_lowercase().contains("pair"));
    }

    #[test]
    fn exit_0_is_unexpected_for_daemon() {
        use std::os::unix::process::ExitStatusExt;
        let status = ExitStatus::from_raw(0);
        let (notice, expired) = daemon_exit_notice(&status);
        assert!(!expired);
        assert!(notice.contains("stopped"));
        assert_eq!(pair_exit_notice(&status), "");
    }

    #[test]
    fn exit_codes_other_than_10_and_1_are_notices() {
        use std::os::unix::process::ExitStatusExt;
        for code in [2, 7, 137] {
            let status = ExitStatus::from_raw(code << 8);
            let (notice, expired) = daemon_exit_notice(&status);
            assert!(!expired);
            assert!(notice.contains(&code.to_string()));
            assert!(pair_exit_notice(&status).contains(&code.to_string()));
        }
    }

    #[test]
    fn official_archive_urls_match_documented_platforms() {
        assert_eq!(
            soloist_archive_url_for("linux", "aarch64"),
            Some("https://soloist-builds.spotifycdn.com/soloist_release_arm64.tar.gz")
        );
        assert_eq!(
            soloist_archive_url_for("linux", "arm"),
            Some("https://soloist-builds.spotifycdn.com/soloist_release_arm32.tar.gz")
        );
        assert_eq!(
            soloist_archive_url_for("linux", "x86_64"),
            Some("https://soloist-builds.spotifycdn.com/soloist_release_x86_64.tar.gz")
        );
        assert_eq!(
            soloist_archive_url_for("macos", "aarch64"),
            Some("https://soloist-builds.spotifycdn.com/soloist_release_osx_arm64.tar.gz")
        );
        assert_eq!(
            soloist_archive_url_for("windows", "x86_64"),
            Some("https://soloist-builds.spotifycdn.com/soloist_release_windows_x86_64.zip")
        );
        assert_eq!(soloist_archive_url_for("linux", "unknown"), None);
    }

    fn tar_header(name: &str, kind: u8, payload: &[u8]) -> [u8; 512] {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000700\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        let size = format!("{:011o}\0", payload.len());
        header[124..136].copy_from_slice(size.as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = kind;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header
    }

    fn tar_gzip(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
        let mut raw = Vec::new();
        for &(name, kind, payload) in entries {
            raw.extend_from_slice(&tar_header(name, kind, payload));
            raw.extend_from_slice(payload);
            let padding = tar_padding(payload.len() as u64);
            raw.extend(std::iter::repeat_n(0u8, padding as usize));
        }
        raw.extend_from_slice(&[0u8; 1024]);
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&raw).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn archive_extracts_only_regular_soloist_and_rejects_unsafe_entries() {
        let archive = tar_gzip(&[
            ("CHANGELOG.md", b'0', b"changes"),
            ("soloist", b'0', b"#!/bin/sh\nexit 0\n"),
            ("licenses.txt", b'0', b"licenses"),
        ]);
        assert_eq!(
            extract_soloist_from_tar_gz(&archive).unwrap(),
            b"#!/bin/sh\nexit 0\n"
        );

        let missing = tar_gzip(&[("CHANGELOG.md", b'0', b"changes")]);
        assert!(extract_soloist_from_tar_gz(&missing).is_err());

        let symlink = tar_gzip(&[("soloist", b'2', b"elsewhere")]);
        assert!(extract_soloist_from_tar_gz(&symlink).is_err());

        let traversal = tar_gzip(&[("../soloist", b'0', b"payload")]);
        assert!(extract_soloist_from_tar_gz(&traversal).is_err());

        let gnu_long_name = tar_gzip(&[
            ("soloist", b'L', b"tools/soloist\0"),
            ("soloist-long", b'0', b"binary"),
        ]);
        assert_eq!(
            extract_soloist_from_tar_gz(&gnu_long_name).unwrap(),
            b"binary"
        );
    }

    #[test]
    fn downloader_fetches_archive_over_http_and_installs_owner_only() {
        let archive = tar_gzip(&[("soloist", b'0', b"downloaded-binary")]);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/soloist.tar.gz", listener.local_addr().unwrap());
        let response_archive = archive.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request).unwrap();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response_archive.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.write_all(&response_archive).unwrap();
        });
        let dir = tempdir("download");
        let target = dir.join("soloist-bin/soloist");
        let installed = download_soloist_from_url(&url, &target).unwrap();
        server.join().unwrap();
        assert_eq!(installed, target);
        assert_eq!(fs::read(&target).unwrap(), b"downloaded-binary");
        assert_eq!(
            fs::metadata(target.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[test]
    fn resolve_soloist_finds_executable_on_path() {
        let dir = tempdir("resolve");
        let candidate = dir.join("soloist");
        fs::write(&candidate, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&candidate, fs::Permissions::from_mode(0o755)).unwrap();
        let path_env = std::ffi::OsString::from(dir.display().to_string());
        assert_eq!(
            resolve_soloist_in(None, Some(&path_env)).unwrap(),
            candidate
        );
        assert!(resolve_soloist_in(Some("/does/not/exist"), Some(&path_env)).is_err());
        assert!(resolve_soloist_in(Some("nope"), Some(&path_env)).is_err());
    }

    #[test]
    fn owner_lock_conflicts_while_held() {
        let dir = tempdir("lock");
        let path = dir.join("owner.lock");
        let OwnerLockOutcome::Acquired(first) = OwnerLock::acquire(&path).unwrap() else {
            panic!("first lock should acquire");
        };
        let outcome = OwnerLock::acquire(&path).unwrap();
        assert!(matches!(outcome, OwnerLockOutcome::Conflict));
        drop(first);
        assert!(matches!(
            OwnerLock::acquire(&path).unwrap(),
            OwnerLockOutcome::Acquired(_)
        ));
    }

    #[test]
    fn private_dirs_and_device_identity_permissions() {
        let dir = tempdir("private");
        let private = dir.join("nested/data");
        ensure_private_dir(&private).unwrap();
        assert_eq!(
            fs::metadata(&private).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let id_path = dir.join("spotify/device_id");
        let value = ensure_device_identity(&id_path, &mut |n| Ok(vec![0xab; n])).unwrap();
        assert_eq!(value.len(), 32);
        assert_eq!(
            fs::metadata(&id_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let again = ensure_device_identity(&id_path, &mut |_| Ok(vec![0xcd; 16])).unwrap();
        assert_eq!(again, value);
    }

    #[test]
    fn wait_for_ws_url_detects_missing_files_or_exited_child() {
        let dir = tempdir("wait");
        let paths = SoloistPaths {
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
        };
        ensure_private_dir(&paths.data_dir).unwrap();
        fs::write(paths.data_dir.join(WS_FILE), "127.0.0.1\n").unwrap();
        fs::write(paths.data_dir.join(WS_PORT_FILE), "33445\n").unwrap();
        let mut child = Command::new("sleep").arg("5").spawn().unwrap();
        assert_eq!(
            wait_for_ws_url(&paths, &mut child).unwrap(),
            "ws://127.0.0.1:33445/"
        );
        let _ = child.kill();
        let _ = child.wait();
        fs::remove_file(paths.data_dir.join(WS_PORT_FILE)).unwrap();
        let mut short = Command::new("true").spawn().unwrap();
        let result = wait_for_ws_url(&paths, &mut short);
        assert!(matches!(result, Err(ChildWait::Exited(_))));
    }

    #[test]
    fn websocket_thread_exchanges_commands_with_loopback_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            socket
                .send(Message::Text(
                    r#"{"type":"auth_state","logged_in":true,"is_active":true,"device_name":"Pixamp"}"#
                        .into(),
                ))
                .unwrap();
            let command = socket.read().unwrap().to_text().unwrap().to_owned();
            socket
                .send(Message::Text(
                    r#"{"type":"command_result","command":"pause"}"#.into(),
                ))
                .unwrap();
            socket
                .close(Some(tungstenite::protocol::CloseFrame {
                    code: tungstenite::protocol::frame::coding::CloseCode::Normal,
                    reason: "".into(),
                }))
                .unwrap();
            command
        });
        let (inbound_tx, inbound_rx) = crossbeam_channel::unbounded();
        let (commands_tx, commands_rx) = crossbeam_channel::unbounded();
        let mut handle = spawn_ws(format!("ws://{addr}/"), inbound_tx, commands_rx);
        commands_tx.send(WsCommand::Pause).unwrap();
        let mut events = Vec::new();
        for _ in 0..4 {
            match inbound_rx.recv_timeout(Duration::from_secs(2)) {
                Ok(WsInbound::Event(event)) => events.push(event),
                Ok(WsInbound::Closed(_)) => break,
                Ok(WsInbound::Malformed(_)) => {}
                Err(_) => break,
            }
        }
        assert!(
            events
                .iter()
                .any(|e| matches!(e, WsEvent::Auth(auth) if auth.logged_in))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, WsEvent::CommandResult(cmd) if cmd == "pause"))
        );
        let received = server.join().unwrap();
        let parsed = parse_ws_event(&received).unwrap();
        assert_eq!(parsed, WsEvent::Unknown("command".to_owned()));
        assert!(received.contains(r#""command":"pause""#));
        handle.stop();
    }

    #[test]
    fn api_notice_is_nonempty() {
        assert!(!api_notice(&ApiError::Notice("problem".to_owned())).is_empty());
    }

    fn tempdir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pixamp-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
