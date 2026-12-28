//! Pixamp's configuration and saved state.
//!
//! The config is `~/.config/pixamp/config.toml`; every key has a default, so a
//! missing file is fine, and an invalid file is reported rather than ignored.
//! Saved state is per Host Monitor under `~/.local/state/pixamp/`.

use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// A substring of the Host Monitor's description, for example `XENEON EDGE`.
    pub monitor: String,
    pub spotify: Spotify,
    pub status: Status,
    pub clock: Clock,
    pub idle: Idle,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Bitrate {
    #[default]
    High,
    Normal,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct Spotify {
    /// Whether this instance may be the Playback Owner on this host.
    pub playback: bool,
    pub bitrate: Bitrate,
    /// Spotify Soloist executable; `None` searches `PATH` for `soloist`.
    pub soloist_bin: Option<String>,
    /// Download the official Spotify Soloist archive when no executable resolves.
    pub auto_download: bool,
}

impl Default for Spotify {
    fn default() -> Self {
        Spotify {
            playback: true,
            bitrate: Bitrate::High,
            soloist_bin: None,
            auto_download: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct Status {
    pub battery: bool,
    pub cpu: bool,
    pub memory: bool,
    pub temperature: bool,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            battery: true,
            cpu: true,
            memory: true,
            temperature: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Clock {
    /// Extra IANA time zones, for example `Asia/Bangkok`.
    pub zones: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct Idle {
    /// Minutes paused and untouched before the Canvas dims.
    pub dim_minutes: u64,
}

impl Default for Idle {
    fn default() -> Self {
        Idle { dim_minutes: 5 }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            monitor: "XENEON EDGE".to_string(),
            spotify: Spotify::default(),
            status: Status::default(),
            clock: Clock::default(),
            idle: Idle::default(),
        }
    }
}

impl Config {
    /// Owner-only Spotify state directory shared by Pixamp instances on this host.
    pub fn spotify_state_dir(&self) -> PathBuf {
        spotify_state_dir()
    }

    pub fn device_id_path(&self) -> PathBuf {
        device_id_path()
    }

    pub fn owner_lock_path(&self) -> PathBuf {
        owner_lock_path()
    }

    pub fn soloist_data_dir(&self) -> PathBuf {
        soloist_data_dir()
    }

    pub fn soloist_cache_dir(&self) -> PathBuf {
        soloist_cache_dir()
    }

    pub fn soloist_downloaded_path(&self) -> PathBuf {
        soloist_downloaded_path()
    }

    pub fn soloist_key_path(&self) -> PathBuf {
        soloist_key_path()
    }

    /// Read the config. A missing file is the default; anything else wrong is
    /// an error that names the file and the problem.
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        toml::from_str::<Config>(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// `~/.config/pixamp/config.toml`.
pub fn default_path() -> PathBuf {
    config_home().join("pixamp/config.toml")
}

/// Where a Host Monitor's Listening Time is saved.
pub fn state_path(monitor: &str) -> PathBuf {
    let slug: String = monitor
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(48)
        .collect();
    let slug = if slug.is_empty() {
        "monitor".to_string()
    } else {
        slug
    };
    state_home().join("pixamp").join(format!("{slug}.toml"))
}

/// Read the saved day and seconds of Listening Time; `None` when never saved.
pub fn load_listening(path: &Path) -> Option<crate::model::Listening> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut day = None;
    let mut seconds = 0.0;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("day = ") {
            day = v.trim_matches('"').parse().ok();
        } else if let Some(v) = line.strip_prefix("seconds = ") {
            seconds = v.trim().parse().unwrap_or(0.0);
        }
    }
    Some(crate::model::Listening { day: day?, seconds })
}

/// Read the saved MediaFormat from the monitor state file, if present.
pub fn load_media(path: &Path) -> Option<crate::model::MediaFormat> {
    let text = std::fs::read_to_string(path).ok()?;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("media = ") {
            return crate::model::MediaFormat::parse(v.trim_matches('"'));
        }
    }
    None
}

/// Save Listening Time atomically.
pub fn save_listening(path: &Path, listening: &crate::model::Listening) -> std::io::Result<()> {
    let media = load_media(path).unwrap_or_default();
    save_monitor_state(path, listening, media)
}

/// Save Listening Time and selected MediaFormat atomically.
pub fn save_monitor_state(
    path: &Path,
    listening: &crate::model::Listening,
    media: crate::model::MediaFormat,
) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(
        &tmp,
        format!(
            "day = \"{}\"\nseconds = {:.3}\nmedia = \"{}\"\n",
            listening.day,
            listening.seconds,
            media.as_str()
        ),
    )?;
    std::fs::rename(&tmp, path)
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
}

fn state_home() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".local/state")))
        .unwrap_or_else(|| PathBuf::from(".local/state"))
}

