//! Drawing the Canvas: everything the user sees, from the Model and the Layout.

use std::sync::LazyLock;
use std::time::Instant;

/// Where marquee scrolling counts from: process start, so it never jumps.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

use crate::canvas::{Canvas, Mask, Rect, Rgba, opaque};
use crate::i18n;
use crate::layout::{Hit, Layout};
use crate::model::{LEVEL_SECONDS, Model, State, format_time};
use crate::sprites;
use crate::text::{Text, Weight};

/// Paint the Canvas for the Model's state at `now`.
pub fn draw(m: &Model, l: &Layout, text: &mut Text, canvas: &mut Canvas, now: Instant) {
    let palette = match m.state(now) {
        State::Dimmed => m.palette.dimmed(0.2),
        _ => m.palette,
    };
    let bg = |i: usize| opaque(palette.bg[i]);
    let ink = |i: usize| opaque(palette.ink[i]);
    canvas.fill(bg(0));

    let caps = m.player.as_ref().map(|p| p.caps).unwrap_or_default();
    let live = m.has_track();
    let playing = m.is_playing();

    // Left: the Record.
    record(m, l, text, canvas, &palette, now);

    // Centre: track info, bars, Transport.
    let title = m
        .player
        .as_ref()
        .and_then(|p| p.track.title.clone())
        .unwrap_or_else(|| {
            if live {
                String::new()
            } else {
                i18n::tr(lang(), i18n::Key::Idle)
            }
        });
    let title_color = if live { ink(3) } else { ink(1) };
    line(
        text,
        canvas,
        &title,
        st(l.title_px, Weight::SemiBold, title_color, Align::Left),
        l.title,
        now,
    );
    let artists = m
        .player
        .as_ref()
        .map(|p| p.track.artists.join(", "))
        .unwrap_or_default();
    line(
        text,
        canvas,
        &artists,
        st(l.artist_px, Weight::Regular, ink(2), Align::Left),
        l.artist,
        now,
    );
    if let Some((notice, _)) = &m.notice {
        let style = st(
            l.album_px,
            Weight::Regular,
            opaque(palette.status[0].bright),
            Align::Left,
        );
        line(text, canvas, notice, style, l.album, now);
    } else if let Some(album) = m.player.as_ref().and_then(|p| p.track.album.clone()) {
        line(
            text,
            canvas,
            &album,
            st(l.album_px, Weight::Regular, ink(1), Align::Left),
            l.album,
            now,
        );
    }

    // HP bar: track progress, or the seek preview under the finger.
    let length = m.player.as_ref().and_then(|p| p.track.length_us);
    let shown_us = match (m.seek_drag, length) {
        (Some(f), Some(len)) if len > 0 => (f * len as f64) as i64,
        _ => m.position_now_us(),
    };
    let progress = match (length, m.seek_drag) {
        (Some(len), Some(f)) if len > 0 => Some(f),
        (Some(len), None) if len > 0 => Some(shown_us as f64 / len as f64),
        _ => None,
    };
    let hp_colors = BarColors {
        fill: opaque(palette.accent),
        frame: ink(2),
        track: bg(1),
        notch: bg(0),
    };
    bar(canvas, l.hp, progress.unwrap_or(0.0), hp_colors, l.hp.h / 2);
    if let Some(f) = m.seek_drag {
        let inner = l.hp.inset(2);
        let x = inner.x + (f.clamp(0.0, 1.0) * (inner.w - 2) as f64).round() as i32;
        canvas.rect(
            Rect::new(x, inner.y, 2, inner.h),
            opaque(palette.accent_ink),
        );
    }
    let small_left = st(l.small_px, Weight::Regular, ink(2), Align::Left);
    line(
        text,
        canvas,
        &format_time(shown_us),
        small_left,
        l.time_left,
        now,
    );
    if let Some(len) = length.filter(|len| *len > 0) {
        let left = (len - shown_us).max(0);
        line(
            text,
            canvas,
            &format!("-{}", format_time(left)),
            st(l.small_px, Weight::Regular, ink(2), Align::Right),
            l.time_right,
            now,
        );
    }

    // XP bar: today's Listening Time towards the next Level.
    let (level, towards) = m.level();
    let xp_colors = BarColors {
        fill: opaque(palette.status[1].bright),
        frame: ink(1),
        track: bg(1),
        notch: bg(0),
    };
    bar(canvas, l.xp, f64::from(towards), xp_colors, l.xp.w / 8);
    line(
        text,
        canvas,
        &format!("{} {level}", i18n::tr(lang(), i18n::Key::Level)),
        st(l.small_px, Weight::Regular, ink(2), Align::Left),
        l.level_left,
        now,
    );
    let minutes = ((LEVEL_SECONDS * (1.0 - f64::from(towards))) / 60.0).ceil() as u32;
    line(
        text,
        canvas,
        &i18n::tr(lang(), i18n::Key::MinutesToNext).replace("{n}", &minutes.to_string()),
        st(l.small_px, Weight::Regular, ink(1), Align::Right),
        l.level_right,
        now,
    );

    // Transport.
    let play_icon = if playing {
        sprites::pause()
    } else {
        sprites::play()
    };
    button(
        canvas,
        l.prev,
        &sprites::prev(),
        l.icon_scale,
        &palette,
        Look {
            pressed: m.pressed == Some(Hit::Prev),
            hovered: m.hover == Some(Hit::Prev),
            enabled: caps.can_previous,
        },
    );
    button(
        canvas,
        l.play,
        &play_icon,
        l.icon_scale,
        &palette,
        Look {
            pressed: m.pressed == Some(Hit::Play),
            hovered: m.hover == Some(Hit::Play),
            enabled: caps.can_play || caps.can_pause,
        },
    );
    button(
        canvas,
        l.next,
        &sprites::next(),
        l.icon_scale,
        &palette,
        Look {
            pressed: m.pressed == Some(Hit::Next),
            hovered: m.hover == Some(Hit::Next),
            enabled: caps.can_go_next,
        },
    );
    let shuffle_on = m.player.as_ref().and_then(|p| p.shuffle);
    let repeat = m.player.as_ref().and_then(|p| p.loop_status.clone());
    if let Some(on) = shuffle_on {
        let look = Look {
            pressed: m.pressed == Some(Hit::Shuffle),
            hovered: m.hover == Some(Hit::Shuffle),
            enabled: true,
        };
        toggle(
            canvas,
            l.shuffle,
            &sprites::shuffle(),
            l.aux_icon_scale,
            &palette,
            look,
            on,
        );
    }
    if let Some(mode) = repeat {
        let look = Look {
            pressed: m.pressed == Some(Hit::Repeat),
            hovered: m.hover == Some(Hit::Repeat),
            enabled: true,
        };
        toggle(
            canvas,
            l.repeat,
            &sprites::repeat(),
            l.aux_icon_scale,
            &palette,
            look,
            mode != "None",
        );
    }

    // Right: Visualizer, clock, Status.
    visualizer(m, l, canvas, &palette);

    if let Some(clock) = m.clock.first() {
        line(
            text,
            canvas,
            &clock.time,
            st(l.clock_px, Weight::SemiBold, ink(3), Align::Right),
            l.clock,
            now,
        );
        line(
            text,
            canvas,
            &clock.date,
            st(l.small_px, Weight::Regular, ink(2), Align::Left),
            l.date,
            now,
        );
    }
    if !m.zones.is_empty() {
        let style = st(l.small_px, Weight::Regular, ink(1), Align::Right);
        line(text, canvas, &m.zones.join("  ·  "), style, l.zones, now);
    }
    if let Some(status) = m.status {
        let mut parts = Vec::new();
        if let Some(pct) = status.battery_pct {
            let charging = status.charging.unwrap_or(false);
            parts.push(format!("BAT {pct}%{}", if charging { "+" } else { "" }));
        }
        parts.push(format!("CPU {:.0}%", status.cpu_pct));
        parts.push(format!("MEM {:.0}%", status.mem_pct));
        if let Some(t) = status.temp_c {
            parts.push(format!("{t:.0}C"));
        }
        let color = if status.battery_pct.is_some_and(|pct| pct <= 20)
            && !status.charging.unwrap_or(false)
        {
            opaque(palette.status[0].bright)
        } else {
            ink(2)
        };
        line(
            text,
            canvas,
            &parts.join("   "),
            st(l.small_px, Weight::Regular, color, Align::Left),
            l.status,
            now,
        );
    }
}

