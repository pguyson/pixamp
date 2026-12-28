//! The dedicated blocking `pixamp-spotify` worker: Soloist supervision,
//! API-key setup, pairing, reset cleanup, and the shared playback controller.
//! UI threads and MPRIS exchange messages with it through channels; no tokio
//! runtime is used.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};

use super::protocol::{AuthState, Entity, PlaybackOptions, PlaybackState, WsCommand, WsEvent};
use super::soloist::{
    self, ChildWait, OwnerLock, OwnerLockOutcome, SoloistPaths, WS_RECONNECT_ATTEMPTS, WsInbound,
    WsThread,
};
use crate::config::Config;
use crate::mpris::{Command as TransportCommand, Event as PlayerEvent, Snapshot, Status, Track};

pub const PAIRING_NOTICE: &str =
    "Spotify playback is unpaired; select Pixamp in Spotify and pair Pixamp's Spotify device";
pub const OWNER_CONFLICT_NOTICE: &str = "Another Pixamp instance is the Playback Owner; this instance will not open a second Spotify Connect session";
pub const OWNER_LOCK_NOTICE: &str = "Spotify playback could not acquire the Playback Owner lock";
pub const STREAM_SPOTIFY_URL: &str = "https://open.spotify.com/";
/// Most clipboard bytes PASTE reads.
const CLIPBOARD_LIMIT: u64 = 64 * 1024;
pub const PAIRING_CANCELLED_NOTICE: &str =
    "Spotify device pairing cancelled; pair Pixamp when ready";
pub const RESET_NOTICE: &str =
    "Cleared Soloist API key and pairing; enter a key to set up Pixamp again";

/// Commands sent from touch UI screens into the `pixamp-spotify` worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCommand {
    /// Put the clipboard's text in the Soloist API Key field.
    Paste,
    /// Save the Soloist API key the person entered, then start Pairing.
    SaveSoloistKey {
        key: String,
    },
    /// Leave the Soloist API Key step without a key.
    SkipSoloistKey,
    /// Stop Soloist, clear Soloist data/cache, key marker, and Album Art cache.
    Reset,
    Pair,
    CancelPair,
    OpenUrl(String),
    OpenSpotify {
        installed: bool,
    },
}

/// Events delivered by the worker to the Canvas model through the app hub.
#[derive(Debug, Clone)]
pub enum WorkerEvent {
    /// Ready for Idle/Playback screens; `playback_enabled` is `[spotify] playback`.
    Ready {
        playback_enabled: bool,
    },
    /// Show the Soloist API Key Setup Screen.
    Setup {
        notice: Option<String>,
        clear_field: bool,
    },
    /// Clipboard text pasted into the Soloist API Key field.
    Pasted {
        text: String,
    },
    /// Transient Canvas Notice on the current screen.
    Notice(String),
    /// Playback controller snapshot/position/vanished state.
    Playback(Box<PlayerEvent>),
    /// Playback unavailable (unpaired, exit, WS bind/retry, owner conflict).
    PlaybackUnavailable {
        notice: String,
        expired_build: bool,
        pair_allowed: bool,
    },
    /// The Soloist API Key step saved a key; Pairing follows.
    SoloistKeySaved,
    PairingStarted,
    PairingCancelled {
        notice: String,
        pair_allowed: bool,
    },
    PairingFailed {
        notice: String,
        expired_build: bool,
        pair_allowed: bool,
    },
    PairingSucceeded,
}

