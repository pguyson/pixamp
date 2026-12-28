//! Spotify Soloist WebSocket protocol and the Spotify entity envelope.
//!
//! Every field and repeat sequence follows the documented Personal Soloist
//! WebSocket API; unknown payload fields are ignored so new Soloist events do
//! not break Pixamp.

use serde_json::{Value, json};

use crate::mpris::{Caps, RepeatMode, Snapshot, Status, Track};
use std::time::Instant;

/// A cover image carried by a Soloist entity.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cover {
    pub url: String,
    pub size: Option<String>,
}

/// A Soloist entity envelope, parsed into what Pixamp draws.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entity {
    pub uri: Option<String>,
    pub entity_type: Option<String>,
    pub name: Option<String>,
    pub covers: Vec<Cover>,
    pub album: Option<String>,
    pub creators: Vec<String>,
    pub duration_ms: Option<i64>,
    pub ratings: Vec<String>,
}

impl Entity {
    /// Prefer the `default` cover size, then any available cover.
    pub fn preferred_cover(&self) -> Option<&str> {
        self.covers
            .iter()
            .find(|c| c.size.as_deref() == Some("default"))
            .or_else(|| self.covers.first())
            .map(|c| c.url.as_str())
    }

    pub fn explicit(&self) -> bool {
        self.ratings
            .iter()
            .any(|r| r.eq_ignore_ascii_case("explicit"))
    }
}

