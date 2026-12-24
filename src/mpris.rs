//! Pixamp's own MPRIS service and the controller-facing snapshot types.
//!
//! Pixamp publishes `org.mpris.MediaPlayer2.pixamp` on the session bus whenever
//! an Account is signed in and Spotify Soloist has a paired session. The
//! transport controls and touch UI share the same controller channel; remote
//! Spotify apps update the Canvas through Soloist events. The service is not
//! served while unpaired or signed out.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    thread,
    time::Instant,
};

use crossbeam_channel::Sender;
use zbus::{
    Connection, ObjectPath, Variant, connection::Builder as ConnectionBuilder, interface,
    object_server::InterfaceRef,
};

/// Something for the playback controller to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Previous,
    PlayPause,
    Play,
    Pause,
    Next,
    /// Jump to an absolute position in microseconds.
    SeekTo(i64),
    SetShuffle(bool),
    SetLoop(RepeatMode),
}

/// Soloist repeat modes and their MPRIS LoopStatus mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    Context,
    Track,
}

impl RepeatMode {
    pub fn parse(mode: &str) -> Option<Self> {
        match mode {
            "off" => Some(Self::Off),
            "context" => Some(Self::Context),
            "track" => Some(Self::Track),
            _ => None,
        }
    }

    pub fn mpris_label(self) -> &'static str {
        match self {
            Self::Off => "None",
            Self::Context => "Playlist",
            Self::Track => "Track",
        }
    }

    pub fn from_mpris(label: &str) -> Option<Self> {
        match label {
            "None" => Some(Self::Off),
            "Playlist" => Some(Self::Context),
            "Track" => Some(Self::Track),
            _ => None,
        }
    }
}

/// The current Spotify track/entity metadata shown on the Canvas.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Track {
    pub title: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub length_us: Option<i64>,
    pub art_url: Option<String>,
    /// Spotify content ratings such as `explicit`, preserved for badges.
    pub ratings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Stopped,
    Paused,
    Playing,
}

/// What Soloist's advertised `available_actions` permit right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Caps {
    pub can_go_next: bool,
    pub can_previous: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_seek: bool,
    pub can_add_to_queue: bool,
    pub can_shuffle: bool,
    pub can_repeat: bool,
}

/// Everything known about Spotify playback at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Own MPRIS bus name.
    pub name: String,
    /// MPRIS Identity.
    pub identity: String,
    pub track: Track,
    pub status: Status,
    /// Playback interpolation speed (Soloist position anchor speed). MPRIS Rate
    /// itself stays fixed at 1.0.
    pub rate: f64,
    pub caps: Caps,
    pub shuffle: Option<bool>,
    pub loop_status: Option<String>,
    /// Position in microseconds at [`Snapshot::position_at`].
    pub position_us: i64,
    /// Local receipt instant used as the position anchor.
    pub position_at: Instant,
}

impl Snapshot {
    /// True when Soloist supplied track metadata.
    pub fn has_track(&self) -> bool {
        self.track.title.is_some()
            || !self.track.artists.is_empty()
            || self.track.album.is_some()
            || self.track.length_us.is_some()
            || self.track.art_url.is_some()
    }

    /// Interpolate from the anchor, freezing paused/stopped playback and clamping
    /// a known duration.
    pub fn position_now_us(&self, now: Instant) -> i64 {
        let mut position = if self.status == Status::Playing && self.rate > 0.0 {
            let elapsed_us = now.saturating_duration_since(self.position_at).as_micros() as i64;
            self.position_us + ((elapsed_us as f64) * self.rate) as i64
        } else {
            self.position_us
        };
        position = position.max(0);
        if let Some(length) = self.track.length_us.filter(|length| *length > 0) {
            position = position.min(length);
        }
        position
    }

    fn metadata(&self) -> HashMap<String, Variant<'static>> {
        let mut metadata = HashMap::new();
        if let Some(title) = &self.track.title {
            metadata.insert("xesam:title".into(), Variant::from(title.clone()));
        }
        if !self.track.artists.is_empty() {
            metadata.insert(
                "xesam:artist".into(),
                Variant::from(self.track.artists.clone()),
            );
        }
        if let Some(album) = &self.track.album {
            metadata.insert("xesam:album".into(), Variant::from(album.clone()));
        }
        if let Some(art_url) = &self.track.art_url {
            metadata.insert("mpris:artUrl".into(), Variant::from(art_url.clone()));
        }
        if let Some(length_us) = self.track.length_us {
            metadata.insert("mpris:length".into(), Variant::from(length_us));
        }
        metadata
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Playback state changed; carries the full snapshot.
    Player(Snapshot),
    /// A fresher position anchor.
    Position(i64, Instant),
    /// Spotify Soloist session vanished/unpaired.
    Vanished,
    /// Something the Canvas should tell the user.
    Notice(String),
}

