//! The dedicated blocking `pixamp-spotify` worker: Account sign-in/logout,
//! Soloist supervision and pairing, Web API Browse/Library/mutations, and the
//! shared playback controller. UI threads and MPRIS exchange messages with it
//! through channels; no tokio runtime is used.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};

use super::auth::{self, AccountStatus};
use super::protocol::{
    AuthState, Entity, PlaybackOptions, PlaybackState, QueueChanged, QueueEntry, WsCommand, WsEvent,
};
use super::soloist::{
    self, ChildWait, OwnerLock, OwnerLockOutcome, SoloistPaths, WS_RECONNECT_ATTEMPTS, WsInbound,
    WsThread,
};
use super::web::{ApiError, MusicKind, PlaylistDetail, SearchTags, WebClient, WebItem, WebPage};
use crate::config::Config;
use crate::model::SetupStep;
use crate::mpris::{Command as TransportCommand, Event as PlayerEvent, Snapshot, Status, Track};

pub const PAIRING_NOTICE: &str =
    "Spotify playback is unpaired; select Pixamp in Spotify and pair Pixamp's Spotify device";
pub const OWNER_CONFLICT_NOTICE: &str = "Another Pixamp instance is the Playback Owner; this instance will not open a second Spotify Connect session";
pub const STREAM_SPOTIFY_URL: &str = "https://open.spotify.com/";
/// Where the Spotify App step sends the person to create their Spotify app.
pub const CREATE_APP_URL: &str = "https://developer.spotify.com/dashboard/create";
/// Most clipboard bytes PASTE reads.
const CLIPBOARD_LIMIT: u64 = 64 * 1024;
pub const QUEUE_UNAVAILABLE_NOTICE: &str =
    "Spotify Connect queue is unavailable until playback is paired";
pub const PAIRING_CANCELLED_NOTICE: &str =
    "Spotify device pairing cancelled; pair Pixamp when ready";
pub const PAIRING_FAILED_NOTICE: &str =
    "Spotify Soloist device pairing failed; select Pixamp again";

/// Commands sent from touch UI screens into the pixamp-spotify worker.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCommand {
    SignIn,
    /// Leave the Sign In Screen while Spotify is awaited: give the attempt up.
    CancelSignIn,
    /// Store the Client ID the person entered, then move on to Sign In.
    SaveClientId {
        client_id: String,
    },
    /// Put the clipboard's text in a Setup Step's field.
    Paste {
        step: SetupStep,
    },
    /// Put `text` on the clipboard.
    CopyText(String),
    /// Save the Soloist API key the person entered, then start Pairing.
    SaveSoloistKey {
        key: String,
    },
    /// Leave the Soloist API Key step without a key.
    SkipSoloistKey,
    Logout,
    Pair,
    CancelPair,
    OpenUrl(String),
    OpenSpotify {
        installed: bool,
    },
    SearchPage {
        kind: MusicKind,
        query: String,
        tags: SearchTags,
        limit: u32,
        offset: u32,
    },
    LibraryPage {
        kind: MusicKind,
        page: usize,
        limit: u32,
    },
    QueuePage {
        page: usize,
        limit: u32,
    },
    AlbumTracks {
        album_id: String,
        page: usize,
        limit: u32,
    },
    ArtistAlbums {
        artist_id: String,
        page: usize,
        limit: u32,
    },
    PlaylistDetail {
        playlist_id: String,
        page: usize,
        limit: u32,
    },
    OwnPlaylistsPicker {
        page: usize,
        limit: u32,
    },
    SaveLibrary {
        uris: Vec<String>,
    },
    RemoveLibrary {
        uris: Vec<String>,
    },
    PlayUri {
        uri: String,
    },
    AddToQueue {
        uri: String,
    },
    CreatePlaylist {
        name: String,
        description: Option<String>,
        public: bool,
        collaborative: bool,
    },
    EditPlaylist {
        playlist_id: String,
        name: String,
        description: Option<String>,
        public: Option<bool>,
        collaborative: Option<bool>,
    },
    PlaylistAddItem {
        playlist_id: String,
        uri: String,
    },
    PlaylistRemoveItem {
        playlist_id: String,
        uri: String,
        snapshot_id: Option<String>,
    },
    PlaylistMoveItem {
        playlist_id: String,
        index: usize,
        total_items: usize,
        up: bool,
        snapshot_id: Option<String>,
    },
    PlaylistClearItems {
        playlist_id: String,
    },
}

/// Account/screen outcome delivered to the Canvas model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountUi {
    /// Signed-in Account; `playback_enabled` is `[spotify] playback`.
    SignedIn { playback_enabled: bool },
    /// Signed out with a Client ID known: the Sign In Screen, with the Client
    /// ID it signs in with and whether the Canvas may change it.
    SignIn {
        notice: Option<String>,
        client_id: String,
        client_id_editable: bool,
    },
    /// A Setup Screen. Spotify App and Client ID come while signed out; the
    /// Soloist API Key once signed in, before any Soloist process runs.
    Setup {
        step: SetupStep,
        notice: Option<String>,
    },
}

/// Browse/Library/queue pages delivered to the Canvas model.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum BrowsePayload {
    Search {
        kind: MusicKind,
        query: String,
        tags: SearchTags,
        limit: u32,
        offset: u32,
        page: WebPage,
    },
    Library {
        kind: MusicKind,
        page_number: usize,
        limit: u32,
        page: WebPage,
    },
    Queue {
        page_number: usize,
        limit: u32,
        items: Vec<WebItem>,
        has_next: bool,
    },
    AlbumTracks {
        album_id: String,
        page_number: usize,
        limit: u32,
        page: WebPage,
    },
    ArtistAlbums {
        artist_id: String,
        page_number: usize,
        limit: u32,
        page: WebPage,
    },
    Playlist {
        playlist_id: String,
        page_number: usize,
        limit: u32,
        detail: PlaylistDetail,
    },
    OwnPlaylists {
        page_number: usize,
        limit: u32,
        page: WebPage,
    },
}

/// Events delivered by the worker to the Canvas model through the app hub.
#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Account(AccountUi),
    /// The clipboard's text for a Setup Step's field.
    Pasted {
        step: SetupStep,
        text: String,
    },
    /// Persistent Canvas Notice on the current screen.
    Notice(String),
    /// Playback controller snapshot/position/vanished state for the Canvas/Music.
    Playback(PlayerEvent),
    /// Account signed-in playback unavailable (unpaired, exit, WS bind/retry,
    /// owner conflict). Browse/Library/Search remain usable.
    PlaybackUnavailable {
        notice: String,
        expired_build: bool,
        pair_allowed: bool,
    },
    Browse(BrowsePayload),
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
    PlaylistCreated(WebItem),
    PlaylistEdited {
        playlist_id: String,
        snapshot_id: Option<String>,
    },
    PlaylistItemAdded {
        playlist_id: String,
        uri: String,
    },
    PlaylistItemRemoved {
        playlist_id: String,
        uri: String,
    },
    PlaylistItemMoved {
        playlist_id: String,
    },
    PlaylistCleared {
        playlist_id: String,
    },
    ItemSaved {
        uri: String,
        saved: bool,
    },
    /// Soloist queue_changed broadcast (capped at 10 previous/upcoming entries).
    QueueBroadcast {
        upcoming: Vec<WebItem>,
        previous: Vec<WebItem>,
    },
}

/// Handle to the pixamp-spotify worker thread.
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

