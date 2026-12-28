//! What Pixamp knows, and the rules that turn it into what the Canvas shows:
//! the Player and its position, Listening Time and Levels, the Spectrum, the
//! Status, Setup state, and whether the Canvas is Live, Idle or Dimmed.

use std::time::{Duration, Instant};

use chrono::Local;

use crate::album::Art;
use crate::audio::{BANDS, Spectrum};
use crate::layout::Hit;
use crate::mpris::{Command, Event, Snapshot, Status as Playback};
use crate::palette::Palette;
use crate::spotify::service::{UiCommand, WorkerEvent};
use crate::status::Status;

/// Seconds of Listening Time in one Level.
pub const LEVEL_SECONDS: f64 = 30.0 * 60.0;

/// A paused, untouched Canvas dims after this long.
pub const DIM_AFTER: Duration = Duration::from_secs(5 * 60);

/// A notice stays on the Canvas this long.
pub const NOTICE_FOR: Duration = Duration::from_secs(4);

/// Most characters the Soloist API Key field holds.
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

/// Which Canvas brightness/track state the user is looking at.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The Soloist API Key Setup Screen.
    Setup,
    /// Playback unavailable (unpaired, expired build, owner conflict,
    /// non-owner playback disabled, or paused/idle Stopped session).
    Idle,
    /// Paired Spotify playback Canvas.
    Playback,
    /// Soloist LAN pairing instruction screen.
    Pairing,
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
    /// Whether `[spotify] playback` is enabled (owner playback supervisor).
    pub playback_enabled: bool,
    /// Persistent playback-unavailable Canvas Notice.
    pub unavailable_notice: Option<String>,
    /// Expired Soloist build Notice downloads link state.
    pub expired_build: bool,
    /// Whether touch pairing is offered on the Idle Screen.
    pub pair_allowed: bool,
    /// Persistent Setup Screen notice in the header.
    pub setup_notice: Option<String>,
    /// Text in the Soloist API Key step's field. Never drawn unmasked.
    pub setup_soloist_key: String,
    /// Soloist LAN pairing instruction active screen flag.
    pub pairing_active: bool,
    /// Whether the Spotify desktop application is installed for OPEN SPOTIFY.
    pub spotify_installed: bool,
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
            screen: Screen::Idle,
            playback_enabled: false,
            unavailable_notice: None,
            expired_build: false,
            pair_allowed: false,
            setup_notice: None,
            setup_soloist_key: String::new(),
            pairing_active: false,
            spotify_installed: crate::spotify::service::spotify_installed(),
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

    fn clear_playback_state(&mut self) {
        self.player = None;
        self.art = None;
        self.art_for = None;
        self.seek_drag = None;
        self.pressed = None;
    }

    /// Take one event from the `pixamp-spotify` worker and update the Canvas
    /// screen, playback snapshot, or persistent notice.
    pub fn apply_worker_event(&mut self, event: &WorkerEvent, now: Instant) {
        match event.clone() {
            WorkerEvent::Ready { playback_enabled } => {
                self.playback_enabled = playback_enabled;
                self.setup_soloist_key.clear();
                self.setup_notice = None;
                self.unavailable_notice = None;
                self.expired_build = false;
                self.pair_allowed = false;
                self.pairing_active = false;
                self.screen = Screen::Idle;
                if !playback_enabled {
                    self.clear_playback_state();
                }
                self.wake(now);
            }
            WorkerEvent::Setup {
                notice,
                clear_field,
            } => {
                self.playback_enabled = true;
                self.setup_notice = notice;
                if clear_field {
                    self.setup_soloist_key.clear();
                }
                self.unavailable_notice = None;
                self.expired_build = false;
                self.pair_allowed = false;
                self.pairing_active = false;
                self.clear_playback_state();
                self.screen = Screen::Setup;
                self.wake(now);
            }
            WorkerEvent::SoloistKeySaved => {
                // Pairing follows at once; the key leaves the Canvas with it.
                self.setup_soloist_key.clear();
                self.wake(now);
            }
            WorkerEvent::Pasted { text } => {
                if self.screen == Screen::Setup {
                    self.setup_soloist_key = text.chars().take(SETUP_TEXT_MAX).collect();
                    self.setup_notice = None;
                }
                self.wake(now);
            }
            WorkerEvent::Playback(event) => match *event {
                Event::Player(snapshot) => {
                    self.apply_event(&Event::Player(snapshot.clone()), now);
                    if matches!(self.screen, Screen::Playback | Screen::Idle)
                        && self.playback_enabled
                    {
                        self.screen = if snapshot.has_track() {
                            Screen::Playback
                        } else {
                            Screen::Idle
                        };
                        self.unavailable_notice = None;
                        self.expired_build = false;
                        self.pair_allowed = false;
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
                self.pair_allowed = pair_allowed && self.playback_enabled;
                self.pairing_active = false;
                self.screen = Screen::Idle;
                self.clear_playback_state();
                self.wake(now);
            }
            WorkerEvent::PairingStarted => {
                self.screen = Screen::Pairing;
                self.pairing_active = true;
                self.unavailable_notice = None;
                self.expired_build = false;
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
                self.pair_allowed = pair_allowed && self.playback_enabled;
                self.clear_playback_state();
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
                self.pair_allowed = pair_allowed && self.playback_enabled;
                self.clear_playback_state();
                self.wake(now);
            }
            WorkerEvent::PairingSucceeded => {
                self.pairing_active = false;
                self.screen = Screen::Idle;
                self.unavailable_notice = None;
                self.expired_build = false;
                self.pair_allowed = false;
                self.wake(now);
            }
        }
    }

    /// Append one ASCII keyboard character to the Soloist API Key field.
    pub fn keyboard_char(&mut self, ch: char) {
        if !is_key_char(ch) {
            return;
        }
        if self.screen == Screen::Setup && self.setup_soloist_key.chars().count() < SETUP_TEXT_MAX {
            self.setup_soloist_key.push(ch);
            self.setup_notice = None;
        }
    }

    /// Delete the last character of the Soloist API Key field.
    pub fn keyboard_backspace(&mut self) {
        if self.screen == Screen::Setup {
            self.setup_soloist_key.pop();
            self.setup_notice = None;
        }
    }

    /// Submit the Soloist API Key field when non-empty.
    pub fn keyboard_submit(&mut self) -> Option<UiCommand> {
        if self.screen == Screen::Setup {
            self.setup_next()
        } else {
            None
        }
    }

    /// Whether NEXT on the Soloist API Key Setup Screen has what it needs.
    pub fn setup_next_ready(&self) -> bool {
        self.screen == Screen::Setup && !self.setup_soloist_key.trim().is_empty()
    }

    fn setup_next(&mut self) -> Option<UiCommand> {
        if !self.setup_next_ready() {
            return None;
        }
        Some(UiCommand::SaveSoloistKey {
            key: self.setup_soloist_key.trim().to_owned(),
        })
    }

    /// Handle a non-transport screen touch hit.
    pub fn press_screen(&mut self, hit: Hit, now: Instant) -> Vec<UiCommand> {
        self.wake(now);
        if !matches!(
            hit,
            Hit::Prev | Hit::Play | Hit::Next | Hit::Shuffle | Hit::Repeat | Hit::Hp
        ) {
            self.pressed = Some(hit);
        }
        match hit {
            Hit::Reset => {
                if self.playback_enabled && matches!(self.screen, Screen::Playback | Screen::Idle) {
                    vec![UiCommand::Reset]
                } else {
                    Vec::new()
                }
            }
            Hit::Pair => {
                if self.screen == Screen::Idle && self.playback_enabled && self.pair_allowed {
                    vec![UiCommand::Pair]
                } else {
                    Vec::new()
                }
            }
            Hit::CancelPair => {
                if self.screen == Screen::Pairing {
                    vec![UiCommand::CancelPair]
                } else {
                    Vec::new()
                }
            }
            Hit::SoloistKey => {
                if self.screen != Screen::Idle || !self.playback_enabled {
                    return Vec::new();
                }
                if self.expired_build {
                    vec![UiCommand::OpenUrl(
                        crate::spotify::soloist::DOWNLOADS_URL.into(),
                    )]
                } else if self.pair_allowed {
                    self.setup_notice = None;
                    self.setup_soloist_key.clear();
                    self.screen = Screen::Setup;
                    Vec::new()
                } else {
                    Vec::new()
                }
            }
            Hit::SetupNext => self.setup_next().into_iter().collect(),
            Hit::Paste => {
                if self.screen == Screen::Setup {
                    vec![UiCommand::Paste]
                } else {
                    Vec::new()
                }
            }
            Hit::Skip => {
                if self.screen == Screen::Setup {
                    self.setup_soloist_key.clear();
                    self.setup_notice = None;
                    self.screen = Screen::Idle;
                    vec![UiCommand::SkipSoloistKey]
                } else {
                    Vec::new()
                }
            }
            Hit::OpenSoloistDashboard => {
                if self.screen == Screen::Setup {
                    vec![UiCommand::OpenUrl(
                        crate::spotify::soloist::DASHBOARD_URL.into(),
                    )]
                } else {
                    Vec::new()
                }
            }
            Hit::LinkBack => vec![UiCommand::OpenSpotify {
                installed: self.spotify_installed,
            }],
            Hit::Key(ch) => {
                self.keyboard_char(ch);
                Vec::new()
            }
            Hit::Backspace => {
                self.keyboard_backspace();
                Vec::new()
            }
            Hit::Submit => self.keyboard_submit().into_iter().collect(),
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

        let target = if playing {
            self.media.spin_speed()
        } else {
            0.0
        };
        let accel = if playing { 4.2 } else { 2.5 };
        self.record_speed += (target - self.record_speed) * (dt * accel).min(1.0);
        self.record_angle = (self.record_angle + self.record_speed * dt) % std::f32::consts::TAU;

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

/// Plain ASCII touch-keyboard characters for the Soloist API Key field.
pub fn is_key_char(ch: char) -> bool {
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
            name: "org.mpris.MediaPlayer2.pixamp".into(),
            identity: "Pixamp".into(),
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

    #[test]
    fn setup_handles_key_entry_skip_downloads_and_reset() {
        let now = Instant::now();
        let mut m = Model::new(crate::palette::derive(&theme::fallback()), 0.0, now);
        m.apply_worker_event(
            &WorkerEvent::Setup {
                notice: None,
                clear_field: true,
            },
            now,
        );
        assert_eq!(m.screen, Screen::Setup);
        assert!(!m.setup_next_ready());
        assert_eq!(m.press_screen(Hit::SetupNext, now), Vec::<UiCommand>::new());
        assert_eq!(m.press_screen(Hit::Paste, now), vec![UiCommand::Paste]);
        m.apply_worker_event(
            &WorkerEvent::Pasted {
                text: "  k3y-abc ".into(),
            },
            now,
        );
        assert_eq!(m.setup_soloist_key, "  k3y-abc ");
        m.keyboard_char('!');
        assert_eq!(m.setup_soloist_key, "  k3y-abc ");
        assert_eq!(
            m.keyboard_submit(),
            Some(UiCommand::SaveSoloistKey {
                key: "k3y-abc".into()
            })
        );
        assert_eq!(
            m.press_screen(Hit::Skip, now),
            vec![UiCommand::SkipSoloistKey]
        );
        assert_eq!(m.screen, Screen::Idle);
        assert!(m.setup_soloist_key.is_empty());
        m.pair_allowed = true;
        assert_eq!(
            m.press_screen(Hit::SoloistKey, now),
            Vec::<UiCommand>::new()
        );
        assert_eq!(m.screen, Screen::Setup);
        m.screen = Screen::Idle;
        m.expired_build = true;
        assert_eq!(
            m.press_screen(Hit::SoloistKey, now),
            vec![UiCommand::OpenUrl(
                crate::spotify::soloist::DOWNLOADS_URL.into()
            )]
        );
        m.screen = Screen::Setup;
        m.setup_soloist_key = "kept-key".into();
        m.apply_worker_event(
            &WorkerEvent::Setup {
                notice: Some("rejected".into()),
                clear_field: false,
            },
            now,
        );
        assert_eq!(m.setup_soloist_key, "kept-key");
        m.screen = Screen::Idle;
        assert_eq!(m.press_screen(Hit::Reset, now), vec![UiCommand::Reset]);
        m.screen = Screen::Playback;
        assert_eq!(m.press_screen(Hit::Reset, now), vec![UiCommand::Reset]);
        m.playback_enabled = false;
        assert_eq!(m.press_screen(Hit::Reset, now), Vec::<UiCommand>::new());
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