/// Handle to the `pixamp-spotify` worker thread.
pub struct SpotifyHandle {
    stop_tx: Option<Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl Drop for SpotifyHandle {
    fn drop(&mut self) {
        if let Some(stop) = self.stop_tx.take() {
            let _ = stop.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Start the dedicated blocking `pixamp-spotify` worker.
pub fn spawn(
    config: Config,
    commands_tx: Sender<TransportCommand>,
    commands_rx: Receiver<TransportCommand>,
    ui_rx: Receiver<UiCommand>,
    events: Sender<WorkerEvent>,
) -> io::Result<SpotifyHandle> {
    let (stop_tx, stop_rx) = crossbeam_channel::unbounded();
    let join = thread::Builder::new()
        .name("pixamp-spotify".into())
        .spawn(move || {
            let mut worker = Worker::new(config, commands_tx, commands_rx, ui_rx, events, stop_rx);
            worker.run();
            worker.cleanup();
        })?;
    Ok(SpotifyHandle {
        stop_tx: Some(stop_tx),
        join: Some(join),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetrySignal {
    WsRetry,
}

#[derive(Debug)]
enum PairEvent {
    Exited(ExitStatus),
    Cancelled,
    Failed(String),
}

struct PairState {
    cancel_tx: Sender<()>,
    join: Option<JoinHandle<()>>,
}

struct Worker {
    config: Config,
    mpris: Option<crate::mpris::MprisHandle>,
    commands_rx: Receiver<TransportCommand>,
    ui_rx: Receiver<UiCommand>,
    events: Sender<WorkerEvent>,
    stop_rx: Receiver<()>,
    owner_lock: Option<OwnerLock>,
    owner_conflict: bool,
    child: Option<Child>,
    ws_thread: Option<WsThread>,
    ws_active: bool,
    ws_retries: u32,
    ws_inbound_tx: Sender<WsInbound>,
    ws_inbound_rx: Receiver<WsInbound>,
    ws_commands_tx: Option<Sender<WsCommand>>,
    retry_tx: Sender<RetrySignal>,
    retry_rx: Receiver<RetrySignal>,
    /// Whether a Soloist API key is stored in Soloist's data.
    soloist_key_set: bool,
    soloist_downloaded: bool,
    download_refresh_used: bool,
    pair_event_tx: Sender<PairEvent>,
    pair_event_rx: Receiver<PairEvent>,
    pair_state: Option<PairState>,
    auth_state: Option<AuthState>,
    playback_state: Option<PlaybackState>,
    snapshot_cache: Option<Snapshot>,
    pending_options: Option<PlaybackOptions>,
    pending_item: Option<Entity>,
    pending_context: Option<Entity>,
    pending_status: Option<String>,
}

impl Worker {
    fn new(
        config: Config,
        commands_tx: Sender<TransportCommand>,
        commands_rx: Receiver<TransportCommand>,
        ui_rx: Receiver<UiCommand>,
        events: Sender<WorkerEvent>,
        stop_rx: Receiver<()>,
    ) -> Self {
        let soloist_key_set = config.soloist_key_path().is_file();
        let mpris = match crate::mpris::MprisHandle::spawn(commands_tx) {
            Ok(handle) => Some(handle),
            Err(error) => {
                let _ = events.send(WorkerEvent::Notice(format!(
                    "Pixamp MPRIS service thread could not start: {error}"
                )));
                None
            }
        };
        let (ws_inbound_tx, ws_inbound_rx) = crossbeam_channel::unbounded();
        let (retry_tx, retry_rx) = crossbeam_channel::unbounded();
        let (pair_event_tx, pair_event_rx) = crossbeam_channel::unbounded();
        let mut worker = Self {
            config,
            mpris,
            commands_rx,
            ui_rx,
            events,
            stop_rx,
            owner_lock: None,
            owner_conflict: false,
            child: None,
            ws_thread: None,
            ws_active: false,
            ws_retries: 0,
            ws_inbound_tx,
            ws_inbound_rx,
            ws_commands_tx: None,
            retry_tx,
            retry_rx,
            soloist_key_set,
            soloist_downloaded: false,
            download_refresh_used: false,
            pair_event_tx,
            pair_event_rx,
            pair_state: None,
            auth_state: None,
            playback_state: None,
            snapshot_cache: None,
            pending_options: None,
            pending_item: None,
            pending_context: None,
            pending_status: None,
        };
        let device_path = worker.config.device_id_path();
        if let Err(error) =
            soloist::ensure_device_identity(&device_path, &mut soloist::random_bytes)
        {
            worker.emit_notice(error);
        }
        if !worker.config.spotify.playback {
            worker.emit(WorkerEvent::Ready {
                playback_enabled: false,
            });
            return worker;
        }
        if worker.acquire_owner().is_err() {
            worker.emit(WorkerEvent::Ready {
                playback_enabled: false,
            });
            let notice = if worker.owner_conflict {
                OWNER_CONFLICT_NOTICE
            } else {
                OWNER_LOCK_NOTICE
            };
            worker.emit_unavailable(notice.into(), false, false);
            return worker;
        }
        if !worker.soloist_key_set {
            worker.emit(WorkerEvent::Setup {
                notice: None,
                clear_field: true,
            });
            return worker;
        }
        worker.emit(WorkerEvent::Ready {
            playback_enabled: true,
        });
        worker.start_supervisor();
        worker
    }

    fn emit(&self, event: WorkerEvent) {
        let _ = self.events.send(event);
    }

    fn emit_notice(&self, text: String) {
        self.emit(WorkerEvent::Notice(text));
    }

    fn withdraw_mpris(&self) {
        if let Some(mpris) = &self.mpris {
            mpris.withdraw();
        }
    }

    fn session_paired(&self) -> bool {
        self.auth_state
            .as_ref()
            .is_some_and(|state| state.logged_in)
            || self.playback_state.is_some()
    }

    fn idle_snapshot(&self, now: Instant) -> Snapshot {
        Snapshot {
            name: "org.mpris.MediaPlayer2.pixamp".into(),
            identity: "Pixamp".into(),
            track: Track::default(),
            status: Status::Stopped,
            rate: 1.0,
            caps: crate::mpris::Caps::default(),
            shuffle: self
                .playback_state
                .as_ref()
                .and_then(|state| state.options.as_ref())
                .map(|options| options.shuffle),
            loop_status: self
                .playback_state
                .as_ref()
                .and_then(|state| state.options.as_ref())
                .and_then(PlaybackOptions::loop_status),
            position_us: 0,
            position_at: now,
        }
    }

    fn publish_mpris(&self) {
        let Some(mpris) = &self.mpris else {
            return;
        };
        if !self.config.spotify.playback || !self.session_paired() {
            mpris.withdraw();
            return;
        }
        let snapshot = self
            .snapshot_cache
            .clone()
            .unwrap_or_else(|| self.idle_snapshot(Instant::now()));
        mpris.player(snapshot);
    }

    fn rebuild_snapshot(&mut self, fresh_anchor: bool) -> Option<Snapshot> {
        let state = self.playback_state.as_ref()?;
        let now = Instant::now();
        let anchor_time = if fresh_anchor {
            now
        } else {
            self.snapshot_cache
                .as_ref()
                .map_or(now, |snapshot| snapshot.position_at)
        };
        let snapshot = state.snapshot(anchor_time);
        self.snapshot_cache = Some(snapshot.clone());
        Some(snapshot)
    }

    fn emit_unavailable(&mut self, notice: String, expired_build: bool, pair_allowed: bool) {
        self.withdraw_mpris();
        self.emit(WorkerEvent::Playback(Box::new(PlayerEvent::Vanished)));
        self.emit(WorkerEvent::PlaybackUnavailable {
            notice,
            expired_build,
            pair_allowed,
        });
    }

    fn clear_session_state(&mut self) {
        self.auth_state = None;
        self.playback_state = None;
        self.snapshot_cache = None;
        self.pending_options = None;
        self.pending_item = None;
        self.pending_context = None;
        self.pending_status = None;
    }

    fn stop_supervised(&mut self) {
        if let Some(mut ws) = self.ws_thread.take() {
            ws.stop();
        }
        self.ws_active = false;
        self.ws_commands_tx = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let paths = SoloistPaths::from_config(&self.config);
        let _ = std::fs::remove_file(paths.data_dir.join(soloist::WS_FILE));
        let _ = std::fs::remove_file(paths.data_dir.join(soloist::WS_PORT_FILE));
        let _ = std::fs::remove_file(paths.data_dir.join(soloist::PID_FILE));
        self.ws_retries = 0;
    }

    fn acquire_owner(&mut self) -> Result<(), ()> {
        if self.owner_conflict {
            return Err(());
        }
        if self.owner_lock.is_some() {
            return Ok(());
        }
        match OwnerLock::acquire(&self.config.owner_lock_path()) {
            Ok(OwnerLockOutcome::Acquired(lock)) => {
                self.owner_lock = Some(lock);
                Ok(())
            }
            Ok(OwnerLockOutcome::Conflict) => {
                self.owner_conflict = true;
                Err(())
            }
            Err(error) => {
                self.emit_notice(format!("Playback Owner lock failed: {error}"));
                Err(())
            }
        }
    }

    fn start_supervisor(&mut self) {
        if !self.config.spotify.playback {
            return;
        }
        self.start_supervised_child();
    }

    fn resolve_soloist_download(&mut self) -> Result<PathBuf, String> {
        let resolved = soloist::resolve_soloist_for_config(&self.config)?;
        self.soloist_downloaded = resolved.downloaded;
        Ok(resolved.path)
    }

    fn refresh_expired_downloaded_soloist(&mut self) -> Result<(), String> {
        soloist::download_soloist(&self.config.soloist_downloaded_path()).map(|_| ())
    }

    fn start_supervised_child(&mut self) {
        if !self.config.spotify.playback || self.child.is_some() {
            return;
        }
        if self.acquire_owner().is_err() {
            let notice = if self.owner_conflict {
                OWNER_CONFLICT_NOTICE
            } else {
                OWNER_LOCK_NOTICE
            };
            self.emit_unavailable(notice.into(), false, false);
            return;
        }
        let binary = match self.resolve_soloist_download() {
            Ok(binary) => binary,
            Err(error) => {
                self.emit_unavailable(error, false, true);
                return;
            }
        };
        let paths = SoloistPaths::from_config(&self.config);
        let mut child = match soloist::spawn_daemon(&binary, &paths) {
            Ok(child) => child,
            Err(error) => {
                self.emit_unavailable(error, false, true);
                return;
            }
        };
        match soloist::wait_for_ws_url(&paths, &mut child) {
            Ok(url) => {
                self.child = Some(child);
                self.launch_ws(url);
            }
            Err(ChildWait::Exited(status)) => {
                let _ = child.wait();
                self.clear_session_state();
                if status.code() == Some(10)
                    && !self.download_refresh_used
                    && self.soloist_downloaded
                    && self.config.spotify.auto_download
                {
                    self.download_refresh_used = true;
                    match self.refresh_expired_downloaded_soloist() {
                        Ok(()) => {
                            self.start_supervised_child();
                            return;
                        }
                        Err(error) => {
                            self.emit_unavailable(
                                format!(
                                    "Spotify Soloist build expired and refresh failed ({error}); download Soloist from {}",
                                    soloist::DOWNLOADS_URL
                                ),
                                true,
                                true,
                            );
                            return;
                        }
                    }
                }
                let (notice, expired) = soloist::daemon_exit_notice(&status);
                self.emit_unavailable(notice, expired, true);
            }
            Err(ChildWait::MissingWs) => {
                let _ = child.kill();
                let _ = child.wait();
                self.clear_session_state();
                self.emit_unavailable(soloist::ws_bind_notice(), false, true);
            }
            Err(ChildWait::Error(error)) => {
                let _ = child.kill();
                let _ = child.wait();
                self.clear_session_state();
                self.emit_unavailable(error, false, true);
            }
        }
    }

    fn launch_ws(&mut self, url: String) {
        self.download_refresh_used = false;
        let (commands_tx, commands_rx) = crossbeam_channel::unbounded();
        self.ws_commands_tx = Some(commands_tx);
        let handle = soloist::spawn_ws(url, self.ws_inbound_tx.clone(), commands_rx);
        self.ws_thread = Some(handle);
        self.ws_active = true;
        self.ws_retries = 0;
        self.send_ws(WsCommand::GetAuthState);
    }

    fn send_ws(&self, command: WsCommand) -> bool {
        if !self.ws_active {
            return false;
        }
        let Some(sender) = &self.ws_commands_tx else {
            return false;
        };
        if sender.send(command).is_err() {
            self.emit_notice("Spotify Soloist connection closed while sending a command".into());
            false
        } else {
            true
        }
    }

    fn handle_ws_closed(&mut self, reason: String) {
        if let Some(mut ws) = self.ws_thread.take() {
            ws.stop();
        }
        self.ws_active = false;
        self.ws_commands_tx = None;
        if self.child.is_none() {
            return;
        }
        let child_status = match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(status) => status,
                Err(error) => {
                    self.emit_notice(format!("polling Spotify Soloist: {error}"));
                    None
                }
            },
            None => None,
        };
        if let Some(status) = child_status {
            self.handle_child_exit(status);
            return;
        }
        let paths = SoloistPaths::from_config(&self.config);
        if let Err(error) = soloist::read_ws_url(&paths) {
            self.stop_supervised();
            self.clear_session_state();
            self.emit_unavailable(
                format!("{} ({error})", soloist::ws_bind_notice()),
                false,
                true,
            );
            return;
        }
        if self.ws_retries >= WS_RECONNECT_ATTEMPTS {
            self.stop_supervised();
            self.clear_session_state();
            self.emit_unavailable(
                soloist::ws_failure_notice(&format!("reconnect attempts exhausted: {reason}")),
                false,
                true,
            );
            return;
        }
        self.ws_retries += 1;
        let shift = self.ws_retries.saturating_sub(1).min(16);
        let backoff_ms = 100u64.saturating_mul(1u64 << shift).min(2_000);
        let retry_tx = self.retry_tx.clone();
        let failure_tx = retry_tx.clone();
        let spawned = thread::Builder::new()
            .name("pixamp-soloist-retry".into())
            .spawn(move || {
                thread::sleep(Duration::from_millis(backoff_ms));
                let _ = retry_tx.send(RetrySignal::WsRetry);
            });
        if spawned.is_err() {
            let _ = failure_tx.send(RetrySignal::WsRetry);
        }
    }

    fn handle_ws_retry(&mut self) {
        if self.child.is_none() || self.ws_active {
            return;
        }
        let child_status = match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(status) => status,
                Err(error) => {
                    self.emit_notice(format!("polling Spotify Soloist: {error}"));
                    None
                }
            },
            None => None,
        };
        if let Some(status) = child_status {
            self.handle_child_exit(status);
            return;
        }
        let paths = SoloistPaths::from_config(&self.config);
        let url = match soloist::read_ws_url(&paths) {
            Ok(url) => url,
            Err(error) => {
                self.stop_supervised();
                self.clear_session_state();
                self.emit_unavailable(
                    format!("{} ({error})", soloist::ws_bind_notice()),
                    false,
                    true,
                );
                return;
            }
        };
        self.launch_ws(url);
    }

    fn handle_child_exit(&mut self, status: ExitStatus) {
        self.stop_supervised();
        self.clear_session_state();
        if status.code() == Some(10)
            && !self.download_refresh_used
            && self.soloist_downloaded
            && self.config.spotify.auto_download
        {
            self.download_refresh_used = true;
            match self.refresh_expired_downloaded_soloist() {
                Ok(()) => {
                    self.start_supervised_child();
                    return;
                }
                Err(error) => {
                    self.emit_unavailable(
                        format!(
                            "Spotify Soloist build expired and refresh failed ({error}); download Soloist from {}",
                            soloist::DOWNLOADS_URL
                        ),
                        true,
                        true,
                    );
                    return;
                }
            }
        }
        let (notice, expired) = soloist::daemon_exit_notice(&status);
        self.emit_unavailable(notice, expired, true);
    }

    fn handle_auth_event(&mut self, auth_state: AuthState) {
        let logged_in = auth_state.logged_in;
        self.auth_state = Some(auth_state);
        if logged_in {
            if self.snapshot_cache.is_none() {
                self.snapshot_cache = Some(self.idle_snapshot(Instant::now()));
            }
            if self.config.spotify.playback {
                let snapshot = self
                    .snapshot_cache
                    .clone()
                    .unwrap_or_else(|| self.idle_snapshot(Instant::now()));
                self.publish_mpris();
                self.emit(WorkerEvent::Playback(Box::new(PlayerEvent::Player(
                    snapshot,
                ))));
            }
            self.send_ws(WsCommand::GetState);
        } else {
            self.clear_session_state();
            self.withdraw_mpris();
            if self.config.spotify.playback {
                self.emit_unavailable(PAIRING_NOTICE.into(), false, !self.owner_conflict);
            }
        }
    }

    fn handle_playback(&mut self, mut state: PlaybackState) {
        if let Some(item) = self.pending_item.take()
            && state.item.uri.is_none()
        {
            state.item = item;
        }
        if let Some(context) = self.pending_context.take()
            && state.context.uri.is_none()
        {
            state.context = context;
        }
        if let Some(options) = self.pending_options.take()
            && state.options.is_none()
        {
            state.options = Some(options);
        }
        if let Some(status) = self.pending_status.take() {
            state.status = status;
        }
        self.playback_state = Some(state);
        if let Some(snapshot) = self.rebuild_snapshot(true) {
            self.publish_mpris();
            if self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(Box::new(PlayerEvent::Player(
                    snapshot,
                ))));
            }
        }
    }

    fn handle_position_sync(&mut self, anchor: super::protocol::PositionAnchor) {
        let Some(state) = self.playback_state.as_mut() else {
            return;
        };
        state.position = anchor;
        if let Some(snapshot) = self.rebuild_snapshot(true) {
            self.publish_mpris();
            if self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(Box::new(PlayerEvent::Position(
                    snapshot.position_us,
                    snapshot.position_at,
                ))));
            }
        }
    }

    fn handle_options(&mut self, options: PlaybackOptions) {
        let Some(state) = self.playback_state.as_mut() else {
            self.pending_options = Some(options);
            return;
        };
        state.options = Some(options);
        if let Some(snapshot) = self.rebuild_snapshot(false) {
            self.publish_mpris();
            if self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(Box::new(PlayerEvent::Player(
                    snapshot,
                ))));
            }
        }
    }

    fn handle_context(&mut self, context: Entity) {
        if let Some(state) = self.playback_state.as_mut() {
            state.context = context;
        } else {
            self.pending_context = Some(context);
        }
    }

    fn handle_device(&mut self, is_active: bool, device_name: String) {
        if let Some(state) = self.playback_state.as_mut() {
            state.is_active = is_active;
        }
        if let Some(auth_state) = self.auth_state.as_mut() {
            auth_state.is_active = is_active;
            if !device_name.is_empty() {
                auth_state.device_name = device_name;
            }
        }
    }

    fn handle_track(&mut self, item: Entity) {
        let Some(state) = self.playback_state.as_mut() else {
            self.pending_item = Some(item);
            return;
        };
        state.item = item;
        if let Some(snapshot) = self.rebuild_snapshot(false) {
            self.publish_mpris();
            if self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(Box::new(PlayerEvent::Player(
                    snapshot,
                ))));
            }
        }
    }

    fn handle_playback_changed(&mut self, status: String) {
        let Some(state) = self.playback_state.as_mut() else {
            self.pending_status = Some(status);
            return;
        };
        state.status = status;
        if let Some(snapshot) = self.rebuild_snapshot(false) {
            self.publish_mpris();
            if self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(Box::new(PlayerEvent::Player(
                    snapshot,
                ))));
            }
        }
    }

    fn handle_volume_changed(&mut self, volume: f64) {
        if let Some(state) = self.playback_state.as_mut() {
            state.volume = Some(volume);
        }
    }

    fn handle_ws_event(&mut self, event: WsEvent) {
        match event {
            WsEvent::Auth(auth_state) => self.handle_auth_event(auth_state),
            WsEvent::Playback { state, .. } => self.handle_playback(state),
            WsEvent::PositionSync(anchor) => self.handle_position_sync(anchor),
            WsEvent::Options(options) => self.handle_options(options),
            WsEvent::Context(context) => self.handle_context(context),
            WsEvent::Device {
                is_active,
                device_name,
            } => self.handle_device(is_active, device_name),
            WsEvent::Track(item) => self.handle_track(item),
            WsEvent::PlaybackChanged { status } => self.handle_playback_changed(status),
            WsEvent::VolumeChanged(volume) => self.handle_volume_changed(volume),
            WsEvent::CommandResult(_) | WsEvent::Unknown(_) => {}
            WsEvent::Error(message) => {
                let (notice, auth_error) = super::protocol::ws_error_notice(&message);
                if auth_error {
                    self.clear_session_state();
                    self.withdraw_mpris();
                    if self.config.spotify.playback {
                        self.emit_unavailable(notice, false, !self.owner_conflict);
                    }
                } else {
                    self.emit_notice(notice);
                }
            }
        }
    }

    fn handle_transport(&mut self, command: TransportCommand) {
        if !self.config.spotify.playback {
            self.emit_notice("Spotify playback is unavailable".into());
            return;
        }
        let Some(state) = self.playback_state.as_ref() else {
            self.emit_notice(PAIRING_NOTICE.into());
            return;
        };
        if !self.ws_active || self.child.is_none() {
            self.emit_notice(
                "Spotify playback is unavailable; pair Pixamp's Spotify device".into(),
            );
            return;
        }
        let caps = state.available_actions.caps();
        let is_active = state.is_active;
        let status = state.status();
        let length_us = state.item.duration_ms.map(|ms| ms.saturating_mul(1_000));
        match command {
            TransportCommand::Previous => {
                if !caps.can_previous {
                    self.emit_notice(
                        "Spotify playback cannot skip to the previous track now".into(),
                    );
                    return;
                }
                if !is_active {
                    self.send_ws(WsCommand::Activate);
                }
                self.send_ws(WsCommand::SkipPrev);
            }
            TransportCommand::Next => {
                if !caps.can_go_next {
                    self.emit_notice("Spotify playback cannot skip to the next track now".into());
                    return;
                }
                if !is_active {
                    self.send_ws(WsCommand::Activate);
                }
                self.send_ws(WsCommand::SkipNext);
            }
            TransportCommand::PlayPause => {
                if status == Status::Playing {
                    if !caps.can_pause {
                        self.emit_notice("Spotify playback cannot pause now".into());
                        return;
                    }
                    if !is_active {
                        self.send_ws(WsCommand::Activate);
                    }
                    self.send_ws(WsCommand::Pause);
                } else {
                    if !caps.can_play {
                        self.emit_notice("Spotify playback cannot play now".into());
                        return;
                    }
                    if !is_active {
                        self.send_ws(WsCommand::Activate);
                    }
                    self.send_ws(WsCommand::Play(None));
                }
            }
            TransportCommand::Play => {
                if !caps.can_play {
                    self.emit_notice("Spotify playback cannot play now".into());
                    return;
                }
                if !is_active {
                    self.send_ws(WsCommand::Activate);
                }
                self.send_ws(WsCommand::Play(None));
            }
            TransportCommand::Pause => {
                if !caps.can_pause {
                    self.emit_notice("Spotify playback cannot pause now".into());
                    return;
                }
                if !is_active {
                    self.send_ws(WsCommand::Activate);
                }
                self.send_ws(WsCommand::Pause);
            }
            TransportCommand::SeekTo(position_us) => {
                if !caps.can_seek {
                    self.emit_notice(
                        "Spotify playback cannot seek now; refresh the position".into(),
                    );
                    return;
                }
                let mut target_us = position_us.max(0);
                if let Some(length) = length_us.filter(|length| *length > 0) {
                    target_us = target_us.min(length);
                }
                if !is_active {
                    self.send_ws(WsCommand::Activate);
                }
                self.send_ws(WsCommand::Seek {
                    position_ms: target_us / 1_000,
                });
            }
            TransportCommand::SetShuffle(enabled) => {
                if !caps.can_shuffle {
                    self.emit_notice("Spotify playback cannot change shuffle now".into());
                    return;
                }
                if !is_active {
                    self.send_ws(WsCommand::Activate);
                }
                self.send_ws(WsCommand::SetShuffle { enabled });
            }
            TransportCommand::SetLoop(mode) => {
                if !caps.can_repeat {
                    self.emit_notice("Spotify playback cannot change repeat mode now".into());
                    return;
                }
                if !is_active {
                    self.send_ws(WsCommand::Activate);
                }
                for command in super::protocol::WsCommand::repeat_sequence(mode) {
                    self.send_ws(command);
                }
            }
        }
    }

    /// PASTE on the Soloist API Key Setup Screen.
    fn handle_paste(&mut self) {
        match clipboard_text(Path::new("wl-paste")) {
            Ok(text) if text.trim().is_empty() => {
                self.emit_notice("The clipboard holds no text to paste".into());
            }
            Ok(text) => self.emit(WorkerEvent::Pasted {
                text: text.trim().to_owned(),
            }),
            Err(error) => self.emit_notice(format!("Cannot paste: {error}")),
        }
    }

    fn soloist_key_step_failed(&self, notice: String) {
        self.emit(WorkerEvent::Setup {
            notice: Some(notice),
            clear_field: false,
        });
    }

    /// NEXT on the Soloist API Key step: pipe the key to Soloist, remember it,
    /// and start Pairing.
    fn handle_save_soloist_key(&mut self, key: String) {
        if !self.config.spotify.playback || self.owner_conflict {
            self.emit_notice("Spotify playback is owned by another instance or disabled".into());
            return;
        }
        let key = key.trim().to_owned();
        if key.is_empty() {
            self.soloist_key_step_failed("The Spotify Soloist API key is required".into());
            return;
        }
        let binary = match self.resolve_soloist_download() {
            Ok(binary) => binary,
            Err(error) => return self.soloist_key_step_failed(error),
        };
        let paths = SoloistPaths::from_config(&self.config);
        if let Err(error) = soloist::setup_api_key(&binary, &paths, &key) {
            return self.soloist_key_step_failed(error);
        }
        if let Err(error) = soloist::mark_soloist_key_set(&self.config) {
            return self.soloist_key_step_failed(error);
        }
        self.soloist_key_set = true;
        self.emit(WorkerEvent::SoloistKeySaved);
        self.handle_pair();
    }

    /// SKIP on the Soloist API Key step. Start supervision once so the Idle
    /// Screen explains playback is unavailable beside PAIR DEVICE and API KEY.
    fn handle_skip_soloist_key(&mut self) {
        if self.config.spotify.playback
            && !self.owner_conflict
            && self.child.is_none()
            && self.pair_state.is_none()
        {
            self.start_supervisor();
        }
    }

    fn handle_reset(&mut self) {
        if !self.config.spotify.playback || self.owner_conflict {
            self.emit_notice(
                "Cannot reset while playback is disabled or owned by another instance".into(),
            );
            return;
        }
        if let Some(mut pair) = self.pair_state.take() {
            let _ = pair.cancel_tx.send(());
            if let Some(join) = pair.join.take() {
                let _ = join.join();
            }
        }
        self.stop_supervised();
        self.clear_session_state();
        self.withdraw_mpris();
        match soloist::reset_storage(&self.config) {
            Ok(()) => self.soloist_key_set = false,
            Err(error) => self.emit_notice(format!("Reset cleanup failed: {error}")),
        }
        self.emit(WorkerEvent::Setup {
            notice: Some(RESET_NOTICE.into()),
            clear_field: true,
        });
    }

    fn handle_open_url(&mut self, url: String) {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            self.emit_notice("Refusing to open an invalid link".into());
            return;
        }
        match Command::new("xdg-open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) if status.success() => {}
            Ok(status) => self.emit_notice(format!("Could not open link (exit {status})")),
            Err(error) => self.emit_notice(format!("Could not open link: {error}")),
        }
    }

    fn handle_open_spotify(&mut self, installed: bool) {
        let uri = self
            .playback_state
            .as_ref()
            .and_then(|state| state.item.uri.clone());
        if installed {
            let mut command = Command::new("spotify");
            if let Some(uri) = &uri {
                command.arg(format!("--uri={uri}"));
            }
            match command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    let _ = thread::Builder::new()
                        .name("pixamp-spotify-launcher".into())
                        .spawn(move || {
                            let _ = child.wait();
                        });
                }
                Err(error) => self.emit_notice(format!("Could not open Spotify: {error}")),
            }
        } else {
            let url = spotify_web_url(uri.as_deref());
            match Command::new("xdg-open")
                .arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
            {
                Ok(status) if status.success() => {}
                Ok(status) => self.emit_notice(format!("Could not open Spotify (exit {status})")),
                Err(error) => self.emit_notice(format!("Could not open Spotify: {error}")),
            }
        }
    }

    fn handle_pair(&mut self) {
        if !self.config.spotify.playback {
            self.emit_notice("Spotify playback is disabled in [spotify] playback=false".into());
            return;
        }
        if self.pair_state.is_some() {
            self.emit_notice("Spotify device pairing is already running; cancel it first".into());
            return;
        }
        if self.owner_conflict {
            self.emit_unavailable(OWNER_CONFLICT_NOTICE.into(), false, false);
            return;
        }
        if self.acquire_owner().is_err() {
            let notice = if self.owner_conflict {
                OWNER_CONFLICT_NOTICE
            } else {
                OWNER_LOCK_NOTICE
            };
            self.emit(WorkerEvent::PairingFailed {
                notice: notice.into(),
                expired_build: false,
                pair_allowed: false,
            });
            return;
        }
        let binary = match self.resolve_soloist_download() {
            Ok(binary) => binary,
            Err(error) => {
                self.emit(WorkerEvent::PairingFailed {
                    notice: error,
                    expired_build: false,
                    pair_allowed: true,
                });
                return;
            }
        };
        self.stop_supervised();
        self.clear_session_state();
        self.withdraw_mpris();
        self.emit(WorkerEvent::Playback(Box::new(PlayerEvent::Vanished)));
        let paths = SoloistPaths::from_config(&self.config);
        let child = match soloist::spawn_pair(&binary, &paths) {
            Ok(child) => child,
            Err(error) => {
                let notice = format!("Spotify Soloist device pairing could not start: {error}");
                self.emit(WorkerEvent::PairingFailed {
                    notice,
                    expired_build: false,
                    pair_allowed: true,
                });
                return;
            }
        };
        let (cancel_tx, cancel_rx) = crossbeam_channel::unbounded::<()>();
        let event_tx = self.pair_event_tx.clone();
        let child_slot = Arc::new(Mutex::new(Some(child)));
        let watcher_child = Arc::clone(&child_slot);
        let join = thread::Builder::new()
            .name("pixamp-soloist-pair".into())
            .spawn(move || pair_watcher(watcher_child, cancel_rx, event_tx));
        match join {
            Ok(join) => {
                self.pair_state = Some(PairState {
                    cancel_tx,
                    join: Some(join),
                });
                self.emit(WorkerEvent::PairingStarted);
            }
            Err(error) => {
                if let Some(mut child) = child_slot
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .take()
                {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                let notice = format!("Spotify Soloist pairing watcher could not start: {error}");
                self.emit(WorkerEvent::PairingFailed {
                    notice,
                    expired_build: false,
                    pair_allowed: true,
                });
            }
        }
    }

    fn handle_cancel_pair(&mut self) {
        let Some(pair) = self.pair_state.as_ref() else {
            self.emit_notice("Spotify device pairing is not running".into());
            return;
        };
        let _ = pair.cancel_tx.send(());
    }

    fn finish_pair_state(&mut self) -> bool {
        let Some(mut pair) = self.pair_state.take() else {
            return false;
        };
        if let Some(join) = pair.join.take() {
            let _ = join.join();
        }
        true
    }

    fn handle_pair_event(&mut self, event: PairEvent) {
        match event {
            PairEvent::Cancelled => {
                if !self.finish_pair_state() {
                    return;
                }
                self.withdraw_mpris();
                self.emit(WorkerEvent::PairingCancelled {
                    notice: PAIRING_CANCELLED_NOTICE.into(),
                    pair_allowed: !self.owner_conflict,
                });
            }
            PairEvent::Failed(message) => {
                if !self.finish_pair_state() {
                    return;
                }
                self.emit(WorkerEvent::PairingFailed {
                    notice: format!("Spotify Soloist device pairing failed: {message}"),
                    expired_build: false,
                    pair_allowed: !self.owner_conflict,
                });
            }
            PairEvent::Exited(status) => {
                if !self.finish_pair_state() {
                    return;
                }
                match status.code() {
                    Some(0) => self.restart_after_pair(),
                    Some(code)
                        if code == 10
                            && self.soloist_downloaded
                            && self.config.spotify.auto_download =>
                    {
                        let notice = match self.refresh_expired_downloaded_soloist() {
                            Ok(()) => format!(
                                "Spotify Soloist build expired; downloaded a current build, pair Pixamp again. Downloads: {}",
                                soloist::DOWNLOADS_URL
                            ),
                            Err(error) => format!(
                                "{}; automatic refresh failed ({error}); download Soloist from {}",
                                soloist::pair_exit_notice(&status),
                                soloist::DOWNLOADS_URL
                            ),
                        };
                        self.emit(WorkerEvent::PairingFailed {
                            notice,
                            expired_build: true,
                            pair_allowed: !self.owner_conflict,
                        });
                    }
                    Some(code) => {
                        let notice = soloist::pair_exit_notice(&status);
                        self.emit(WorkerEvent::PairingFailed {
                            notice,
                            expired_build: code == 10,
                            pair_allowed: !self.owner_conflict,
                        });
                    }
                    None => {
                        self.emit(WorkerEvent::PairingFailed {
                            notice: soloist::pair_exit_notice(&status),
                            expired_build: false,
                            pair_allowed: !self.owner_conflict,
                        });
                    }
                }
            }
        }
    }

    fn restart_after_pair(&mut self) {
        let binary = match self.resolve_soloist_download() {
            Ok(binary) => binary,
            Err(error) => {
                self.emit(WorkerEvent::PairingFailed {
                    notice: error,
                    expired_build: false,
                    pair_allowed: true,
                });
                return;
            }
        };
        let paths = SoloistPaths::from_config(&self.config);
        let mut child = match soloist::spawn_daemon(&binary, &paths) {
            Ok(child) => child,
            Err(error) => {
                self.emit(WorkerEvent::PairingFailed {
                    notice: error,
                    expired_build: false,
                    pair_allowed: true,
                });
                return;
            }
        };
        match soloist::wait_for_ws_url(&paths, &mut child) {
            Ok(url) => {
                self.child = Some(child);
                self.ws_retries = 0;
                self.launch_ws(url);
                self.emit(WorkerEvent::PairingSucceeded);
            }
            Err(ChildWait::Exited(status)) => {
                let _ = child.wait();
                let (notice, expired) = soloist::daemon_exit_notice(&status);
                self.clear_session_state();
                self.emit(WorkerEvent::PairingFailed {
                    notice,
                    expired_build: expired,
                    pair_allowed: true,
                });
            }
            Err(ChildWait::MissingWs) => {
                let _ = child.kill();
                let _ = child.wait();
                self.clear_session_state();
                self.emit(WorkerEvent::PairingFailed {
                    notice: soloist::ws_bind_notice(),
                    expired_build: false,
                    pair_allowed: true,
                });
            }
            Err(ChildWait::Error(error)) => {
                let _ = child.kill();
                let _ = child.wait();
                self.clear_session_state();
                self.emit(WorkerEvent::PairingFailed {
                    notice: error,
                    expired_build: false,
                    pair_allowed: true,
                });
            }
        }
    }

    fn dispatch_ui(&mut self, command: UiCommand) {
        match command {
            UiCommand::Paste => self.handle_paste(),
            UiCommand::SaveSoloistKey { key } => self.handle_save_soloist_key(key),
            UiCommand::SkipSoloistKey => self.handle_skip_soloist_key(),
            UiCommand::Reset => self.handle_reset(),
            UiCommand::Pair => self.handle_pair(),
            UiCommand::CancelPair => self.handle_cancel_pair(),
            UiCommand::OpenUrl(url) => self.handle_open_url(url),
            UiCommand::OpenSpotify { installed } => self.handle_open_spotify(installed),
        }
    }

    fn run(&mut self) {
        #[allow(clippy::large_enum_variant)]
        enum SelectMsg {
            Stop,
            Ui(UiCommand),
            Transport(TransportCommand),
            Ws(WsInbound),
            Pair(PairEvent),
            Retry,
            Skip,
        }
        loop {
            let msg = crossbeam_channel::select! {
                recv(self.stop_rx.clone()) -> result => match result {
                    Ok(()) | Err(_) => SelectMsg::Stop,
                },
                recv(self.ui_rx.clone()) -> result => match result {
                    Ok(command) => SelectMsg::Ui(command),
                    Err(_) => SelectMsg::Stop,
                },
                recv(self.commands_rx.clone()) -> result => match result {
                    Ok(command) => SelectMsg::Transport(command),
                    Err(_) => SelectMsg::Skip,
                },
                recv(self.ws_inbound_rx.clone()) -> result => match result {
                    Ok(inbound) => SelectMsg::Ws(inbound),
                    Err(_) => SelectMsg::Skip,
                },
                recv(self.pair_event_rx.clone()) -> result => match result {
                    Ok(event) => SelectMsg::Pair(event),
                    Err(_) => SelectMsg::Skip,
                },
                recv(self.retry_rx.clone()) -> result => match result {
                    Ok(RetrySignal::WsRetry) => SelectMsg::Retry,
                    Err(_) => SelectMsg::Skip,
                },
            };
            match msg {
                SelectMsg::Stop => break,
                SelectMsg::Ui(command) => self.dispatch_ui(command),
                SelectMsg::Transport(command) => self.handle_transport(command),
                SelectMsg::Ws(inbound) => match inbound {
                    WsInbound::Event(event) => self.handle_ws_event(event),
                    WsInbound::Malformed(message) => self.emit_notice(message),
                    WsInbound::Closed(reason) => self.handle_ws_closed(reason),
                },
                SelectMsg::Pair(event) => self.handle_pair_event(event),
                SelectMsg::Retry => self.handle_ws_retry(),
                SelectMsg::Skip => {}
            }
        }
    }

    fn cleanup(&mut self) {
        if let Some(mut pair) = self.pair_state.take() {
            let _ = pair.cancel_tx.send(());
            if let Some(join) = pair.join.take() {
                let _ = join.join();
            }
        }
        self.stop_supervised();
        self.withdraw_mpris();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn pair_watcher(
    child_slot: Arc<Mutex<Option<Child>>>,
    cancel_rx: Receiver<()>,
    event_tx: Sender<PairEvent>,
) {
    loop {
        match cancel_rx.try_recv() {
            Ok(()) | Err(crossbeam_channel::TryRecvError::Disconnected) => {
                let child = child_slot
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .take();
                if let Some(mut child) = child {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                let _ = event_tx.send(PairEvent::Cancelled);
                return;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {}
        }
        let exited = {
            let mut slot = child_slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(child) = slot.as_mut() else {
                return;
            };
            match child.try_wait() {
                Ok(status) => status,
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    slot.take();
                    let _ = event_tx.send(PairEvent::Failed(format!(
                        "polling Spotify Soloist pairing process: {error}"
                    )));
                    return;
                }
            }
        };
        if let Some(status) = exited {
            let mut slot = child_slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(mut child) = slot.take() {
                let _ = child.wait();
            }
            let _ = event_tx.send(PairEvent::Exited(status));
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn spotify_web_url(uri: Option<&str>) -> String {
    let Some(uri) = uri else {
        return STREAM_SPOTIFY_URL.to_owned();
    };
    let Some((kind, id)) = uri
        .strip_prefix("spotify:")
        .and_then(|rest| rest.split_once(':'))
    else {
        return STREAM_SPOTIFY_URL.to_owned();
    };
    let path = match kind {
        "track" | "album" | "artist" | "playlist" | "episode" | "show" => kind,
        _ => return STREAM_SPOTIFY_URL.to_owned(),
    };
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return STREAM_SPOTIFY_URL.to_owned();
    }
    format!("https://open.spotify.com/{path}/{id}")
}

fn path_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .ok()
        .is_some_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// True when a Spotify desktop executable is on PATH, selecting OPEN SPOTIFY.
pub fn spotify_installed_in(path_env: Option<&std::ffi::OsStr>) -> bool {
    let Some(path_env) = path_env else {
        return false;
    };
    std::env::split_paths(path_env).any(|dir| path_executable(&dir.join("spotify")))
}

pub fn spotify_installed() -> bool {
    spotify_installed_in(std::env::var_os("PATH").as_deref())
}

/// The clipboard's text through `paste` (`wl-paste`): the first `text/*` type
/// it offers, at most `CLIPBOARD_LIMIT` bytes.
fn clipboard_text(paste: &Path) -> Result<String, String> {
    let types = clipboard_output(paste, ["--list"])?;
    let offered = String::from_utf8_lossy(&types);
    let mime = offered
        .lines()
        .map(str::trim)
        .find(|kind| kind.starts_with("text/"))
        .ok_or_else(|| "the clipboard holds no text".to_owned())?
        .to_owned();
    let bytes = clipboard_output(paste, ["--no-newline", "--type", &mime])?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn clipboard_output<const N: usize>(paste: &Path, args: [&str; N]) -> Result<Vec<u8>, String> {
    let mut child = Command::new(paste)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("starting {}: {error}", paste.display()))?;
    let mut bytes = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        stdout
            .take(CLIPBOARD_LIMIT)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("reading {}: {error}", paste.display()))?;
    }
    let truncated = bytes.len() as u64 >= CLIPBOARD_LIMIT;
    let _ = child.kill();
    match child.wait() {
        Ok(status) if status.success() || truncated => Ok(bytes),
        Ok(status) => Err(format!("{} exited with {status}", paste.display())),
        Err(error) => Err(format!("waiting for {}: {error}", paste.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn spotify_installed_scans_path_for_executable() {
        let dir = temp_dir("installed");
        let exe = dir.join("spotify");
        std::fs::write(&exe, b"#!/bin/sh\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = OsString::from(dir.display().to_string());
        assert!(spotify_installed_in(Some(&env)));
        assert!(!spotify_installed_in(Some(std::ffi::OsStr::new(
            "/nonexistent"
        ))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn owner_conflict_emits_persistent_notice_and_no_connect_session() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("owner-conflict");
        let state = root.join("state");
        let cache = root.join("cache");
        let (old_state, old_cache) = set_temp_env(&state, &cache);
        let owner_lock = match OwnerLock::acquire(&crate::config::owner_lock_path()).unwrap() {
            OwnerLockOutcome::Acquired(lock) => lock,
            OwnerLockOutcome::Conflict => panic!("test owner lock unexpectedly conflicted"),
        };
        let marker = root.join("soloist-started");
        let script = fake_soloist_script(&root, &format!("touch '{}'; exit 0", marker.display()));
        let mut config = Config::default();
        config.spotify.soloist_bin = Some(script.display().to_string());
        soloist::mark_soloist_key_set(&config).unwrap();
        let (ui_tx, events_rx, handle) = spawn_worker(config);
        let event = recv_event(&events_rx, |event| {
            matches!(event, WorkerEvent::PlaybackUnavailable { .. })
        });
        let WorkerEvent::PlaybackUnavailable {
            notice,
            expired_build,
            pair_allowed,
        } = event
        else {
            unreachable!()
        };
        assert_eq!(notice, OWNER_CONFLICT_NOTICE);
        assert!(!expired_build);
        assert!(!pair_allowed);
        assert!(
            !marker.exists(),
            "conflicting owner must not start a Soloist child"
        );
        ui_tx.send(UiCommand::Reset).unwrap();
        recv_event(&events_rx, |event| matches!(event, WorkerEvent::Notice(_)));
        assert!(
            crate::config::soloist_key_path().exists(),
            "conflicting owner must not wipe the Playback Owner's key marker"
        );
        drop(ui_tx);
        drop(handle);
        drop(owner_lock);
        restore_env(old_state, old_cache);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn soloist_key_step_pipes_the_key_starts_pairing_and_reset_forgets_it() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("setup-soloist-key");
        let (old_state, old_cache) = set_temp_env(&root.join("state"), &root.join("cache"));
        let received = root.join("key-received");
        let script = fake_soloist_script(
            &root,
            &format!(
                "case \"$1\" in setup-api-key) IFS= read -r key; printf '%s\\n' \"$key\" > '{}';;\n--pair) sleep 30;;\n*) exit 1;;\nesac",
                received.display()
            ),
        );
        let mut config = Config::default();
        config.spotify.soloist_bin = Some(script.display().to_string());
        let (ui_tx, events_rx, handle) = spawn_worker(config);
        recv_event(&events_rx, |event| {
            matches!(
                event,
                WorkerEvent::Setup {
                    notice: None,
                    clear_field: true
                }
            )
        });
        assert!(!crate::config::soloist_key_path().exists());
        ui_tx
            .send(UiCommand::SaveSoloistKey {
                key: " soloist-key-123 ".into(),
            })
            .unwrap();
        recv_event(&events_rx, |event| {
            matches!(event, WorkerEvent::SoloistKeySaved)
        });
        assert_eq!(
            std::fs::read_to_string(&received).unwrap(),
            "soloist-key-123\n"
        );
        assert!(crate::config::soloist_key_path().exists());
        recv_event(&events_rx, |event| {
            matches!(event, WorkerEvent::PairingStarted)
        });
        ui_tx.send(UiCommand::Reset).unwrap();
        let event = recv_event(&events_rx, |event| {
            matches!(event, WorkerEvent::Setup { .. })
        });
        assert!(matches!(
            event,
            WorkerEvent::Setup {
                notice: Some(_),
                clear_field: true
            }
        ));
        assert!(!crate::config::soloist_key_path().exists());
        assert!(!crate::config::soloist_data_dir().exists());
        drop(ui_tx);
        drop(handle);
        restore_env(old_state, old_cache);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expired_daemon_exit_and_reset_cleanup() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("expired");
        let state = root.join("state");
        let cache = root.join("cache");
        let (old_state, old_cache) = set_temp_env(&state, &cache);
        std::fs::create_dir_all(crate::config::soloist_data_dir()).unwrap();
        std::fs::create_dir_all(crate::config::soloist_cache_dir()).unwrap();
        let art_dir = crate::config::cache_home().join("pixamp").join("art");
        std::fs::create_dir_all(&art_dir).unwrap();
        std::fs::write(art_dir.join("old.img"), b"x").unwrap();
        let script = fake_soloist_script(&root, "exit 10");
        let mut config = Config::default();
        config.spotify.soloist_bin = Some(script.display().to_string());
        soloist::mark_soloist_key_set(&config).unwrap();
        let (ui_tx, events_rx, handle) = spawn_worker(config);
        let event = recv_event(&events_rx, |event| {
            matches!(event, WorkerEvent::PlaybackUnavailable { .. })
        });
        let WorkerEvent::PlaybackUnavailable {
            notice,
            expired_build,
            pair_allowed,
        } = event
        else {
            unreachable!()
        };
        assert!(expired_build);
        assert!(notice.contains(soloist::DOWNLOADS_URL));
        assert!(pair_allowed);

        ui_tx.send(UiCommand::Reset).unwrap();
        let event = recv_event(&events_rx, |event| {
            matches!(event, WorkerEvent::Setup { .. })
        });
        assert!(matches!(
            event,
            WorkerEvent::Setup {
                notice: Some(_),
                clear_field: true
            }
        ));
        assert!(!crate::config::soloist_key_path().exists());
        assert!(!crate::config::soloist_data_dir().exists());
        assert!(!crate::config::soloist_cache_dir().exists());
        assert!(!art_dir.exists());
        drop(handle);
        restore_env(old_state, old_cache);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn exit_1_emits_pairing_unavailable_notice() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("exit1");
        let state = root.join("state");
        let cache = root.join("cache");
        let (old_state, old_cache) = set_temp_env(&state, &cache);
        let script = fake_soloist_script(&root, "exit 1");
        let mut config = Config::default();
        config.spotify.soloist_bin = Some(script.display().to_string());
        soloist::mark_soloist_key_set(&config).unwrap();
        let (ui_tx, events_rx, handle) = spawn_worker(config);
        let event = recv_event(&events_rx, |event| {
            matches!(event, WorkerEvent::PlaybackUnavailable { .. })
        });
        let WorkerEvent::PlaybackUnavailable {
            notice,
            expired_build,
            pair_allowed,
        } = event
        else {
            unreachable!()
        };
        assert!(!expired_build);
        assert!(notice.to_lowercase().contains("pair"));
        assert!(pair_allowed);
        drop(ui_tx);
        drop(handle);
        restore_env(old_state, old_cache);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clipboard_text_takes_the_first_text_type() {
        let root = temp_dir("clipboard");
        let paste = fake_soloist_script(
            &root,
            "case \"$1\" in --list) printf 'image/png\\ntext/plain;charset=utf-8\\n';; *) printf '  pasted value\\n\\n';; esac",
        );
        assert_eq!(clipboard_text(&paste), Ok("  pasted value\n\n".to_owned()));
        let image_root = temp_dir("clipboard-image");
        let image_only = fake_soloist_script(&image_root, "printf 'image/png\\n'");
        assert!(clipboard_text(&image_only).unwrap_err().contains("no text"));
        assert!(
            clipboard_text(Path::new("/nonexistent/wl-paste"))
                .unwrap_err()
                .contains("starting")
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&image_root);
    }

    fn recv_event(
        events_rx: &Receiver<WorkerEvent>,
        wanted: impl Fn(&WorkerEvent) -> bool,
    ) -> WorkerEvent {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match events_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(event) if wanted(&event) => return event,
                Ok(_) => {}
                Err(_) => {}
            }
        }
        panic!("expected worker event did not arrive");
    }

    fn spawn_worker(config: Config) -> (Sender<UiCommand>, Receiver<WorkerEvent>, SpotifyHandle) {
        let (commands_tx, commands_rx) = crossbeam_channel::unbounded();
        let (ui_tx, ui_rx) = crossbeam_channel::unbounded();
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let handle =
            spawn(config, commands_tx, commands_rx, ui_rx, events_tx).expect("worker thread");
        (ui_tx, events_rx, handle)
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pixamp-service-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock after epoch")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_soloist_script(dir: &Path, body: &str) -> std::path::PathBuf {
        let script = dir.join("soloist");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    fn set_temp_env(state: &Path, cache: &Path) -> (Option<OsString>, Option<OsString>) {
        let old_state = std::env::var_os("XDG_STATE_HOME");
        let old_cache = std::env::var_os("XDG_CACHE_HOME");
        // SAFETY: test-only environment mutation guarded by ENV_LOCK.
        unsafe {
            std::env::set_var("XDG_STATE_HOME", state);
            std::env::set_var("XDG_CACHE_HOME", cache);
        }
        (old_state, old_cache)
    }

    fn restore_env(old_state: Option<OsString>, old_cache: Option<OsString>) {
        // SAFETY: restored under ENV_LOCK.
        unsafe {
            match old_state {
                Some(value) => std::env::set_var("XDG_STATE_HOME", value),
                None => std::env::remove_var("XDG_STATE_HOME"),
            }
            match old_cache {
                Some(value) => std::env::set_var("XDG_CACHE_HOME", value),
                None => std::env::remove_var("XDG_CACHE_HOME"),
            }
        }
    }
}
