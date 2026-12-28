//! The compositor loop: an ordinary xdg-shell window, compositor-routed touch
//! and pointer input, frame pacing, and the GPU blit.
//!
//! Pixamp is a normal Wayland window the user can move, resize and fullscreen.
//! `--monitor` (or the config's `monitor`) is only a startup hint: when that
//! output exists, the window asks to open fullscreen on it. The window's buffer
//! is always sized in physical pixels (through `wp_fractional_scale_v1` and
//! `wp_viewporter`), so a Fat Pixel stays a whole number of panel pixels on
//! fractional-scale monitors.
//!
//! One `Ui` is the state behind every Wayland handler. It runs on the main
//! thread under calloop; the Player, audio and status threads reach it only
//! through channels, and a self-pipe wakes the loop for each event.

use std::io::{Read, Write};
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, Mode};
use crossbeam_channel::{Receiver, Sender};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, FrameCallbackData};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop;
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState, SimpleGlobal};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::touch::TouchHandler;
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::{delegate_registry, registry_handlers};
use wayland_client::protocol::{wl_output, wl_pointer, wl_seat, wl_surface, wl_touch};
use wayland_client::{Connection, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};

use crate::album::Art;
use crate::canvas::Canvas;
use crate::config::Config;
use crate::draw;
use crate::layout::{self, Layout};
use crate::model::Model;
use crate::mpris::Command;
use crate::render::{Handles, Renderer};
use crate::spotify::service::{UiCommand, WorkerEvent};
use crate::text::Text;
use crate::{album, audio, clock, config, palette, status, theme};

/// A visible window's frame callback arrives on its next compositor frame.
/// If none arrives in this time, keep dirty drawing rather than stall behind
/// `frame_pending`.
const FRAME_CALLBACK_TIMEOUT: Duration = Duration::from_millis(250);

/// Something for the compositor loop, from one of the other threads.
#[allow(clippy::large_enum_variant)]
pub enum AppEvent {
    Worker(WorkerEvent),
    /// The cover for an `mpris:artUrl`, when it could be loaded.
    Art(String, Option<Art>),
    /// The cover for a Browse item page, when it could be loaded.
    BrowseArt(String, Option<Art>),
}

/// Everything the loop needs that is not Wayland.
pub struct App {
    pub config: Config,
    /// Set when the config file could not be read; shown on the Canvas.
    pub config_error: Option<String>,
    pub model: Model,
    pub text: Text,
    pub events: Receiver<AppEvent>,
    pub event_tx: Sender<AppEvent>,
    pub commands: Sender<Command>,
    pub ui_commands: Sender<UiCommand>,
    pub audio: audio::Handle,
    pub status: status::Handle,
    pub theme: theme::ThemeWatcher,
    pub state_path: PathBuf,
    pub wake_tx: Arc<UnixStream>,
    pub wake_rx: UnixStream,
}

/// What Pixamp knows about the output its window is on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OutputInfo {
    name: String,
    /// Physical size in millimetres, from `wl_output`.
    mm: (i32, i32),
    transform: wl_output::Transform,
}

/// The state behind every Wayland handler, plus the loop's own bookkeeping.
pub struct Ui {
    app: App,
    conn: Connection,
    qh: QueueHandle<Ui>,
    registry: RegistryState,
    seat: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    xdg: XdgShell,
    viewporter: SimpleGlobal<wp_viewporter::WpViewporter, 1>,
    fractional: SimpleGlobal<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, 1>,
    fractional_scale: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    viewport: Option<wp_viewport::WpViewport>,
    surface: Option<wl_surface::WlSurface>,
    window: Option<Window>,
    pointer: Option<wl_pointer::WlPointer>,
    touch: Option<wl_touch::WlTouch>,
    output: Option<wl_output::WlOutput>,
    output_info: Option<OutputInfo>,
    renderer: Option<Renderer>,
    layout: Option<Layout>,
    canvas: Canvas,
    theme_colors: theme::ThemeColors,
    /// The window's logical size, from the last configure.
    logical: (i32, i32),
    /// The buffer's physical size, from the fractional scale or the integer one.
    buffer: (i32, i32),
    /// `wp_fractional_scale_v1`'s preferred scale, in 1/120 units.
    scale120: Option<u32>,
    scale_int: i32,
    fullscreened: bool,
    frame_pending: bool,
    frame_requested_at: Option<Instant>,
    dirty: bool,
    marquee: bool,
    last_tick: Instant,
    last_save: Instant,
    /// The contact that drives the UI; others are ignored until it lifts.
    primary_touch: Option<i32>,
    exit: bool,
}

