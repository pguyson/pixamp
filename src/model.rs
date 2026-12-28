//! What Pixamp knows, and the rules that turn it into what the Canvas shows:
//! the Player and its position, Listening Time and Levels, the Spectrum, the
//! Status, and whether the Canvas is Live, Idle, Dimmed or Locked.

use std::time::{Duration, Instant};

use chrono::Local;

use crate::album::Art;
use crate::audio::{BANDS, Spectrum};
use crate::layout::Hit;
use crate::mpris::{Command, Event, Snapshot, Status as Playback};
use crate::palette::Palette;
use crate::spotify::service::{AccountUi, BrowsePayload, UiCommand, WorkerEvent};
use crate::spotify::web::{
    MusicKind, PlaylistDetail, SEARCH_QUERY_MAX, SearchTags, WebItem, WebPage,
};
use crate::status::Status;

/// Seconds of Listening Time in one Level.
pub const LEVEL_SECONDS: f64 = 30.0 * 60.0;

/// A paused, untouched Canvas dims after this long.
pub const DIM_AFTER: Duration = Duration::from_secs(5 * 60);

/// A notice stays on the Canvas this long.
pub const NOTICE_FOR: Duration = Duration::from_secs(4);

/// Most characters a Setup Step's field holds.
const SETUP_TEXT_MAX: usize = 128;

/// The Record turns at 33 1/3 rpm while the Player plays.
const RECORD_SPEED: f32 = std::f32::consts::TAU * 200.0 / 360.0;

/// Which physical media deck the Canvas displays around the Album Art.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MediaFormat {
    #[default]
    Vinyl,
    Cassette,
    LaserDisc,
    Cd,
}

impl MediaFormat {
    pub const ALL: [MediaFormat; 4] = [
        MediaFormat::Vinyl,
        MediaFormat::Cassette,
        MediaFormat::LaserDisc,
        MediaFormat::Cd,
    ];

    pub fn next(self) -> Self {
        match self {
            MediaFormat::Vinyl => MediaFormat::Cassette,
            MediaFormat::Cassette => MediaFormat::LaserDisc,
            MediaFormat::LaserDisc => MediaFormat::Cd,
            MediaFormat::Cd => MediaFormat::Vinyl,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            MediaFormat::Vinyl => "VNL",
            MediaFormat::Cassette => "TAPE",
            MediaFormat::LaserDisc => "LD",
            MediaFormat::Cd => "CD",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            MediaFormat::Vinyl => "vinyl",
            MediaFormat::Cassette => "cassette",
            MediaFormat::LaserDisc => "laserdisc",
            MediaFormat::Cd => "cd",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "vinyl" | "vnl" => Some(MediaFormat::Vinyl),
            "cassette" | "tape" => Some(MediaFormat::Cassette),
            "laserdisc" | "ld" => Some(MediaFormat::LaserDisc),
            "cd" => Some(MediaFormat::Cd),
            _ => None,
        }
    }

    /// Angular speed in rad/s while playing.
    pub fn spin_speed(self) -> f32 {
        match self {
            MediaFormat::Vinyl => RECORD_SPEED,
            MediaFormat::Cassette => 2.4,
            MediaFormat::LaserDisc => 5.6,
            MediaFormat::Cd => 7.2,
        }
    }
}

/// A 16-bit celebratory pixel particle spawned on Level Up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    /// Position normalized to `0..1` of the Canvas width/height.
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub size: i32,
    pub color_idx: usize,
    pub life: f32,
}

/// Which Canvas the user is looking at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Paused and untouched for five minutes: everything at 20% brightness.
    Dimmed,
    /// No Player with a track: the Idle Screen.
    Idle,
    /// A track is showing.
    Live,
}

/// Listening Time for one day.
#[derive(Clone, Debug, PartialEq)]
pub struct Listening {
    pub day: chrono::NaiveDate,
    pub seconds: f64,
}

impl Listening {
    pub fn today(seconds: f64) -> Listening {
        Listening {
            day: Local::now().date_naive(),
            seconds,
        }
    }

    /// The Level reached today and the progress towards the next one.
    pub fn level(&self) -> (u32, f32) {
        let levels = (self.seconds / LEVEL_SECONDS).floor() as u32;
        (
            levels + 1,
            ((self.seconds % LEVEL_SECONDS) / LEVEL_SECONDS) as f32,
        )
    }
}

/// The active Canvas screen.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum Screen {
    /// A Setup Step with its own Setup Screen: Spotify App, Client ID or
    /// Soloist API Key.
    Setup(SetupStep),
    /// The Sign In step: no Account is signed in and a Client ID is known.
    SignIn,
    /// Spotify playback unavailable (unpaired, expired build, owner conflict,
    /// non-owner playback disabled, paused/idle Stopped session).
    Idle,
    /// Paired Spotify playback Canvas.
    Playback,
    /// Soloist LAN pairing instruction screen.
    Pairing,
    /// Web API Browse/Library/Queue/detail canvas.
    Browse(BrowseView),
}

impl Screen {
    pub fn is_browse(&self) -> bool {
        matches!(self, Screen::Browse(_))
    }
}

/// The Setup Steps shown on their own Setup Screen, besides Sign In and
/// Pairing, which have theirs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupStep {
    SpotifyApp,
    ClientId,
    SoloistKey,
}

/// Root Browse tabs: Search, Library, Queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowseTab {
    Search,
    Library,
    Queue,
}

/// A Browse tab page or item detail screen from Web API reads.
#[derive(Clone, Debug, PartialEq)]
pub enum BrowseView {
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
        page: usize,
        limit: u32,
        data: WebPage,
    },
    Queue {
        page: usize,
        limit: u32,
        items: Vec<WebItem>,
        has_next: bool,
    },
    Album {
        album_id: String,
        page: usize,
        limit: u32,
        tracks: WebPage,
        album: Option<WebItem>,
    },
    Artist {
        artist_id: String,
        page: usize,
        limit: u32,
        albums: WebPage,
        artist: Option<WebItem>,
    },
    Playlist {
        playlist_id: String,
        page: usize,
        limit: u32,
        detail: PlaylistDetail,
    },
    /// A track item page: Play, Add to queue, Save/Remove Library, Add to playlist.
    TrackDetail { track: WebItem },
    /// Owned/followed playlist picker for appending a track at the end.
    OwnPlaylistsPicker {
        page: usize,
        limit: u32,
        data: WebPage,
    },
    /// Playlist create/edit keyboard screen.
    PlaylistEditor(PlaylistEditor),
}

/// Which playlist editor field the ASCII keyboard edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorField {
    Name,
    Description,
}

/// Playlist create/edit screen state. Name is required; blank description is
/// omitted. Collaborative is only valid for private playlists.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistEditor {
    /// `None` creates a playlist; `Some(id)` edits an owned playlist.
    pub playlist_id: Option<String>,
    pub name: String,
    pub description: String,
    pub public: bool,
    pub collaborative: bool,
    pub active_field: EditorField,
}

impl PlaylistEditor {
    pub fn create() -> Self {
        Self {
            playlist_id: None,
            name: String::new(),
            description: String::new(),
            public: false,
            collaborative: false,
            active_field: EditorField::Name,
        }
    }

    pub fn edit(item: &WebItem) -> Self {
        Self {
            playlist_id: Some(item.id.clone()),
            name: item.name.clone(),
            description: item.description.clone().unwrap_or_default(),
            public: item.public.unwrap_or(false),
            collaborative: item.collaborative && item.public != Some(true),
            active_field: EditorField::Name,
        }
    }

    pub fn active_text(&self) -> &str {
        match self.active_field {
            EditorField::Name => &self.name,
            EditorField::Description => &self.description,
        }
    }

    fn active_text_mut(&mut self) -> &mut String {
        match self.active_field {
            EditorField::Name => &mut self.name,
            EditorField::Description => &mut self.description,
        }
    }
}

/// A pending destructive operation awaiting touch confirmation.
#[derive(Clone, Debug, PartialEq)]
pub struct Confirmation {
    pub prompt: String,
    pub action: UiCommand,
}

/// Everything the Canvas is drawn from.
pub struct Model {
    pub palette: Palette,
    pub player: Option<Snapshot>,
    /// MPRIS `Position` in microseconds, read at `position_at`.
    pub position_us: i64,
    pub position_at: Instant,
    /// The cover for `art_for` (its `mpris:artUrl`), once loaded.
    pub art: Option<Art>,
    pub art_for: Option<String>,
    /// The cover for a Browse item page and its cover URL, once loaded.
    pub browse_art: Option<Art>,
    pub browse_art_for: Option<String>,
    pub spectrum: Spectrum,
    pub status: Option<Status>,
    pub listening: Listening,
    pub notice: Option<(String, Instant)>,
    pub pressed: Option<Hit>,
    /// While the HP Bar is held: the fraction under the finger.
    pub seek_drag: Option<f64>,
    pub hover: Option<Hit>,
    pub record_angle: f32,
    record_speed: f32,
    /// Selected physical media deck format (Vinyl, Cassette, LaserDisc, CD).
    pub media: MediaFormat,
    /// 0..1 snappy eject/load bounce animation on media switch.
    pub media_anim: f32,
    /// 0..1 slide-in animation on track change.
    pub track_anim: f32,
    /// 0..1 low-frequency bass pulse for beat-reactive accents.
    pub beat_pulse: f32,
    /// Smooth brightness multiplier (1.0 live -> 0.2 dimmed).
    pub dim_factor: f32,
    /// 0..1 shimmer flash after reaching a new Level.
    pub xp_flash: f32,
    /// Active pixel confetti particles spawned on Level Up.
    pub particles: Vec<Particle>,
    pub viz: [f32; BANDS],
    pub peaks: [f32; BANDS],
    peak_vel: [f32; BANDS],
    pub last_activity: Instant,
    pub clock: Vec<crate::clock::ClockText>,
    /// Extra clocks, already formatted, for example `Bangkok 21:05`.
    pub zones: Vec<String>,
    /// How long a paused, untouched Canvas stays bright.
    pub dim_after: Duration,
    /// Active Canvas screen.
    pub screen: Screen,
    /// Whether Spotify Account credentials are signed in.
    pub account_signed_in: bool,
    /// Whether `[spotify] playback` is enabled (owner playback supervisor).
    pub playback_enabled: bool,
    /// Persistent playback-unavailable Canvas Notice.
    pub unavailable_notice: Option<String>,
    /// Expired Soloist build Notice downloads link state.
    pub expired_build: bool,
    /// Whether touch pairing is offered on this signed-in unavailable screen.
    pub pair_allowed: bool,
    /// Persistent Setup Step or Sign In notice in the screen header.
    pub sign_in_notice: Option<String>,
    /// Text in the Client ID step's field: the current Client ID when the
    /// person came back from the Sign In Screen.
    pub setup_client_id: String,
    /// Whether the Canvas may change the Client ID; false when `[spotify]
    /// client_id` pins it.
    pub client_id_editable: bool,
    /// Text in the Soloist API Key step's field. Never drawn unmasked.
    pub setup_soloist_key: String,
    /// Whether a sign-in attempt is awaited from the browser.
    pub sign_in_pending: bool,
    /// Soloist LAN pairing instruction active screen flag.
    pub pairing_active: bool,
    /// Destructive mutation awaiting confirmation.
    pub confirmation: Option<Confirmation>,
    /// Previous screen for Back navigation from a detail/picker/editor.
    pub back_stack: Vec<Screen>,
    /// Album/artist detail metadata retained across paged catalog reads.
    pub detail_item: Option<WebItem>,
    /// Track URI pending append from the Add-to-playlist picker.
    pub pending_add_track_uri: Option<String>,
    /// Whether the Spotify desktop application is installed for OPEN SPOTIFY.
    pub spotify_installed: bool,
    /// Latest Soloist queue_changed broadcast upcoming entries (capped by Soloist).
    pub queue_upcoming: Vec<WebItem>,
    /// Latest Soloist queue_changed broadcast previous entries (capped by Soloist).
    pub queue_previous: Vec<WebItem>,
}