/// Parse the entity envelope, tolerating absent decorations and unknown entity
/// types. Covers preserve Spotify's size names; ratings keep Spotify's labels.
pub fn parse_entity(value: &Value) -> Entity {
    let object = value.as_object();
    let uri = object
        .and_then(|o| o.get("uri"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let entity_type = object
        .and_then(|o| o.get("entity_type"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let decorations = object
        .and_then(|o| o.get("decorations"))
        .and_then(Value::as_object);

    let name = decorations
        .and_then(|d| d.get("identity"))
        .and_then(|v| v.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let covers = decorations
        .and_then(|d| d.get("visual_identity"))
        .and_then(|v| v.get("cover"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(Cover {
                url: c.get("url").and_then(Value::as_str)?.to_string(),
                size: c.get("size").and_then(Value::as_str).map(str::to_owned),
            })
        })
        .collect();

    let album = decorations
        .and_then(|d| d.get("parent"))
        .and_then(|v| v.get("entity"))
        .and_then(|v| {
            v.get("decorations")
                .and_then(|d| d.get("identity"))
                .and_then(|i| i.get("name"))
                .and_then(Value::as_str)
                .or_else(|| v.get("name").and_then(Value::as_str))
        })
        .map(str::to_owned);

    let creators = decorations
        .and_then(|d| d.get("creators"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(entity_display_name)
        .collect();

    let playback = decorations
        .and_then(|d| d.get("playback"))
        .and_then(Value::as_object);
    let duration_ms = playback
        .and_then(|p| p.get("duration_ms"))
        .and_then(Value::as_i64);

    let mut ratings = Vec::new();
    let mut collect_ratings = |value: Option<&Value>| {
        if let Some(array) = value.and_then(Value::as_array) {
            for item in array {
                let label = match item {
                    Value::String(s) => Some(s.clone()),
                    Value::Object(o) => o
                        .get("label")
                        .or_else(|| o.get("name"))
                        .or_else(|| o.get("type"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    _ => None,
                };
                if let Some(label) = label
                    && !label.is_empty()
                    && !ratings.iter().any(|r| r == &label)
                {
                    ratings.push(label);
                }
            }
        }
    };
    collect_ratings(object.and_then(|o| o.get("content_ratings")));
    collect_ratings(decorations.and_then(|d| d.get("content_ratings")));
    collect_ratings(playback.and_then(|p| p.get("content_ratings")));

    Entity {
        uri,
        entity_type,
        name,
        covers,
        album,
        creators,
        duration_ms,
        ratings,
    }
}

fn entity_display_name(value: &Value) -> Option<String> {
    value
        .get("decorations")
        .and_then(|d| d.get("identity"))
        .and_then(|i| i.get("name"))
        .and_then(Value::as_str)
        .or_else(|| value.get("name").and_then(Value::as_str))
        .map(str::to_owned)
}

/// A playback position anchor from Soloist.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionAnchor {
    pub position_ms: i64,
    pub timestamp_ms: i64,
    pub speed: f64,
}

impl PositionAnchor {
    /// Position at local wall clock `now_ms`, from Soloist's server timestamp.
    pub fn interpolate_ms(&self, now_ms: i64, duration_ms: Option<i64>) -> i64 {
        let mut pos = if self.speed <= 0.0 {
            self.position_ms
        } else {
            self.position_ms
                + ((now_ms.saturating_sub(self.timestamp_ms) as f64) * self.speed) as i64
        };
        pos = pos.max(0);
        if let Some(len) = duration_ms.filter(|len| *len > 0) {
            pos = pos.min(len);
        }
        pos
    }

    pub fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            position_ms: value.get("position_ms")?.as_i64()?,
            timestamp_ms: value.get("timestamp_ms")?.as_i64()?,
            speed: value.get("speed")?.as_f64()?,
        })
    }
}

/// Soloist playback options.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackOptions {
    pub shuffle: bool,
    pub repeat: String,
    pub playback_speed: Option<f64>,
    pub modes: Value,
}

impl PlaybackOptions {
    pub fn parse(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        Some(Self {
            shuffle: object.get("shuffle")?.as_bool()?,
            repeat: object.get("repeat")?.as_str()?.to_owned(),
            playback_speed: object.get("playback_speed").and_then(Value::as_f64),
            modes: object.get("modes").cloned().unwrap_or(Value::Null),
        })
    }

    /// MPRIS LoopStatus for Soloist's repeat mode.
    pub fn loop_status(&self) -> Option<String> {
        Some(
            match self.repeat.as_str() {
                "off" => "None",
                "track" => "Track",
                "context" => "Playlist",
                _ => return None,
            }
            .to_owned(),
        )
    }
}

/// Soloist's advertised available actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AvailableActions {
    pub pause: bool,
    pub play: bool,
    pub seek: bool,
    pub skip_next: bool,
    pub skip_prev: bool,
    pub add_to_queue: bool,
    pub shuffle: bool,
    pub set_repeat: bool,
}

impl AvailableActions {
    pub fn parse(value: &Value) -> Self {
        let object = value.as_object();
        // Soloist advertises available actions as objects: `{}` when the
        // action needs no parameters, or an object carrying its parameters.
        // Boolean values are tolerated for older payload shapes.
        let get = |name: &str| {
            object
                .and_then(|o| o.get(name))
                .is_some_and(|value| match value {
                    Value::Object(_) => true,
                    Value::Bool(enabled) => *enabled,
                    _ => false,
                })
        };
        Self {
            pause: get("pause"),
            play: get("play"),
            seek: get("seek"),
            skip_next: get("skip_next"),
            skip_prev: get("skip_prev"),
            add_to_queue: get("add_to_queue"),
            shuffle: get("shuffle"),
            set_repeat: get("set_repeat"),
        }
    }

    pub fn caps(&self) -> Caps {
        Caps {
            can_go_next: self.skip_next,
            can_previous: self.skip_prev,
            can_play: self.play,
            can_pause: self.pause,
            can_seek: self.seek,
            can_add_to_queue: self.add_to_queue,
            can_shuffle: self.shuffle,
            can_repeat: self.set_repeat,
        }
    }
}

/// Soloist's playback state.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackState {
    pub status: String,
    pub audio_quality: String,
    pub source_bit_depth: Option<i64>,
    pub item: Entity,
    pub context: Entity,
    pub position: PositionAnchor,
    pub volume: Option<f64>,
    pub is_active: bool,
    pub options: Option<PlaybackOptions>,
    pub available_actions: AvailableActions,
}

impl PlaybackState {
    pub fn parse(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let position = PositionAnchor::parse(object.get("position")?)?;
        let audio = object.get("audio_quality");
        let options = object.get("options").and_then(PlaybackOptions::parse);
        Some(Self {
            status: object.get("status")?.as_str()?.to_owned(),
            audio_quality: audio
                .and_then(|a| a.get("tier"))
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned(),
            source_bit_depth: audio
                .and_then(|a| a.get("source_bit_depth"))
                .and_then(Value::as_i64),
            item: parse_entity(object.get("item").unwrap_or(&Value::Null)),
            context: parse_entity(object.get("context").unwrap_or(&Value::Null)),
            position,
            volume: object.get("volume").and_then(Value::as_f64),
            is_active: object
                .get("is_active")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            options,
            available_actions: object
                .get("available_actions")
                .map(AvailableActions::parse)
                .unwrap_or_default(),
        })
    }

    pub fn status(&self) -> Status {
        match self.status.as_str() {
            "playing" | "buffering" => Status::Playing,
            "paused" => Status::Paused,
            _ => Status::Stopped,
        }
    }

    /// Build the controller snapshot. Soloist timestamps are server wall-clock;
    /// the local receipt instant is the anchor Pixamp interpolates from.
    pub fn snapshot(&self, now: Instant) -> Snapshot {
        let status = self.status();
        let track = if status == Status::Stopped {
            // Idle paired playback has Stopped status and no track metadata.
            Track::default()
        } else {
            let explicit = self.item.explicit();
            let mut track = Track {
                title: self.item.name.clone(),
                artists: self.item.creators.clone(),
                album: self.item.album.clone(),
                length_us: self.item.duration_ms.map(|ms| ms * 1_000),
                art_url: self.item.preferred_cover().map(str::to_owned),
                ratings: self.item.ratings.clone(),
            };
            if explicit
                && !track
                    .ratings
                    .iter()
                    .any(|rating| rating.eq_ignore_ascii_case("explicit"))
            {
                track.ratings.push("explicit".to_owned());
            }
            track
        };
        Snapshot {
            name: "org.mpris.MediaPlayer2.pixamp".into(),
            identity: "Pixamp".into(),
            track,
            status,
            rate: self.position.speed.max(0.0),
            caps: self.available_actions.caps(),
            shuffle: self.options.as_ref().map(|o| o.shuffle),
            loop_status: self.options.as_ref().and_then(PlaybackOptions::loop_status),
            position_us: self.position.position_ms.max(0) * 1_000,
            position_at: now,
        }
    }
}

/// Soloist auth state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuthState {
    pub logged_in: bool,
    pub is_active: bool,
    pub device_name: String,
}

impl AuthState {
    pub fn parse(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        Some(Self {
            logged_in: object.get("logged_in")?.as_bool()?,
            is_active: object.get("is_active")?.as_bool()?,
            device_name: object
                .get("device_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
    }
}

/// One Spotify Connect queue entry.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueEntry {
    pub uid: String,
    pub source: String,
    pub item: Entity,
}

impl QueueEntry {
    pub fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            uid: value
                .get("uid")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            source: value
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("queue")
                .to_owned(),
            item: parse_entity(value.get("item").unwrap_or(&Value::Null)),
        })
    }
}