const MPRIS_NAME: &str = "org.mpris.MediaPlayer2.pixamp";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
#[cfg(test)]
const ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
#[cfg(test)]
const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

/// Handle to the Pixamp MPRIS worker thread.
pub struct MprisHandle {
    updates: async_channel::Sender<Option<Snapshot>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MprisHandle {
    /// Spawn the session-bus worker. It owns no name until [`Self::update`] sends
    /// `Some(snapshot)`; sending `None` drops the connection and releases the
    /// name. Dropping the handle closes the channel and joins the worker.
    pub fn spawn(commands: Sender<Command>) -> std::io::Result<Self> {
        let (updates, updates_rx) = async_channel::unbounded::<Option<Snapshot>>();
        let handle = thread::Builder::new()
            .name("pixamp-mpris".into())
            .spawn(move || zbus::block_on(mpris_main(updates_rx, commands)))?;
        Ok(Self {
            updates,
            handle: Some(handle),
        })
    }

    /// Publish or withdraw Pixamp's MPRIS service.
    pub fn update(&self, snapshot: Option<Snapshot>) {
        let _ = self.updates.send_blocking(snapshot);
    }

    /// Convenience for changing playback state only.
    pub fn player(&self, snapshot: Snapshot) {
        self.update(Some(snapshot));
    }

    /// Convenience for withdrawing MPRIS (unpaired/logout/Sign In).
    pub fn withdraw(&self) {
        self.update(None);
    }
}

impl Drop for MprisHandle {
    fn drop(&mut self) {
        // Closing the async channel wakes the worker out of recv so it drops the
        // connection and releases the bus name.
        let (empty_tx, _) = async_channel::unbounded::<Option<Snapshot>>();
        self.updates = empty_tx;
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct PixampRoot;

#[interface(name = "org.mpris.MediaPlayer2")]
impl PixampRoot {
    #[zbus(property)]
    fn identity(&self) -> String {
        "Pixamp".into()
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["spotify".into()]
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct PixampPlayer {
    state: Arc<Mutex<Option<Snapshot>>>,
    commands: Sender<Command>,
}

impl PixampPlayer {
    fn snapshot(&self) -> zbus::fdo::Result<Snapshot> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| zbus::fdo::Error::Failed("Pixamp playback is unavailable".into()))
    }

    fn send(&self, command: Command) -> zbus::fdo::Result<()> {
        self.commands
            .send(command)
            .map_err(|_| zbus::fdo::Error::Failed("Pixamp playback controller is gone".into()))
    }

    fn require(&self, allowed: bool, action: &str) -> zbus::fdo::Result<Snapshot> {
        let snapshot = self.snapshot()?;
        if allowed {
            Ok(snapshot)
        } else {
            Err(zbus::fdo::Error::NotSupported(format!(
                "Spotify playback does not allow {action}"
            )))
        }
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl PixampPlayer {
    /// MPRIS PlayPause. Pixamp exposes an idle Stopped snapshot when no track is
    /// loaded, so a stopped player needs CanPlay.
    async fn play_pause(&self) -> zbus::fdo::Result<()> {
        let snapshot = self.snapshot()?;
        let allowed = if snapshot.status == Status::Playing {
            snapshot.caps.can_pause
        } else {
            snapshot.caps.can_play
        };
        self.require(allowed, "PlayPause")?;
        self.send(Command::PlayPause)
    }

    async fn play(&self) -> zbus::fdo::Result<()> {
        self.require(self.snapshot()?.caps.can_play, "Play")?;
        self.send(Command::Play)
    }

    async fn pause(&self) -> zbus::fdo::Result<()> {
        self.require(self.snapshot()?.caps.can_pause, "Pause")?;
        self.send(Command::Pause)
    }

    async fn next(&self) -> zbus::fdo::Result<()> {
        self.require(self.snapshot()?.caps.can_go_next, "Next")?;
        self.send(Command::Next)
    }

    async fn previous(&self) -> zbus::fdo::Result<()> {
        self.require(self.snapshot()?.caps.can_previous, "Previous")?;
        self.send(Command::Previous)
    }

    async fn seek(&self, offset_us: i64) -> zbus::fdo::Result<()> {
        let snapshot = self.require(self.snapshot()?.caps.can_seek, "Seek")?;
        let mut target = snapshot.position_now_us(Instant::now()) + offset_us;
        target = target.max(0);
        if let Some(length) = snapshot.track.length_us.filter(|length| *length > 0) {
            target = target.min(length);
        }
        self.send(Command::SeekTo(target))
    }

    async fn set_position(
        &self,
        track_id: ObjectPath<'_>,
        position_us: i64,
    ) -> zbus::fdo::Result<()> {
        let snapshot = self.require(self.snapshot()?.caps.can_seek, "SetPosition")?;
        if !snapshot.has_track() {
            return Err(zbus::fdo::Error::NotSupported(
                "Spotify playback has no loaded track".into(),
            ));
        }
        if track_id.as_str() != NO_TRACK && snapshot.track.title.is_none() {
            return Err(zbus::fdo::Error::InvalidArgs(
                "SetPosition track id does not identify a loaded track".into(),
            ));
        }
        let mut target = position_us.max(0);
        if let Some(length) = snapshot.track.length_us.filter(|length| *length > 0) {
            target = target.min(length);
        }
        self.send(Command::SeekTo(target))
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        match self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            Some(snapshot) => match snapshot.status {
                Status::Playing => "Playing",
                Status::Paused => "Paused",
                Status::Stopped => "Stopped",
            }
            .into(),
            None => "Stopped".into(),
        }
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Variant<'static>> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(Snapshot::metadata)
            .unwrap_or_default()
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|snapshot| snapshot.shuffle)
            .unwrap_or(false)
    }

    #[zbus(property)]
    fn set_shuffle(&self, enabled: bool) -> zbus::fdo::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot = state
            .as_mut()
            .ok_or_else(|| zbus::fdo::Error::Failed("Pixamp playback is unavailable".into()))?;
        if !snapshot.caps.can_shuffle {
            return Err(zbus::fdo::Error::NotSupported(
                "Spotify playback does not allow shuffle".into(),
            ));
        }
        snapshot.shuffle = Some(enabled);
        self.send(Command::SetShuffle(enabled))?;
        Ok(())
    }

    #[zbus(property)]
    fn loop_status(&self) -> String {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|snapshot| snapshot.loop_status.clone())
            .unwrap_or_else(|| RepeatMode::Off.mpris_label().into())
    }