/// Start the dedicated blocking pixamp-spotify worker.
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

/// A browser sign-in attempt still awaited; raising `cancel` ends its wait.
struct SignInAttempt {
    id: u64,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Debug)]
struct QueueRequest {
    page: usize,
    limit: usize,
}

#[derive(Clone, Debug)]
enum LastView {
    Search {
        kind: MusicKind,
        query: String,
        tags: SearchTags,
        limit: u32,
        offset: u32,
    },
    Library {
        kind: MusicKind,
        page: usize,
        limit: u32,
    },
    Queue {
        page: usize,
        limit: usize,
    },
    AlbumTracks {
        album_id: String,
        page: usize,
        limit: u32,
    },
    ArtistAlbums {
        artist_id: String,
        page: usize,
        limit: u32,
    },
    PlaylistDetail {
        playlist_id: String,
        page: usize,
        limit: u32,
    },
    OwnPlaylists {
        page: usize,
        limit: u32,
    },
}

struct Worker {
    config: Config,
    web: WebClient,
    account_signed_in: bool,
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
    auth_result_tx: Sender<(u64, Result<auth::AccountToken, String>)>,
    auth_result_rx: Receiver<(u64, Result<auth::AccountToken, String>)>,
    /// The Client ID Pixamp signs in with: config's, else the Canvas's.
    client_id: String,
    /// The sign-in attempt awaited from the browser, if any.
    sign_in: Option<SignInAttempt>,
    next_sign_in_id: u64,
    /// Whether a Soloist API key is stored in Soloist's data.
    soloist_key_set: bool,
    /// A sign-in just succeeded with a key stored: start Pairing as soon as
    /// Soloist turns out unpaired, instead of offering PAIR.
    pair_after_sign_in: bool,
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
    queue_upcoming: Vec<QueueEntry>,
    pending_queue_queries: VecDeque<QueueRequest>,
    last_view: Option<LastView>,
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
        let client_id = config.client_id().unwrap_or_default();
        let soloist_key_set = config.soloist_key_path().is_file();
        let account_path = config.account_path();
        let account_status = auth::account_status(
            &account_path,
            (!client_id.is_empty()).then_some(client_id.as_str()),
            auth::now_unix(),
        );
        let token = match &account_status {
            AccountStatus::SignedIn(token) => Some(token.clone()),
            AccountStatus::Absent | AccountStatus::Invalid(_) => None,
        };
        let web = WebClient::new(account_path, client_id.clone(), token);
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
        let (auth_result_tx, auth_result_rx) = crossbeam_channel::unbounded();
        let mut worker = Self {
            account_signed_in: matches!(account_status, AccountStatus::SignedIn(_)),
            config,
            web,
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
            auth_result_tx,
            auth_result_rx,
            client_id,
            sign_in: None,
            next_sign_in_id: 0,
            soloist_key_set,
            pair_after_sign_in: false,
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
            queue_upcoming: Vec::new(),
            pending_queue_queries: VecDeque::new(),
            last_view: None,
        };
        // Persistent per-host owner-only Spotify Device identity shared by Pixamp instances.
        let device_path = worker.config.device_id_path();
        if let Err(error) =
            soloist::ensure_device_identity(&device_path, &mut |len| auth::random_bytes(len))
        {
            worker.emit_notice(error);
        }
        match account_status {
            AccountStatus::SignedIn(_) => {
                worker.emit(WorkerEvent::Account(AccountUi::SignedIn {
                    playback_enabled: worker.config.spotify.playback,
                }));
                if worker.config.spotify.playback {
                    worker.start_supervisor();
                }
            }
            AccountStatus::Absent => {
                worker.emit(WorkerEvent::Account(worker.signed_out_ui(None)));
            }
            AccountStatus::Invalid(message) => {
                // Without a Client ID there is nothing to sign in with yet.
                let notice = (!worker.client_id.is_empty()).then_some(message);
                worker.emit(WorkerEvent::Account(worker.signed_out_ui(notice)));
            }
        }
        worker
    }

    /// Signed out: Setup starts at the Spotify App step until a Client ID is
    /// known, then shows the Sign In Screen carrying `notice`.
    fn signed_out_ui(&self, notice: Option<String>) -> AccountUi {
        if self.client_id.is_empty() {
            AccountUi::Setup {
                step: SetupStep::SpotifyApp,
                notice: None,
            }
        } else {
            AccountUi::SignIn {
                notice,
                client_id: self.client_id.clone(),
                client_id_editable: !self.config.client_id_pinned(),
            }
        }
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
        if !self.account_signed_in || !self.config.spotify.playback || !self.session_paired() {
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
        self.pair_after_sign_in = false;
        self.withdraw_mpris();
        self.emit(WorkerEvent::Playback(PlayerEvent::Vanished));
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
        self.queue_upcoming.clear();
        self.pending_queue_queries.clear();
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
        if !self.account_signed_in || !self.config.spotify.playback {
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
        if self.account_signed_in && self.config.spotify.playback && self.child.is_none() {
            if self.acquire_owner().is_err() {
                if self.owner_conflict {
                    self.emit_unavailable(OWNER_CONFLICT_NOTICE.into(), false, false);
                } else {
                    self.emit_unavailable(
                        "Spotify playback could not acquire the Playback Owner lock".into(),
                        false,
                        true,
                    );
                }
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
        // The fresh WS thread reads GetAuthState; Auth handler requests GetState.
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
            if self.account_signed_in && self.config.spotify.playback {
                let snapshot = self
                    .snapshot_cache
                    .clone()
                    .unwrap_or_else(|| self.idle_snapshot(Instant::now()));
                self.publish_mpris();
                self.emit(WorkerEvent::Playback(PlayerEvent::Player(snapshot)));
            }
            self.send_ws(WsCommand::GetState);
        } else {
            self.playback_state = None;
            self.snapshot_cache = None;
            self.pending_options = None;
            self.pending_item = None;
            self.pending_context = None;
            self.pending_status = None;
            self.queue_upcoming.clear();
            self.pending_queue_queries.clear();
            self.withdraw_mpris();
            self.unpaired();
        }
    }

    /// Soloist has no Spotify Connect session. Right after a sign-in with a
    /// key stored, Setup starts Pairing by itself; otherwise the Idle Screen
    /// offers PAIR.
    fn unpaired(&mut self) {
        if !self.account_signed_in || !self.config.spotify.playback {
            return;
        }
        self.clear_session_state();
        if self.pair_after_sign_in && !self.owner_conflict {
            self.pair_after_sign_in = false;
            self.handle_pair();
        } else {
            self.emit_unavailable(PAIRING_NOTICE.into(), false, !self.owner_conflict);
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
            if self.account_signed_in && self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(PlayerEvent::Player(snapshot)));
            }
        }
    }

    fn handle_position_sync(&mut self, anchor: super::protocol::PositionAnchor) {
        let Some(state) = self.playback_state.as_mut() else {
            return;
        };
        state.position = anchor;
        let snapshot = self.rebuild_snapshot(true);
        if let Some(snapshot) = snapshot {
            self.publish_mpris();
            if self.account_signed_in && self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(PlayerEvent::Position(
                    snapshot.position_us,
                    snapshot.position_at,
                )));
            }
        }
    }

    fn handle_options(&mut self, options: PlaybackOptions) {
        let Some(state) = self.playback_state.as_mut() else {
            self.pending_options = Some(options);
            return;
        };
        state.options = Some(options);
        let snapshot = self.rebuild_snapshot(false);
        if let Some(snapshot) = snapshot {
            self.publish_mpris();
            if self.account_signed_in && self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(PlayerEvent::Player(snapshot)));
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
        let snapshot = self.rebuild_snapshot(false);
        if let Some(snapshot) = snapshot {
            self.publish_mpris();
            if self.account_signed_in && self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(PlayerEvent::Player(snapshot)));
            }
        }
    }

    fn handle_playback_changed(&mut self, status: String) {
        let Some(state) = self.playback_state.as_mut() else {
            self.pending_status = Some(status);
            return;
        };
        state.status = status;
        let snapshot = self.rebuild_snapshot(false);
        if let Some(snapshot) = snapshot {
            self.publish_mpris();
            if self.account_signed_in && self.config.spotify.playback {
                self.emit(WorkerEvent::Playback(PlayerEvent::Player(snapshot)));
            }
        }
    }

    fn handle_volume_changed(&mut self, volume: f64) {
        if let Some(state) = self.playback_state.as_mut() {
            state.volume = Some(volume);
        }
    }

    fn handle_queue(&mut self, queue: QueueChanged) {
        if let Some(request) = self.pending_queue_queries.pop_front() {
            self.queue_upcoming = queue.upcoming.clone();
            let items = queue_items(&queue.upcoming);
            let total = items.len();
            let limit = request.limit.max(1);
            let start = request.page.saturating_mul(limit).min(total);
            let end = start.saturating_add(limit).min(total);
            let mut page_items = items[start..end].to_vec();
            let has_next = end < total;
            match self.web.annotate_saved(&mut page_items) {
                Ok(()) => {
                    self.emit(WorkerEvent::Browse(BrowsePayload::Queue {
                        page_number: request.page,
                        limit: limit as u32,
                        items: page_items,
                        has_next,
                    }));
                }
                Err(ApiError::AuthRevoked(message)) => {
                    self.handle_auth_revoked(message);
                }
                Err(error) => {
                    self.emit_notice(error.notice_text().to_owned());
                    self.emit(WorkerEvent::Browse(BrowsePayload::Queue {
                        page_number: request.page,
                        limit: limit as u32,
                        items: page_items,
                        has_next,
                    }));
                }
            }
        } else {
            // Broadcast queue_changed carries at most 10 previous/upcoming
            // entries and is never treated as the complete queue; Queue tab
            // pages use get_queue limit 0.
            self.queue_upcoming.clone_from(&queue.upcoming);
            self.emit(WorkerEvent::QueueBroadcast {
                upcoming: queue_items(&self.queue_upcoming),
                previous: queue_items(&queue.previous),
            });
        }
    }

    fn handle_ws_event(&mut self, event: WsEvent) {
        match event {
            WsEvent::Auth(auth_state) => self.handle_auth_event(auth_state),
            WsEvent::Playback { state, .. } => self.handle_playback(state),
            WsEvent::PositionSync(anchor) => self.handle_position_sync(anchor),
            WsEvent::Queue { queue, .. } => self.handle_queue(queue),
            WsEvent::Options(options) => self.handle_options(options),
            WsEvent::Context(context) => self.handle_context(context),
            WsEvent::Device {
                is_active,
                device_name,
            } => self.handle_device(is_active, device_name),
            WsEvent::Track(item) => self.handle_track(item),
            WsEvent::PlaybackChanged { status } => self.handle_playback_changed(status),
            WsEvent::VolumeChanged(volume) => self.handle_volume_changed(volume),
            WsEvent::CommandResult(_) => {
                // Dispatch confirmation only; playback state comes from events.
            }
            WsEvent::Error(message) => {
                let (notice, auth_error) = super::protocol::ws_error_notice(&message);
                if auth_error {
                    self.clear_session_state();
                    self.withdraw_mpris();
                    if self.account_signed_in && self.config.spotify.playback {
                        self.emit_unavailable(notice, false, !self.owner_conflict);
                    }
                } else {
                    self.emit_notice(notice);
                }
                // Offending client stays connected; only its connection remains.
            }
            WsEvent::Unknown(_) => {}
        }
    }

    fn handle_auth_revoked(&mut self, message: String) {
        self.account_signed_in = false;
        let _ = auth::clear_account(&self.config.account_path());
        self.web.clear_session();
        self.withdraw_mpris();
        self.emit(WorkerEvent::Account(self.signed_out_ui(Some(message))));
    }

    fn handle_api_read_error(&mut self, error: ApiError) {
        match error {
            ApiError::AuthRevoked(message) => self.handle_auth_revoked(message),
            other => self.emit_notice(other.notice_text().to_owned()),
        }
    }

    fn require_account(&mut self) -> bool {
        if self.account_signed_in {
            return true;
        }
        self.emit(WorkerEvent::Account(
            self.signed_out_ui(Some("Sign in to Spotify to browse".into())),
        ));
        false
    }

    fn refresh_last_view(&mut self) {
        let Some(view) = self.last_view.clone() else {
            return;
        };
        match view {
            LastView::Search {
                kind,
                query,
                tags,
                limit,
                offset,
            } => match self.web.search_page(kind, &query, tags, limit, offset) {
                Ok(page) => self.emit(WorkerEvent::Browse(BrowsePayload::Search {
                    kind,
                    query,
                    tags,
                    limit,
                    offset,
                    page,
                })),
                Err(error) => self.handle_api_read_error(error),
            },
            LastView::Library { kind, page, limit } => {
                match self.web.library_page(kind, page, limit) {
                    Ok(page_data) => self.emit(WorkerEvent::Browse(BrowsePayload::Library {
                        kind,
                        page_number: page,
                        limit,
                        page: page_data,
                    })),
                    Err(error) => self.handle_api_read_error(error),
                }
            }
            LastView::Queue { page, limit } => self.request_queue_page(page, limit),
            LastView::AlbumTracks {
                album_id,
                page,
                limit,
            } => match self.web.album_tracks(&album_id, page, limit) {
                Ok(page_data) => self.emit(WorkerEvent::Browse(BrowsePayload::AlbumTracks {
                    album_id,
                    page_number: page,
                    limit,
                    page: page_data,
                })),
                Err(error) => self.handle_api_read_error(error),
            },
            LastView::ArtistAlbums {
                artist_id,
                page,
                limit,
            } => match self.web.artist_albums(&artist_id, page, limit) {
                Ok(page_data) => self.emit(WorkerEvent::Browse(BrowsePayload::ArtistAlbums {
                    artist_id,
                    page_number: page,
                    limit,
                    page: page_data,
                })),
                Err(error) => self.handle_api_read_error(error),
            },
            LastView::PlaylistDetail {
                playlist_id,
                page,
                limit,
            } => match self.web.playlist_detail(&playlist_id, page, limit) {
                Ok(detail) => self.emit(WorkerEvent::Browse(BrowsePayload::Playlist {
                    playlist_id,
                    page_number: page,
                    limit,
                    detail,
                })),
                Err(error) => self.handle_api_read_error(error),
            },
            LastView::OwnPlaylists { page, limit } => {
                match self.web.own_playlists_page(page, limit) {
                    Ok(page_data) => self.emit(WorkerEvent::Browse(BrowsePayload::OwnPlaylists {
                        page_number: page,
                        limit,
                        page: page_data,
                    })),
                    Err(error) => self.handle_api_read_error(error),
                }
            }
        }
    }

    fn mutation_error(&mut self, error: ApiError) {
        match error {
            ApiError::AuthRevoked(message) => self.handle_auth_revoked(message),
            other => {
                self.emit_notice(other.notice_text().to_owned());
                self.refresh_last_view();
            }
        }
    }

    fn request_queue_page(&mut self, page: usize, limit: usize) {
        if !self.account_signed_in {
            self.require_account();
            return;
        }
        if !self.config.spotify.playback || !self.ws_active || self.child.is_none() {
            self.emit_notice(QUEUE_UNAVAILABLE_NOTICE.into());
            return;
        }
        let limit = limit.clamp(1, 10);
        self.pending_queue_queries
            .push_back(QueueRequest { page, limit });
        if !self.send_ws(WsCommand::GetQueue(Some(0))) {
            self.pending_queue_queries.pop_back();
            self.emit_notice("Spotify Soloist WebSocket is unavailable; refresh the queue".into());
        }
    }

    fn handle_search(
        &mut self,
        kind: MusicKind,
        query: String,
        tags: SearchTags,
        limit: u32,
        offset: u32,
    ) {
        if !self.require_account() {
            return;
        }
        match self.web.search_page(kind, &query, tags, limit, offset) {
            Ok(page) => {
                self.last_view = Some(LastView::Search {
                    kind,
                    query: query.clone(),
                    tags,
                    limit,
                    offset,
                });
                self.emit(WorkerEvent::Browse(BrowsePayload::Search {
                    kind,
                    query,
                    tags,
                    limit,
                    offset,
                    page,
                }));
            }
            Err(error) => self.handle_api_read_error(error),
        }
    }

    fn handle_library(&mut self, kind: MusicKind, page: usize, limit: u32) {
        if !self.require_account() {
            return;
        }
        match self.web.library_page(kind, page, limit) {
            Ok(page_data) => {
                self.last_view = Some(LastView::Library { kind, page, limit });
                self.emit(WorkerEvent::Browse(BrowsePayload::Library {
                    kind,
                    page_number: page,
                    limit,
                    page: page_data,
                }));
            }
            Err(error) => self.handle_api_read_error(error),
        }
    }

    fn handle_queue_page(&mut self, page: usize, limit: u32) {
        self.request_queue_page(page, limit as usize);
        if self.account_signed_in {
            self.last_view = Some(LastView::Queue {
                page,
                limit: limit.clamp(1, 10) as usize,
            });
        }
    }

    fn handle_album_tracks(&mut self, album_id: String, page: usize, limit: u32) {
        if !self.require_account() {
            return;
        }
        match self.web.album_tracks(&album_id, page, limit) {
            Ok(page_data) => {
                self.last_view = Some(LastView::AlbumTracks {
                    album_id: album_id.clone(),
                    page,
                    limit,
                });
                self.emit(WorkerEvent::Browse(BrowsePayload::AlbumTracks {
                    album_id,
                    page_number: page,
                    limit,
                    page: page_data,
                }));
            }
            Err(error) => self.handle_api_read_error(error),
        }
    }

    fn handle_artist_albums(&mut self, artist_id: String, page: usize, limit: u32) {
        if !self.require_account() {
            return;
        }
        match self.web.artist_albums(&artist_id, page, limit) {
            Ok(page_data) => {
                self.last_view = Some(LastView::ArtistAlbums {
                    artist_id: artist_id.clone(),
                    page,
                    limit,
                });
                self.emit(WorkerEvent::Browse(BrowsePayload::ArtistAlbums {
                    artist_id,
                    page_number: page,
                    limit,
                    page: page_data,
                }));
            }
            Err(error) => self.handle_api_read_error(error),
        }
    }

    fn handle_playlist_detail(&mut self, playlist_id: String, page: usize, limit: u32) {
        if !self.require_account() {
            return;
        }
        match self.web.playlist_detail(&playlist_id, page, limit) {
            Ok(detail) => {
                self.last_view = Some(LastView::PlaylistDetail {
                    playlist_id: playlist_id.clone(),
                    page,
                    limit,
                });
                self.emit(WorkerEvent::Browse(BrowsePayload::Playlist {
                    playlist_id,
                    page_number: page,
                    limit,
                    detail,
                }));
            }
            Err(error) => self.handle_api_read_error(error),
        }
    }

    fn handle_own_playlists(&mut self, page: usize, limit: u32) {
        if !self.require_account() {
            return;
        }
        match self.web.own_playlists_page(page, limit) {
            Ok(page_data) => {
                self.last_view = Some(LastView::OwnPlaylists { page, limit });
                self.emit(WorkerEvent::Browse(BrowsePayload::OwnPlaylists {
                    page_number: page,
                    limit,
                    page: page_data,
                }));
            }
            Err(error) => self.handle_api_read_error(error),
        }
    }

    fn handle_library_mutation(&mut self, uris: Vec<String>, save: bool) {
        if !self.require_account() {
            return;
        }
        let mut music_uris: Vec<String> = Vec::new();
        for uri in uris {
            if !uri.starts_with("spotify:") {
                continue;
            }
            let music = [
                "spotify:track:",
                "spotify:album:",
                "spotify:artist:",
                "spotify:playlist:",
            ]
            .iter()
            .any(|prefix| uri.starts_with(prefix));
            if music && !music_uris.contains(&uri) {
                music_uris.push(uri);
            }
        }
        if music_uris.is_empty() {
            self.emit_notice("No Spotify Library items were selected".into());
            return;
        }
        if music_uris.len() > 40 {
            self.emit_notice("Spotify Library updates accept at most 40 items".into());
            return;
        }
        let result = if save {
            self.web.save_library(&music_uris)
        } else {
            self.web.remove_library(&music_uris)
        };
        match result {
            Ok(()) => {
                for uri in &music_uris {
                    self.emit(WorkerEvent::ItemSaved {
                        uri: uri.clone(),
                        saved: save,
                    });
                }
                self.refresh_last_view();
            }
            Err(error) => self.mutation_error(error),
        }
    }

    fn handle_create_playlist(
        &mut self,
        name: String,
        description: Option<String>,
        public: bool,
        collaborative: bool,
    ) {
        if !self.require_account() {
            return;
        }
        if public && collaborative {
            self.emit_notice("Collaborative playlists must be private".into());
            return;
        }
        let description = description.unwrap_or_default();
        match self
            .web
            .create_playlist(&name, &description, public, collaborative)
        {
            Ok(item) => {
                self.last_view = Some(LastView::PlaylistDetail {
                    playlist_id: item.id.clone(),
                    page: 0,
                    limit: 5,
                });
                self.emit(WorkerEvent::PlaylistCreated(item));
            }
            Err(error) => self.mutation_error(error),
        }
    }

    fn handle_edit_playlist(
        &mut self,
        playlist_id: String,
        name: String,
        description: Option<String>,
        public: Option<bool>,
        collaborative: Option<bool>,
    ) {
        if !self.require_account() {
            return;
        }
        let description = description.unwrap_or_default();
        match self
            .web
            .edit_playlist(&playlist_id, &name, &description, public, collaborative)
        {
            Ok(snapshot_id) => {
                self.emit(WorkerEvent::PlaylistEdited {
                    playlist_id: playlist_id.clone(),
                    snapshot_id,
                });
                self.refresh_last_view();
            }
            Err(error) => self.mutation_error(error),
        }
    }

    fn handle_playlist_add_item(&mut self, playlist_id: String, uri: String) {
        if !self.require_account() {
            return;
        }
        match self.web.playlist_add_item(&playlist_id, &uri) {
            Ok(_) => {
                self.emit(WorkerEvent::PlaylistItemAdded { playlist_id, uri });
                self.refresh_last_view();
            }
            Err(error) => self.mutation_error(error),
        }
    }

    fn handle_playlist_remove_item(
        &mut self,
        playlist_id: String,
        uri: String,
        snapshot_id: Option<String>,
    ) {
        if !self.require_account() {
            return;
        }
        match self
            .web
            .playlist_remove_item(&playlist_id, &uri, snapshot_id.as_deref())
        {
            Ok(_) => {
                self.emit(WorkerEvent::PlaylistItemRemoved { playlist_id, uri });
                self.refresh_last_view();
            }
            Err(error) => self.mutation_error(error),
        }
    }

    fn handle_playlist_move_item(
        &mut self,
        playlist_id: String,
        index: usize,
        total_items: usize,
        up: bool,
        snapshot_id: Option<String>,
    ) {
        if !self.require_account() {
            return;
        }
        match self.web.playlist_move_item(
            &playlist_id,
            index,
            total_items,
            up,
            snapshot_id.as_deref(),
        ) {
            Ok(Some(_)) => {
                self.emit(WorkerEvent::PlaylistItemMoved { playlist_id });
                self.refresh_last_view();
            }
            Ok(None) => {
                self.emit_notice("Playlist item cannot move further in that direction".into());
            }
            Err(error) => self.mutation_error(error),
        }
    }

    fn handle_playlist_clear(&mut self, playlist_id: String) {
        if !self.require_account() {
            return;
        }
        match self.web.playlist_clear_items(&playlist_id) {
            Ok(_) => {
                self.emit(WorkerEvent::PlaylistCleared { playlist_id });
                self.refresh_last_view();
            }
            Err(error) => self.mutation_error(error),
        }
    }

    fn handle_transport(&mut self, command: TransportCommand) {
        if !self.account_signed_in || !self.config.spotify.playback {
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

    fn handle_play_uri(&mut self, uri: String) {
        if !self.account_signed_in || !self.config.spotify.playback {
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
        if let Err(notice) = validate_play_uri(&uri) {
            self.emit_notice(notice.to_owned());
            return;
        }
        let caps = state.available_actions.caps();
        if !caps.can_play {
            self.emit_notice("Spotify playback cannot play now".into());
            return;
        }
        let is_active = state.is_active;
        if !is_active {
            self.send_ws(WsCommand::Activate);
        }
        self.send_ws(WsCommand::Play(Some(uri)));
    }

    fn handle_add_to_queue(&mut self, uri: String) {
        if !self.account_signed_in || !self.config.spotify.playback {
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
        if !uri.starts_with("spotify:track:") {
            self.emit_notice("Only Spotify track URIs can be added to the queue".into());
            return;
        }
        let caps = state.available_actions.caps();
        if !caps.can_add_to_queue {
            self.emit_notice("Spotify playback cannot add to the queue now".into());
            return;
        }
        let is_active = state.is_active;
        if !is_active {
            self.send_ws(WsCommand::Activate);
        }
        self.send_ws(WsCommand::AddToQueue { uri });
        if let Some(LastView::Queue { page, limit }) = self.last_view.clone() {
            self.request_queue_page(page, limit);
        }
    }

    fn handle_sign_in(&mut self) {
        if self.account_signed_in {
            self.emit_notice("Spotify account is already signed in".into());
            return;
        }
        if self.sign_in.is_some() {
            self.emit_notice("Spotify sign-in is already in progress".into());
            return;
        }
        if self.client_id.is_empty() {
            self.emit(WorkerEvent::Account(self.signed_out_ui(None)));
            return;
        }
        self.next_sign_in_id += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let attempt = SignInAttempt {
            id: self.next_sign_in_id,
            cancel: Arc::clone(&cancel),
        };
        let client_id = self.client_id.clone();
        let account_path = self.web.account_path().to_path_buf();
        let result_tx = self.auth_result_tx.clone();
        let id = attempt.id;
        let spawned = thread::Builder::new()
            .name("pixamp-auth".into())
            .spawn(move || {
                let _ = result_tx.send((id, auth::sign_in(&client_id, &account_path, &cancel)));
            });
        match spawned {
            Ok(_) => self.sign_in = Some(attempt),
            Err(error) => {
                self.emit(WorkerEvent::Account(
                    self.signed_out_ui(Some(format!("Spotify sign-in failed: {error}"))),
                ));
            }
        }
    }

    /// The person left the Sign In Screen: the attempt's callback wait ends
    /// at once, and its result, should one still arrive, is ignored.
    fn handle_cancel_sign_in(&mut self) {
        if let Some(attempt) = self.sign_in.take() {
            attempt.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn handle_sign_in_result(&mut self, (id, result): (u64, Result<auth::AccountToken, String>)) {
        if self.sign_in.as_ref().map(|attempt| attempt.id) != Some(id) {
            return;
        }
        self.sign_in = None;
        match result {
            Ok(token) => {
                self.web.set_account_token(token);
                self.account_signed_in = true;
                self.pair_after_sign_in = self.config.spotify.playback;
                self.emit(WorkerEvent::Account(AccountUi::SignedIn {
                    playback_enabled: self.config.spotify.playback,
                }));
                if self.config.spotify.playback {
                    if self.child.is_none() && !self.soloist_key_set {
                        // Setup asks for the Soloist API Key before any Soloist
                        // process runs, unless another instance owns playback.
                        self.pair_after_sign_in = false;
                        if self.acquire_owner().is_err() {
                            if self.owner_conflict {
                                self.emit_unavailable(OWNER_CONFLICT_NOTICE.into(), false, false);
                            }
                            return;
                        }
                        self.emit(WorkerEvent::Account(AccountUi::Setup {
                            step: SetupStep::SoloistKey,
                            notice: None,
                        }));
                        return;
                    }
                    if self.child.is_some() {
                        if self.auth_state.as_ref().is_some_and(|auth| !auth.logged_in) {
                            self.unpaired();
                        } else {
                            let snapshot = self
                                .snapshot_cache
                                .clone()
                                .unwrap_or_else(|| self.idle_snapshot(Instant::now()));
                            if self.snapshot_cache.is_none() {
                                self.snapshot_cache = Some(snapshot.clone());
                            }
                            self.publish_mpris();
                            self.emit(WorkerEvent::Playback(PlayerEvent::Player(snapshot)));
                            if self.auth_state.is_none() {
                                self.send_ws(WsCommand::GetAuthState);
                            }
                        }
                    } else {
                        self.start_supervisor();
                    }
                }
            }
            Err(message) => {
                self.pair_after_sign_in = false;
                self.emit(WorkerEvent::Account(self.signed_out_ui(Some(format!(
                    "Spotify sign-in failed: {message}"
                )))));
            }
        }
    }

    /// NEXT on the Client ID step. A non-empty `[spotify] client_id` still
    /// wins; Setup only shows this step while it is unset.
    fn handle_save_client_id(&mut self, client_id: String) {
        let client_id = client_id.trim().to_owned();
        let failed = |notice: String| AccountUi::Setup {
            step: SetupStep::ClientId,
            notice: Some(notice),
        };
        if !crate::config::is_client_id(&client_id) {
            self.emit(WorkerEvent::Account(failed(
                "A Spotify Client ID is 32 hexadecimal characters; paste it again".into(),
            )));
            return;
        }
        if let Err(error) = crate::config::save_client_id(&self.config.client_id_path(), &client_id)
        {
            self.emit(WorkerEvent::Account(failed(format!(
                "Cannot store the Client ID: {error}"
            ))));
            return;
        }
        self.web.set_client_id(client_id.clone());
        self.client_id = client_id;
        self.emit(WorkerEvent::Account(self.signed_out_ui(None)));
    }

    /// PASTE on a Setup Screen: the clipboard's text goes to that step's field.
    fn handle_paste(&mut self, step: SetupStep) {
        match clipboard_text(Path::new("wl-paste")) {
            Ok(text) if text.trim().is_empty() => {
                self.emit_notice("The clipboard holds no text to paste".into());
            }
            Ok(text) => self.emit(WorkerEvent::Pasted {
                step,
                text: text.trim().to_owned(),
            }),
            Err(error) => self.emit_notice(format!("Cannot paste: {error}")),
        }
    }

    /// COPY on the Spotify App step: `text` goes on the clipboard.
    fn handle_copy_text(&mut self, text: String) {
        let copied = Command::new("wl-copy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("starting wl-copy: {error}"))
            .and_then(|mut child| {
                if let Some(mut stdin) = child.stdin.take() {
                    stdin
                        .write_all(text.as_bytes())
                        .map_err(|error| format!("wl-copy: {error}"))?;
                }
                child.wait().map_err(|error| format!("wl-copy: {error}"))
            });
        match copied {
            Ok(status) if status.success() => {}
            Ok(status) => self.emit_notice(format!("Cannot copy (wl-copy: {status})")),
            Err(error) => self.emit_notice(format!("Cannot copy: {error}")),
        }
    }

    /// NEXT on the Soloist API Key step: pipe the key to Soloist, remember it,
    /// and start Pairing.
    fn handle_save_soloist_key(&mut self, key: String) {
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

    /// The Soloist API Key step keeps its text and shows `notice` in its header.
    fn soloist_key_step_failed(&mut self, notice: String) {
        self.emit(WorkerEvent::Account(AccountUi::Setup {
            step: SetupStep::SoloistKey,
            notice: Some(notice),
        }));
    }

    /// SKIP on the Soloist API Key step. Without a key Soloist cannot play:
    /// start it once so the Idle Screen says so, beside PAIR and SOLOIST KEY.
    fn handle_skip_soloist_key(&mut self) {
        self.pair_after_sign_in = false;
        if self.child.is_none() && self.pair_state.is_none() {
            self.start_supervisor();
        }
    }

    fn handle_logout(&mut self) {
        if let Some(mut pair) = self.pair_state.take() {
            let _ = pair.cancel_tx.send(());
            if let Some(join) = pair.join.take() {
                let _ = join.join();
            }
        }
        self.stop_supervised();
        self.clear_session_state();
        self.account_signed_in = false;
        let _ = auth::logout(self.web.account_path());
        self.web.clear_session();
        self.withdraw_mpris();
        self.pair_after_sign_in = false;
        match soloist::clear_soloist_and_art_cache(&self.config) {
            Ok(()) => self.soloist_key_set = false,
            Err(error) => self.emit_notice(format!("Spotify logout cleanup failed: {error}")),
        }
        // The Client ID entered on the Canvas outlives logout.
        self.emit(WorkerEvent::Account(self.signed_out_ui(Some(
            "Logged out. Pair Pixamp again after signing in.".into(),
        ))));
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
            .and_then(|state| state.item.uri.clone())
            .or_else(|| match &self.last_view {
                Some(LastView::AlbumTracks { album_id, .. }) => {
                    Some(format!("spotify:album:{album_id}"))
                }
                Some(LastView::ArtistAlbums { artist_id, .. }) => {
                    Some(format!("spotify:artist:{artist_id}"))
                }
                Some(LastView::PlaylistDetail { playlist_id, .. }) => {
                    Some(format!("spotify:playlist:{playlist_id}"))
                }
                _ => None,
            });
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
        if !self.account_signed_in {
            self.emit_notice(
                "Sign in to Spotify before pairing Pixamp's Spotify Connect device".into(),
            );
            return;
        }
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
        if let Err(()) = self.acquire_owner() {
            if self.owner_conflict {
                self.emit_unavailable(OWNER_CONFLICT_NOTICE.into(), false, false);
            } else {
                self.emit(WorkerEvent::PairingFailed {
                    notice: "Spotify playback could not acquire the Playback Owner lock".into(),
                    expired_build: false,
                    pair_allowed: true,
                });
            }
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
        self.emit(WorkerEvent::Playback(PlayerEvent::Vanished));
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
            UiCommand::SignIn => self.handle_sign_in(),
            UiCommand::CancelSignIn => self.handle_cancel_sign_in(),
            UiCommand::SaveClientId { client_id } => self.handle_save_client_id(client_id),
            UiCommand::Paste { step } => self.handle_paste(step),
            UiCommand::CopyText(text) => self.handle_copy_text(text),
            UiCommand::SaveSoloistKey { key } => self.handle_save_soloist_key(key),
            UiCommand::SkipSoloistKey => self.handle_skip_soloist_key(),
            UiCommand::Logout => self.handle_logout(),
            UiCommand::Pair => self.handle_pair(),
            UiCommand::CancelPair => self.handle_cancel_pair(),
            UiCommand::OpenUrl(url) => self.handle_open_url(url),
            UiCommand::OpenSpotify { installed } => self.handle_open_spotify(installed),
            UiCommand::SearchPage {
                kind,
                query,
                tags,
                limit,
                offset,
            } => self.handle_search(kind, query, tags, limit, offset),
            UiCommand::LibraryPage { kind, page, limit } => self.handle_library(kind, page, limit),
            UiCommand::QueuePage { page, limit } => self.handle_queue_page(page, limit),
            UiCommand::AlbumTracks {
                album_id,
                page,
                limit,
            } => self.handle_album_tracks(album_id, page, limit),
            UiCommand::ArtistAlbums {
                artist_id,
                page,
                limit,
            } => self.handle_artist_albums(artist_id, page, limit),
            UiCommand::PlaylistDetail {
                playlist_id,
                page,
                limit,
            } => self.handle_playlist_detail(playlist_id, page, limit),
            UiCommand::OwnPlaylistsPicker { page, limit } => self.handle_own_playlists(page, limit),
            UiCommand::SaveLibrary { uris } => self.handle_library_mutation(uris, true),
            UiCommand::RemoveLibrary { uris } => self.handle_library_mutation(uris, false),
            UiCommand::PlayUri { uri } => self.handle_play_uri(uri),
            UiCommand::AddToQueue { uri } => self.handle_add_to_queue(uri),
            UiCommand::CreatePlaylist {
                name,
                description,
                public,
                collaborative,
            } => self.handle_create_playlist(name, description, public, collaborative),
            UiCommand::EditPlaylist {
                playlist_id,
                name,
                description,
                public,
                collaborative,
            } => self.handle_edit_playlist(playlist_id, name, description, public, collaborative),
            UiCommand::PlaylistAddItem { playlist_id, uri } => {
                self.handle_playlist_add_item(playlist_id, uri)
            }
            UiCommand::PlaylistRemoveItem {
                playlist_id,
                uri,
                snapshot_id,
            } => self.handle_playlist_remove_item(playlist_id, uri, snapshot_id),
            UiCommand::PlaylistMoveItem {
                playlist_id,
                index,
                total_items,
                up,
                snapshot_id,
            } => self.handle_playlist_move_item(playlist_id, index, total_items, up, snapshot_id),
            UiCommand::PlaylistClearItems { playlist_id } => {
                self.handle_playlist_clear(playlist_id)
            }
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
            Auth((u64, Result<auth::AccountToken, String>)),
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
                recv(self.auth_result_rx.clone()) -> result => match result {
                    Ok(result) => SelectMsg::Auth(result),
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
                SelectMsg::Auth(result) => self.handle_sign_in_result(result),
                SelectMsg::Skip => {}
            }
        }
    }

    fn cleanup(&mut self) {
        self.handle_cancel_sign_in();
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

/// Validate a Playback action URI: track, album, or playlist only. Artist Play is omitted.
pub fn validate_play_uri(uri: &str) -> Result<(), &'static str> {
    if uri.starts_with("spotify:track:")
        || uri.starts_with("spotify:album:")
        || uri.starts_with("spotify:playlist:")
    {
        Ok(())
    } else if uri.starts_with("spotify:artist:") {
        Err("Artist playback is not supported; open an album to play")
    } else {
        Err("Pixamp can play Spotify track, album, or playlist URIs")
    }
}

/// Convert a Soloist Entity envelope into a tolerant Browse/Queue item.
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

fn entity_to_item(entity: &Entity) -> WebItem {
    let uri = entity.uri.clone().unwrap_or_default();
    let kind = match entity.entity_type.as_deref() {
        Some("album") => MusicKind::Album,
        Some("artist") => MusicKind::Artist,
        Some("playlist") => MusicKind::Playlist,
        _ => MusicKind::Track,
    };
    let id = uri.split(':').nth(2).unwrap_or_default().to_owned();
    let explicit = entity.explicit();
    WebItem {
        kind,
        uri,
        id,
        name: entity
            .name
            .clone()
            .unwrap_or_else(|| "Unknown Spotify item".into()),
        subtitle: entity.creators.join(", "),
        cover_url: entity.preferred_cover().map(str::to_owned),
        length_ms: entity.duration_ms,
        ratings: entity.ratings.clone(),
        explicit,
        description: None,
        owner_id: None,
        owner_name: None,
        public: None,
        collaborative: false,
        snapshot_id: None,
        saved: None,
        playlist_index: None,
    }
}

fn queue_items(entries: &[QueueEntry]) -> Vec<WebItem> {
    entries
        .iter()
        .map(|entry| entity_to_item(&entry.item))
        .collect()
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
/// it offers, at most `CLIPBOARD_LIMIT` bytes. `wl-paste --no-newline` keeps
/// interior newlines, so the caller trims.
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

/// Run `paste` with `args` and collect its stdout, stopping at
/// `CLIPBOARD_LIMIT` bytes.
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
    // A selection longer than the limit is cut short, so its exit status
    // after the kill does not matter.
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
    use serde_json::json;
    use std::ffi::OsString;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn entity_from(value: serde_json::Value) -> Entity {
        super::super::protocol::parse_entity(&value)
    }

    #[test]
    fn play_uri_validation_allows_track_album_playlist_and_rejects_artist() {
        assert!(validate_play_uri("spotify:track:abc").is_ok());
        assert!(validate_play_uri("spotify:album:abc").is_ok());
        assert!(validate_play_uri("spotify:playlist:abc").is_ok());
        assert!(
            validate_play_uri("spotify:artist:abc")
                .unwrap_err()
                .to_lowercase()
                .contains("album")
        );
        assert!(validate_play_uri("spotify:episode:abc").is_err());
        assert!(validate_play_uri("").is_err());
    }

    #[test]
    fn entity_conversion_is_tolerant_of_missing_decorations() {
        let entity = entity_from(json!({}));
        let item = entity_to_item(&entity);
        assert_eq!(item.kind, MusicKind::Track);
        assert!(item.uri.is_empty());
        assert_eq!(item.name, "Unknown Spotify item");
        assert_eq!(item.saved, None);
        let track = entity_from(json!({
            "uri": "spotify:track:t1",
            "entity_type": "track",
            "decorations": {
                "identity": {"name": "Song"},
                "creators": [{"decorations": {"identity": {"name": "Artist"}}}],
                "visual_identity": {"cover": [
                    {"url": "https://cdn/default", "size": "default"},
                    {"url": "https://cdn/small", "size": "small"}
                ]},
                "playback": {"duration_ms": 123000, "content_ratings": [{"label": "explicit"}]}
            }
        }));
        let item = entity_to_item(&track);
        assert_eq!(item.kind, MusicKind::Track);
        assert_eq!(item.id, "t1");
        assert_eq!(item.name, "Song");
        assert_eq!(item.subtitle, "Artist");
        assert_eq!(item.cover_url.as_deref(), Some("https://cdn/default"));
        assert_eq!(item.length_ms, Some(123000));
        assert!(item.explicit);
        assert_eq!(item.ratings, vec!["explicit".to_owned()]);
    }

    #[test]
    fn queue_items_keep_upcoming_entries_only() {
        let entry = super::super::protocol::QueueEntry::parse(&json!({
            "uid": "u1",
            "source": "queue",
            "item": {
                "uri": "spotify:track:t2",
                "entity_type": "track",
                "decorations": {"identity": {"name": "Next Song"}}
            }
        }))
        .unwrap();
        let items = queue_items(&[entry]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].uri, "spotify:track:t2".to_owned());
        assert_eq!(items[0].name, "Next Song");
    }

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
        let spotify_dir = crate::config::spotify_state_dir();
        std::fs::create_dir_all(&spotify_dir).unwrap();
        write_account(&spotify_dir, "cid");
        let owner_lock = match OwnerLock::acquire(&crate::config::owner_lock_path()).unwrap() {
            OwnerLockOutcome::Acquired(lock) => lock,
            OwnerLockOutcome::Conflict => panic!("test owner lock unexpectedly conflicted"),
        };
        let marker = root.join("soloist-started");
        let script = fake_soloist_script(&root, &format!("touch '{}'; exit 0", marker.display()));
        let mut config = Config::default();
        config.spotify.client_id = Some("cid".into());
        config.spotify.soloist_bin = Some(script.display().to_string());
        let (commands_tx, commands_rx) = crossbeam_channel::unbounded();
        let (ui_tx, ui_rx) = crossbeam_channel::unbounded();
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let handle =
            spawn(config, commands_tx, commands_rx, ui_rx, events_tx).expect("worker thread");
        let mut unavailable = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match events_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(WorkerEvent::PlaybackUnavailable {
                    notice,
                    expired_build,
                    pair_allowed,
                }) => {
                    unavailable = Some((notice, expired_build, pair_allowed));
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let (notice, expired, pair_allowed) =
            unavailable.expect("owner conflict unavailable event");
        assert_eq!(notice, OWNER_CONFLICT_NOTICE);
        assert!(!expired);
        assert!(!pair_allowed);
        assert!(
            !marker.exists(),
            "conflicting owner must not start a Soloist child"
        );
        drop(ui_tx);
        drop(handle);
        drop(owner_lock);
        restore_env(old_state, old_cache);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The next Account event, skipping whatever else the worker emits first.
    fn recv_account(events_rx: &Receiver<WorkerEvent>) -> AccountUi {
        match recv_event(events_rx, |event| matches!(event, WorkerEvent::Account(_))) {
            WorkerEvent::Account(ui) => ui,
            _ => unreachable!("recv_event returns only matching events"),
        }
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

    #[test]
    fn setup_starts_at_spotify_app_and_stores_a_canvas_client_id() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("setup-client-id");
        let (old_state, old_cache) = set_temp_env(&root.join("state"), &root.join("cache"));
        let (ui_tx, events_rx, handle) = spawn_worker(Config::default());
        assert_eq!(
            recv_account(&events_rx),
            AccountUi::Setup {
                step: SetupStep::SpotifyApp,
                notice: None
            }
        );
        let id = "0123456789abcdef0123456789abcdef";
        ui_tx
            .send(UiCommand::SaveClientId {
                client_id: "too-short".into(),
            })
            .unwrap();
        assert_eq!(
            recv_account(&events_rx),
            AccountUi::Setup {
                step: SetupStep::ClientId,
                notice: Some(
                    "A Spotify Client ID is 32 hexadecimal characters; paste it again".into()
                )
            }
        );
        ui_tx
            .send(UiCommand::SaveClientId {
                client_id: format!("  {id}\n"),
            })
            .unwrap();
        assert_eq!(
            recv_account(&events_rx),
            AccountUi::SignIn {
                notice: None,
                client_id: id.into(),
                client_id_editable: true
            }
        );
        assert_eq!(Config::default().client_id().as_deref(), Some(id));
        let pinned = Config {
            spotify: crate::config::Spotify {
                client_id: Some("pinned".into()),
                ..Default::default()
            },
            ..Config::default()
        };
        assert_eq!(pinned.client_id().as_deref(), Some("pinned"));
        drop(ui_tx);
        drop(handle);
        restore_env(old_state, old_cache);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn soloist_key_step_pipes_the_key_starts_pairing_and_logout_forgets_it() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("setup-soloist-key");
        let (old_state, old_cache) = set_temp_env(&root.join("state"), &root.join("cache"));
        let spotify_dir = crate::config::spotify_state_dir();
        std::fs::create_dir_all(&spotify_dir).unwrap();
        write_account(&spotify_dir, "cid");
        // A Soloist stand-in: record the key from stdin, pair until killed,
        // and refuse to run as a daemon.
        let received = root.join("key-received");
        let script = fake_soloist_script(
            &root,
            &format!(
                "case \"$1\" in setup-api-key) IFS= read -r key; printf '%s\\n' \"$key\" > '{}';;\n--pair) sleep 30;;\n*) exit 1;;\nesac",
                received.display()
            ),
        );
        let mut config = Config::default();
        config.spotify.client_id = Some("cid".into());
        config.spotify.soloist_bin = Some(script.display().to_string());
        let (ui_tx, events_rx, handle) = spawn_worker(config);
        assert_eq!(
            recv_account(&events_rx),
            AccountUi::SignedIn {
                playback_enabled: true
            }
        );
        recv_event(&events_rx, |event| {
            matches!(
                event,
                WorkerEvent::PlaybackUnavailable {
                    pair_allowed: true,
                    ..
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
        ui_tx.send(UiCommand::Logout).unwrap();
        assert_eq!(
            recv_account(&events_rx),
            AccountUi::SignIn {
                notice: Some("Logged out. Pair Pixamp again after signing in.".into()),
                client_id: "cid".into(),
                client_id_editable: false,
            }
        );
        assert!(!crate::config::soloist_key_path().exists());
        assert!(!crate::config::soloist_data_dir().exists());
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

    fn write_account(dir: &Path, client_id: &str) {
        use std::io::Write;
        let now = auth::now_unix();
        let account = auth::AccountToken {
            client_id: client_id.to_owned(),
            access_token: "access".into(),
            refresh_token: "refresh".into(),
            expires_at: now + 3600,
            authorized_at: now,
        };
        let text = serde_json::to_vec(&account).unwrap();
        let path = dir.join("account.json");
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&path)
            .unwrap();
        file.write_all(&text).unwrap();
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

    #[test]
    fn expired_daemon_exit_and_logout_cleanup() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("expired");
        let state = root.join("state");
        let cache = root.join("cache");
        let (old_state, old_cache) = set_temp_env(&state, &cache);
        let spotify_dir = crate::config::spotify_state_dir();
        std::fs::create_dir_all(&spotify_dir).unwrap();
        write_account(&spotify_dir, "cid");
        // Prepare stale Soloist dirs and Album Art cache for logout cleanup assertions.
        std::fs::create_dir_all(crate::config::soloist_data_dir()).unwrap();
        std::fs::create_dir_all(crate::config::soloist_cache_dir()).unwrap();
        let art_dir = crate::config::cache_home().join("pixamp").join("art");
        std::fs::create_dir_all(&art_dir).unwrap();
        std::fs::write(art_dir.join("old.img"), b"x").unwrap();
        let script = fake_soloist_script(&root, "exit 10");
        let mut config = Config::default();
        config.spotify.client_id = Some("cid".into());
        config.spotify.soloist_bin = Some(script.display().to_string());
        let (commands_tx, commands_rx) = crossbeam_channel::unbounded();
        let (ui_tx, ui_rx) = crossbeam_channel::unbounded();
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let handle =
            spawn(config, commands_tx, commands_rx, ui_rx, events_tx).expect("worker thread");
        let mut saw_account = false;
        let mut unavailable: Option<(String, bool, bool)> = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match events_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(WorkerEvent::Account(AccountUi::SignedIn { .. })) => saw_account = true,
                Ok(WorkerEvent::PlaybackUnavailable {
                    notice,
                    expired_build,
                    pair_allowed,
                }) => {
                    unavailable = Some((notice, expired_build, pair_allowed));
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        assert!(saw_account);
        let (notice, expired, pair_allowed) = unavailable.expect("unavailable event");
        assert!(expired);
        assert!(notice.contains(soloist::DOWNLOADS_URL));
        assert!(pair_allowed);

        ui_tx.send(UiCommand::Logout).unwrap();
        let mut sign_in = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match events_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(WorkerEvent::Account(AccountUi::SignIn { notice, .. })) => {
                    sign_in = Some(notice);
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let sign_in_notice = sign_in.expect("logout SignIn event");
        assert!(sign_in_notice.is_some());
        assert!(!crate::config::account_path().exists());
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
        let spotify_dir = crate::config::spotify_state_dir();
        std::fs::create_dir_all(&spotify_dir).unwrap();
        write_account(&spotify_dir, "cid");
        let script = fake_soloist_script(&root, "exit 1");
        let mut config = Config::default();
        config.spotify.client_id = Some("cid".into());
        config.spotify.soloist_bin = Some(script.display().to_string());
        let (commands_tx, commands_rx) = crossbeam_channel::unbounded();
        let (ui_tx, ui_rx) = crossbeam_channel::unbounded();
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let handle =
            spawn(config, commands_tx, commands_rx, ui_rx, events_tx).expect("worker thread");
        let mut unavailable = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match events_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(WorkerEvent::PlaybackUnavailable {
                    notice,
                    expired_build,
                    pair_allowed,
                }) => {
                    unavailable = Some((notice, expired_build, pair_allowed));
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let (notice, expired, pair_allowed) = unavailable.expect("unavailable event");
        assert!(!expired);
        assert!(notice.to_lowercase().contains("pair"));
        assert!(pair_allowed);
        drop(ui_tx);
        drop(handle);
        restore_env(old_state, old_cache);
        let _ = std::fs::remove_dir_all(&root);
    }
}