/// A queue_changed payload's previous and upcoming entries.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QueueChanged {
    pub previous: Vec<QueueEntry>,
    pub upcoming: Vec<QueueEntry>,
}

impl QueueChanged {
    pub fn parse(value: &Value) -> Option<Self> {
        let parse_list = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(QueueEntry::parse)
                .collect()
        };
        Some(Self {
            previous: parse_list("previous"),
            upcoming: parse_list("upcoming"),
        })
    }
}

/// A parsed inbound WebSocket payload.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum WsEvent {
    Auth(AuthState),
    Playback {
        state: PlaybackState,
        query: bool,
    },
    PositionSync(PositionAnchor),
    Queue {
        queue: QueueChanged,
        query: bool,
    },
    Options(PlaybackOptions),
    Context(Entity),
    Device {
        is_active: bool,
        device_name: String,
    },
    Track(Entity),
    PlaybackChanged {
        status: String,
    },
    VolumeChanged(f64),
    CommandResult(String),
    Error(String),
    Unknown(String),
}

/// Parse a decoded inbound WebSocket JSON message.
pub fn parse_ws_event(text: &str) -> Result<WsEvent, serde_json::Error> {
    Ok(parse_ws_value(&serde_json::from_str::<Value>(text)?))
}

pub fn parse_ws_value(value: &Value) -> WsEvent {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "auth_state" => {
            AuthState::parse(value).map_or_else(|| WsEvent::Unknown(kind.to_owned()), WsEvent::Auth)
        }
        "playback_state" => PlaybackState::parse(value).map_or_else(
            || WsEvent::Unknown(kind.to_owned()),
            |state| WsEvent::Playback {
                state,
                query: false,
            },
        ),
        "position_sync" => value
            .get("position")
            .and_then(PositionAnchor::parse)
            .map_or_else(|| WsEvent::Unknown(kind.to_owned()), WsEvent::PositionSync),
        "queue_changed" => QueueChanged::parse(value).map_or_else(
            || WsEvent::Unknown(kind.to_owned()),
            |queue| WsEvent::Queue {
                queue,
                query: false,
            },
        ),
        "options_changed" => value
            .get("options")
            .and_then(PlaybackOptions::parse)
            .map_or_else(|| WsEvent::Unknown(kind.to_owned()), WsEvent::Options),
        "context_changed" => WsEvent::Context(parse_entity(value.get("context").unwrap_or(value))),
        "device_changed" => WsEvent::Device {
            is_active: value
                .get("is_active")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            device_name: value
                .get("device_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        "track_changed" => WsEvent::Track(parse_entity(value.get("item").unwrap_or(value))),
        "playback_changed" => WsEvent::PlaybackChanged {
            status: value
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("idle")
                .to_owned(),
        },
        "volume_changed" => WsEvent::VolumeChanged(
            value
                .get("volume")
                .and_then(Value::as_f64)
                .unwrap_or_default(),
        ),
        "command_result" => WsEvent::CommandResult(
            value
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        ),
        "error" => WsEvent::Error(
            value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown Spotify Soloist error")
                .to_owned(),
        ),
        other => WsEvent::Unknown(other.to_owned()),
    }
}

/// A Soloist WebSocket command with the documented JSON field names.
#[derive(Debug, Clone, PartialEq)]
pub enum WsCommand {
    GetAuthState,
    GetState,
    GetQueue(Option<u32>),
    Play(Option<String>),
    Pause,
    SkipNext,
    SkipPrev,
    Seek { position_ms: i64 },
    AddToQueue { uri: String },
    SetShuffle { enabled: bool },
    SetRepeatContext { enabled: bool },
    SetRepeatTrack { enabled: bool },
    Activate,
    Deactivate,
}

impl WsCommand {
    pub fn name(&self) -> &'static str {
        match self {
            Self::GetAuthState => "get_auth_state",
            Self::GetState => "get_state",
            Self::GetQueue(_) => "get_queue",
            Self::Play(_) => "play",
            Self::Pause => "pause",
            Self::SkipNext => "skip_next",
            Self::SkipPrev => "skip_prev",
            Self::Seek { .. } => "seek",
            Self::AddToQueue { .. } => "add_to_queue",
            Self::SetShuffle { .. } => "set_shuffle",
            Self::SetRepeatContext { .. } => "set_repeat_context",
            Self::SetRepeatTrack { .. } => "set_repeat_track",
            Self::Activate => "activate",
            Self::Deactivate => "deactivate",
        }
    }

    /// Exact command JSON, omitting optional fields when absent.
    pub fn json(&self) -> String {
        let mut body = json!({"type": "command", "command": self.name()});
        let object = body.as_object_mut().expect("command object");
        match self {
            Self::GetAuthState
            | Self::GetState
            | Self::Pause
            | Self::SkipNext
            | Self::SkipPrev
            | Self::Activate
            | Self::Deactivate => {}
            Self::GetQueue(limit) => {
                if let Some(limit) = limit {
                    object.insert("limit".into(), json!(limit));
                }
            }
            Self::Play(uri) => {
                if let Some(uri) = uri {
                    object.insert("uri".into(), json!(uri));
                }
            }
            Self::Seek { position_ms } => {
                object.insert("position_ms".into(), json!(position_ms));
            }
            Self::AddToQueue { uri } => {
                object.insert("uri".into(), json!(uri));
            }
            Self::SetShuffle { enabled }
            | Self::SetRepeatContext { enabled }
            | Self::SetRepeatTrack { enabled } => {
                object.insert("enabled".into(), json!(enabled));
            }
        }
        body.to_string()
    }

    /// Exact documented repeat coordination sequences.
    pub fn repeat_sequence(mode: RepeatMode) -> Vec<WsCommand> {
        match mode {
            RepeatMode::Off => vec![
                WsCommand::SetRepeatTrack { enabled: false },
                WsCommand::SetRepeatContext { enabled: false },
            ],
            RepeatMode::Context => vec![
                WsCommand::SetRepeatTrack { enabled: false },
                WsCommand::SetRepeatContext { enabled: true },
            ],
            RepeatMode::Track => vec![
                WsCommand::SetRepeatContext { enabled: false },
                WsCommand::SetRepeatTrack { enabled: true },
            ],
        }
    }
}