impl Model {
    pub fn new(palette: Palette, listening_seconds: f64, now: Instant) -> Model {
        Model {
            palette,
            player: None,
            position_us: 0,
            position_at: now,
            art: None,
            art_for: None,
            browse_art: None,
            browse_art_for: None,
            spectrum: Spectrum {
                level: [0.0; BANDS],
                silent: true,
            },
            status: None,
            listening: Listening::today(listening_seconds),
            notice: None,
            pressed: None,
            seek_drag: None,
            hover: None,
            record_angle: 0.0,
            record_speed: 0.0,
            media: MediaFormat::Vinyl,
            media_anim: 1.0,
            track_anim: 1.0,
            beat_pulse: 0.0,
            dim_factor: 1.0,
            xp_flash: 0.0,
            particles: Vec::new(),
            viz: [0.0; BANDS],
            peaks: [0.0; BANDS],
            peak_vel: [0.0; BANDS],
            last_activity: now,
            clock: Vec::new(),
            zones: Vec::new(),
            dim_after: DIM_AFTER,
            screen: Screen::SignIn,
            account_signed_in: false,
            playback_enabled: false,
            unavailable_notice: None,
            expired_build: false,
            pair_allowed: false,
            sign_in_notice: None,
            setup_client_id: String::new(),
            client_id_editable: true,
            setup_soloist_key: String::new(),
            sign_in_pending: false,
            pairing_active: false,
            confirmation: None,
            back_stack: Vec::new(),
            detail_item: None,
            pending_add_track_uri: None,
            spotify_installed: crate::spotify::service::spotify_installed(),
            queue_upcoming: Vec::new(),
            queue_previous: Vec::new(),
        }
    }