/// Connect, open the window and run until it is closed or the compositor goes.
pub fn run(app: App) -> anyhow::Result<()> {
    let conn =
        Connection::connect_to_env().context("no Wayland display: is a compositor running?")?;
    let (globals, mut event_queue) = wayland_client::globals::registry_queue_init(&conn)?;
    let qh = event_queue.handle();
    let theme_colors = theme::load_current();
    let mut ui = Ui {
        app,
        conn: conn.clone(),
        qh: qh.clone(),
        registry: RegistryState::new(&globals),
        seat: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).context("wl_compositor is missing")?,
        xdg: XdgShell::bind(&globals, &qh).context("xdg_shell is missing")?,
        viewporter: SimpleGlobal::<wp_viewporter::WpViewporter, 1>::bind(&globals, &qh)
            .context("wp_viewporter is missing")?,
        fractional:
            SimpleGlobal::<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, 1>::bind(
                &globals, &qh,
            )
            .context("wp_fractional_scale_v1 is missing")?,
        fractional_scale: None,
        viewport: None,
        surface: None,
        window: None,
        pointer: None,
        touch: None,
        output: None,
        output_info: None,
        renderer: None,
        layout: None,
        canvas: Canvas::new(1, 1),
        theme_colors,
        logical: (0, 0),
        buffer: (0, 0),
        scale120: None,
        scale_int: 1,
        fullscreened: false,
        frame_pending: false,
        frame_requested_at: None,
        dirty: true,
        marquee: false,
        last_tick: Instant::now(),
        last_save: Instant::now(),
        primary_touch: None,
        exit: false,
    };
    // Learn the outputs and the seat before opening the window.
    event_queue.roundtrip(&mut ui)?;
    event_queue.roundtrip(&mut ui)?;
    ui.create_window()?;

    let mut event_loop: EventLoop<Ui> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue).insert(handle.clone())?;
    handle
        .insert_source(Timer::immediate(), |_, _, ui| {
            ui.on_tick();
            TimeoutAction::ToDuration(ui.next_tick())
        })
        .map_err(|e| anyhow::anyhow!("timer source: {e}"))?;
    let theme_fd = ui.app.theme.fd();
    handle.insert_source(
        unsafe {
            Generic::new(
                BorrowedFd::borrow_raw(theme_fd),
                Interest::READ,
                Mode::Level,
            )
        },
        |_, _, ui| {
            ui.on_theme();
            Ok(calloop::PostAction::Continue)
        },
    )?;
    let wake_rx = ui.app.wake_rx.try_clone()?;
    wake_rx.set_nonblocking(true)?;
    handle.insert_source(
        Generic::new(wake_rx, Interest::READ, Mode::Level),
        |_readiness: calloop::Readiness,
         stream: &mut calloop::generic::NoIoDrop<UnixStream>,
         ui: &mut Ui| {
            let mut sink = [0u8; 64];
            let mut stream: &UnixStream = stream;
            while stream.read(&mut sink).is_ok_and(|n| n == sink.len()) {}
            ui.on_app_events();
            Ok(calloop::PostAction::Continue)
        },
    )?;

    let signal = event_loop.get_signal();
    event_loop.run(None, &mut ui, |ui| {
        if ui.exit {
            signal.stop();
        }
    })?;
    Ok(())
}