fn lang() -> &'static str {
    // The language is fixed for the process; see `i18n::language`.
    i18n::language()
}

/// The Record: a vinyl whose label is the Album Art, turning with the Player.
fn record(
    m: &Model,
    l: &Layout,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &crate::palette::Palette,
    _now: Instant,
) {
    let _ = text;
    let (cx, cy, r) = (l.record.cx as f32, l.record.cy as f32, l.record.r as f32);
    let ink = |i: usize| opaque(palette.ink[i]);
    let bg = |i: usize| opaque(palette.bg[i]);
    let label_r = r * 0.4;
    canvas.disc(cx, cy, r, bg(1));
    let mut rr = label_r + 8.0;
    let mut band = 0;
    while rr < r - 4.0 {
        canvas.ring(
            cx,
            cy,
            rr + 2.0,
            rr,
            if band % 2 == 0 { bg(2) } else { bg(1) },
        );
        rr += 6.0;
        band += 1;
    }
    canvas.ring(cx, cy, r, r - 2.0, ink(2));
    match (&m.art, m.has_track()) {
        (Some(art), true) => {
            let scale = ((2.0 * label_r) / art.size as f32).max(1.0);
            let (sin, cos) = m.record_angle.sin_cos();
            let x0 = (cx - label_r).floor() as i32;
            let x1 = (cx + label_r).ceil() as i32;
            let y0 = (cy - label_r).floor() as i32;
            let y1 = (cy + label_r).ceil() as i32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                    if dx * dx + dy * dy > label_r * label_r {
                        continue;
                    }
                    let u = (dx * cos + dy * sin) / scale + art.size as f32 / 2.0;
                    let v = (-dx * sin + dy * cos) / scale + art.size as f32 / 2.0;
                    if u < 0.0 || v < 0.0 || u >= art.size as f32 || v >= art.size as f32 {
                        continue;
                    }
                    let c = art.px[(v as usize) * art.size as usize + u as usize];
                    if c[3] != 0 {
                        canvas.set(x, y, c);
                    }
                }
            }
        }
        _ => {
            let note = sprites::note();
            let scale = ((2.0 * label_r) / 20.0).max(1.0) as i32;
            let sz = 16 * scale;
            canvas.mask(
                &note.scaled(scale),
                cx as i32 - sz / 2,
                cy as i32 - sz / 2,
                None,
                ink(2),
            );
        }
    }
    canvas.ring(cx, cy, label_r + 1.0, label_r, ink(1));
    canvas.disc(cx, cy, 5.0, bg(0));
    canvas.ring(cx, cy, 5.0, 4.0, ink(1));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Right,
}