    pub fn is_playing(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|p| p.status == Playback::Playing)
    }

    /// Whether the Record is still turning (winding down after a pause).
    pub fn spinning(&self) -> bool {
        self.record_speed > 0.01
    }

    /// Whether any UI transition, particle burst or smooth dim fade is in flight.
    pub fn has_active_fx(&self, now: Instant) -> bool {
        let dim_target = if self.state(now) == State::Dimmed {
            0.2
        } else {
            1.0
        };
        self.media_anim < 0.999
            || self.track_anim < 0.999
            || self.xp_flash > 0.005
            || !self.particles.is_empty()
            || (self.dim_factor - dim_target).abs() > 0.005
            || self.peaks.iter().any(|p| *p > 0.004)
    }

    /// Switch the active physical media deck with a snappy load/eject bounce.
    pub fn set_media(&mut self, media: MediaFormat, now: Instant) {
        self.wake(now);
        if self.media != media {
            self.media = media;
            self.media_anim = 0.0;
        }
    }

    /// Cycle through Vinyl -> Cassette -> LaserDisc -> CD.
    pub fn cycle_media(&mut self, now: Instant) {
        let next = self.media.next();
        self.set_media(next, now);
    }

    fn spawn_level_up_particles(&mut self) {
        self.xp_flash = 1.0;
        self.particles.clear();
        for i in 0..28 {
            let angle = (i as f32 / 28.0) * std::f32::consts::TAU + (i % 3) as f32 * 0.17;
            let speed = 0.14 + (i % 5) as f32 * 0.055;
            self.particles.push(Particle {
                x: 0.5 + ((i % 7) as f32 - 3.0) * 0.03,
                y: 0.42,
                vx: angle.cos() * speed,
                vy: angle.sin() * speed - 0.28,
                size: if i % 3 == 0 { 6 } else { 4 },
                color_idx: i % 6,
                life: 0.85 + (i % 4) as f32 * 0.18,
            });
        }
    }

    pub fn has_track(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|p| p.track.title.is_some())
    }

    /// The Player's position now, extrapolated from the last reading.
    pub fn position_now_us(&self) -> i64 {
        let Some(player) = &self.player else {
            return 0;
        };
        if player.status != Playback::Playing {
            return self.position_us.max(0);
        }
        let elapsed = self.position_at.elapsed().as_secs_f64() * player.rate;
        (self.position_us + (elapsed * 1e6) as i64).max(0)
    }

    /// Progress through the track, 0 to 1, when the Player reports a length.
    pub fn track_progress(&self) -> Option<f64> {
        let length = self.player.as_ref()?.track.length_us?;
        if length <= 0 {
            return None;
        }
        Some((self.position_now_us() as f64 / length as f64).clamp(0.0, 1.0))
    }

    pub fn level(&self) -> (u32, f32) {
        self.listening.level()
    }

    pub fn state(&self, now: Instant) -> State {
        if !self.has_track() {
            State::Idle
        } else if !self.is_playing() && now.duration_since(self.last_activity) > self.dim_after {
            State::Dimmed
        } else {
            State::Live
        }
    }

    fn wake(&mut self, now: Instant) {
        self.last_activity = now;
    }

    /// Take one event from the pixamp-spotify worker and update the Canvas
    /// screen, browse pages, playback snapshot, or persistent notice.
    pub fn apply_worker_event(&mut self, event: &WorkerEvent, now: Instant) {
        match event.clone() {
            WorkerEvent::Account(AccountUi::SignedIn { playback_enabled }) => {
                self.account_signed_in = true;
                self.playback_enabled = playback_enabled;
                self.sign_in_pending = false;
                self.setup_soloist_key.clear();
                self.sign_in_notice = None;
                self.unavailable_notice = None;
                self.expired_build = false;
                self.pair_allowed = false;
                self.pairing_active = false;
                self.confirmation = None;
                self.pending_add_track_uri = None;
                self.back_stack.clear();
                self.detail_item = None;
                self.screen = Screen::Idle;
                if !playback_enabled {
                    self.player = None;
                    self.art = None;
                    self.art_for = None;
                    self.seek_drag = None;
                    self.pressed = None;
                }
                self.wake(now);
            }
            WorkerEvent::Account(AccountUi::SignIn {
                notice,
                client_id,
                client_id_editable,
            }) => {
                self.setup_client_id = client_id;
                self.client_id_editable = client_id_editable;
                self.sign_out(Screen::SignIn, notice, now);
            }
            WorkerEvent::Account(AccountUi::Setup { step, notice }) => {
                self.sign_in_pending = false;
                match step {
                    // Signed in: the Soloist API Key step follows Sign In.
                    SetupStep::SoloistKey => {
                        self.sign_in_notice = notice;
                        self.setup_soloist_key.clear();
                        self.confirmation = None;
                        self.pending_add_track_uri = None;
                        self.back_stack.clear();
                        self.detail_item = None;
                        self.pressed = None;
                        self.screen = Screen::Setup(step);
                        self.wake(now);
                    }
                    SetupStep::SpotifyApp | SetupStep::ClientId => {
                        self.sign_out(Screen::Setup(step), notice, now);
                    }
                }
            }
            WorkerEvent::SoloistKeySaved => {
                // Pairing follows at once; the key leaves the Canvas with it.
                self.setup_soloist_key.clear();
                self.wake(now);
            }
            WorkerEvent::Pasted { step, text } => {
                if self.screen == Screen::Setup(step)
                    && let Some(field) = self.setup_field(step)
                {
                    *field = text.chars().take(SETUP_TEXT_MAX).collect();
                    self.sign_in_notice = None;
                }
                self.wake(now);
            }
            WorkerEvent::Playback(event) => match event {
                Event::Player(snapshot) => {
                    self.apply_event(&Event::Player(snapshot.clone()), now);
                    match &self.screen {
                        Screen::Browse(_) => {}
                        Screen::SignIn | Screen::Pairing | Screen::Setup(_) => {}
                        Screen::Playback | Screen::Idle => {
                            if self.account_signed_in && self.playback_enabled {
                                if snapshot.has_track() {
                                    self.screen = Screen::Playback;
                                } else {
                                    self.screen = Screen::Idle;
                                }
                                self.unavailable_notice = None;
                                self.expired_build = false;
                                self.pair_allowed = false;
                            }
                        }
                    }
                }
                Event::Position(us, at) => {
                    self.apply_event(&Event::Position(us, at), now);
                }
                Event::Vanished => {
                    self.apply_event(&Event::Vanished, now);
                    if self.screen == Screen::Playback {
                        self.screen = Screen::Idle;
                    }
                }
                Event::Notice(text) => self.apply_event(&Event::Notice(text), now),
            },
            WorkerEvent::Notice(text) => {
                self.notice = Some((text, now));
                self.wake(now);
            }
            WorkerEvent::PlaybackUnavailable {
                notice,
                expired_build,
                pair_allowed,
            } => {
                self.unavailable_notice = Some(notice);
                self.expired_build = expired_build;
                self.pair_allowed = pair_allowed && self.account_signed_in && self.playback_enabled;
                self.pairing_active = false;
                self.confirmation = None;
                self.pending_add_track_uri = None;
                if !self.screen.is_browse() {
                    self.screen = Screen::Idle;
                    self.player = None;
                    self.art = None;
                    self.art_for = None;
                    self.seek_drag = None;
                    self.pressed = None;
                }
                self.wake(now);
            }
            WorkerEvent::Browse(payload) => {
                self.confirmation = None;
                match payload {
                    BrowsePayload::Search {
                        kind,
                        query,
                        tags,
                        limit,
                        offset,
                        page,
                    } => {
                        self.detail_item = None;
                        self.pending_add_track_uri = None;
                        self.screen = Screen::Browse(BrowseView::Search {
                            kind,
                            query,
                            tags,
                            limit,
                            offset,
                            page,
                        });
                    }
                    BrowsePayload::Library {
                        kind,
                        page_number,
                        limit,
                        page,
                    } => {
                        self.detail_item = None;
                        self.pending_add_track_uri = None;
                        self.screen = Screen::Browse(BrowseView::Library {
                            kind,
                            page: page_number,
                            limit,
                            data: page,
                        });
                    }
                    BrowsePayload::Queue {
                        page_number,
                        limit,
                        items,
                        has_next,
                    } => {
                        self.detail_item = None;
                        self.pending_add_track_uri = None;
                        self.screen = Screen::Browse(BrowseView::Queue {
                            page: page_number,
                            limit,
                            items,
                            has_next,
                        });
                    }
                    BrowsePayload::AlbumTracks {
                        album_id,
                        page_number,
                        limit,
                        page,
                    } => {
                        let album = self.detail_item.clone().filter(|item| item.id == album_id);
                        self.screen = Screen::Browse(BrowseView::Album {
                            album_id,
                            page: page_number,
                            limit,
                            tracks: page,
                            album,
                        });
                    }
                    BrowsePayload::ArtistAlbums {
                        artist_id,
                        page_number,
                        limit,
                        page,
                    } => {
                        let artist = self.detail_item.clone().filter(|item| item.id == artist_id);
                        self.pending_add_track_uri = None;
                        self.screen = Screen::Browse(BrowseView::Artist {
                            artist_id,
                            page: page_number,
                            limit,
                            albums: page,
                            artist,
                        });
                    }
                    BrowsePayload::Playlist {
                        playlist_id,
                        page_number,
                        limit,
                        detail,
                    } => {
                        self.pending_add_track_uri = None;
                        self.screen = Screen::Browse(BrowseView::Playlist {
                            playlist_id,
                            page: page_number,
                            limit,
                            detail,
                        });
                    }
                    BrowsePayload::OwnPlaylists {
                        page_number,
                        limit,
                        page,
                    } => {
                        self.screen = Screen::Browse(BrowseView::OwnPlaylistsPicker {
                            page: page_number,
                            limit,
                            data: page,
                        });
                    }
                }
                self.wake(now);
            }
            WorkerEvent::PairingStarted => {
                self.screen = Screen::Pairing;
                self.pairing_active = true;
                self.unavailable_notice = None;
                self.expired_build = false;
                self.confirmation = None;
                self.pending_add_track_uri = None;
                self.back_stack.clear();
                self.detail_item = None;
                self.wake(now);
            }
            WorkerEvent::PairingCancelled {
                notice,
                pair_allowed,
            } => {
                self.pairing_active = false;
                self.screen = Screen::Idle;
                self.unavailable_notice = Some(notice);
                self.expired_build = false;
                self.pair_allowed = pair_allowed && self.account_signed_in && self.playback_enabled;
                self.confirmation = None;
                self.pending_add_track_uri = None;
                self.back_stack.clear();
                self.detail_item = None;
                self.player = None;
                self.art = None;
                self.art_for = None;
                self.browse_art = None;
                self.browse_art_for = None;
                self.seek_drag = None;
                self.pressed = None;
                self.wake(now);
            }
            WorkerEvent::PairingFailed {
                notice,
                expired_build,
                pair_allowed,
            } => {
                self.pairing_active = false;
                self.screen = Screen::Idle;
                self.unavailable_notice = Some(notice);
                self.expired_build = expired_build;
                self.pair_allowed = pair_allowed && self.account_signed_in && self.playback_enabled;
                self.confirmation = None;
                self.pending_add_track_uri = None;
                self.back_stack.clear();
                self.detail_item = None;
                self.player = None;
                self.art = None;
                self.art_for = None;
                self.browse_art = None;
                self.browse_art_for = None;
                self.seek_drag = None;
                self.pressed = None;
                self.wake(now);
            }
            WorkerEvent::PairingSucceeded => {
                self.pairing_active = false;
                self.screen = Screen::Idle;
                self.unavailable_notice = None;
                self.expired_build = false;
                self.pair_allowed = false;
                self.confirmation = None;
                self.pending_add_track_uri = None;
                self.back_stack.clear();
                self.detail_item = None;
                self.wake(now);
            }
            WorkerEvent::PlaylistCreated(item) => {
                self.pending_add_track_uri = None;
                let playlist_id = item.id.clone();
                self.screen = Screen::Browse(BrowseView::Playlist {
                    playlist_id,
                    page: 0,
                    limit: 5,
                    detail: PlaylistDetail {
                        playlist: item,
                        snapshot_id: None,
                        items: WebPage::default(),
                        total_items: Some(0),
                    },
                });
                self.wake(now);
            }
            WorkerEvent::PlaylistEdited {
                playlist_id,
                snapshot_id,
            } => {
                if let Screen::Browse(BrowseView::Playlist {
                    playlist_id: current,
                    detail,
                    ..
                }) = &mut self.screen
                    && current == &playlist_id
                {
                    detail.snapshot_id = snapshot_id;
                }
                self.wake(now);
            }
            WorkerEvent::PlaylistItemAdded { playlist_id, uri } => {
                if self.pending_add_track_uri.as_deref() == Some(uri.as_str()) {
                    self.pending_add_track_uri = None;
                }
                if let Screen::Browse(BrowseView::Playlist {
                    playlist_id: current,
                    detail,
                    ..
                }) = &mut self.screen
                    && current == &playlist_id
                {
                    detail.snapshot_id = None;
                }
                self.wake(now);
            }
            WorkerEvent::PlaylistItemRemoved { playlist_id, uri } => {
                if let Screen::Browse(BrowseView::Playlist {
                    playlist_id: current,
                    detail,
                    ..
                }) = &mut self.screen
                    && current == &playlist_id
                {
                    detail.items.items.retain(|item| item.uri != uri);
                    detail.snapshot_id = None;
                }
                self.wake(now);
            }
            WorkerEvent::PlaylistItemMoved { playlist_id } => {
                if let Screen::Browse(BrowseView::Playlist {
                    playlist_id: current,
                    detail,
                    ..
                }) = &mut self.screen
                    && current == &playlist_id
                {
                    detail.snapshot_id = None;
                }
                self.wake(now);
            }
            WorkerEvent::PlaylistCleared { playlist_id } => {
                if let Screen::Browse(BrowseView::Playlist {
                    playlist_id: current,
                    detail,
                    ..
                }) = &mut self.screen
                    && current == &playlist_id
                {
                    detail.items.items.clear();
                    detail.total_items = Some(0);
                    detail.snapshot_id = None;
                }
                self.wake(now);
            }
            WorkerEvent::ItemSaved { uri, saved } => {
                self.annotate_saved(&uri, saved);
                self.wake(now);
            }
            WorkerEvent::QueueBroadcast { upcoming, previous } => {
                self.queue_upcoming = upcoming.clone();
                self.queue_previous = previous;
                if let Screen::Browse(BrowseView::Queue {
                    page,
                    items,
                    has_next,
                    ..
                }) = &mut self.screen
                    && *page == 0
                {
                    *items = upcoming;
                    *has_next = false;
                }
                self.wake(now);
            }
        }
    }

    /// Mark an item URI saved/followed in every visible page/detail.
    fn annotate_saved(&mut self, uri: &str, saved: bool) {
        fn annotate(items: &mut [WebItem], uri: &str, saved: bool) {
            for item in items {
                if item.uri == uri {
                    item.saved = Some(saved);
                }
            }
        }
        match &mut self.screen {
            Screen::Browse(BrowseView::Search { page, .. }) => {
                annotate(&mut page.items, uri, saved)
            }
            Screen::Browse(BrowseView::Library { data, .. }) => {
                annotate(&mut data.items, uri, saved)
            }
            Screen::Browse(BrowseView::Queue { items, .. }) => annotate(items, uri, saved),
            Screen::Browse(BrowseView::Album { tracks, album, .. }) => {
                annotate(&mut tracks.items, uri, saved);
                if let Some(item) = album
                    && item.uri == uri
                {
                    item.saved = Some(saved);
                }
            }
            Screen::Browse(BrowseView::Artist { albums, artist, .. }) => {
                annotate(&mut albums.items, uri, saved);
                if let Some(item) = artist
                    && item.uri == uri
                {
                    item.saved = Some(saved);
                }
            }
            Screen::Browse(BrowseView::Playlist { detail, .. }) => {
                annotate(&mut detail.items.items, uri, saved);
                if detail.playlist.uri == uri {
                    detail.playlist.saved = Some(saved);
                }
            }
            Screen::Browse(BrowseView::TrackDetail { track }) => {
                if track.uri == uri {
                    track.saved = Some(saved);
                }
            }
            Screen::Browse(BrowseView::OwnPlaylistsPicker { data, .. }) => {
                annotate(&mut data.items, uri, saved);
            }
            Screen::Browse(BrowseView::PlaylistEditor(_)) => {}
            Screen::SignIn
            | Screen::Idle
            | Screen::Playback
            | Screen::Pairing
            | Screen::Setup(_) => {}
        }
        annotate(&mut self.queue_upcoming, uri, saved);
    }

    /// Append one ASCII keyboard character to the active query or playlist
    /// editor field. Only Latin letters, digits, space, hyphen and apostrophe
    /// are accepted; other characters (including Thai) are ignored.
    pub fn keyboard_char(&mut self, ch: char) {
        if !is_query_char(ch) {
            return;
        }
        match &mut self.screen {
            Screen::Browse(BrowseView::Search { query, .. }) => {
                if query.chars().count() < SEARCH_QUERY_MAX {
                    query.push(ch);
                }
            }
            Screen::Browse(BrowseView::PlaylistEditor(editor)) => {
                let field = editor.active_text_mut();
                if field.chars().count() < SEARCH_QUERY_MAX {
                    field.push(ch);
                }
            }
            Screen::Setup(step) => {
                let step = *step;
                if let Some(field) = self.setup_field(step)
                    && field.chars().count() < SETUP_TEXT_MAX
                {
                    field.push(ch);
                    self.sign_in_notice = None;
                }
            }
            _ => {}
        }
    }

    /// One backspace deletes the last character of the active query/editor.
    pub fn keyboard_backspace(&mut self) {
        match &mut self.screen {
            Screen::Browse(BrowseView::Search { query, .. }) => {
                query.pop();
            }
            Screen::Browse(BrowseView::PlaylistEditor(editor)) => {
                editor.active_text_mut().pop();
            }
            Screen::Setup(step) => {
                let step = *step;
                if let Some(field) = self.setup_field(step) {
                    field.pop();
                    self.sign_in_notice = None;
                }
            }
            _ => {}
        }
    }

    /// Submit the active query or playlist editor. Returns the UiCommand to
    /// send, or None when required input is blank.
    pub fn keyboard_submit(&mut self) -> Option<UiCommand> {
        match &mut self.screen {
            Screen::Browse(BrowseView::Search {
                kind,
                query,
                tags,
                limit,
                offset,
                ..
            }) => {
                let trimmed = query.trim();
                if trimmed.is_empty() && !tags.new && !tags.hipster {
                    self.notice = Some((
                        "Enter a Spotify search query or choose a tag filter".into(),
                        self.last_activity,
                    ));
                    return None;
                }
                // A newly submitted query starts at the first result page.
                *offset = 0;
                Some(UiCommand::SearchPage {
                    kind: *kind,
                    query: query.clone(),
                    tags: *tags,
                    limit: (*limit).clamp(1, 10),
                    offset: 0,
                })
            }
            Screen::Browse(BrowseView::PlaylistEditor(editor)) => {
                let name = editor.name.trim().to_owned();
                if name.is_empty() {
                    self.notice = Some(("Playlist name is required".into(), self.last_activity));
                    return None;
                }
                if editor.public && editor.collaborative {
                    editor.collaborative = false;
                }
                let description = {
                    let trimmed = editor.description.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_owned())
                    }
                };
                match editor.playlist_id.clone() {
                    None => Some(UiCommand::CreatePlaylist {
                        name,
                        description,
                        public: editor.public,
                        collaborative: editor.collaborative,
                    }),
                    Some(playlist_id) => Some(UiCommand::EditPlaylist {
                        playlist_id,
                        name,
                        description,
                        public: Some(editor.public),
                        collaborative: Some(editor.collaborative),
                    }),
                }
            }
            Screen::Setup(step) => {
                let step = *step;
                self.setup_next(step).into_iter().next()
            }
            _ => None,
        }
    }

    /// The Setup Step's field the touch keyboard and PASTE edit.
    fn setup_field(&mut self, step: SetupStep) -> Option<&mut String> {
        match step {
            SetupStep::ClientId => Some(&mut self.setup_client_id),
            SetupStep::SoloistKey => Some(&mut self.setup_soloist_key),
            SetupStep::SpotifyApp => None,
        }
    }

    /// Whether NEXT on the current Setup Screen has what the step needs.
    pub fn setup_next_ready(&self) -> bool {
        match &self.screen {
            Screen::Setup(SetupStep::SpotifyApp) => true,
            Screen::Setup(SetupStep::ClientId) => {
                crate::config::is_client_id(self.setup_client_id.trim())
            }
            Screen::Setup(SetupStep::SoloistKey) => !self.setup_soloist_key.trim().is_empty(),
            _ => false,
        }
    }

    /// NEXT, or the keyboard's submit, on `step`: move on to the next Setup
    /// Step, or hand the entered text to the worker once the step is complete.
    fn setup_next(&mut self, step: SetupStep) -> Vec<UiCommand> {
        if self.screen != Screen::Setup(step) || !self.setup_next_ready() {
            return Vec::new();
        }
        match step {
            SetupStep::SpotifyApp => {
                self.sign_in_notice = None;
                self.screen = Screen::Setup(SetupStep::ClientId);
                Vec::new()
            }
            SetupStep::ClientId => vec![UiCommand::SaveClientId {
                client_id: self.setup_client_id.trim().to_owned(),
            }],
            SetupStep::SoloistKey => vec![UiCommand::SaveSoloistKey {
                key: self.setup_soloist_key.trim().to_owned(),
            }],
        }
    }

    /// BACK on a Setup Screen: Sign In returns to Client ID, giving up a
    /// sign-in attempt still awaited, and Client ID returns to Spotify App.
    /// A Client ID pinned in config has no step to return to.
    fn setup_back(&mut self) -> Option<Vec<UiCommand>> {
        let previous = match &self.screen {
            Screen::SignIn if self.client_id_editable => SetupStep::ClientId,
            Screen::Setup(SetupStep::ClientId) => SetupStep::SpotifyApp,
            _ => return None,
        };
        let commands = if self.sign_in_pending {
            vec![UiCommand::CancelSignIn]
        } else {
            Vec::new()
        };
        self.sign_in_pending = false;
        self.sign_in_notice = None;
        self.screen = Screen::Setup(previous);
        Some(commands)
    }

    /// No Account is signed in: drop everything a session held and show
    /// `screen`, which carries `notice` in its header.
    fn sign_out(&mut self, screen: Screen, notice: Option<String>, now: Instant) {
        self.account_signed_in = false;
        self.playback_enabled = false;
        self.sign_in_pending = false;
        self.sign_in_notice = notice;
        self.unavailable_notice = None;
        self.expired_build = false;
        self.pair_allowed = false;
        self.pairing_active = false;
        self.setup_soloist_key.clear();
        self.confirmation = None;
        self.pending_add_track_uri = None;
        self.back_stack.clear();
        self.detail_item = None;
        self.screen = screen;
        self.player = None;
        self.art = None;
        self.art_for = None;
        self.browse_art = None;
        self.browse_art_for = None;
        self.seek_drag = None;
        self.pressed = None;
        self.wake(now);
    }

    /// Activate a playground field, toggle playlist privacy/collaboration, or
    /// perform a screen touch hit. Playback transport hits still use [`press`].
    pub fn press_screen(&mut self, hit: Hit, now: Instant) -> Vec<UiCommand> {
        self.wake(now);
        if !matches!(
            hit,
            Hit::Prev | Hit::Play | Hit::Next | Hit::Shuffle | Hit::Repeat | Hit::Hp
        ) {
            self.pressed = Some(hit);
        }
        match hit {
            Hit::SignIn => {
                if matches!(self.screen, Screen::SignIn)
                    && !self.account_signed_in
                    && !self.sign_in_pending
                {
                    self.sign_in_pending = true;
                    vec![UiCommand::SignIn]
                } else {
                    Vec::new()
                }
            }
            Hit::Logout => {
                let logout_shown = match &self.screen {
                    Screen::Browse(_) => self.confirmation.is_none(),
                    Screen::Playback | Screen::Idle => true,
                    Screen::SignIn | Screen::Pairing | Screen::Setup(_) => false,
                };
                if self.account_signed_in && logout_shown {
                    vec![UiCommand::Logout]
                } else {
                    Vec::new()
                }
            }
            Hit::Pair => {
                if matches!(self.screen, Screen::Idle)
                    && self.account_signed_in
                    && self.playback_enabled
                    && self.pair_allowed
                {
                    vec![UiCommand::Pair]
                } else {
                    Vec::new()
                }
            }
            Hit::CancelPair => {
                if matches!(self.screen, Screen::Pairing) {
                    vec![UiCommand::CancelPair]
                } else {
                    Vec::new()
                }
            }
            Hit::SoloistKey => {
                if !matches!(self.screen, Screen::Idle)
                    || !self.account_signed_in
                    || !self.playback_enabled
                {
                    return Vec::new();
                }
                if self.expired_build {
                    vec![UiCommand::OpenUrl(
                        crate::spotify::soloist::DOWNLOADS_URL.into(),
                    )]
                } else if self.pair_allowed {
                    // The Idle Screen's way back into Setup: replace the key.
                    self.sign_in_notice = None;
                    self.setup_soloist_key.clear();
                    self.screen = Screen::Setup(SetupStep::SoloistKey);
                    Vec::new()
                } else {
                    Vec::new()
                }
            }
            Hit::SetupNext => match &self.screen {
                Screen::Setup(step) => self.setup_next(*step),
                _ => Vec::new(),
            },
            Hit::Paste => match &self.screen {
                Screen::Setup(step @ (SetupStep::ClientId | SetupStep::SoloistKey)) => {
                    vec![UiCommand::Paste { step: *step }]
                }
                _ => Vec::new(),
            },
            Hit::Skip => {
                if matches!(self.screen, Screen::Setup(SetupStep::SoloistKey)) {
                    self.setup_soloist_key.clear();
                    self.sign_in_notice = None;
                    self.screen = Screen::Idle;
                    vec![UiCommand::SkipSoloistKey]
                } else {
                    Vec::new()
                }
            }
            Hit::OpenAppDashboard => {
                if matches!(self.screen, Screen::Setup(SetupStep::SpotifyApp)) {
                    vec![UiCommand::OpenUrl(
                        crate::spotify::service::CREATE_APP_URL.into(),
                    )]
                } else {
                    Vec::new()
                }
            }
            Hit::OpenSoloistDashboard => {
                if matches!(self.screen, Screen::Setup(SetupStep::SoloistKey)) {
                    vec![UiCommand::OpenUrl(
                        crate::spotify::soloist::DASHBOARD_URL.into(),
                    )]
                } else {
                    Vec::new()
                }
            }
            Hit::CopyUri => {
                if matches!(self.screen, Screen::Setup(SetupStep::SpotifyApp)) {
                    vec![UiCommand::CopyText(
                        crate::spotify::auth::REGISTERED_REDIRECT_URI.into(),
                    )]
                } else {
                    Vec::new()
                }
            }
            Hit::LinkBack => vec![UiCommand::OpenSpotify {
                installed: self.spotify_installed,
            }],
            Hit::PlaybackTab => {
                if matches!(
                    self.screen,
                    Screen::Browse(
                        BrowseView::Search { .. }
                            | BrowseView::Library { .. }
                            | BrowseView::Queue { .. }
                    )
                ) {
                    self.back_stack.clear();
                    self.detail_item = None;
                    self.confirmation = None;
                    self.screen = if self.account_signed_in
                        && self.playback_enabled
                        && self.player.as_ref().is_some_and(Snapshot::has_track)
                    {
                        Screen::Playback
                    } else {
                        Screen::Idle
                    };
                }
                Vec::new()
            }
            Hit::BrowseTab(tab) => {
                if matches!(
                    self.screen,
                    Screen::Browse(_) | Screen::Playback | Screen::Idle
                ) {
                    self.open_browse_tab(tab)
                } else {
                    Vec::new()
                }
            }
            Hit::MusicTab(kind) => self.search_kind(kind),
            Hit::TagNew => self.search_tag(true),
            Hit::TagHipster => self.search_tag(false),
            Hit::BrowseItem(index) => self.open_browse_item(index),
            Hit::PagePrev => self.page_prev(),
            Hit::PageNext => self.page_next(),
            Hit::PageSize(size) => self.page_size(size),
            Hit::Back => {
                if let Some(commands) = self.setup_back() {
                    return commands;
                }
                if !self.screen.is_browse() {
                    return Vec::new();
                }
                let leaving_picker = matches!(
                    self.screen,
                    Screen::Browse(BrowseView::OwnPlaylistsPicker { .. })
                );
                if let Some(previous) = self.back_stack.pop() {
                    self.screen = previous;
                    if leaving_picker {
                        self.pending_add_track_uri = None;
                    }
                    if self.screen.is_browse() {
                        self.confirmation = None;
                    }
                } else {
                    self.open_browse_tab(BrowseTab::Search);
                }
                Vec::new()
            }
            Hit::Key(ch) => {
                self.keyboard_char(ch);
                Vec::new()
            }
            Hit::Backspace => {
                self.keyboard_backspace();
                Vec::new()
            }
            Hit::Submit => self.keyboard_submit().into_iter().collect(),
            Hit::EditorName => {
                if let Screen::Browse(BrowseView::PlaylistEditor(editor)) = &mut self.screen {
                    editor.active_field = EditorField::Name;
                }
                Vec::new()
            }
            Hit::EditorDescription => {
                if let Screen::Browse(BrowseView::PlaylistEditor(editor)) = &mut self.screen {
                    editor.active_field = EditorField::Description;
                }
                Vec::new()
            }
            Hit::TogglePublic => {
                if let Screen::Browse(BrowseView::PlaylistEditor(editor)) = &mut self.screen {
                    editor.public = !editor.public;
                    if editor.public {
                        editor.collaborative = false;
                    }
                }
                Vec::new()
            }
            Hit::ToggleCollaborative => {
                if let Screen::Browse(BrowseView::PlaylistEditor(editor)) = &mut self.screen {
                    if editor.public {
                        editor.collaborative = false;
                    } else {
                        editor.collaborative = !editor.collaborative;
                    }
                }
                Vec::new()
            }
            Hit::TrackPlay => self.track_uri_action(|uri| UiCommand::PlayUri { uri }),
            Hit::TrackQueue => self.track_uri_action(|uri| UiCommand::AddToQueue { uri }),
            Hit::TrackAddPlaylist => self.open_own_playlists_picker(),
            Hit::TrackSaveToggle => self.saved_item_action(true),
            Hit::TrackRemoveToggle => self.saved_item_action(false),
            Hit::AlbumPlay => self.album_uri_action(|uri| UiCommand::PlayUri { uri }),
            Hit::AlbumSaveToggle => self.saved_item_action(true),
            Hit::AlbumRemoveToggle => self.saved_item_action(false),
            Hit::ArtistFollowToggle => self.follow_action(true),
            Hit::ArtistUnfollowToggle => self.follow_action(false),
            Hit::PlaylistPlay => self.playlist_uri_action(|uri| UiCommand::PlayUri { uri }),
            Hit::PlaylistSaveToggle => self.playlist_save_action(),
            Hit::PlaylistRemoveToggle => self.playlist_remove_action(),
            Hit::PlaylistEdit => self.edit_playlist_action(),
            Hit::PlaylistDelete => self.confirm_playlist_delete(),
            Hit::PlaylistClear => self.confirm_playlist_clear(),
            Hit::PlaylistItemRemove(index) => self.confirm_playlist_item_remove(index),
            Hit::PlaylistItemMoveUp(index) => self.move_playlist_item(index, true),
            Hit::PlaylistItemMoveDown(index) => self.move_playlist_item(index, false),
            Hit::CreatePlaylist => self.open_create_editor(),
            Hit::EditOwnPlaylist(index) => self.open_edit_editor(index),
            Hit::Confirm => {
                if self.screen.is_browse() {
                    self.confirmation
                        .take()
                        .map(|confirm| vec![confirm.action])
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            }
            Hit::ConfirmCancel => {
                if self.screen.is_browse() {
                    self.confirmation = None;
                }
                Vec::new()
            }
            Hit::MediaFormat(format) => {
                self.set_media(format, now);
                Vec::new()
            }
            Hit::MediaCycle => {
                self.cycle_media(now);
                Vec::new()
            }
            Hit::Prev | Hit::Play | Hit::Next | Hit::Shuffle | Hit::Repeat | Hit::Hp => Vec::new(),
        }
    }

    fn track_uri_action(&self, make: impl FnOnce(String) -> UiCommand) -> Vec<UiCommand> {
        match &self.screen {
            Screen::Browse(BrowseView::TrackDetail { track }) => {
                vec![make(track.uri.clone())]
            }
            _ => Vec::new(),
        }
    }

    fn album_uri_action(&self, make: impl FnOnce(String) -> UiCommand) -> Vec<UiCommand> {
        match &self.screen {
            Screen::Browse(BrowseView::Album {
                album: Some(item), ..
            }) => {
                vec![make(item.uri.clone())]
            }
            _ => Vec::new(),
        }
    }

    fn playlist_uri_action(&self, make: impl FnOnce(String) -> UiCommand) -> Vec<UiCommand> {
        match &self.screen {
            Screen::Browse(BrowseView::Playlist { detail, .. }) => {
                vec![make(detail.playlist.uri.clone())]
            }
            _ => Vec::new(),
        }
    }

    fn saved_item_action(&mut self, save: bool) -> Vec<UiCommand> {
        let uri = match &self.screen {
            Screen::Browse(BrowseView::TrackDetail { track }) => Some(track.uri.clone()),
            Screen::Browse(BrowseView::Album {
                album: Some(item), ..
            }) => Some(item.uri.clone()),
            _ => None,
        };
        let Some(uri) = uri else {
            return Vec::new();
        };
        if save {
            vec![UiCommand::SaveLibrary { uris: vec![uri] }]
        } else {
            self.confirmation = Some(Confirmation {
                prompt: format!("Remove {uri} from Library?"),
                action: UiCommand::RemoveLibrary { uris: vec![uri] },
            });
            Vec::new()
        }
    }

    fn follow_action(&mut self, follow: bool) -> Vec<UiCommand> {
        let uri = match &self.screen {
            Screen::Browse(BrowseView::Artist {
                artist: Some(item), ..
            }) => Some(item.uri.clone()),
            _ => None,
        };
        let Some(uri) = uri else {
            return Vec::new();
        };
        if follow {
            vec![UiCommand::SaveLibrary { uris: vec![uri] }]
        } else {
            self.confirmation = Some(Confirmation {
                prompt: format!("Unfollow artist {uri}?"),
                action: UiCommand::RemoveLibrary { uris: vec![uri] },
            });
            Vec::new()
        }
    }

    fn playlist_save_action(&self) -> Vec<UiCommand> {
        match &self.screen {
            Screen::Browse(BrowseView::Playlist { detail, .. }) => vec![UiCommand::SaveLibrary {
                uris: vec![detail.playlist.uri.clone()],
            }],
            _ => Vec::new(),
        }
    }

    fn playlist_remove_action(&mut self) -> Vec<UiCommand> {
        let uri = match &self.screen {
            Screen::Browse(BrowseView::Playlist { detail, .. }) => {
                Some(detail.playlist.uri.clone())
            }
            _ => None,
        };
        if let Some(uri) = uri {
            self.confirmation = Some(Confirmation {
                prompt: format!("Unfollow playlist {uri}?"),
                action: UiCommand::RemoveLibrary { uris: vec![uri] },
            });
        }
        Vec::new()
    }

    fn edit_playlist_action(&mut self) -> Vec<UiCommand> {
        let item = match &self.screen {
            Screen::Browse(BrowseView::Playlist { detail, .. }) => Some(detail.playlist.clone()),
            _ => None,
        };
        if let Some(item) = item {
            self.back_stack.push(self.screen.clone());
            self.screen = Screen::Browse(BrowseView::PlaylistEditor(PlaylistEditor::edit(&item)));
        }
        Vec::new()
    }

    fn confirm_playlist_delete(&mut self) -> Vec<UiCommand> {
        let uri = match &self.screen {
            Screen::Browse(BrowseView::Playlist { detail, .. }) => {
                Some(detail.playlist.uri.clone())
            }
            _ => None,
        };
        if let Some(uri) = uri {
            self.confirmation = Some(Confirmation {
                prompt: format!("Delete/unfollow playlist {uri}?"),
                action: UiCommand::RemoveLibrary { uris: vec![uri] },
            });
        }
        Vec::new()
    }

    fn confirm_playlist_clear(&mut self) -> Vec<UiCommand> {
        let Some(playlist_id) = (match &self.screen {
            Screen::Browse(BrowseView::Playlist {
                playlist_id,
                detail,
                ..
            }) => Some((playlist_id.clone(), detail.playlist.name.clone())),
            _ => None,
        }) else {
            return Vec::new();
        };
        let (playlist_id, name) = playlist_id;
        self.confirmation = Some(Confirmation {
            prompt: format!("Clear playlist {name}? All items will be replaced."),
            action: UiCommand::PlaylistClearItems { playlist_id },
        });
        Vec::new()
    }

    fn confirm_playlist_item_remove(&mut self, index: usize) -> Vec<UiCommand> {
        let data = match &self.screen {
            Screen::Browse(BrowseView::Playlist {
                playlist_id,
                detail,
                ..
            }) => detail.items.items.get(index).map(|item| {
                (
                    playlist_id.clone(),
                    item.name.clone(),
                    item.uri.clone(),
                    detail.snapshot_id.clone(),
                )
            }),
            _ => None,
        };
        if let Some((playlist_id, name, uri, snapshot_id)) = data {
            self.confirmation = Some(Confirmation {
                prompt: format!("Remove {name} from playlist?"),
                action: UiCommand::PlaylistRemoveItem {
                    playlist_id,
                    uri,
                    snapshot_id,
                },
            });
        }
        Vec::new()
    }

    fn move_playlist_item(&mut self, index: usize, up: bool) -> Vec<UiCommand> {
        let data = match &self.screen {
            Screen::Browse(BrowseView::Playlist {
                playlist_id,
                detail,
                ..
            }) => {
                let Some(item) = detail.items.items.get(index) else {
                    return Vec::new();
                };
                let raw_index = item.playlist_index.unwrap_or(index);
                let total_items = detail.total_items.unwrap_or(detail.items.items.len());
                if up && raw_index == 0 {
                    return Vec::new();
                }
                if !up && raw_index + 1 >= total_items.max(1) {
                    return Vec::new();
                }
                Some((
                    playlist_id.clone(),
                    raw_index,
                    total_items,
                    detail.snapshot_id.clone(),
                ))
            }
            _ => None,
        };
        let Some((playlist_id, raw_index, total_items, snapshot_id)) = data else {
            return Vec::new();
        };
        vec![UiCommand::PlaylistMoveItem {
            playlist_id,
            index: raw_index,
            total_items,
            up,
            snapshot_id,
        }]
    }

    fn open_own_playlists_picker(&mut self) -> Vec<UiCommand> {
        let uri = match &self.screen {
            Screen::Browse(BrowseView::TrackDetail { track }) => track.uri.clone(),
            _ => return Vec::new(),
        };
        self.pending_add_track_uri = Some(uri);
        self.back_stack.push(self.screen.clone());
        self.screen = Screen::Browse(BrowseView::OwnPlaylistsPicker {
            page: 0,
            limit: 5,
            data: WebPage::default(),
        });
        vec![UiCommand::OwnPlaylistsPicker { page: 0, limit: 5 }]
    }

    fn open_create_editor(&mut self) -> Vec<UiCommand> {
        self.back_stack.push(self.screen.clone());
        self.screen = Screen::Browse(BrowseView::PlaylistEditor(PlaylistEditor::create()));
        Vec::new()
    }

    fn open_edit_editor(&mut self, index: usize) -> Vec<UiCommand> {
        let item = match &self.screen {
            Screen::Browse(BrowseView::OwnPlaylistsPicker { data, .. }) => {
                data.items.get(index).cloned()
            }
            _ => None,
        };
        if let Some(item) = item {
            self.back_stack.push(self.screen.clone());
            self.screen = Screen::Browse(BrowseView::PlaylistEditor(PlaylistEditor::edit(&item)));
        }
        Vec::new()
    }

    fn open_browse_tab(&mut self, tab: BrowseTab) -> Vec<UiCommand> {
        if !self.account_signed_in {
            return Vec::new();
        }
        self.back_stack.clear();
        self.detail_item = None;
        self.confirmation = None;
        self.pending_add_track_uri = None;
        match tab {
            BrowseTab::Search => {
                self.screen = Screen::Browse(BrowseView::Search {
                    kind: MusicKind::Track,
                    query: String::new(),
                    tags: SearchTags::default(),
                    limit: 5,
                    offset: 0,
                    page: WebPage::default(),
                });
                Vec::new()
            }
            BrowseTab::Library => {
                self.screen = Screen::Browse(BrowseView::Library {
                    kind: MusicKind::Track,
                    page: 0,
                    limit: 5,
                    data: WebPage::default(),
                });
                vec![UiCommand::LibraryPage {
                    kind: MusicKind::Track,
                    page: 0,
                    limit: 5,
                }]
            }
            BrowseTab::Queue => {
                self.screen = Screen::Browse(BrowseView::Queue {
                    page: 0,
                    limit: 5,
                    items: Vec::new(),
                    has_next: false,
                });
                vec![UiCommand::QueuePage { page: 0, limit: 5 }]
            }
        }
    }

    fn search_kind(&mut self, kind: MusicKind) -> Vec<UiCommand> {
        match &mut self.screen {
            Screen::Browse(BrowseView::Search {
                kind: current,
                query,
                tags,
                limit,
                offset,
                ..
            }) => {
                *current = kind;
                let query = query.clone();
                let tags = *tags;
                let clamped_limit = (*limit).clamp(1, 10);
                let clamped_offset = (*offset).min(1000u32.saturating_sub(clamped_limit));
                *limit = clamped_limit;
                *offset = clamped_offset;
                vec![UiCommand::SearchPage {
                    kind,
                    query,
                    tags,
                    limit: clamped_limit,
                    offset: clamped_offset,
                }]
            }
            Screen::Browse(BrowseView::Library {
                kind: current,
                page,
                limit,
                ..
            }) => {
                *current = kind;
                vec![UiCommand::LibraryPage {
                    kind,
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            _ => Vec::new(),
        }
    }

    fn search_tag(&mut self, new_tag: bool) -> Vec<UiCommand> {
        if let Screen::Browse(BrowseView::Search {
            kind,
            query,
            tags,
            limit,
            offset,
            ..
        }) = &mut self.screen
        {
            if new_tag {
                tags.new = !tags.new;
            } else {
                tags.hipster = !tags.hipster;
            }
            return vec![UiCommand::SearchPage {
                kind: *kind,
                query: query.clone(),
                tags: *tags,
                limit: (*limit).clamp(1, 10),
                offset: (*offset).min(1000u32.saturating_sub((*limit).clamp(1, 10))),
            }];
        }
        Vec::new()
    }

    fn page_prev(&mut self) -> Vec<UiCommand> {
        match &mut self.screen {
            Screen::Browse(BrowseView::Search {
                kind,
                query,
                tags,
                limit,
                offset,
                ..
            }) => {
                let clamped_limit = (*limit).clamp(1, 10);
                *limit = clamped_limit;
                let new_offset = (*offset).saturating_sub(clamped_limit);
                *offset = new_offset;
                vec![UiCommand::SearchPage {
                    kind: *kind,
                    query: query.clone(),
                    tags: *tags,
                    limit: clamped_limit,
                    offset: new_offset,
                }]
            }
            Screen::Browse(BrowseView::Library {
                kind, page, limit, ..
            }) => {
                *page = page.saturating_sub(1);
                vec![UiCommand::LibraryPage {
                    kind: *kind,
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::Queue { page, limit, .. }) => {
                *page = page.saturating_sub(1);
                vec![UiCommand::QueuePage {
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::Album {
                album_id,
                page,
                limit,
                ..
            }) => {
                *page = page.saturating_sub(1);
                vec![UiCommand::AlbumTracks {
                    album_id: album_id.clone(),
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::Artist {
                artist_id,
                page,
                limit,
                ..
            }) => {
                *page = page.saturating_sub(1);
                vec![UiCommand::ArtistAlbums {
                    artist_id: artist_id.clone(),
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::Playlist {
                playlist_id,
                page,
                limit,
                ..
            }) => {
                *page = page.saturating_sub(1);
                vec![UiCommand::PlaylistDetail {
                    playlist_id: playlist_id.clone(),
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::OwnPlaylistsPicker { page, limit, .. }) => {
                *page = page.saturating_sub(1);
                vec![UiCommand::OwnPlaylistsPicker {
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            _ => Vec::new(),
        }
    }

    fn page_next(&mut self) -> Vec<UiCommand> {
        match &mut self.screen {
            Screen::Browse(BrowseView::Search {
                kind,
                query,
                tags,
                limit,
                offset,
                ..
            }) => {
                let clamped_limit = (*limit).clamp(1, 10);
                *limit = clamped_limit;
                let new_offset = (*offset)
                    .saturating_add(clamped_limit)
                    .min(1000u32.saturating_sub(clamped_limit));
                *offset = new_offset;
                vec![UiCommand::SearchPage {
                    kind: *kind,
                    query: query.clone(),
                    tags: *tags,
                    limit: clamped_limit,
                    offset: new_offset,
                }]
            }
            Screen::Browse(BrowseView::Library {
                kind, page, limit, ..
            }) => {
                *page = (*page).saturating_add(1);
                vec![UiCommand::LibraryPage {
                    kind: *kind,
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::Queue { page, limit, .. }) => {
                *page = (*page).saturating_add(1);
                vec![UiCommand::QueuePage {
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::Album {
                album_id,
                page,
                limit,
                ..
            }) => {
                *page = (*page).saturating_add(1);
                vec![UiCommand::AlbumTracks {
                    album_id: album_id.clone(),
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::Artist {
                artist_id,
                page,
                limit,
                ..
            }) => {
                *page = (*page).saturating_add(1);
                vec![UiCommand::ArtistAlbums {
                    artist_id: artist_id.clone(),
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::Playlist {
                playlist_id,
                page,
                limit,
                ..
            }) => {
                *page = (*page).saturating_add(1);
                vec![UiCommand::PlaylistDetail {
                    playlist_id: playlist_id.clone(),
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            Screen::Browse(BrowseView::OwnPlaylistsPicker { page, limit, .. }) => {
                *page = (*page).saturating_add(1);
                vec![UiCommand::OwnPlaylistsPicker {
                    page: *page,
                    limit: (*limit).clamp(1, 10),
                }]
            }
            _ => Vec::new(),
        }
    }

    fn page_size(&mut self, size: u32) -> Vec<UiCommand> {
        let requested = size.clamp(1, 10);
        match &mut self.screen {
            Screen::Browse(BrowseView::Search {
                kind,
                query,
                tags,
                limit: current,
                offset,
                ..
            }) => {
                *current = requested;
                let new_offset = (*offset).min(1000u32.saturating_sub(requested));
                *offset = new_offset;
                vec![UiCommand::SearchPage {
                    kind: *kind,
                    query: query.clone(),
                    tags: *tags,
                    limit: requested,
                    offset: new_offset,
                }]
            }
            Screen::Browse(BrowseView::Library {
                kind, page, limit, ..
            }) => {
                *limit = requested;
                vec![UiCommand::LibraryPage {
                    kind: *kind,
                    page: *page,
                    limit: requested,
                }]
            }
            Screen::Browse(BrowseView::Queue { page, limit, .. }) => {
                *limit = requested;
                vec![UiCommand::QueuePage {
                    page: *page,
                    limit: requested,
                }]
            }
            Screen::Browse(BrowseView::Album {
                album_id,
                page,
                limit,
                ..
            }) => {
                *limit = requested;
                vec![UiCommand::AlbumTracks {
                    album_id: album_id.clone(),
                    page: *page,
                    limit: requested,
                }]
            }
            Screen::Browse(BrowseView::Artist {
                artist_id,
                page,
                limit,
                ..
            }) => {
                *limit = requested;
                vec![UiCommand::ArtistAlbums {
                    artist_id: artist_id.clone(),
                    page: *page,
                    limit: requested,
                }]
            }
            Screen::Browse(BrowseView::Playlist {
                playlist_id,
                page,
                limit,
                ..
            }) => {
                *limit = requested;
                vec![UiCommand::PlaylistDetail {
                    playlist_id: playlist_id.clone(),
                    page: *page,
                    limit: requested,
                }]
            }
            Screen::Browse(BrowseView::OwnPlaylistsPicker { page, limit, .. }) => {
                *limit = requested;
                vec![UiCommand::OwnPlaylistsPicker {
                    page: *page,
                    limit: requested,
                }]
            }
            _ => Vec::new(),
        }
    }

    fn open_browse_item(&mut self, index: usize) -> Vec<UiCommand> {
        let item = match &self.screen {
            Screen::Browse(BrowseView::Search { page, .. }) => page.items.get(index).cloned(),
            Screen::Browse(BrowseView::Library { data, .. }) => data.items.get(index).cloned(),
            Screen::Browse(BrowseView::Queue { items, .. }) => items.get(index).cloned(),
            Screen::Browse(BrowseView::Album { tracks, .. }) => tracks.items.get(index).cloned(),
            Screen::Browse(BrowseView::Artist { albums, .. }) => albums.items.get(index).cloned(),
            Screen::Browse(BrowseView::Playlist { detail, .. }) => {
                detail.items.items.get(index).cloned()
            }
            Screen::Browse(BrowseView::OwnPlaylistsPicker { data, .. }) => {
                data.items.get(index).cloned()
            }
            _ => None,
        };
        let Some(item) = item else {
            return Vec::new();
        };
        let current = self.screen.clone();
        if matches!(
            current,
            Screen::Browse(BrowseView::OwnPlaylistsPicker { .. })
        ) {
            let Some(track_uri) = self.pending_add_track_uri.take() else {
                return Vec::new();
            };
            self.back_stack.push(current);
            let playlist_id = item.id.clone();
            self.screen = Screen::Browse(BrowseView::Playlist {
                playlist_id: playlist_id.clone(),
                page: 0,
                limit: 5,
                detail: PlaylistDetail {
                    playlist: item.clone(),
                    snapshot_id: item.snapshot_id.clone(),
                    items: WebPage::default(),
                    total_items: None,
                },
            });
            return vec![
                UiCommand::PlaylistAddItem {
                    playlist_id,
                    uri: track_uri,
                },
                UiCommand::PlaylistDetail {
                    playlist_id: item.id,
                    page: 0,
                    limit: 5,
                },
            ];
        }
        self.back_stack.push(current);
        match item.kind {
            MusicKind::Track => {
                self.detail_item = None;
                self.screen = Screen::Browse(BrowseView::TrackDetail { track: item });
                Vec::new()
            }
            MusicKind::Album => {
                let album_id = item.id.clone();
                self.detail_item = Some(item.clone());
                self.screen = Screen::Browse(BrowseView::Album {
                    album_id: album_id.clone(),
                    page: 0,
                    limit: 5,
                    tracks: WebPage::default(),
                    album: Some(item),
                });
                vec![UiCommand::AlbumTracks {
                    album_id,
                    page: 0,
                    limit: 5,
                }]
            }
            MusicKind::Artist => {
                let artist_id = item.id.clone();
                self.detail_item = Some(item.clone());
                self.screen = Screen::Browse(BrowseView::Artist {
                    artist_id: artist_id.clone(),
                    page: 0,
                    limit: 5,
                    albums: WebPage::default(),
                    artist: Some(item),
                });
                vec![UiCommand::ArtistAlbums {
                    artist_id,
                    page: 0,
                    limit: 5,
                }]
            }
            MusicKind::Playlist => {
                let playlist_id = item.id.clone();
                self.screen = Screen::Browse(BrowseView::Playlist {
                    playlist_id: playlist_id.clone(),
                    page: 0,
                    limit: 5,
                    detail: PlaylistDetail {
                        playlist: item.clone(),
                        snapshot_id: item.snapshot_id.clone(),
                        items: WebPage::default(),
                        total_items: None,
                    },
                });
                vec![UiCommand::PlaylistDetail {
                    playlist_id,
                    page: 0,
                    limit: 5,
                }]
            }
        }
    }

    /// Take one event from the Player thread.
    pub fn apply_event(&mut self, event: &Event, now: Instant) {
        match event {
            Event::Player(snapshot) => {
                let track_changed = self.player.as_ref().is_none_or(|old| {
                    old.track.art_url != snapshot.track.art_url
                        || old.track.title != snapshot.track.title
                });
                if track_changed {
                    self.art = None;
                    self.art_for = None;
                    self.track_anim = 0.0;
                    self.wake(now);
                }
                self.position_us = snapshot.position_us;
                self.position_at = snapshot.position_at;
                self.player = Some(snapshot.clone());
            }
            Event::Position(us, at) => {
                self.position_us = *us;
                self.position_at = *at;
            }
            Event::Vanished => {
                self.player = None;
                self.art = None;
                self.art_for = None;
                self.browse_art = None;
                self.browse_art_for = None;
                self.seek_drag = None;
                self.pressed = None;
                self.wake(now);
            }
            Event::Notice(text) => self.notice = Some((text.clone(), now)),
        }
    }

    /// Remember that a command was sent, so the Canvas responds at once.
    pub fn command_sent(&mut self, command: &Command, now: Instant) {
        self.wake(now);
        match command {
            Command::SeekTo(us) => {
                self.position_us = *us;
                self.position_at = now;
            }
            Command::PlayPause => {
                if let Some(player) = &mut self.player {
                    player.status = match player.status {
                        Playback::Playing => Playback::Paused,
                        _ => Playback::Playing,
                    };
                }
            }
            _ => {}
        }
    }

    /// A finger or button went down on `hit`. `hp_fraction` is where, along the
    /// HP Bar. Returns the command to send now, if any: the Transport acts on
    /// touch-down, the HP Bar only when released.
    pub fn press(
        &mut self,
        hit: Hit,
        hp_fraction: Option<f64>,
        caps: crate::mpris::Caps,
        now: Instant,
    ) -> Option<Command> {
        self.wake(now);
        match hit {
            Hit::Hp => {
                self.seek_drag = if caps.can_seek { hp_fraction } else { None };
                None
            }
            Hit::Prev => {
                self.pressed = Some(hit);
                caps.can_previous.then_some(Command::Previous)
            }
            Hit::Next => {
                self.pressed = Some(hit);
                caps.can_go_next.then_some(Command::Next)
            }
            Hit::Play => {
                self.pressed = Some(hit);
                (caps.can_play || caps.can_pause).then_some(Command::PlayPause)
            }
            Hit::Shuffle => {
                self.pressed = Some(hit);
                let enabled = !self
                    .player
                    .as_ref()
                    .and_then(|player| player.shuffle)
                    .unwrap_or(false);
                caps.can_shuffle.then_some(Command::SetShuffle(enabled))
            }
            Hit::Repeat => {
                self.pressed = Some(hit);
                let mode = self
                    .player
                    .as_ref()
                    .and_then(|player| player.loop_status.as_deref())
                    .and_then(crate::mpris::RepeatMode::from_mpris)
                    .unwrap_or(crate::mpris::RepeatMode::Off);
                let next = match mode {
                    crate::mpris::RepeatMode::Off => crate::mpris::RepeatMode::Context,
                    crate::mpris::RepeatMode::Context => crate::mpris::RepeatMode::Track,
                    crate::mpris::RepeatMode::Track => crate::mpris::RepeatMode::Off,
                };
                caps.can_repeat.then_some(Command::SetLoop(next))
            }
            _ => None,
        }
    }

    /// The finger or button came up. Finishes a seek.
    pub fn release(&mut self, caps: crate::mpris::Caps) -> Option<Command> {
        self.pressed = None;
        let fraction = self.seek_drag.take()?;
        let length = self.player.as_ref()?.track.length_us?;
        if !caps.can_seek || length <= 0 {
            return None;
        }
        Some(Command::SeekTo(
            (fraction.clamp(0.0, 1.0) * length as f64) as i64,
        ))
    }

    /// Advance every animation and counter by `dt` seconds.
    pub fn tick(&mut self, now: Instant, dt: f32) {
        let dt = dt.clamp(0.0, 1.0);
        let today = Local::now().date_naive();
        if self.listening.day != today {
            self.listening = Listening::today(0.0);
        }
        let playing = self.is_playing();
        let level_before = self.listening.level().0;
        if playing {
            self.listening.seconds += f64::from(dt);
        }
        if self.listening.level().0 > level_before {
            self.spawn_level_up_particles();
        }
        // Smooth transitions for dim, media switch, track slide-in and XP flash.
        let dim_target = if self.state(now) == State::Dimmed {
            0.2
        } else {
            1.0
        };
        self.dim_factor += (dim_target - self.dim_factor) * (dt * 8.0).min(1.0);
        if (self.dim_factor - dim_target).abs() < 0.002 {
            self.dim_factor = dim_target;
        }
        self.media_anim = (self.media_anim + dt * 5.5).min(1.0);
        self.track_anim = (self.track_anim + dt * 4.5).min(1.0);
        self.xp_flash = (self.xp_flash - dt * 1.4).max(0.0);

        // The media deck spins up and winds down rather than stopping dead.
        let target = if playing {
            self.media.spin_speed()
        } else {
            0.0
        };
        let accel = if playing { 4.2 } else { 2.5 };
        self.record_speed += (target - self.record_speed) * (dt * accel).min(1.0);
        self.record_angle = (self.record_angle + self.record_speed * dt) % std::f32::consts::TAU;

        // Bars jump up fast and fall smoothly; peak caps fall with gravity.
        let mut bass_sum = 0.0f32;
        for i in 0..BANDS {
            let level = self.spectrum.level[i];
            if i < 8 {
                bass_sum += level;
            }
            let v = &mut self.viz[i];
            if level > *v {
                *v += (level - *v) * (dt * 28.0).min(1.0);
            } else {
                *v -= *v * (dt * 4.5).min(1.0);
            }
            if *v >= self.peaks[i] {
                self.peaks[i] = *v;
                self.peak_vel[i] = 0.0;
            } else {
                self.peak_vel[i] += dt * 0.85;
                self.peaks[i] = (self.peaks[i] - self.peak_vel[i] * dt).max(0.0);
            }
        }
        let bass_target = if playing {
            (bass_sum / 8.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.beat_pulse += (bass_target - self.beat_pulse) * (dt * 14.0).min(1.0);

        // Advance celebratory pixel confetti particles.
        for p in &mut self.particles {
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.vy += 0.65 * dt;
            p.life -= dt;
        }
        self.particles.retain(|p| p.life > 0.0);

        if self
            .notice
            .as_ref()
            .is_some_and(|(_, at)| now.duration_since(*at) > NOTICE_FOR)
        {
            self.notice = None;
        }
    }
}

/// Plain ASCII query/playlist-editor keyboard characters: Latin letters,
/// digits, space, hyphen and apostrophe. Thai and extra punctuation defer.
pub fn is_query_char(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch.is_ascii_digit() || ch == ' ' || ch == '-' || ch == '\''
}

/// `m:ss` for a duration in microseconds; hours appear when needed.
pub fn format_time(us: i64) -> String {
    let total = us.div_euclid(1_000_000);
    let (h, m, s) = (total / 3600, total % 3600 / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpris::{Caps, Track};
    use crate::theme;

    fn snapshot(
        status: Playback,
        length_us: Option<i64>,
        position_us: i64,
        at: Instant,
    ) -> Snapshot {
        Snapshot {
            name: "org.mpris.MediaPlayer2.chromium.instance1".into(),
            identity: "Chrome".into(),
            track: Track {
                title: Some("ฟ้าจางจำ".into()),
                artists: vec!["Pixamp".into()],
                album: None,
                length_us,
                art_url: None,
                ratings: Vec::new(),
            },
            status,
            rate: 1.0,
            caps: Caps::default(),
            shuffle: None,
            loop_status: None,
            position_us,
            position_at: at,
        }
    }

    #[test]
    fn position_extrapolates_only_while_playing() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        m.apply_event(
            &Event::Player(snapshot(
                Playback::Playing,
                Some(240_000_000),
                30_000_000,
                now - Duration::from_secs(10),
            )),
            now,
        );
        assert!((40..42).contains(&(m.position_now_us() / 1_000_000)));
        m.player.as_mut().unwrap().status = Playback::Paused;
        assert_eq!(m.position_now_us() / 1_000_000, 30);
    }

    #[test]
    fn progress_and_rate() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        m.apply_event(
            &Event::Player(snapshot(
                Playback::Playing,
                Some(100_000_000),
                90_000_000,
                now - Duration::from_secs(30),
            )),
            now,
        );
        assert_eq!(m.track_progress(), Some(1.0));
    }

    #[test]
    fn levels_are_thirty_minutes_each() {
        assert_eq!(Listening::today(0.0).level(), (1, 0.0));
        assert_eq!(Listening::today(LEVEL_SECONDS * 3.5).level(), (4, 0.5));
    }

    #[test]
    fn listening_time_counts_only_while_playing_and_resets_at_midnight() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        m.apply_event(
            &Event::Player(snapshot(Playback::Paused, None, 0, now)),
            now,
        );
        for _ in 0..60 {
            m.tick(now, 1.0);
        }
        assert_eq!(m.listening.seconds, 0.0);
        m.player.as_mut().unwrap().status = Playback::Playing;
        for _ in 0..60 {
            m.tick(now, 1.0);
        }
        assert_eq!(m.listening.seconds, 60.0);
        m.listening.day = m.listening.day.pred_opt().unwrap();
        m.tick(now, 1.0);
        assert_eq!(m.listening.seconds, 1.0);
    }

    #[test]
    fn states_follow_track_and_idle() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        assert_eq!(m.state(now), State::Idle);
        m.apply_event(
            &Event::Player(snapshot(Playback::Paused, None, 0, now)),
            now,
        );
        assert_eq!(m.state(now), State::Live);
        assert_eq!(
            m.state(now + DIM_AFTER + Duration::from_secs(1)),
            State::Dimmed
        );
        m.player.as_mut().unwrap().status = Playback::Playing;
        assert_eq!(
            m.state(now + DIM_AFTER + Duration::from_secs(1)),
            State::Live
        );
        m.apply_event(&Event::Vanished, now);
        assert_eq!(m.player, None);
        assert_eq!(m.state(now), State::Idle);
    }

    #[test]
    fn transport_acts_on_press_and_seek_on_release() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        let mut caps = Caps::default();
        m.apply_event(
            &Event::Player(snapshot(Playback::Paused, Some(200_000_000), 0, now)),
            now,
        );
        assert_eq!(
            m.press(Hit::Next, None, caps, now),
            None,
            "next is unavailable while caps are off"
        );
        caps.can_go_next = true;
        caps.can_pause = true;
        caps.can_seek = true;
        assert_eq!(m.press(Hit::Next, None, caps, now), Some(Command::Next));
        assert_eq!(m.pressed, Some(Hit::Next));
        assert_eq!(m.release(caps), None);
        assert_eq!(
            m.press(Hit::Play, None, caps, now),
            Some(Command::PlayPause)
        );
        m.command_sent(&Command::PlayPause, now);
        assert!(m.is_playing());
        assert_eq!(m.press(Hit::Hp, Some(0.25), caps, now), None);
        assert_eq!(m.release(caps), Some(Command::SeekTo(50_000_000)));
        assert_eq!(m.seek_drag, None);
        assert_eq!(m.release(caps), None);
    }

    #[test]
    fn pause_press_flips_a_playing_transport() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        m.apply_event(
            &Event::Player(snapshot(Playback::Playing, Some(200_000_000), 0, now)),
            now,
        );
        let caps = Caps {
            can_pause: true,
            ..Caps::default()
        };
        assert_eq!(
            m.press(Hit::Play, None, caps, now),
            Some(Command::PlayPause)
        );
        assert_eq!(m.pressed, Some(Hit::Play));
        m.command_sent(&Command::PlayPause, now);
        assert!(!m.is_playing());
    }

    #[test]
    fn a_new_track_drops_the_old_cover_and_wakes_the_canvas() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        m.apply_event(
            &Event::Player(snapshot(Playback::Paused, None, 0, now)),
            now,
        );
        m.art_for = Some("file:///old.png".into());
        let mut next = snapshot(Playback::Paused, None, 0, now);
        next.track.title = Some("อื่น".into());
        m.apply_event(&Event::Player(next), now + Duration::from_secs(600));
        assert_eq!(m.art_for, None);
        assert_eq!(m.last_activity, now + Duration::from_secs(600));
    }

    fn setup_model(screen: Screen) -> Model {
        let mut m = Model::new(
            crate::palette::derive(&theme::fallback()),
            0.0,
            Instant::now(),
        );
        m.screen = screen;
        m
    }

    #[test]
    fn setup_next_hands_over_only_a_complete_step() {
        let mut m = setup_model(Screen::Setup(SetupStep::SpotifyApp));
        let now = m.last_activity;
        assert_eq!(m.press_screen(Hit::SetupNext, now), Vec::<UiCommand>::new());
        assert_eq!(m.screen, Screen::Setup(SetupStep::ClientId));
        m.setup_client_id = "abc".into();
        assert!(!m.setup_next_ready());
        assert_eq!(m.press_screen(Hit::SetupNext, now), Vec::<UiCommand>::new());
        let id = "0123456789abcdef0123456789ABCDEF";
        m.apply_worker_event(
            &WorkerEvent::Pasted {
                step: SetupStep::ClientId,
                text: format!("  {id}\n"),
            },
            now,
        );
        assert_eq!(
            m.press_screen(Hit::SetupNext, now),
            vec![UiCommand::SaveClientId {
                client_id: id.into()
            }]
        );
        // A paste meant for another step leaves this screen's field alone.
        m.screen = Screen::Setup(SetupStep::SoloistKey);
        m.apply_worker_event(
            &WorkerEvent::Pasted {
                step: SetupStep::ClientId,
                text: "leak".into(),
            },
            now,
        );
        assert!(m.setup_soloist_key.is_empty());
        for ch in "k3y-".chars() {
            m.keyboard_char(ch);
        }
        m.keyboard_char('é');
        assert_eq!(m.setup_soloist_key, "k3y-");
        assert_eq!(
            m.keyboard_submit(),
            Some(UiCommand::SaveSoloistKey { key: "k3y-".into() })
        );
    }

    #[test]
    fn setup_screens_walk_back_and_skip_the_way_the_glossary_says() {
        let mut m = setup_model(Screen::SignIn);
        m.sign_in_pending = true;
        let now = m.last_activity;
        assert_eq!(m.press_screen(Hit::SignIn, now), Vec::<UiCommand>::new());
        assert_eq!(
            m.press_screen(Hit::Back, now),
            vec![UiCommand::CancelSignIn]
        );
        assert_eq!(m.screen, Screen::Setup(SetupStep::ClientId));
        assert!(!m.sign_in_pending);
        m.sign_in_pending = false;
        assert_eq!(m.press_screen(Hit::SignIn, now), Vec::<UiCommand>::new());
        m.screen = Screen::SignIn;
        assert_eq!(m.press_screen(Hit::SignIn, now), vec![UiCommand::SignIn]);
        assert!(m.sign_in_pending);
        m.sign_in_pending = false;
        assert_eq!(m.press_screen(Hit::Back, now), Vec::<UiCommand>::new());
        assert_eq!(m.screen, Screen::Setup(SetupStep::ClientId));
        assert_eq!(m.press_screen(Hit::Back, now), Vec::<UiCommand>::new());
        assert_eq!(m.screen, Screen::Setup(SetupStep::SpotifyApp));
        assert_eq!(m.press_screen(Hit::Back, now), Vec::<UiCommand>::new());
        assert_eq!(m.screen, Screen::Setup(SetupStep::SpotifyApp));
        // A Client ID pinned in config leaves the Sign In Screen no step to
        // go back to.
        m.screen = Screen::SignIn;
        m.client_id_editable = false;
        assert_eq!(m.press_screen(Hit::Back, now), Vec::<UiCommand>::new());
        assert_eq!(m.screen, Screen::SignIn);
        // SKIP leaves the Soloist API Key step for the Idle Screen, key forgotten.
        m.account_signed_in = true;
        m.playback_enabled = true;
        m.screen = Screen::Setup(SetupStep::SoloistKey);
        m.setup_soloist_key = "half-entered".into();
        assert_eq!(
            m.press_screen(Hit::Skip, now),
            vec![UiCommand::SkipSoloistKey]
        );
        assert_eq!(m.screen, Screen::Idle);
        assert!(m.setup_soloist_key.is_empty());
        // The Idle Screen's SOLOIST KEY returns to that step, and DOWNLOADS
        // replaces it for an expired build.
        m.pair_allowed = true;
        assert_eq!(
            m.press_screen(Hit::SoloistKey, now),
            Vec::<UiCommand>::new()
        );
        assert_eq!(m.screen, Screen::Setup(SetupStep::SoloistKey));
        m.screen = Screen::Idle;
        m.expired_build = true;
        assert_eq!(
            m.press_screen(Hit::SoloistKey, now),
            vec![UiCommand::OpenUrl(
                crate::spotify::soloist::DOWNLOADS_URL.into()
            )]
        );
    }

    #[test]
    fn account_events_pick_the_setup_screen_the_account_state_calls_for() {
        let mut m = setup_model(Screen::Playback);
        let now = m.last_activity;
        let id = "0123456789abcdef0123456789abcdef";
        m.apply_worker_event(
            &WorkerEvent::Account(AccountUi::Setup {
                step: SetupStep::SpotifyApp,
                notice: None,
            }),
            now,
        );
        assert!(!m.account_signed_in);
        assert_eq!(m.screen, Screen::Setup(SetupStep::SpotifyApp));
        m.apply_worker_event(
            &WorkerEvent::Account(AccountUi::SignIn {
                notice: None,
                client_id: id.into(),
                client_id_editable: true,
            }),
            now,
        );
        assert_eq!(m.screen, Screen::SignIn);
        assert_eq!(m.setup_client_id, id);
        m.apply_worker_event(
            &WorkerEvent::Account(AccountUi::SignedIn {
                playback_enabled: true,
            }),
            now,
        );
        m.setup_soloist_key = "typed before the step was announced".into();
        m.apply_worker_event(
            &WorkerEvent::Account(AccountUi::Setup {
                step: SetupStep::SoloistKey,
                notice: None,
            }),
            now,
        );
        assert!(m.account_signed_in);
        assert_eq!(m.screen, Screen::Setup(SetupStep::SoloistKey));
        assert!(m.setup_soloist_key.is_empty());
    }

    #[test]
    fn time_formatting() {
        assert_eq!(format_time(83_000_000), "1:23");
        assert_eq!(format_time(3_725_000_000), "1:02:05");
    }

    #[test]
    fn bars_attack_fast_and_decay_slowly() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        m.spectrum.level[0] = 1.0;
        m.tick(now, 1.0 / 60.0);
        let up = m.viz[0];
        assert!(up > 0.3, "{up}");
        m.spectrum.level[0] = 0.0;
        m.tick(now, 1.0 / 60.0);
        assert!(m.viz[0] > up * 0.9, "{} {}", m.viz[0], up);
        assert!(m.peaks[0] >= m.viz[0]);
    }

    #[test]
    fn media_format_switches_cycles_and_animates() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        assert_eq!(m.media, MediaFormat::Vinyl);
        assert_eq!(m.media_anim, 1.0);

        m.press_screen(Hit::MediaCycle, now);
        assert_eq!(m.media, MediaFormat::Cassette);
        assert_eq!(m.media_anim, 0.0);

        m.tick(now, 0.2);
        assert!(m.media_anim >= 1.0);

        m.press_screen(Hit::MediaFormat(MediaFormat::LaserDisc), now);
        assert_eq!(m.media, MediaFormat::LaserDisc);
        assert_eq!(m.media_anim, 0.0);

        m.press_screen(Hit::MediaCycle, now);
        assert_eq!(m.media, MediaFormat::Cd);
        m.press_screen(Hit::MediaCycle, now);
        assert_eq!(m.media, MediaFormat::Vinyl);
    }
}