impl Ui {
    fn create_window(&mut self) -> anyhow::Result<()> {
        let surface = self.compositor.create_surface(&self.qh);
        let window =
            self.xdg
                .create_window(surface.clone(), WindowDecorations::ServerDefault, &self.qh);
        window.set_app_id("pixamp");
        window.set_title("Pixamp");
        window.set_min_size(Some((320, 90)));
        let viewport = self
            .viewporter
            .get()
            .context("wp_viewporter vanished")?
            .get_viewport(&surface, &self.qh, ());
        let fractional = self
            .fractional
            .get()
            .context("wp_fractional_scale_v1 vanished")?
            .get_fractional_scale(&surface, &self.qh, ());
        // Ask for the hinted output before the first commit, so the window
        // opens fullscreen there when the compositor agrees.
        if let Some(output) = self.hint_output() {
            window.set_fullscreen(Some(&output));
            self.fullscreened = true;
        }
        window.commit();
        self.viewport = Some(viewport);
        self.fractional_scale = Some(fractional);
        self.surface = Some(surface);
        self.window = Some(window);
        tracing::info!("window opened");
        Ok(())
    }

    /// The output whose description or name matches the configured hint.
    fn hint_output(&self) -> Option<wl_output::WlOutput> {
        let needle = self.app.config.monitor.to_ascii_lowercase();
        if needle.is_empty() {
            return None;
        }
        for output in self.outputs.outputs() {
            let Some(info) = self.outputs.info(&output) else {
                continue;
            };
            let matches = info
                .description
                .as_deref()
                .is_some_and(|d| d.to_ascii_lowercase().contains(&needle))
                || info
                    .name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&needle));
            if matches {
                return Some(output);
            }
        }
        None
    }

    /// Size the buffer in physical pixels and map it 1:1 onto the window.
    fn recompute_buffer(&mut self) {
        let (lw, lh) = self.logical;
        if lw <= 0 || lh <= 0 {
            return;
        }
        let (bw, bh) = match self.scale120 {
            Some(s) => (
                (f64::from(lw) * f64::from(s) / 120.0).round() as i32,
                (f64::from(lh) * f64::from(s) / 120.0).round() as i32,
            ),
            None => (lw * self.scale_int.max(1), lh * self.scale_int.max(1)),
        };
        if bw <= 0 || bh <= 0 {
            return;
        }
        let mm = self.output_info.as_ref().map_or(0, |i| i.mm.0.max(0)) as u32;
        let fat = layout::choose_scale(bw as u32, mm);
        let layout = Layout::build(bw as u32, bh as u32, fat);
        if self.buffer == (bw, bh)
            && self.layout.as_ref().is_some_and(|l| *l == layout)
            && self.renderer.is_some()
        {
            return;
        }
        tracing::info!(logical = ?(lw, lh), buffer = ?(bw, bh), scale120 = ?self.scale120, mm, fat, wide = layout.wide, "buffer");
        self.buffer = (bw, bh);
        if let Some(surface) = &self.surface {
            surface.set_buffer_scale(1);
        }
        if let Some(viewport) = &self.viewport {
            viewport.set_source(0.0, 0.0, f64::from(bw), f64::from(bh));
            viewport.set_destination(lw, lh);
        }
        self.canvas = Canvas::new(layout.grid_w, layout.grid_h);
        self.layout = Some(layout);
        match &mut self.renderer {
            Some(renderer) => renderer.resize(bw as u32, bh as u32),
            None => {
                let Some(surface) = self.surface.clone() else {
                    return;
                };
                let handles = Handles {
                    display: RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
                        std::ptr::NonNull::new(self.conn.backend().display_ptr() as *mut _)
                            .expect("wl_display pointer"),
                    )),
                    window: RawWindowHandle::Wayland(WaylandWindowHandle::new(
                        std::ptr::NonNull::new(surface.id().as_ptr() as *mut _)
                            .expect("wl_surface pointer"),
                    )),
                };
                // SAFETY: the handles point at the connection and the surface
                // this `Ui` owns; the renderer is dropped before them.
                match unsafe { Renderer::new(handles, bw as u32, bh as u32) } {
                    Ok(renderer) => self.renderer = Some(renderer),
                    Err(e) => {
                        tracing::error!("graphics: {e:#}");
                        self.exit = true;
                    }
                }
            }
        }
        self.dirty = true;
    }

    fn animating(&self) -> bool {
        let m = &self.app.model;
        let now = Instant::now();
        m.is_playing()
            || m.spinning()
            || m.viz.iter().any(|v| *v > 0.004)
            || m.seek_drag.is_some()
            || m.has_active_fx(now)
            || self.marquee
    }

    fn next_tick(&self) -> Duration {
        if self.animating() {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(500)
        }
    }

    fn on_tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(1.0);
        let state_before = self.app.model.state(self.last_tick);
        self.last_tick = now;
        self.app.model.spectrum = self.app.audio.spectrum();
        if let Some(s) = self.app.status.get()
            && self.app.model.status != Some(s)
        {
            self.app.model.status = Some(s);
            self.dirty = true;
        }
        self.load_art();
        let notice_before = self.app.model.notice.is_some();
        self.app.model.tick(now, dt);
        if notice_before && self.app.model.notice.is_none() {
            self.dirty = true;
        }
        self.update_clock();
        if self.app.model.state(now) != state_before {
            self.dirty = true;
        }
        if now.duration_since(self.last_save) > Duration::from_secs(60) {
            self.last_save = now;
            if let Err(e) = config::save_monitor_state(
                &self.app.state_path,
                &self.app.model.listening,
                self.app.model.media,
            ) {
                tracing::warn!("saving monitor state: {e}");
            }
        }
        if self.frame_callback_stale(now) {
            self.frame_pending = false;
            self.frame_requested_at = None;
        }
        if self.dirty && !self.frame_pending {
            self.present(now);
        }
        let _ = self.conn.flush();
    }

    fn frame_callback_stale(&self, now: Instant) -> bool {
        self.frame_pending
            && self
                .frame_requested_at
                .is_some_and(|at| now.duration_since(at) > FRAME_CALLBACK_TIMEOUT)
    }

    fn update_clock(&mut self) {
        let zones: Vec<String> = self.app.config.clock.zones.clone();
        let clocks = clock::now(crate::i18n::language(), &zones);
        let extra = clocks
            .iter()
            .skip(1)
            .zip(zones.iter())
            .map(|(c, z)| {
                let city = z.rsplit('/').next().unwrap_or(z).replace('_', " ");
                format!("{city} {}", c.time)
            })
            .collect();
        if self.app.model.clock != clocks || self.app.model.zones != extra {
            self.app.model.clock = clocks;
            self.app.model.zones = extra;
            self.dirty = true;
        }
    }

    /// Start loading the cover when the track has a new `artUrl`.
    fn load_art(&mut self) {
        if let Some(url) = self
            .app
            .model
            .player
            .as_ref()
            .and_then(|p| p.track.art_url.clone())
            && self.app.model.art_for.as_deref() != Some(url.as_str())
        {
            self.app.model.art_for = Some(url.clone());
            let events = self.app.event_tx.clone();
            let Ok(mut wake) = self.app.wake_tx.try_clone() else {
                return;
            };
            std::thread::Builder::new()
                .name("pixamp-art".into())
                .spawn(move || {
                    let art = album::load(&url, album::ART_SIZE)
                        .map_err(|e| tracing::debug!("cover {url}: {e:#}"))
                        .ok();
                    let _ = events.send(AppEvent::Art(url, art));
                    let _ = wake.write(&[1]);
                })
                .ok();
        }
        let cover = self.browse_cover_url();
        match cover {
            Some(url) => {
                if self.app.model.browse_art_for.as_deref() != Some(url.as_str()) {
                    self.app.model.browse_art_for = Some(url.clone());
                    self.app.model.browse_art = None;
                    let events = self.app.event_tx.clone();
                    let Ok(mut wake) = self.app.wake_tx.try_clone() else {
                        return;
                    };
                    std::thread::Builder::new()
                        .name("pixamp-browse-art".into())
                        .spawn(move || {
                            let art = album::load(&url, album::ART_SIZE)
                                .map_err(|e| tracing::debug!("cover {url}: {e:#}"))
                                .ok();
                            let _ = events.send(AppEvent::BrowseArt(url, art));
                            let _ = wake.write(&[1]);
                        })
                        .ok();
                }
            }
            None => {
                self.app.model.browse_art = None;
                self.app.model.browse_art_for = None;
            }
        }
    }

    fn browse_cover_url(&self) -> Option<String> {
        use crate::model::{BrowseView, Screen};
        match &self.app.model.screen {
            Screen::Browse(BrowseView::Album {
                album: Some(item), ..
            }) => item.cover_url.clone(),
            Screen::Browse(BrowseView::Artist {
                artist: Some(item), ..
            }) => item.cover_url.clone(),
            Screen::Browse(BrowseView::Playlist { detail, .. }) => {
                detail.playlist.cover_url.clone()
            }
            Screen::Browse(BrowseView::TrackDetail { track }) => track.cover_url.clone(),
            _ => None,
        }
    }

    fn on_app_events(&mut self) {
        let now = Instant::now();
        while let Ok(event) = self.app.events.try_recv() {
            match event {
                AppEvent::Worker(event) => self.app.model.apply_worker_event(&event, now),
                AppEvent::Art(url, art) => {
                    if self.app.model.art_for.as_deref() == Some(url.as_str()) {
                        self.app.model.art = art;
                    }
                }
                AppEvent::BrowseArt(url, art) => {
                    if self.app.model.browse_art_for.as_deref() == Some(url.as_str()) {
                        self.app.model.browse_art = art;
                    }
                }
            }
            self.dirty = true;
        }
        self.load_art();
    }

    fn on_theme(&mut self) {
        if !self.app.theme.poll() {
            return;
        }
        // The switch removes and recreates files; give it a moment to settle.
        std::thread::sleep(Duration::from_millis(80));
        let _ = self.app.theme.poll();
        let theme = theme::load_current();
        if theme != self.theme_colors {
            tracing::info!(name = ?theme.name, "theme changed");
            self.theme_colors = theme.clone();
            self.app.model.palette = palette::derive(&theme);
            self.dirty = true;
        }
    }

    /// A point in window-local logical pixels, to Fat Pixels of the grid.
    fn grid(&self, x: f64, y: f64) -> (i32, i32) {
        let Some(l) = &self.layout else {
            return (0, 0);
        };
        let (lw, lh) = (
            f64::from(self.logical.0.max(1)),
            f64::from(self.logical.1.max(1)),
        );
        (
            (x / lw * f64::from(l.grid_w)) as i32,
            (y / lh * f64::from(l.grid_h)) as i32,
        )
    }

    fn hp_fraction(&self, x: i32) -> Option<f64> {
        let l = self.layout.as_ref()?;
        Some((f64::from(x - l.hp.x) / f64::from(l.hp.w.max(1))).clamp(0.0, 1.0))
    }

    fn screen_hit(&self, l: &Layout, gx: i32, gy: i32) -> Option<layout::Hit> {
        use crate::model::Screen;
        let screen = &self.app.model.screen;
        let screen_layout = l.screen_layout(screen, self.app.model.confirmation.is_some());
        let hit = screen_layout.hit(gx, gy);
        match screen {
            Screen::Playback | Screen::Idle => hit.or_else(|| l.hit(gx, gy)),
            Screen::Browse(_) | Screen::SignIn | Screen::Pairing | Screen::Setup(_) => hit,
        }
    }

    fn press(&mut self, x: f64, y: f64) {
        let Some(l) = self.layout.clone() else {
            return;
        };
        let (gx, gy) = self.grid(x, y);
        let Some(hit) = self.screen_hit(&l, gx, gy) else {
            return;
        };
        let now = Instant::now();
        if matches!(
            hit,
            layout::Hit::Prev
                | layout::Hit::Play
                | layout::Hit::Next
                | layout::Hit::Shuffle
                | layout::Hit::Repeat
                | layout::Hit::Hp
        ) {
            let fraction = match hit {
                layout::Hit::Hp => self.hp_fraction(gx),
                _ => None,
            };
            let caps = self
                .app
                .model
                .player
                .as_ref()
                .map(|p| p.caps)
                .unwrap_or_default();
            let command = self.app.model.press(hit, fraction, caps, now);
            self.send(command);
        } else {
            let media_before = self.app.model.media;
            let commands = self.app.model.press_screen(hit, now);
            if self.app.model.media != media_before
                && let Err(e) = config::save_monitor_state(
                    &self.app.state_path,
                    &self.app.model.listening,
                    self.app.model.media,
                )
            {
                tracing::warn!("saving media format: {e}");
            }
            self.send_ui(commands);
        }
    }

    fn motion(&mut self, x: f64, _y: f64) {
        if self.app.model.seek_drag.is_some() {
            let (gx, _) = self.grid(x, 0.0);
            self.app.model.seek_drag = self.hp_fraction(gx);
            self.dirty = true;
        }
    }

    fn release(&mut self) {
        let caps = self
            .app
            .model
            .player
            .as_ref()
            .map(|p| p.caps)
            .unwrap_or_default();
        let command = self.app.model.release(caps);
        self.send(command);
        self.dirty = true;
    }

    fn send(&mut self, command: Option<Command>) {
        let now = Instant::now();
        if let Some(command) = &command {
            if let Err(e) = self.app.commands.send(*command) {
                tracing::warn!("Player thread is gone: {e}");
            }
            self.app.model.command_sent(command, now);
        }
        self.dirty = true;
    }

    fn send_ui(&mut self, commands: Vec<UiCommand>) {
        for command in commands {
            if let Err(e) = self.app.ui_commands.send(command) {
                tracing::warn!("Spotify worker is gone: {e}");
            }
        }
        self.dirty = true;
    }

    /// Draw and show one frame, then ask the compositor for the next one when
    /// something is still moving.
    fn present(&mut self, now: Instant) {
        let Some(layout) = self.layout.clone() else {
            return;
        };
        self.marquee = self.needs_marquee(&layout);
        if let Some(config_error) = &self.app.config_error
            && self.app.model.notice.is_none()
        {
            self.app.model.notice = Some((format!("Config: {config_error}"), now));
        }
        draw::draw(
            &self.app.model,
            &layout,
            &mut self.app.text,
            &mut self.canvas,
            now,
        );
        let animating = self.animating();
        let request_callback = animating && !self.frame_pending;
        let surface = self.surface.clone();
        let qh = self.qh.clone();
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let mut requested = false;
        match renderer.present(&self.canvas, || {
            if request_callback && let Some(surface) = surface {
                surface.frame(&qh, FrameCallbackData(surface.clone()));
                requested = true;
            }
        }) {
            Ok(true) => {
                if request_callback {
                    self.frame_pending = requested;
                    self.frame_requested_at = requested.then_some(now);
                }
                self.dirty = request_callback && !requested;
            }
            Ok(false) => {
                // The compositor did not hand out a frame; try again next tick.
                self.dirty = true;
            }
            Err(e) => {
                tracing::error!("frame: {e:#}");
                self.exit = true;
            }
        }
    }

    fn needs_marquee(&mut self, l: &Layout) -> bool {
        if !matches!(self.app.model.screen, crate::model::Screen::Playback) {
            let sl = l.screen_layout(
                &self.app.model.screen,
                self.app.model.confirmation.is_some(),
            );
            let header = draw::screen_header_text(&self.app.model);
            if self
                .app
                .text
                .line(
                    &header,
                    draw::screen_text_px(l),
                    crate::text::Weight::SemiBold,
                )
                .width
                > sl.metadata.w
            {
                return true;
            }
            if !matches!(
                self.app.model.screen,
                crate::model::Screen::SignIn
                    | crate::model::Screen::Pairing
                    | crate::model::Screen::Setup(_)
            ) && sl.items.iter().any(|rect| {
                draw::screen_item_texts(&self.app.model)
                    .into_iter()
                    .any(|text| {
                        self.app
                            .text
                            .line(&text, draw::screen_text_px(l), crate::text::Weight::Regular)
                            .width
                            > rect.w
                    })
            }) {
                return true;
            }
        }
        let title = self
            .app
            .model
            .player
            .as_ref()
            .and_then(|p| p.track.title.clone())
            .unwrap_or_default();
        let artists = self
            .app
            .model
            .player
            .as_ref()
            .map(|p| p.track.artists.join(", "))
            .unwrap_or_default();
        self.app
            .text
            .line(&title, l.title_px, crate::text::Weight::SemiBold)
            .width
            > l.title.w
            || self
                .app
                .text
                .line(&artists, l.artist_px, crate::text::Weight::Regular)
                .width
                > l.artist.w
    }

    fn is_our_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.surface.as_ref() == Some(surface)
    }
}