/// Map a Soloist error message into a Canvas Notice and whether it means the
/// Spotify Device lost authentication.
pub fn ws_error_notice(message: &str) -> (String, bool) {
    if message == "command requires authentication" {
        ("Spotify playback requires pairing".into(), true)
    } else {
        (format!("Spotify playback: {message}"), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_command_fields_and_repeat_sequences() {
        assert_eq!(
            WsCommand::Seek { position_ms: 4200 }.json(),
            r#"{"command":"seek","position_ms":4200,"type":"command"}"#
        );
        assert_eq!(
            WsCommand::GetQueue(Some(0)).json(),
            r#"{"command":"get_queue","limit":0,"type":"command"}"#
        );
        assert_eq!(
            WsCommand::GetQueue(None).json(),
            r#"{"command":"get_queue","type":"command"}"#
        );
        assert_eq!(
            WsCommand::AddToQueue {
                uri: "spotify:track:t".into()
            }
            .json(),
            r#"{"command":"add_to_queue","type":"command","uri":"spotify:track:t"}"#
        );
        assert_eq!(
            WsCommand::SetShuffle { enabled: true }.json(),
            r#"{"command":"set_shuffle","enabled":true,"type":"command"}"#
        );
        assert_eq!(
            WsCommand::Play(None).json(),
            r#"{"command":"play","type":"command"}"#
        );
        assert_eq!(
            WsCommand::Play(Some("spotify:album:a".into())).json(),
            r#"{"command":"play","type":"command","uri":"spotify:album:a"}"#
        );
        assert_eq!(
            WsCommand::repeat_sequence(RepeatMode::Off),
            vec![
                WsCommand::SetRepeatTrack { enabled: false },
                WsCommand::SetRepeatContext { enabled: false },
            ]
        );
        assert_eq!(
            WsCommand::repeat_sequence(RepeatMode::Context),
            vec![
                WsCommand::SetRepeatTrack { enabled: false },
                WsCommand::SetRepeatContext { enabled: true },
            ]
        );
        assert_eq!(
            WsCommand::repeat_sequence(RepeatMode::Track),
            vec![
                WsCommand::SetRepeatContext { enabled: false },
                WsCommand::SetRepeatTrack { enabled: true },
            ]
        );
    }

    #[test]
    fn entity_prefers_default_cover_and_reads_ratings_both_places() {
        let value: Value = serde_json::from_str(
            r#"{
              "uri":"spotify:track:t1","entity_type":"track",
              "decorations": {
                "identity":{"name":"Song"},
                "visual_identity":{"cover":[
                  {"url":"https://cdn/small","size":"small"},
                  {"url":"https://cdn/default","size":"default"}
                ]},
                "parent":{"entity":{"uri":"spotify:album:a1","entity_type":"album","decorations":{"identity":{"name":"Album"}}}},
                "creators":[{"decorations":{"identity":{"name":"Artist"}}}],
                "playback":{"duration_ms":245000,"content_ratings":[{"label":"explicit"},{"label":"south_korea_19"}]}
              }
            }"#,
        )
        .unwrap();
        let entity = parse_entity(&value);
        assert_eq!(entity.name.as_deref(), Some("Song"));
        assert_eq!(entity.preferred_cover(), Some("https://cdn/default"));
        assert_eq!(entity.album.as_deref(), Some("Album"));
        assert_eq!(entity.creators, vec!["Artist"]);
        assert_eq!(entity.duration_ms, Some(245_000));
        assert_eq!(entity.ratings, vec!["explicit", "south_korea_19"]);
        assert!(entity.explicit());
    }

    #[test]
    fn idle_snapshot_has_stopped_status_no_metadata_and_advertised_caps() {
        let value = json!({
            "type": "playback_state",
            "status": "idle",
            "position": {"position_ms": 0, "timestamp_ms": 0, "speed": 0.0},
            "item": {
                "uri": "spotify:track:old",
                "entity_type": "track",
                "decorations": {"identity": {"name": "Old Song"}}
            },
            "available_actions": {"pause": {}, "play": {}, "seek": false}
        });
        let state = PlaybackState::parse(&value).unwrap();
        let snapshot = state.snapshot(Instant::now());
        assert_eq!(snapshot.status, Status::Stopped);
        assert!(!snapshot.has_track());
        assert!(snapshot.caps.can_pause);
        assert!(snapshot.caps.can_play);
        assert!(!snapshot.caps.can_seek);
    }

    #[test]
    fn playback_state_maps_status_caps_options_and_position() {
        let value: Value = serde_json::from_str(
            r#"{
              "type":"playback_state","status":"buffering",
              "audio_quality":{"tier":"high","source_bit_depth":24},
              "item":{"uri":"spotify:track:t","entity_type":"track","decorations":{"identity":{"name":"Song"},"playback":{"duration_ms":100000}}},
              "context":{"uri":"","entity_type":"unknown"},
              "position":{"position_ms":30000,"timestamp_ms":1000,"speed":1.0},
              "volume":80,"is_active":false,
              "options":{"shuffle":true,"repeat":"context","playback_speed":1.0,"modes":{"context_enhancement":"NONE"}},
              "available_actions":{"pause":{},"seek":{},"seek_backward":{"step_ms":15000},"seek_forward":{"step_ms":15000},"skip_next":{},"add_to_queue":{},"shuffle":{},"set_repeat":{}}
            }"#,
        )
        .unwrap();
        let state = PlaybackState::parse(&value).unwrap();
        assert_eq!(state.status(), Status::Playing);
        assert_eq!(state.audio_quality, "high");
        assert!(!state.available_actions.caps().can_play);
        assert!(state.available_actions.caps().can_pause);
        assert!(state.available_actions.caps().can_seek);
        assert!(state.available_actions.caps().can_go_next);
        assert!(!state.available_actions.caps().can_previous);
        assert!(state.available_actions.caps().can_add_to_queue);
        assert!(state.available_actions.caps().can_shuffle);
        assert!(state.available_actions.caps().can_repeat);
        let snapshot = state.snapshot(Instant::now());
        assert_eq!(snapshot.identity, "Pixamp");
        assert_eq!(snapshot.track.title.as_deref(), Some("Song"));
        assert_eq!(snapshot.track.length_us, Some(100_000_000));
        assert_eq!(snapshot.shuffle, Some(true));
        assert_eq!(snapshot.loop_status.as_deref(), Some("Playlist"));
        assert_eq!(snapshot.rate, 1.0);
        assert_eq!(snapshot.position_us, 30_000_000);
        assert_eq!(snapshot.track.ratings, Vec::<String>::new());
    }

    #[test]
    fn position_interpolates_clamps_and_freezes_at_speed_zero() {
        let anchor = PositionAnchor {
            position_ms: 10_000,
            timestamp_ms: 1_000,
            speed: 1.0,
        };
        assert_eq!(anchor.interpolate_ms(3_000, None), 12_000);
        assert_eq!(anchor.interpolate_ms(20_000, Some(15_000)), 15_000);
        let frozen = PositionAnchor {
            position_ms: 10_000,
            timestamp_ms: 1_000,
            speed: 0.0,
        };
        assert_eq!(frozen.interpolate_ms(20_000, None), 10_000);
    }

    #[test]
    fn repeat_modes_map_to_mpris_loop_status() {
        assert_eq!(RepeatMode::Off.mpris_label(), "None");
        assert_eq!(RepeatMode::Context.mpris_label(), "Playlist");
        assert_eq!(RepeatMode::Track.mpris_label(), "Track");
        assert_eq!(
            RepeatMode::from_mpris("Playlist"),
            Some(RepeatMode::Context)
        );
        assert_eq!(RepeatMode::parse("track"), Some(RepeatMode::Track));
    }

    #[test]
    fn ws_error_authentication_maps_to_degraded_notice() {
        let (notice, auth) = ws_error_notice("command requires authentication");
        assert!(auth);
        assert!(notice.contains("pairing"));
        let (notice, auth) = ws_error_notice("unknown failure");
        assert!(!auth);
        assert!(notice.contains("unknown failure"));
    }
}