/// How one line of text is drawn: size, weight, colour and alignment.
#[derive(Clone, Copy)]
struct Style {
    px: u32,
    weight: Weight,
    color: Rgba,
    align: Align,
}

fn st(px: u32, weight: Weight, color: Rgba, align: Align) -> Style {
    Style {
        px,
        weight,
        color,
        align,
    }
}

/// One line of text in its box: right-aligned, or left-aligned and marquee-
/// scrolling when it is too wide.
fn line(text: &mut Text, canvas: &mut Canvas, s: &str, style: Style, box_: Rect, now: Instant) {
    let Style {
        px,
        weight,
        color,
        align,
    } = style;
    if s.is_empty() {
        return;
    }
    let shaped = text.line(s, px, weight);
    let (w, bw) = (shaped.width, box_.w);
    let x = if w <= bw || align == Align::Right {
        match align {
            Align::Left => box_.x,
            Align::Right => box_.right() - w,
        }
    } else {
        // Rest, scroll left until the end has passed, rest, repeat.
        let ms = now.duration_since(*START).as_millis() as i32;
        let step = (ms / 16) % (w + 64);
        box_.x - step.saturating_sub(32)
    };
    text.draw(
        canvas,
        &shaped,
        x,
        Layout::baseline(box_, px),
        color,
        Some(box_),
    );
}

/// The four colours of a segmented bar.
#[derive(Clone, Copy)]
struct BarColors {
    fill: Rgba,
    frame: Rgba,
    track: Rgba,
    notch: Rgba,
}

fn bar(canvas: &mut Canvas, r: Rect, fraction: f64, colors: BarColors, segment: i32) {
    let BarColors {
        fill,
        frame,
        track,
        notch,
    } = colors;
    canvas.rect(r, frame);
    let inner = r.inset(1);
    canvas.rect(inner, track);
    canvas.rect(Layout::bar_fill(r, fraction as f32, 2), fill);
    let segment = segment.max(2);
    let mut x = inner.x + segment;
    while x < inner.right() {
        canvas.vline(x, inner.y, inner.bottom() - 1, notch);
        x += segment;
    }
}