pub fn cache_home() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".cache")))
        .unwrap_or_else(|| PathBuf::from(".cache"))
}

/// Owner-only Spotify state shared by Pixamp instances on this host.
pub fn spotify_state_dir() -> PathBuf {
    state_home().join("pixamp").join("spotify")
}

/// Pixamp-owned Soloist data directory.
pub fn soloist_data_dir() -> PathBuf {
    state_home().join("pixamp").join("soloist")
}

/// Pixamp-owned Soloist cache directory.
pub fn soloist_cache_dir() -> PathBuf {
    cache_home().join("pixamp").join("soloist")
}

/// Pixamp-owned installed Soloist executable downloaded from Spotify.
pub fn soloist_downloaded_path() -> PathBuf {
    state_home()
        .join("pixamp")
        .join("soloist-bin")
        .join("soloist")
}

/// Persistent Spotify Device identifier file.
pub fn device_id_path() -> PathBuf {
    spotify_state_dir().join("device_id")
}

/// Playback Owner lock file.
pub fn owner_lock_path() -> PathBuf {
    spotify_state_dir().join("owner.lock")
}

/// Marker for a Soloist API key saved through Setup. Reset removes it with
/// Soloist's data, so Setup asks for the key again.
pub fn soloist_key_path() -> PathBuf {
    spotify_state_dir().join("soloist-key")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::load(&dir.path().join("config.toml")).unwrap();
        assert_eq!(cfg, Config::default());
        assert!(cfg.spotify.playback);
        assert_eq!(cfg.spotify.bitrate, Bitrate::High);
    }

    #[test]
    fn full_file_invalid_file_and_legacy_keys_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "monitor = \"Odyssey\"\n[player]\npriority = [\"spotify\"]\n[spotify]\nplayback = false\nbitrate = \"normal\"\nclient_id = \"legacy-cid\"\nsoloist_bin = \"soloist-custom\"\n[idle]\ndim_minutes = 2\n",
        )
        .unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.monitor, "Odyssey");
        assert_eq!(cfg.spotify.soloist_bin.as_deref(), Some("soloist-custom"));
        assert!(!cfg.spotify.playback);
        assert!(cfg.spotify.auto_download);
        assert_eq!(cfg.spotify.bitrate, Bitrate::Normal);
        assert_eq!(cfg.idle.dim_minutes, 2);
        std::fs::write(&path, "monitor = 5\n").unwrap();
        assert!(Config::load(&path).unwrap_err().contains("config.toml"));
        std::fs::write(&path, "[spotify]\nbitrate = \"very_high\"\n").unwrap();
        assert!(Config::load(&path).unwrap_err().contains("config.toml"));
    }

    #[test]
    fn listening_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = state_path("Cyrix Corporation XENEON EDGE");
        assert!(path.ends_with("cyrix-corporation-xeneon-edge.toml"));
        let path = dir.path().join("x.toml");
        let listening = crate::model::Listening {
            day: chrono::NaiveDate::from_ymd_opt(2026, 12, 24).unwrap(),
            seconds: 61.5,
        };
        save_listening(&path, &listening).unwrap();
        assert_eq!(load_listening(&path), Some(listening.clone()));
        assert_eq!(load_media(&path), Some(crate::model::MediaFormat::Vinyl));
        save_monitor_state(&path, &listening, crate::model::MediaFormat::LaserDisc).unwrap();
        assert_eq!(
            load_media(&path),
            Some(crate::model::MediaFormat::LaserDisc)
        );
        assert_eq!(load_listening(&path), Some(listening));
        assert_eq!(load_listening(&dir.path().join("none.toml")), None);
    }
}