impl CompositorHandler for Ui {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if !self.is_our_surface(surface) {
            return;
        }
        if self.scale120.is_none() {
            self.scale_int = factor.max(1);
            self.recompute_buffer();
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        if !self.frame_pending {
            return;
        }
        self.frame_pending = false;
        self.frame_requested_at = None;
        self.present(Instant::now());
        let _ = self.conn.flush();
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if !self.is_our_surface(surface) {
            return;
        }
        self.output = Some(output.clone());
        if let Some(info) = self.outputs.info(output) {
            self.output_info = Some(OutputInfo {
                name: info.name.clone().unwrap_or_default(),
                mm: info.physical_size,
                transform: info.transform,
            });
            if info.transform != wl_output::Transform::Normal {
                tracing::warn!(transform = ?info.transform, "the window's output is rotated; Pixamp draws landscape");
            }
        }
        self.recompute_buffer();
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
        if self.is_our_surface(surface) {
            self.output = None;
        }
    }
}

impl OutputHandler for Ui {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        // The hinted output may have been plugged in after start.
        if !self.fullscreened
            && let (Some(window), Some(output)) = (self.window.clone(), self.hint_output())
        {
            window.set_fullscreen(Some(&output));
            self.fullscreened = true;
        }
    }

    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.output.as_ref() == Some(&output)
            && let Some(info) = self.outputs.info(&output)
        {
            self.output_info = Some(OutputInfo {
                name: info.name.clone().unwrap_or_default(),
                mm: info.physical_size,
                transform: info.transform,
            });
            self.recompute_buffer();
        }
    }

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.output.as_ref() == Some(&output) {
            self.output = None;
            self.output_info = None;
        }
    }
}