/// How a button or toggle looks under the finger and pointer.
#[derive(Clone, Copy)]
struct Look {
    pressed: bool,
    hovered: bool,
    enabled: bool,
}

fn button(
    canvas: &mut Canvas,
    r: Rect,
    icon: &Mask,
    icon_scale: i32,
    palette: &crate::palette::Palette,
    look: Look,
) {
    let Look {
        pressed,
        hovered,
        enabled,
    } = look;
    let face = if pressed || hovered {
        palette.bg[2]
    } else {
        palette.bg[1]
    };
    let light = palette.bg[3];
    let dark = palette.ink[0];
    let icon_color = if enabled {
        palette.ink[3]
    } else {
        palette.ink[1]
    };
    bevel(canvas, r, opaque(face), opaque(light), opaque(dark));
    let size = 16 * icon_scale;
    let nudge = i32::from(pressed);
    let scaled = icon.scaled(icon_scale);
    canvas.mask(
        &scaled,
        r.x + (r.w - size) / 2 + nudge,
        r.y + (r.h - size) / 2 + nudge,
        None,
        opaque(icon_color),
    );
}

/// A small toggle: the same button with an accent face while on.
fn toggle(
    canvas: &mut Canvas,
    r: Rect,
    icon: &Mask,
    icon_scale: i32,
    palette: &crate::palette::Palette,
    look: Look,
    on: bool,
) {
    let Look {
        pressed, hovered, ..
    } = look;
    let (face, icon_color) = if on {
        (palette.accent, palette.accent_ink)
    } else if hovered {
        (palette.bg[2], palette.ink[2])
    } else {
        (palette.bg[1], palette.ink[1])
    };
    bevel(
        canvas,
        r,
        opaque(face),
        opaque(palette.bg[3]),
        opaque(palette.ink[0]),
    );
    let size = 16 * icon_scale;
    let nudge = i32::from(pressed);
    let scaled = icon.scaled(icon_scale);
    canvas.mask(
        &scaled,
        r.x + (r.w - size) / 2 + nudge,
        r.y + (r.h - size) / 2 + nudge,
        None,
        opaque(icon_color),
    );
}

fn bevel(canvas: &mut Canvas, r: Rect, face: Rgba, light: Rgba, dark: Rgba) {
    let b = (r.w / 24).clamp(1, 3);
    canvas.rect(r, face);
    canvas.rect(Rect::new(r.x, r.y, r.w, b), light);
    canvas.rect(Rect::new(r.x, r.y, b, r.h), light);
    canvas.rect(Rect::new(r.x, r.bottom() - b, r.w, b), dark);
    canvas.rect(Rect::new(r.right() - b, r.y, b, r.h), dark);
}

/// Segmented bars with peak caps, in accent and ink.
fn visualizer(m: &Model, l: &Layout, canvas: &mut Canvas, palette: &crate::palette::Palette) {
    let v = l.viz;
    canvas.rect(v, opaque(palette.bg[1]));
    let n = crate::audio::BANDS as i32;
    let pitch = (v.w / n).max(2);
    let gap = (pitch / 4).max(1);
    let width = pitch - gap;
    let x0 = v.x + (v.w - pitch * n) / 2;
    let inner_h = v.h - 4;
    let cell = pitch.max(2);
    for i in 0..n {
        let x = x0 + i * pitch;
        let h = ((m.viz[i as usize] * inner_h as f32).round() as i32)
            .max(i32::from(m.viz[i as usize] > 0.02));
        let mut top = v.bottom() - 2;
        while top > v.bottom() - 2 - h {
            let c = cell.min(top - (v.bottom() - 2 - h));
            canvas.rect(Rect::new(x, top - c, width, c), opaque(palette.accent));
            top -= cell + 1;
        }
        if m.peaks[i as usize] > 0.02 {
            let ph = (m.peaks[i as usize] * inner_h as f32).round() as i32 + 2;
            canvas.rect(
                Rect::new(x, v.bottom() - 2 - ph, width, 2),
                opaque(palette.ink[3]),
            );
        }
    }
}
