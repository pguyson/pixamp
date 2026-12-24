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
use crate::status::Status;

/// Seconds of Listening Time in one Level.
pub const LEVEL_SECONDS: f64 = 30.0 * 60.0;

/// A paused, untouched Canvas dims after this long.
pub const DIM_AFTER: Duration = Duration::from_secs(5 * 60);

/// A notice stays on the Canvas this long.
pub const NOTICE_FOR: Duration = Duration::from_secs(4);

/// The Record turns at 33 1/3 rpm while the Player plays.
const RECORD_SPEED: f32 = std::f32::consts::TAU * 200.0 / 360.0;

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
    pub viz: [f32; BANDS],
    pub peaks: [f32; BANDS],
    pub last_activity: Instant,
    pub clock: Vec<crate::clock::ClockText>,
    /// Extra clocks, already formatted, for example `Bangkok 21:05`.
    pub zones: Vec<String>,
    /// How long a paused, untouched Canvas stays bright.
    pub dim_after: Duration,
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
            viz: [0.0; BANDS],
            peaks: [0.0; BANDS],
            last_activity: now,
            clock: Vec::new(),
            zones: Vec::new(),
            dim_after: DIM_AFTER,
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
                self.seek_drag = hp_fraction;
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
            Hit::Shuffle | Hit::Repeat => None,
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
        if playing {
            self.listening.seconds += f64::from(dt);
        }
        // The Record spins up and winds down rather than stopping dead.
        let target = if playing { RECORD_SPEED } else { 0.0 };
        self.record_speed += (target - self.record_speed) * (dt * 2.5).min(1.0);
        self.record_angle = (self.record_angle + self.record_speed * dt) % std::f32::consts::TAU;
        // Bars jump up fast and fall slowly; peak caps fall slower still.
        for i in 0..BANDS {
            let level = self.spectrum.level[i];
            let v = &mut self.viz[i];
            if level > *v {
                *v += (level - *v) * (dt * 30.0).min(1.0);
            } else {
                *v -= *v * (dt * 4.0).min(1.0);
            }
            let peak = &mut self.peaks[i];
            *peak = (*peak - 0.2 * dt).max(*v).max(0.0);
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, at)| now.duration_since(*at) > NOTICE_FOR)
        {
            self.notice = None;
        }
    }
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
}