    #[zbus(property)]
    fn set_loop_status(&self, loop_status: String) -> zbus::fdo::Result<()> {
        let mode = RepeatMode::from_mpris(&loop_status).ok_or_else(|| {
            zbus::fdo::Error::InvalidArgs(format!(
                "LoopStatus must be None, Track or Playlist, got {loop_status:?}"
            ))
        })?;
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot = state
            .as_mut()
            .ok_or_else(|| zbus::fdo::Error::Failed("Pixamp playback is unavailable".into()))?;
        if !snapshot.caps.can_repeat {
            return Err(zbus::fdo::Error::NotSupported(
                "Spotify playback does not allow repeat mode changes".into(),
            ));
        }
        snapshot.loop_status = Some(mode.mpris_label().into());
        self.send(Command::SetLoop(mode))?;
        Ok(())
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|snapshot| snapshot.position_now_us(Instant::now()))
            .unwrap_or(0)
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|snapshot| snapshot.caps.can_go_next)
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|snapshot| snapshot.caps.can_previous)
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|snapshot| snapshot.caps.can_play)
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|snapshot| snapshot.caps.can_pause)
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|snapshot| snapshot.caps.can_seek)
    }

    #[zbus(property)]
    fn can_add_to_queue(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|snapshot| snapshot.caps.can_add_to_queue)
    }

    #[zbus(property)]
    fn can_shuffle(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|snapshot| snapshot.caps.can_shuffle)
    }

    #[zbus(property)]
    fn can_repeat(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|snapshot| snapshot.caps.can_repeat)
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
}

