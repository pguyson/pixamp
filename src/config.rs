//! Pixamp's configuration and saved state.
//!
//! The config is `~/.config/pixamp/config.toml`; every key has a default, so a
//! missing file is fine, and an invalid file is reported rather than ignored.
//! Saved state is per Host Monitor under `~/.local/state/pixamp/`.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::mpris::DEFAULT_PRIORITY;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// A substring of the Host Monitor's description, for example `XENEON EDGE`.
    pub monitor: String,
    pub player: Player,
    pub status: Status,
    pub clock: Clock,
    pub idle: Idle,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct Player {
    /// Bus names after `org.mpris.MediaPlayer2.`, most wanted first.
    pub priority: Vec<String>,
}

impl Default for Player {
    fn default() -> Self {
        Player {
            priority: DEFAULT_PRIORITY.iter().map(|s| s.to_string()).collect(),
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
            player: Player::default(),
            status: Status::default(),
            clock: Clock::default(),
            idle: Idle::default(),
        }
    }
}

impl Config {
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

/// Save Listening Time atomically.
pub fn save_listening(path: &Path, listening: &crate::model::Listening) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(
        &tmp,
        format!(
            "day = \"{}\"\nseconds = {:.3}\n",
            listening.day, listening.seconds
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::load(&dir.path().join("config.toml")).unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.player.priority, DEFAULT_PRIORITY);
    }

    #[test]
    fn full_file_and_invalid_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "monitor = \"Odyssey\"\n[player]\npriority = [\"spotify\"]\n[idle]\ndim_minutes = 2\n",
        )
        .unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.monitor, "Odyssey");
        assert_eq!(cfg.player.priority, vec!["spotify".to_string()]);
        assert_eq!(cfg.idle.dim_minutes, 2);
        std::fs::write(&path, "monitor = 5\n").unwrap();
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
        assert_eq!(load_listening(&path), Some(listening));
        assert_eq!(load_listening(&dir.path().join("none.toml")), None);
    }
}