impl WindowHandler for Ui {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        tracing::info!("window closed");
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let w = configure
            .new_size
            .0
            .map_or(self.logical.0, |v| v.get() as i32);
        let h = configure
            .new_size
            .1
            .map_or(self.logical.1, |v| v.get() as i32);
        if w > 0 && h > 0 {
            self.logical = (w, h);
        }
        self.recompute_buffer();
        self.dirty = true;
        let _ = self.conn.flush();
    }
}

impl SeatHandler for Ui {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            match self.seat.get_pointer(qh, &seat) {
                Ok(pointer) => self.pointer = Some(pointer),
                Err(e) => tracing::warn!("pointer: {e}"),
            }
        }
        if capability == Capability::Touch && self.touch.is_none() {
            match self.seat.get_touch(qh, &seat) {
                Ok(touch) => self.touch = Some(touch),
                Err(e) => tracing::warn!("touch: {e}"),
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            pointer.release();
        }
        if capability == Capability::Touch
            && let Some(touch) = self.touch.take()
        {
            touch.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for Ui {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        use PointerEventKind::*;
        for event in events {
            if !self.is_our_surface(&event.surface) {
                continue;
            }
            let (x, y) = event.position;
            match event.kind {
                Enter { .. } | Motion { .. } => {
                    let (gx, gy) = self.grid(x, y);
                    let hover = self
                        .layout
                        .as_ref()
                        .and_then(|l| self.screen_hit(l, gx, gy));
                    if hover != self.app.model.hover {
                        self.app.model.hover = hover;
                        self.dirty = true;
                    }
                    if self.app.model.seek_drag.is_some() {
                        self.motion(x, y);
                    }
                }
                Leave { .. } => {
                    if self.app.model.hover.take().is_some() {
                        self.dirty = true;
                    }
                }
                Press { button: 0x110, .. } => self.press(x, y),
                Release { button: 0x110, .. } => self.release(),
                _ => {}
            }
        }
        let _ = self.conn.flush();
    }
}

impl TouchHandler for Ui {
    fn down(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _serial: u32,
        _time: u32,
        surface: wl_surface::WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        if !self.is_our_surface(&surface) || self.primary_touch.is_some() {
            return;
        }
        self.primary_touch = Some(id);
        self.press(position.0, position.1);
    }

    fn up(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _serial: u32,
        _time: u32,
        id: i32,
    ) {
        if self.primary_touch == Some(id) {
            self.primary_touch = None;
            self.release();
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _time: u32,
        id: i32,
        position: (f64, f64),
    ) {
        if self.primary_touch == Some(id) {
            self.press_motion(position.0, position.1);
        }
    }

    fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_touch::WlTouch) {
        if self.primary_touch.take().is_some() {
            self.release();
        }
    }

    fn shape(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _id: i32,
        _major: f64,
        _minor: f64,
    ) {
    }

    fn orientation(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_touch::WlTouch,
        _id: i32,
        _orientation: f64,
    ) {
    }
}

impl Ui {
    fn press_motion(&mut self, x: f64, y: f64) {
        self.motion(x, y);
    }
}

impl wayland_client::Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for Ui {
    fn event(
        state: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.scale120 = Some(scale);
            state.scale_int = 1;
            state.recompute_buffer();
        }
    }
}

impl wayland_client::Dispatch<wp_viewport::WpViewport, ()> for Ui {
    fn event(
        _: &mut Self,
        _: &wp_viewport::WpViewport,
        _: wp_viewport::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl AsMut<SimpleGlobal<wp_viewporter::WpViewporter, 1>> for Ui {
    fn as_mut(&mut self) -> &mut SimpleGlobal<wp_viewporter::WpViewporter, 1> {
        &mut self.viewporter
    }
}

impl AsMut<SimpleGlobal<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, 1>> for Ui {
    fn as_mut(
        &mut self,
    ) -> &mut SimpleGlobal<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, 1> {
        &mut self.fractional
    }
}

delegate_noop!(Ui: wp_viewporter::WpViewporter);
delegate_noop!(Ui: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_registry!(Ui);

impl ProvidesRegistryState for Ui {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers!(OutputState, SeatState);
}

smithay_client_toolkit::delegate_dispatch2!(Ui);