async fn mpris_main(updates: async_channel::Receiver<Option<Snapshot>>, commands: Sender<Command>) {
    let state = Arc::new(Mutex::new(None::<Snapshot>));
    let mut connection: Option<Connection> = None;

    while let Ok(update) = updates.recv().await {
        match update {
            None => {
                connection = None;
                *state.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            Some(snapshot) => {
                let old = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if connection.is_none() {
                    let player = PixampPlayer {
                        state: Arc::clone(&state),
                        commands: commands.clone(),
                    };
                    let built = ConnectionBuilder::session()
                        .name(MPRIS_NAME)
                        .serve_at(MPRIS_PATH, PixampRoot)
                        .serve_at(MPRIS_PATH, player)
                        .build()
                        .await;
                    match built {
                        Ok(built) => connection = Some(built),
                        Err(e) => {
                            tracing::warn!("cannot publish Pixamp MPRIS service: {e}");
                            continue;
                        }
                    }
                }
                *state.lock().unwrap_or_else(|e| e.into_inner()) = Some(snapshot.clone());
                if let Some(conn) = &connection
                    && let Some(old) = old
                    && let Ok(player_iface) = conn
                        .object_server()
                        .interface::<_, PixampPlayer>(MPRIS_PATH)
                        .await
                    && let Err(e) = emit_changes(&player_iface, &old, &snapshot).await
                {
                    tracing::warn!("cannot emit Pixamp MPRIS property changes: {e}");
                }
            }
        }
    }
}

async fn emit_changes(
    player: &InterfaceRef<PixampPlayer>,
    old: &Snapshot,
    new: &Snapshot,
) -> zbus::Result<()> {
    if old.status != new.status {
        player
            .get()
            .await
            .playback_status_changed(player.signal_emitter())
            .await?;
    }
    if old.track.title != new.track.title
        || old.track.artists != new.track.artists
        || old.track.album != new.track.album
        || old.track.length_us != new.track.length_us
        || old.track.art_url != new.track.art_url
    {
        player
            .get()
            .await
            .metadata_changed(player.signal_emitter())
            .await?;
    }
    if old.shuffle != new.shuffle {
        player
            .get()
            .await
            .shuffle_changed(player.signal_emitter())
            .await?;
    }
    if old.loop_status != new.loop_status {
        player
            .get()
            .await
            .loop_status_changed(player.signal_emitter())
            .await?;
    }
    if old.caps.can_go_next != new.caps.can_go_next {
        player
            .get()
            .await
            .can_go_next_changed(player.signal_emitter())
            .await?;
    }
    if old.caps.can_previous != new.caps.can_previous {
        player
            .get()
            .await
            .can_go_previous_changed(player.signal_emitter())
            .await?;
    }
    if old.caps.can_play != new.caps.can_play {
        player
            .get()
            .await
            .can_play_changed(player.signal_emitter())
            .await?;
    }
    if old.caps.can_pause != new.caps.can_pause {
        player
            .get()
            .await
            .can_pause_changed(player.signal_emitter())
            .await?;
    }
    if old.caps.can_seek != new.caps.can_seek {
        player
            .get()
            .await
            .can_seek_changed(player.signal_emitter())
            .await?;
    }
    if old.caps.can_add_to_queue != new.caps.can_add_to_queue {
        player
            .get()
            .await
            .can_add_to_queue_changed(player.signal_emitter())
            .await?;
    }
    if old.caps.can_shuffle != new.caps.can_shuffle {
        player
            .get()
            .await
            .can_shuffle_changed(player.signal_emitter())
            .await?;
    }
    if old.caps.can_repeat != new.caps.can_repeat {
        player
            .get()
            .await
            .can_repeat_changed(player.signal_emitter())
            .await?;
    }
    if old.position_us != new.position_us
        || old.position_at != new.position_at
        || old.rate != new.rate
        || old.status != new.status
    {
        player
            .get()
            .await
            .position_changed(player.signal_emitter())
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::time::Duration;

    fn snapshot() -> Snapshot {
        Snapshot {
            name: MPRIS_NAME.into(),
            identity: "Pixamp".into(),
            track: Track {
                title: Some("Song".into()),
                artists: vec!["Artist".into()],
                album: Some("Album".into()),
                length_us: Some(240_000_000),
                art_url: Some("https://cdn/default".into()),
                ratings: vec!["explicit".into()],
            },
            status: Status::Playing,
            rate: 1.0,
            caps: Caps {
                can_go_next: true,
                can_previous: true,
                can_play: true,
                can_pause: true,
                can_seek: true,
                can_add_to_queue: true,
                can_shuffle: true,
                can_repeat: true,
            },
            shuffle: Some(true),
            loop_status: Some("Playlist".into()),
            position_us: 30_000_000,
            position_at: Instant::now(),
        }
    }

    #[test]
    fn snapshot_metadata_has_title_artists_album_art_length_and_not_ratings() {
        let metadata = snapshot().metadata();
        assert_eq!(
            metadata
                .get("xesam:title")
                .and_then(|v| v.downcast_ref::<String>().ok()),
            Some("Song".to_owned())
        );
        assert_eq!(
            metadata
                .get("xesam:album")
                .and_then(|v| v.downcast_ref::<String>().ok()),
            Some("Album".to_owned())
        );
        assert_eq!(
            metadata
                .get("mpris:artUrl")
                .and_then(|v| v.downcast_ref::<String>().ok()),
            Some("https://cdn/default".to_owned())
        );
        assert_eq!(
            metadata
                .get("mpris:length")
                .and_then(|v| v.downcast_ref::<i64>().ok()),
            Some(240_000_000)
        );
        assert_eq!(metadata.len(), 5);
    }

    #[test]
    fn idle_snapshot_has_no_metadata_and_frozen_position() {
        let snapshot = Snapshot {
            track: Track::default(),
            status: Status::Stopped,
            position_us: 42_000,
            position_at: Instant::now(),
            rate: 1.0,
            ..snapshot()
        };
        assert!(!snapshot.has_track());
        assert!(snapshot.metadata().is_empty());
        assert_eq!(snapshot.position_now_us(Instant::now()), 42_000);
    }

    #[test]
    fn position_interpolates_clamps_and_freezes_paused() {
        let base = snapshot();
        let now = base.position_at + Duration::from_secs(10);
        assert_eq!(base.position_now_us(now), 40_000_000);
        let mut paused = base.clone();
        paused.status = Status::Paused;
        paused.position_at = Instant::now();
        assert_eq!(
            paused.position_now_us(Instant::now() + Duration::from_secs(10)),
            paused.position_us
        );
        let mut over = base.clone();
        over.track.length_us = Some(35_000_000);
        assert_eq!(over.position_now_us(now), 35_000_000);
    }

    #[test]
    fn repeat_modes_map_mpris_labels() {
        assert_eq!(RepeatMode::Off.mpris_label(), "None");
        assert_eq!(RepeatMode::Context.mpris_label(), "Playlist");
        assert_eq!(RepeatMode::Track.mpris_label(), "Track");
        assert_eq!(RepeatMode::from_mpris("None"), Some(RepeatMode::Off));
        assert_eq!(
            RepeatMode::from_mpris("Playlist"),
            Some(RepeatMode::Context)
        );
        assert_eq!(RepeatMode::from_mpris("Track"), Some(RepeatMode::Track));
        assert_eq!(RepeatMode::from_mpris("Bad"), None);
    }

    async fn wait_for_proxy(connection: &Connection) -> zbus::Result<zbus::Proxy<'static>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(proxy) = zbus::proxy::Builder::<zbus::Proxy<'static>>::new(connection)
                .destination(MPRIS_NAME)
                .path(MPRIS_PATH)
                .interface(PLAYER_INTERFACE)
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await
                && proxy.get_property::<String>("PlaybackStatus").await.is_ok()
            {
                return Ok(proxy);
            }
            if Instant::now() >= deadline {
                return Err(zbus::Error::Failure("MPRIS service never appeared".into()));
            }
            async_io::Timer::after(Duration::from_millis(50)).await;
        }
    }

    #[test]
    fn pixamp_mpris_service_exposes_properties_and_routes_commands() {
        let Ok(dir) = tempfile::tempdir() else {
            panic!("tempdir failed");
        };
        let address = format!("unix:path={}", dir.path().join("bus").display());
        let Ok(mut daemon) = std::process::Command::new("dbus-daemon")
            .arg("--session")
            .arg("--nofork")
            .arg("--nopidfile")
            .arg(format!("--address={address}"))
            .arg("--print-address=1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            eprintln!("skipping: no dbus-daemon on PATH");
            return;
        };
        let mut printed = String::new();
        let stdout = daemon.stdout.take().expect("piped stdout");
        let mut reader = std::io::BufReader::new(stdout);
        std::io::BufRead::read_line(&mut reader, &mut printed).expect("read bus address");
        let address = printed.trim().to_owned();
        let old_bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
        // SAFETY: this is the only test using the session bus address.
        unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &address) };
        let (commands_tx, commands_rx) = crossbeam_channel::unbounded::<Command>();
        let handle = MprisHandle::spawn(commands_tx).expect("spawn MPRIS service thread");
        handle.player(snapshot());

        zbus::block_on(async {
            let connection = ConnectionBuilder::address(address.as_str())
                .build()
                .await
                .expect("client session connection");
            let proxy = wait_for_proxy(&connection)
                .await
                .expect("MPRIS service proxy");

            assert_eq!(
                proxy
                    .get_property::<String>("PlaybackStatus")
                    .await
                    .unwrap(),
                "Playing"
            );
            assert_eq!(proxy.get_property::<f64>("Rate").await.unwrap(), 1.0);
            assert!(proxy.get_property::<bool>("Shuffle").await.unwrap());
            assert_eq!(
                proxy.get_property::<String>("LoopStatus").await.unwrap(),
                "Playlist"
            );
            assert!(proxy.get_property::<bool>("CanGoNext").await.unwrap());
            assert!(proxy.get_property::<bool>("CanSeek").await.unwrap());
            assert!(proxy.get_property::<bool>("CanAddToQueue").await.unwrap());
            assert!(proxy.get_property::<bool>("CanShuffle").await.unwrap());
            assert!(proxy.get_property::<bool>("CanRepeat").await.unwrap());
            assert!(proxy.get_property::<bool>("CanControl").await.unwrap());
            assert!(proxy.get_property::<bool>("CanGoPrevious").await.unwrap());

            let all: HashMap<String, zbus::OwnedVariant> = proxy
                .get_property("Metadata")
                .await
                .expect("metadata property");
            assert_eq!(all.len(), 5);
            let title = all
                .get("xesam:title")
                .unwrap()
                .try_clone()
                .ok()
                .and_then(|variant| String::try_from(variant).ok());
            assert_eq!(title.as_deref(), Some("Song"));
            let artists = all
                .get("xesam:artist")
                .unwrap()
                .try_clone()
                .ok()
                .and_then(|variant| Vec::<String>::try_from(variant).ok());
            assert_eq!(artists, Some(vec!["Artist".to_owned()]));

            let root_proxy = zbus::proxy::Builder::<zbus::Proxy<'static>>::new(&connection)
                .destination(MPRIS_NAME)
                .path(MPRIS_PATH)
                .interface(ROOT_INTERFACE)
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await
                .expect("root proxy");
            assert_eq!(
                root_proxy.get_property::<String>("Identity").await.unwrap(),
                "Pixamp"
            );
            assert!(
                !root_proxy
                    .get_property::<bool>("HasTrackList")
                    .await
                    .unwrap()
            );

            proxy.call_method("PlayPause", &()).await.unwrap();
            assert_eq!(
                commands_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                Command::PlayPause
            );
            proxy.call_method("Next", &()).await.unwrap();
            assert_eq!(
                commands_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                Command::Next
            );
            proxy.call_method("Previous", &()).await.unwrap();
            assert_eq!(
                commands_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                Command::Previous
            );

            proxy.set_property("Shuffle", false).await.unwrap();
            assert_eq!(
                commands_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                Command::SetShuffle(false)
            );
            proxy.set_property("LoopStatus", "Track").await.unwrap();
            assert_eq!(
                commands_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                Command::SetLoop(RepeatMode::Track)
            );

            let object = ObjectPath::try_from("/org/mpris/MediaPlayer2/TrackList/NoTrack").unwrap();
            proxy
                .call_method("SetPosition", &(object, 12_000_000_i64))
                .await
                .unwrap();
            assert_eq!(
                commands_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
                Command::SeekTo(12_000_000)
            );
            proxy.call_method("Seek", &(5_000_000_i64,)).await.unwrap();
            let command = commands_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            match command {
                Command::SeekTo(position) => assert!(position > 30_000_000),
                other => panic!("expected SeekTo, got {other:?}"),
            }

            handle.withdraw();
            handle.player(snapshot());
        });

        drop(handle);
        // SAFETY: restore the session bus address for the rest of the process.
        unsafe {
            match old_bus {
                Some(value) => std::env::set_var("DBUS_SESSION_BUS_ADDRESS", value),
                None => std::env::remove_var("DBUS_SESSION_BUS_ADDRESS"),
            }
        }
        let _ = daemon.kill();
        let _ = daemon.wait();
    }
}
