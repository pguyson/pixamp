//! Drawing the Canvas: everything the user sees, from the Model and the Layout.

use std::sync::LazyLock;
use std::time::Instant;

/// Where marquee scrolling counts from: process start, so it never jumps.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

use crate::canvas::{Canvas, Mask, Rect, Rgba, opaque};
use crate::i18n;
use crate::layout::{Hit, Layout, ScreenLayout};
use crate::model::{
    BrowseView, EditorField, LEVEL_SECONDS, MediaFormat, Model, Screen, SetupStep, State,
    format_time,
};
use crate::palette::{Palette, mixed_towards};
use crate::spotify::branding;
use crate::spotify::web::{MusicKind, WebItem};
use crate::sprites;
use crate::text::{Text, Weight};

const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

/// Paint the Canvas for the Model's state at `now`.
pub fn draw(m: &Model, l: &Layout, text: &mut Text, canvas: &mut Canvas, now: Instant) {
    let palette = if m.state(now) == State::Dimmed && (m.dim_factor - 1.0).abs() < 0.001 {
        m.palette.dimmed(0.2)
    } else if m.dim_factor < 0.999 {
        m.palette.dimmed(m.dim_factor)
    } else {
        m.palette
    };
    let bg = |i: usize| opaque(palette.bg[i]);
    let ink = |i: usize| opaque(palette.ink[i]);
    canvas.fill(bg(0));
    let screen_layout = l.screen_layout(&m.screen, m.confirmation.is_some());
    if !matches!(m.screen, Screen::Playback | Screen::Idle) {
        draw_screen(m, l, text, canvas, now, &palette, &screen_layout);
        draw_particles(m, l, canvas, &palette);
        return;
    }

    let caps = m.player.as_ref().map(|p| p.caps).unwrap_or_default();
    let live = m.has_track();
    let playing = m.is_playing();

    // 1. Unified 16-bit RPG Top HUD Banner.
    draw_hud_banner(m, l, text, canvas, &palette, &screen_layout, now);

    // 2. Left (or Top, in Narrow) Hero RPG Card.
    canvas.rpg_frame(l.left_card, bg(1), ink(2), bg(0), bg(3));

    // Animated physical media deck (Vinyl / Cassette / LaserDisc / CD)
    // keeping Album Art square, static, uncropped, original-colour (ADR-0007).
    draw_media(m, l, text, canvas, &palette, now);

    // Tactile 4-format selector buttons ([VNL] [TAPE] [LD] [CD]).
    for (fmt, rect) in MediaFormat::ALL.into_iter().zip(l.media_buttons) {
        arcade_text_button(
            text,
            canvas,
            rect,
            Hit::MediaFormat(fmt),
            fmt.short_label(),
            m,
            &palette,
            true,
            m.media == fmt,
        );
    }

    // Track info with smooth slide-in on track change.
    let align = if l.wide { Align::Left } else { Align::Center };
    let slide_x = ((1.0 - m.track_anim) * 18.0 * l.factor).round() as i32;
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
    let title_box = l.title.translate(slide_x, 0);
    let title_color = if live { ink(3) } else { ink(1) };
    if live {
        line(
            text,
            canvas,
            &title,
            st(l.title_px, Weight::SemiBold, opaque(palette.well), align),
            title_box.translate(1, 1),
            now,
        );
    }
    line(
        text,
        canvas,
        &title,
        st(l.title_px, Weight::SemiBold, title_color, align),
        title_box,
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
        st(l.artist_px, Weight::Regular, ink(2), align),
        l.artist.translate(slide_x, 0),
        now,
    );
    if let Some((notice, _)) = &m.notice {
        let style = st(
            l.album_px,
            Weight::Regular,
            opaque(palette.status[0].bright),
            align,
        );
        line(text, canvas, notice, style, l.album, now);
    } else if let Some(unavail) = &m.unavailable_notice {
        let style = st(
            l.album_px,
            Weight::Regular,
            opaque(palette.status[0].bright),
            align,
        );
        line(text, canvas, unavail, style, l.album, now);
    } else if let Some(album) = m.player.as_ref().and_then(|p| p.track.album.clone()) {
        line(
            text,
            canvas,
            &album,
            st(l.album_px, Weight::Regular, ink(1), align),
            l.album.translate(slide_x, 0),
            now,
        );
    }

    // RPG HP Bar with pixel heart + "HP" prefix.
    draw_rpg_hp_bar(m, l, text, canvas, &palette, now);

    // Transport (on Playback) or spacious PAIR / API KEY actions (on Idle).
    if matches!(m.screen, Screen::Idle) {
        arcade_text_button(
            text,
            canvas,
            screen_layout.pair,
            Hit::Pair,
            "PAIR DEVICE",
            m,
            &palette,
            m.account_signed_in && m.playback_enabled && m.pair_allowed,
            m.account_signed_in && m.playback_enabled && m.pair_allowed,
        );
        arcade_text_button(
            text,
            canvas,
            screen_layout.soloist_key,
            Hit::SoloistKey,
            if m.expired_build {
                "DOWNLOADS"
            } else {
                "API KEY"
            },
            m,
            &palette,
            m.account_signed_in && m.playback_enabled && (m.pair_allowed || m.expired_build),
            false,
        );
    } else {
        let play_icon = if playing {
            sprites::pause()
        } else {
            sprites::play()
        };
        arcade_icon_button(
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
            false,
        );
        arcade_icon_button(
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
            caps.can_play || caps.can_pause,
        );
        arcade_icon_button(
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
            false,
        );
        let shuffle_on = m.player.as_ref().and_then(|p| p.shuffle);
        let repeat = m.player.as_ref().and_then(|p| p.loop_status.clone());
        if let Some(on) = shuffle_on {
            arcade_icon_button(
                canvas,
                l.shuffle,
                &sprites::shuffle(),
                l.aux_icon_scale,
                &palette,
                Look {
                    pressed: m.pressed == Some(Hit::Shuffle),
                    hovered: m.hover == Some(Hit::Shuffle),
                    enabled: caps.can_shuffle,
                },
                caps.can_shuffle && on,
            );
        }
        if let Some(mode) = repeat {
            arcade_icon_button(
                canvas,
                l.repeat,
                &sprites::repeat(),
                l.aux_icon_scale,
                &palette,
                Look {
                    pressed: m.pressed == Some(Hit::Repeat),
                    hovered: m.hover == Some(Hit::Repeat),
                    enabled: caps.can_repeat,
                },
                caps.can_repeat && mode != "None",
            );
        }
    }

    // 3. Full-Height Mirror-Reflection Spectrum Analyzer.
    visualizer(m, l, text, canvas, &palette, now);

    // Narrow layout places Clock/Date/Zones/Status on a neat row above Attribution.
    if l.narrow {
        draw_meta_strip(m, l, text, canvas, &palette, now);
    }

    // 4. Dedicated Spotify Attribution Tray (official logo + generous exclusion zone + Link Back).
    canvas.rect(l.attr_card, bg(1));
    canvas.thick_frame(l.attr_card, 2, ink(1));
    branding::draw_logo(canvas, screen_layout.logo, bg(1));
    arcade_text_button(
        text,
        canvas,
        screen_layout.link_back,
        Hit::LinkBack,
        link_label(m),
        m,
        &palette,
        true,
        false,
    );

    // Celebratory pixel confetti on Level Up.
    draw_particles(m, l, canvas, &palette);
}

/// Unified 16-bit RPG Top HUD Banner: Star LV, XP bar, vitals, clock/date/zones,
/// and Browse/Logout arcade buttons.
fn draw_hud_banner(
    m: &Model,
    l: &Layout,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &Palette,
    sl: &ScreenLayout,
    now: Instant,
) {
    let bg = |i: usize| opaque(palette.bg[i]);
    let ink = |i: usize| opaque(palette.ink[i]);
    canvas.dither(l.hud, bg(1), bg(2));
    canvas.thick_frame(l.hud, 2, ink(2));

    // Star sprite + LV badge.
    let (level, towards) = m.level();
    let star_color = if m.xp_flash > 0.01 {
        opaque(palette.accent)
    } else {
        opaque(palette.status[1].bright)
    };
    let star_scale = (l.level_left.h / 18).clamp(1, 2);
    let star_sz = 16 * star_scale;
    let star_y = l.level_left.y + (l.level_left.h - star_sz) / 2;
    if l.level_left.w > star_sz + 14 {
        let star_mask = sprites::star().scaled(star_scale);
        canvas.mask(&star_mask, l.level_left.x, star_y, Some(l.hud), star_color);
        let lv_box = Rect::new(
            l.level_left.x + star_sz + 3,
            l.level_left.y,
            (l.level_left.w - star_sz - 3).max(1),
            l.level_left.h,
        );
        let lv_px = (l.small_px + 1).min((lv_box.h.saturating_sub(2)).max(8) as u32);
        line(
            text,
            canvas,
            &format!("{}.{level:02}", i18n::tr(lang(), i18n::Key::Level)),
            st(lv_px, Weight::SemiBold, star_color, Align::Left),
            lv_box,
            now,
        );
    } else {
        let lv_px = l
            .small_px
            .min((l.level_left.h.saturating_sub(2)).max(8) as u32);
        line(
            text,
            canvas,
            &format!("LV.{level}"),
            st(lv_px, Weight::SemiBold, star_color, Align::Left),
            l.level_left,
            now,
        );
    }

    // Inline RPG XP gauge.
    canvas.rect(l.xp, opaque(palette.well));
    canvas.frame(l.xp, ink(2));
    let xp_inner = l.xp.inset(2);
    if xp_inner.w > 0 && xp_inner.h > 0 {
        let fill_w = ((xp_inner.w as f32) * towards.clamp(0.0, 1.0)).round() as i32;
        let xp_fill = if m.xp_flash > 0.01 {
            palette.ink[3]
        } else {
            palette.status[1].bright
        };
        if fill_w > 0 {
            canvas.rect(
                Rect::new(xp_inner.x, xp_inner.y, fill_w, xp_inner.h),
                opaque(xp_fill),
            );
            canvas.rect(
                Rect::new(xp_inner.x, xp_inner.y, fill_w, 2.min(xp_inner.h)),
                opaque(mixed_towards(xp_fill, WHITE, 0.35)),
            );
        }
    }
    let minutes = ((LEVEL_SECONDS * (1.0 - f64::from(towards))) / 60.0).ceil() as u32;
    let rem_px = l
        .small_px
        .min((l.level_right.h.saturating_sub(2)).max(8) as u32);
    line(
        text,
        canvas,
        &format!("{minutes}m"),
        st(rem_px, Weight::SemiBold, ink(1), Align::Left),
        l.level_right,
        now,
    );

    // Wide & Standard draw Status, Clock, Date and extra Zones inside the HUD banner.
    if !l.narrow {
        draw_meta_strip(m, l, text, canvas, palette, now);
    }

    // Top HUD nav buttons: SEARCH / LIBRARY / QUEUE / LOGOUT.
    let compact_tabs = l.playback_tabs[0].w < 58;
    let tab_labels = if compact_tabs {
        ["SRC", "LIB", "QUE"]
    } else {
        ["SEARCH", "LIBRARY", "QUEUE"]
    };
    for (index, label) in tab_labels.into_iter().enumerate() {
        arcade_text_button(
            text,
            canvas,
            l.playback_tabs[index],
            Hit::BrowseTab(match index {
                0 => crate::model::BrowseTab::Search,
                1 => crate::model::BrowseTab::Library,
                _ => crate::model::BrowseTab::Queue,
            }),
            label,
            m,
            palette,
            m.account_signed_in,
            false,
        );
    }
    arcade_text_button(
        text,
        canvas,
        sl.logout,
        Hit::Logout,
        if sl.logout.w < 58 { "OUT" } else { "LOGOUT" },
        m,
        palette,
        m.account_signed_in,
        false,
    );
}

/// System vitals + local clock, date and extra time zones.
fn draw_meta_strip(
    m: &Model,
    l: &Layout,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &Palette,
    now: Instant,
) {
    let ink = |i: usize| opaque(palette.ink[i]);
    let meta_px = l.small_px.min((l.clock.h.saturating_sub(2)).max(8) as u32);
    if let Some(clock) = m.clock.first() {
        line(
            text,
            canvas,
            &clock.time,
            st(
                l.clock_px.min((l.clock.h.saturating_sub(1)).max(8) as u32),
                Weight::SemiBold,
                ink(3),
                if l.narrow { Align::Left } else { Align::Right },
            ),
            l.clock,
            now,
        );
        line(
            text,
            canvas,
            &clock.date,
            st(
                meta_px,
                Weight::Regular,
                ink(2),
                if l.narrow { Align::Left } else { Align::Right },
            ),
            l.date,
            now,
        );
    }
    if !m.zones.is_empty() {
        line(
            text,
            canvas,
            &m.zones.join(" · "),
            st(meta_px, Weight::Regular, ink(1), Align::Right),
            l.zones,
            now,
        );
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
            parts.push(format!("{t:.0}°C"));
        }
        let color = if status.battery_pct.is_some_and(|pct| pct <= 20)
            && !status.charging.unwrap_or(false)
        {
            opaque(palette.status[0].bright)
        } else {
            ink(2)
        };
        let status_px = l.small_px.min((l.status.h.saturating_sub(2)).max(8) as u32);
        line(
            text,
            canvas,
            &parts.join(" · "),
            st(
                status_px,
                Weight::SemiBold,
                color,
                if l.narrow { Align::Right } else { Align::Left },
            ),
            l.status,
            now,
        );
    }
}

/// RPG HP Bar with pixel heart sprite, segmented accent fill + specular shine,
/// seek cursor, and elapsed/remaining timestamps.
fn draw_rpg_hp_bar(
    m: &Model,
    l: &Layout,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &Palette,
    now: Instant,
) {
    let ink = |i: usize| opaque(palette.ink[i]);
    let heart_col = opaque(palette.status[0].bright);
    // Heart icon + "HP" label cleanly tucked left of `l.hp`.
    let lead_w = (l.hp.x - l.title.x).max(0);
    if lead_w >= 18 {
        let scale = (l.hp.h / 18).clamp(1, 2);
        let sz = 16 * scale;
        let hx = l.title.x.max(l.hp.x - lead_w);
        let hy = l.hp.y + (l.hp.h - sz) / 2;
        canvas.mask(&sprites::heart().scaled(scale), hx, hy, None, heart_col);
        if lead_w >= sz + 18 {
            let hp_label_box = Rect::new(hx + sz + 2, l.hp.y, lead_w - sz - 4, l.hp.h);
            let px = l.small_px.min((l.hp.h.saturating_sub(2)).max(8) as u32);
            line(
                text,
                canvas,
                "HP",
                st(px, Weight::SemiBold, heart_col, Align::Left),
                hp_label_box,
                now,
            );
        }
    }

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

    let active_frame = if m.hover == Some(Hit::Hp) || m.seek_drag.is_some() {
        opaque(palette.accent)
    } else {
        ink(3)
    };
    canvas.rect(l.hp, opaque(palette.well));
    canvas.thick_frame(l.hp, 2, active_frame);
    let inner = l.hp.inset(3);
    if inner.w > 0 && inner.h > 0 {
        let fill_w = ((inner.w as f64) * progress.unwrap_or(0.0).clamp(0.0, 1.0)).round() as i32;
        if fill_w > 0 {
            canvas.rect(
                Rect::new(inner.x, inner.y, fill_w, inner.h),
                opaque(palette.accent),
            );
            // Crisp 16-bit specular shine along top of filled HP bar.
            let shine = mixed_towards(palette.accent, WHITE, 0.38);
            canvas.rect(
                Rect::new(inner.x, inner.y, fill_w, 3.min(inner.h)),
                opaque(shine),
            );
        }
        // Dark vertical RPG segment notches.
        let seg = (l.hp.h / 2).clamp(6, 14);
        let mut sx = inner.x + seg;
        while sx < inner.right() - 1 {
            canvas.rect_alpha(Rect::new(sx, inner.y, 2, inner.h), palette.bg[0], 170);
            sx += seg;
        }
        if let Some(f) = m.seek_drag {
            let cx = inner.x + (f.clamp(0.0, 1.0) * (inner.w - 3).max(0) as f64).round() as i32;
            canvas.rect(Rect::new(cx, inner.y, 3, inner.h), ink(3));
        }
    }

    let time_px = l
        .small_px
        .min((l.time_left.h.saturating_sub(1)).max(8) as u32);
    line(
        text,
        canvas,
        &format_time(shown_us),
        st(time_px, Weight::SemiBold, ink(3), Align::Left),
        l.time_left,
        now,
    );
    if let Some(len) = length.filter(|len| *len > 0) {
        let left = (len - shown_us).max(0);
        line(
            text,
            canvas,
            &format!("-{}", format_time(left)),
            st(time_px, Weight::SemiBold, ink(2), Align::Right),
            l.time_right,
            now,
        );
    }
}

fn lang() -> &'static str {
    // The language is fixed for the process; see `i18n::language`.
    i18n::language()
}

/// Render the active physical media deck (`Vinyl`, `Cassette`, `LaserDisc`, `Cd`)
/// with a snappy eject/load bounce on switch. Album Art is ALWAYS square,
/// uncropped, static, original-colour and clear of overlays (ADR-0007).
fn draw_media(
    m: &Model,
    l: &Layout,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &Palette,
    now: Instant,
) {
    let pop_y = (((1.0 - m.media_anim) * std::f32::consts::PI).sin() * 10.0 * l.factor).round();
    let cx = l.record.cx as f32;
    let cy = l.record.cy as f32 + pop_y;
    let r = l.record.r as f32;
    let progress = m
        .seek_drag
        .or_else(|| m.track_progress())
        .unwrap_or(0.35)
        .clamp(0.0, 1.0) as f32;

    match m.media {
        MediaFormat::Vinyl => draw_vinyl(m, canvas, palette, cx, cy, r),
        MediaFormat::Cassette => draw_cassette(m, text, canvas, palette, cx, cy, r, progress, now),
        MediaFormat::LaserDisc => {
            draw_laserdisc(m, text, canvas, palette, cx, cy, r, progress, now)
        }
        MediaFormat::Cd => draw_cd(m, text, canvas, palette, cx, cy, r, now),
    }
}

/// Paint square uncropped Album Art (or pixel eighth-note placeholder) into `cover`.
fn draw_media_art(m: &Model, canvas: &mut Canvas, palette: &Palette, cover: Rect) {
    if cover.w <= 0 || cover.h <= 0 {
        return;
    }
    match (&m.art, m.has_track()) {
        (Some(art), true) => draw_art_square(canvas, cover, art),
        _ => {
            let placeholder = crate::album::placeholder(crate::album::ART_SIZE, palette.ink);
            draw_art_square(canvas, cover, &placeholder);
        }
    }
}

/// 12" 16-bit Vinyl Record: dark concentric grooves, beat-reactive halo,
/// 4 spinning beat-marker squares, and static square Album Art.
fn draw_vinyl(m: &Model, canvas: &mut Canvas, palette: &Palette, cx: f32, cy: f32, r: f32) {
    let ink = |i: usize| opaque(palette.ink[i]);
    let bg = |i: usize| opaque(palette.bg[i]);
    if m.is_playing() && m.has_track() && m.beat_pulse > 0.25 {
        let alpha = (m.beat_pulse * 190.0).clamp(0.0, 220.0) as u8;
        canvas.ring_alpha(cx, cy, r + 5.0, r + 2.5, palette.accent, alpha);
    }
    canvas.disc(cx, cy, r + 2.0, ink(2));
    let body = if palette.light {
        mixed_towards(palette.bg[2], BLACK, 0.30)
    } else {
        palette.well
    };
    canvas.disc(cx, cy, r, opaque(body));

    let art_side = ((r * 0.80).floor() as i32) & !1;
    let min_r = (art_side as f32 * 0.74).ceil();
    let mut gr = min_r;
    let mut band = 0;
    while gr < r - 3.0 {
        canvas.ring(
            cx,
            cy,
            gr + 2.0,
            gr,
            if band % 2 == 0 { bg(2) } else { bg(1) },
        );
        gr += 6.0;
        band += 1;
    }

    // 4 spinning beat-marker squares on the grooves.
    if r - min_r > 8.0 {
        let mr = (min_r + r - 6.0) * 0.5;
        for i in 0..4 {
            let a = m.record_angle + i as f32 * std::f32::consts::FRAC_PI_2;
            let mx = (cx + a.cos() * mr).round() as i32;
            let my = (cy + a.sin() * mr).round() as i32;
            let col = if i == 0 {
                opaque(palette.accent)
            } else {
                ink(2)
            };
            canvas.rect(Rect::new(mx - 3, my - 3, 6, 6), col);
        }
    }

    let ax = (cx - art_side as f32 * 0.5).round() as i32;
    let ay = (cy - art_side as f32 * 0.5).round() as i32;
    let cover = Rect::new(ax, ay, art_side, art_side);
    canvas.rect(
        Rect::new(cover.x - 3, cover.y - 3, cover.w + 6, cover.h + 6),
        ink(3),
    );
    canvas.rect(
        Rect::new(cover.x - 1, cover.y - 1, cover.w + 2, cover.h + 2),
        bg(0),
    );
    draw_media_art(m, canvas, palette, cover);
}

/// Retro Audio Cassette Tape: chamfered plastic shell, corner screws,
/// upper J-card label framing uncropped square Album Art (`SIDE A` / `CrO2 90`),
/// recessed tape window with two spinning 6-tooth hubs & progress-sized spools,
/// moving accent tape ticks, and bottom pinch-roller bridge.
#[allow(clippy::too_many_arguments)]
fn draw_cassette(
    m: &Model,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &Palette,
    cx: f32,
    cy: f32,
    r: f32,
    progress: f32,
    now: Instant,
) {
    let ink = |i: usize| opaque(palette.ink[i]);
    let bg = |i: usize| opaque(palette.bg[i]);
    let cw = (r * 2.16).round() as i32;
    let ch = (r * 1.90).round() as i32;
    let x = (cx - cw as f32 * 0.5).round() as i32;
    let y = (cy - ch as f32 * 0.5).round() as i32;
    let shell = Rect::new(x, y, cw, ch);

    // Hard drop shadow + beat-reactive outer outline.
    canvas.rect(shell.translate(4, 4), opaque(palette.well));
    if m.is_playing() && m.has_track() && m.beat_pulse > 0.35 {
        let a = (m.beat_pulse * 180.0).clamp(0.0, 210.0) as u8;
        let halo = Rect::new(x - 3, y - 3, cw + 6, ch + 6);
        canvas.rect_alpha(Rect::new(halo.x, halo.y, halo.w, 2), palette.accent, a);
        canvas.rect_alpha(
            Rect::new(halo.x, halo.bottom() - 2, halo.w, 2),
            palette.accent,
            a,
        );
        canvas.rect_alpha(Rect::new(halo.x, halo.y, 2, halo.h), palette.accent, a);
        canvas.rect_alpha(
            Rect::new(halo.right() - 2, halo.y, 2, halo.h),
            palette.accent,
            a,
        );
    }

    canvas.chamfer_rect(shell, 4, bg(2), ink(2), opaque(palette.well));
    canvas.thick_frame(shell.inset(2), 2, ink(2));

    // Four metallic corner screws.
    for (sx, sy) in [
        (x + 8, y + 8),
        (x + cw - 12, y + 8),
        (x + 8, y + ch - 12),
        (x + cw - 12, y + ch - 12),
    ] {
        canvas.rect(Rect::new(sx, sy, 4, 4), ink(1));
        canvas.rect(Rect::new(sx + 1, sy + 1, 2, 2), opaque(palette.well));
    }

    // Upper J-card label sticker housing the square uncropped static Album Art.
    let pad_x = (cw / 18).max(8);
    let lbl_x = x + pad_x;
    let lbl_y = y + (ch / 18).max(6);
    let lbl_w = (cw - 2 * pad_x).max(20);
    let art_side = ((r * 0.84).floor() as i32 & !1).max(12);
    let lbl_h = art_side + 12;
    let lbl = Rect::new(lbl_x, lbl_y, lbl_w, lbl_h);
    canvas.rect(lbl, bg(3));
    canvas.frame(lbl, ink(1));

    let art_x = (cx - art_side as f32 * 0.5).round() as i32;
    let art_y = lbl_y + 6;
    let cover = Rect::new(art_x, art_y, art_side, art_side);
    let side_w = (art_x - lbl_x - 8).max(0);
    if side_w >= 14 {
        // Retro J-card stripes + SIDE A / CrO2 90 markings cleanly clear of Album Art.
        canvas.rect(
            Rect::new(lbl_x + 4, lbl_y + 6, side_w, 5),
            opaque(palette.accent),
        );
        canvas.rect(
            Rect::new(lbl_x + 4, lbl_y + 13, side_w, 3),
            opaque(palette.status[0].bright),
        );
        canvas.rect(
            Rect::new(cover.right() + 4, lbl_y + 6, side_w, 5),
            opaque(palette.accent),
        );
        canvas.rect(
            Rect::new(cover.right() + 4, lbl_y + 13, side_w, 3),
            opaque(palette.status[0].bright),
        );
        if side_w >= 26 && lbl_h >= 54 {
            let small = 9;
            let big = ((r * 0.16).round() as u32).clamp(11, 18);
            line(
                text,
                canvas,
                "SIDE",
                st(small, Weight::SemiBold, ink(1), Align::Center),
                Rect::new(lbl_x + 3, lbl_y + 24, side_w + 2, 13),
                now,
            );
            line(
                text,
                canvas,
                "A",
                st(big, Weight::SemiBold, ink(3), Align::Center),
                Rect::new(lbl_x + 3, lbl_y + 38, side_w + 2, 22),
                now,
            );
            line(
                text,
                canvas,
                "CrO2",
                st(small, Weight::SemiBold, ink(1), Align::Center),
                Rect::new(cover.right() + 3, lbl_y + 24, side_w + 2, 13),
                now,
            );
            line(
                text,
                canvas,
                "90",
                st(big, Weight::SemiBold, opaque(palette.accent), Align::Center),
                Rect::new(cover.right() + 3, lbl_y + 38, side_w + 2, 22),
                now,
            );
        }
    }

    canvas.rect(
        Rect::new(cover.x - 2, cover.y - 2, cover.w + 4, cover.h + 4),
        opaque(palette.well),
    );
    draw_media_art(m, canvas, palette, cover);

    // Lower recessed tape window with two spinning geared reels.
    let win_x = x + (cw / 14).max(10);
    let win_y = lbl.bottom() + 6;
    let win_w = (cw - 2 * (cw / 14).max(10)).max(24);
    let trap_h = (ch / 11).clamp(10, 16);
    let win_h = (shell.bottom() - win_y - trap_h - 6).max(20);
    let win = Rect::new(win_x, win_y, win_w, win_h);
    canvas.rect(win, opaque(palette.well));
    canvas.thick_frame(win, 2, ink(2));

    let reel_y = win.y as f32 + win.h as f32 * 0.5;
    let left_rx = win.x as f32 + win.w as f32 * 0.25;
    let right_rx = win.x as f32 + win.w as f32 * 0.75;
    let max_spool = ((win.h as f32 * 0.43).min(win.w as f32 * 0.21)).max(6.0);
    let hub_r = (max_spool * 0.50).max(5.0);
    let spool_span = (max_spool - hub_r - 2.0).max(1.0);
    let left_spool_r = hub_r + 2.0 + spool_span * (1.0 - progress * 0.76);
    let right_spool_r = hub_r + 2.0 + spool_span * (0.24 + progress * 0.76);

    let tape_col = if palette.light {
        mixed_towards(palette.bg[2], BLACK, 0.55)
    } else {
        mixed_towards(palette.bg[1], palette.ink[0], 0.35)
    };
    canvas.disc(left_rx, reel_y, left_spool_r, opaque(tape_col));
    canvas.ring(left_rx, reel_y, left_spool_r, left_spool_r - 1.2, ink(0));
    canvas.disc(right_rx, reel_y, right_spool_r, opaque(tape_col));
    canvas.ring(right_rx, reel_y, right_spool_r, right_spool_r - 1.2, ink(0));

    // Moving tape ribbon ticks across bottom of window.
    let ribbon_y = (reel_y + hub_r * 0.55).round() as i32;
    let rx0 = left_rx.round() as i32;
    let rx1 = right_rx.round() as i32;
    if rx1 > rx0 {
        canvas.rect(Rect::new(rx0, ribbon_y, rx1 - rx0, 2), ink(0));
        let off = ((m.record_angle * 14.0).rem_euclid(10.0)).round() as i32;
        let mut tx = rx0 + off;
        while tx < rx1 - 3 {
            canvas.rect(Rect::new(tx, ribbon_y, 4, 2), opaque(palette.accent));
            tx += 10;
        }
    }
    // Center progress scale ticks in tape window.
    for i in -2..=2 {
        let tick_h = if i == 0 { 6 } else { 4 };
        canvas.rect(
            Rect::new(cx.round() as i32 + i * 8, win.y + 4, 2, tick_h),
            ink(1),
        );
    }

    // Two 6-tooth spinning pixel cassette hubs.
    for (idx, rx) in [left_rx, right_rx].into_iter().enumerate() {
        canvas.disc(rx, reel_y, hub_r, ink(3));
        canvas.disc(rx, reel_y, (hub_r - 3.5).max(2.0), opaque(palette.well));
        let a0 = m.record_angle * if idx == 0 { 1.0 } else { 1.18 };
        for t in 0..6 {
            let a = a0 + (t as f32 / 6.0) * std::f32::consts::TAU;
            let tx = (rx + a.cos() * (hub_r - 2.0)).round() as i32;
            let ty = (reel_y + a.sin() * (hub_r - 2.0)).round() as i32;
            let col = if t == 0 {
                opaque(palette.accent)
            } else {
                bg(1)
            };
            canvas.rect(Rect::new(tx - 1, ty - 1, 3, 3), col);
        }
    }

    // Bottom trapezoid pinch-roller bridge with illuminated play head.
    let trap_w = (cw * 58 / 100).max(24);
    let trap_x = (cx - trap_w as f32 * 0.5).round() as i32;
    let trap_y = shell.bottom() - trap_h - 2;
    let trap = Rect::new(trap_x, trap_y, trap_w, trap_h);
    canvas.rect(trap, bg(1));
    canvas.frame(trap, ink(1));
    if trap_w > 48 {
        canvas.rect(
            Rect::new(trap.x + 12, trap.y + 4, 5, 5),
            opaque(palette.well),
        );
        canvas.rect(
            Rect::new(trap.right() - 17, trap.y + 4, 5, 5),
            opaque(palette.well),
        );
    }
    let head_w = (trap_w / 4).clamp(12, 24);
    let head_col = if m.is_playing() && m.has_track() {
        opaque(palette.accent)
    } else {
        opaque(palette.well)
    };
    canvas.rect(
        Rect::new(
            cx.round() as i32 - head_w / 2,
            trap.y + 3,
            head_w,
            (trap_h - 6).max(3),
        ),
        head_col,
    );
}

/// 12" Metallic Optical LaserDisc: gleaming platter, dual spinning prismatic
/// rainbow wedges, animated red laser-pickup sled tracking radially with track
/// progress, `LD · CLV` rim etching, and static chrome-framed Album Art.
#[allow(clippy::too_many_arguments)]
fn draw_laserdisc(
    m: &Model,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &Palette,
    cx: f32,
    cy: f32,
    r: f32,
    progress: f32,
    now: Instant,
) {
    if m.is_playing() && m.has_track() && m.beat_pulse > 0.25 {
        let alpha = (m.beat_pulse * 185.0).clamp(0.0, 210.0) as u8;
        canvas.ring_alpha(cx, cy, r + 5.0, r + 2.5, palette.status[3].bright, alpha);
    }

    let rim = if palette.light {
        mixed_towards(palette.ink[1], WHITE, 0.35)
    } else {
        mixed_towards(palette.ink[2], WHITE, 0.14)
    };
    let base = if palette.light {
        mixed_towards(palette.bg[3], WHITE, 0.45)
    } else {
        mixed_towards(palette.bg[3], palette.ink[2], 0.50)
    };
    canvas.disc(cx, cy, r + 2.0, opaque(rim));
    canvas.disc(cx, cy, r, opaque(base));

    let art_side = ((r * 0.76).floor() as i32 & !1).max(12);
    let inner_ring = (art_side as f32 * 0.74).ceil();

    // Spinning opposite prismatic rainbow flares strictly outside Album Art.
    let rainbow = [
        palette.status[3].bright, // cyan
        palette.status[5].bright, // magenta
        palette.status[1].bright, // gold
        palette.status[4].bright, // blue
    ];
    let flare_alpha = if palette.light { 92 } else { 108 };
    let glint_alpha = if palette.light { 122 } else { 88 };
    for side in 0..2 {
        let base_a = m.record_angle + side as f32 * std::f32::consts::PI;
        for (i, col) in rainbow.into_iter().enumerate() {
            let a0 = base_a - 0.55 + i as f32 * 0.26;
            canvas.ring_sector_alpha(cx, cy, r - 2.0, inner_ring, a0, a0 + 0.24, col, flare_alpha);
        }
        canvas.ring_sector_alpha(
            cx,
            cy,
            r - 2.0,
            inner_ring,
            base_a - 0.08,
            base_a + 0.08,
            WHITE,
            glint_alpha,
        );
    }

    // Fine optical concentric track lines + outer clamp ring.
    let mut gr = inner_ring + 4.0;
    while gr < r - 4.0 {
        canvas.ring_alpha(cx, cy, gr + 1.0, gr, palette.well, 70);
        gr += 7.0;
    }
    canvas.ring_alpha(cx, cy, r - 1.5, r - 3.5, palette.accent, 168);

    // Animated red pixel laser-pickup sled along lower-right diagonal.
    if r - inner_ring > 18.0 {
        let sled_a = 0.62f32;
        let r_min = inner_ring + 9.0;
        let r_max = r - 9.0;
        let sx1 = (cx + sled_a.cos() * r_min).round() as i32;
        let sy1 = (cy + sled_a.sin() * r_min).round() as i32;
        let sx2 = (cx + sled_a.cos() * r_max).round() as i32;
        let sy2 = (cy + sled_a.sin() * r_max).round() as i32;
        canvas.thick_line(sx1, sy1, sx2, sy2, 2, opaque(palette.well));
        canvas.thick_line(sx1, sy1, sx2, sy2, 0, opaque(palette.ink[1]));

        let laser_r = r_min + (r_max - r_min) * progress;
        let lx = (cx + sled_a.cos() * laser_r).round() as i32;
        let ly = (cy + sled_a.sin() * laser_r).round() as i32;
        let head = Rect::new(lx - 4, ly - 4, 9, 9);
        canvas.rect(head, opaque(palette.bg[1]));
        canvas.frame(head, opaque(palette.ink[2]));
        let pulse_on = m.is_playing()
            && m.has_track()
            && ((now.duration_since(*START).as_millis() / 120).is_multiple_of(2)
                || m.beat_pulse > 0.2);
        let diode = if pulse_on {
            opaque(palette.status[0].bright)
        } else {
            opaque(palette.ink[0])
        };
        canvas.rect(Rect::new(lx - 2, ly - 2, 4, 4), diode);
    }

    // Crisp `LD · CLV` rim etching above the cover (clear of Album Art).
    if r >= 70.0 {
        line(
            text,
            canvas,
            "LD · CLV",
            st(9, Weight::SemiBold, opaque(palette.well), Align::Center),
            Rect::new(
                (cx - 36.0).round() as i32,
                (cy - r + 7.0).round() as i32,
                72,
                13,
            ),
            now,
        );
    }

    let ax = (cx - art_side as f32 * 0.5).round() as i32;
    let ay = (cy - art_side as f32 * 0.5).round() as i32;
    let cover = Rect::new(ax, ay, art_side, art_side);
    let border = Rect::new(cover.x - 3, cover.y - 3, cover.w + 6, cover.h + 6);
    canvas.rect(border, opaque(palette.well));
    canvas.frame(border, opaque(WHITE));
    draw_media_art(m, canvas, palette, cover);
}

/// Compact Disc inside a Recessed Top-Loader Pixel Jewel Tray:
/// corner retainer clips, brisk spinning icy holographic sheen, blinking green
/// read LED, `CD` badge, and static square Album Art.
#[allow(clippy::too_many_arguments)]
fn draw_cd(
    m: &Model,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &Palette,
    cx: f32,
    cy: f32,
    r: f32,
    now: Instant,
) {
    let ink = |i: usize| opaque(palette.ink[i]);
    let bg = |i: usize| opaque(palette.bg[i]);
    let tray_side = (r * 2.02).round() as i32;
    let tx = (cx - tray_side as f32 * 0.5).round() as i32;
    let ty = (cy - tray_side as f32 * 0.5).round() as i32;
    let tray = Rect::new(tx, ty, tray_side, tray_side);

    canvas.rect(tray.translate(3, 3), opaque(palette.well));
    canvas.chamfer_rect(tray, 4, bg(0), ink(2), opaque(palette.well));
    canvas.thick_frame(tray.inset(2), 2, ink(1));

    // Four molded corner disc-retainer clips.
    let c = bg(3);
    canvas.rect(Rect::new(tx + 6, ty + 6, 12, 4), c);
    canvas.rect(Rect::new(tx + 6, ty + 6, 4, 12), c);
    canvas.rect(Rect::new(tray.right() - 18, ty + 6, 12, 4), c);
    canvas.rect(Rect::new(tray.right() - 10, ty + 6, 4, 12), c);
    canvas.rect(Rect::new(tx + 6, tray.bottom() - 10, 12, 4), c);
    canvas.rect(Rect::new(tx + 6, tray.bottom() - 18, 4, 12), c);
    canvas.rect(Rect::new(tray.right() - 18, tray.bottom() - 10, 12, 4), c);
    canvas.rect(Rect::new(tray.right() - 10, tray.bottom() - 18, 4, 12), c);

    // Compact Disc platter inside tray.
    let cd_r = (r * 0.86).max(8.0);
    let cd_silver = if palette.light {
        mixed_towards(palette.bg[2], WHITE, 0.70)
    } else {
        mixed_towards(palette.ink[2], palette.status[3].bright, 0.16)
    };
    canvas.ring_alpha(cx, cy, cd_r + 2.0, cd_r, WHITE, 140);
    canvas.disc(cx, cy, cd_r, opaque(cd_silver));

    let art_side = ((cd_r * 0.78).floor() as i32 & !1).max(10);
    let inner_r = (art_side as f32 * 0.74).ceil();

    // Brisk icy cyan/white/magenta holographic shimmer wedges.
    let sheen = [
        palette.status[3].bright,
        WHITE,
        palette.status[5].bright,
        palette.accent,
    ];
    let sheen_alpha = if palette.light { 88 } else { 112 };
    for side in 0..2 {
        let a0 = m.record_angle + side as f32 * std::f32::consts::PI;
        for (i, col) in sheen.into_iter().enumerate() {
            let start = a0 - 0.42 + i as f32 * 0.22;
            canvas.ring_sector_alpha(
                cx,
                cy,
                cd_r - 1.0,
                inner_r,
                start,
                start + 0.22,
                col,
                sheen_alpha,
            );
        }
    }

    canvas.ring_alpha(cx, cy, cd_r, cd_r - 1.5, palette.ink[3], 180);
    let mid_r = (cd_r + inner_r) * 0.5;
    canvas.ring_alpha(cx, cy, mid_r + 1.0, mid_r, WHITE, 72);

    // Blinking green read LED (bottom-left) + crisp `CD` badge (bottom-right).
    let blink = m.is_playing()
        && m.has_track()
        && (now.duration_since(*START).as_millis() / 260).is_multiple_of(2);
    let led_col = if blink {
        opaque(palette.status[2].bright)
    } else {
        ink(0)
    };
    canvas.rect(Rect::new(tx + 10, tray.bottom() - 16, 6, 6), led_col);
    if tray_side >= 100 {
        line(
            text,
            canvas,
            "CD",
            st(9, Weight::SemiBold, ink(1), Align::Right),
            Rect::new(tray.right() - 32, tray.bottom() - 20, 24, 14),
            now,
        );
    }

    let ax = (cx - art_side as f32 * 0.5).round() as i32;
    let ay = (cy - art_side as f32 * 0.5).round() as i32;
    let cover = Rect::new(ax, ay, art_side, art_side);
    canvas.rect(
        Rect::new(cover.x - 2, cover.y - 2, cover.w + 4, cover.h + 4),
        opaque(palette.well),
    );
    draw_media_art(m, canvas, palette, cover);
}

/// Celebratory 16-bit pixel confetti burst rendered on Level Up.
fn draw_particles(m: &Model, l: &Layout, canvas: &mut Canvas, palette: &Palette) {
    for p in &m.particles {
        let px = (p.x * l.grid_w as f32).round() as i32;
        let py = (p.y * l.grid_h as f32).round() as i32;
        let col = palette.status[p.color_idx % 6].bright;
        canvas.rect(Rect::new(px, py, p.size, p.size), opaque(col));
    }
}

/// Paint Album Art into its square box at nearest Pixel Canvas grid scale,
/// preserving original RGBA pixels with no crop, rotation, blur, overlay or
/// rounded corners.
fn draw_art_square(canvas: &mut Canvas, cover: Rect, art: &crate::album::Art) {
    if cover.w <= 0 || cover.h <= 0 || art.size == 0 {
        return;
    }
    let size = art.size as i64;
    for y in 0..cover.h {
        let sy = y as i64 * size / i64::from(cover.h);
        for x in 0..cover.w {
            let sx = x as i64 * size / i64::from(cover.w);
            let px = art.px[(sy * size + sx) as usize];
            if px[3] != 0 {
                canvas.set_clipped(cover.x + x, cover.y + y, px, Some(cover));
            }
        }
    }
}

fn header_notice(m: &Model) -> Option<&str> {
    let on_setup = matches!(m.screen, Screen::Setup(_));
    m.notice
        .as_ref()
        .map(|(text, _)| text.as_str())
        .or(m.unavailable_notice.as_deref().filter(|_| !on_setup))
        .or_else(|| {
            (matches!(m.screen, Screen::SignIn) || on_setup)
                .then_some(m.sign_in_notice.as_deref())
                .flatten()
        })
}

fn item_text(item: &WebItem) -> String {
    let mut text = item.name.clone();
    if !item.subtitle.is_empty() {
        text.push_str(" · ");
        text.push_str(&item.subtitle);
    }
    let ratings = item.rating_badges();
    if !ratings.is_empty() {
        text.push_str("  [");
        text.push_str(&ratings.join(" "));
        text.push(']');
    }
    text
}

fn screen_items(m: &Model) -> Vec<&WebItem> {
    match &m.screen {
        Screen::Browse(BrowseView::Search { page, .. }) => page.items.iter().collect(),
        Screen::Browse(BrowseView::Library { data, .. }) => data.items.iter().collect(),
        Screen::Browse(BrowseView::Queue { items, .. }) => items.iter().collect(),
        Screen::Browse(BrowseView::Album { tracks, .. }) => tracks.items.iter().collect(),
        Screen::Browse(BrowseView::Artist { albums, .. }) => albums.items.iter().collect(),
        Screen::Browse(BrowseView::Playlist { detail, .. }) => detail.items.items.iter().collect(),
        Screen::Browse(BrowseView::OwnPlaylistsPicker { data, .. }) => data.items.iter().collect(),
        _ => Vec::new(),
    }
}

/// Header metadata text currently drawn for the active screen.
pub(crate) fn screen_header_text(m: &Model) -> String {
    if let Some(confirmation) = &m.confirmation {
        return confirmation.prompt.clone();
    }
    if let Some(notice) = header_notice(m) {
        return notice.to_owned();
    }
    match &m.screen {
        Screen::Setup(SetupStep::SpotifyApp) => "SPOTIFY APP".into(),
        Screen::Setup(SetupStep::ClientId) => "CLIENT ID".into(),
        Screen::Setup(SetupStep::SoloistKey) => "SOLOIST API KEY".into(),
        Screen::SignIn => "SPOTIFY ACCOUNT".into(),
        Screen::Pairing => "SPOTIFY DEVICE PAIRING".into(),
        Screen::Browse(view) => match view {
            BrowseView::Search {
                kind, query, tags, ..
            } => {
                let mut label = format!("SPOTIFY {} SEARCH", kind.tab_label());
                if !query.trim().is_empty() {
                    label.push_str(&format!("  {}", query.trim()));
                }
                if tags.new {
                    label.push_str("  TAG:NEW");
                }
                if tags.hipster {
                    label.push_str("  TAG:HIPSTER");
                }
                label
            }
            BrowseView::Library { kind, page, .. } => {
                format!("SPOTIFY LIBRARY {} PAGE {}", kind.tab_label(), page + 1)
            }
            BrowseView::Queue { page, .. } => format!("SPOTIFY CONNECT QUEUE PAGE {}", page + 1),
            BrowseView::Album { album, .. } => album
                .as_ref()
                .map(item_text)
                .unwrap_or_else(|| "SPOTIFY ALBUM".into()),
            BrowseView::Artist { artist, .. } => artist
                .as_ref()
                .map(item_text)
                .unwrap_or_else(|| "SPOTIFY ARTIST".into()),
            BrowseView::Playlist { detail, .. } => item_text(&detail.playlist),
            BrowseView::TrackDetail { track } => item_text(track),
            BrowseView::OwnPlaylistsPicker { .. } => "CHOOSE OWN PLAYLIST".into(),
            BrowseView::PlaylistEditor(_) => "PLAYLIST EDITOR".into(),
        },
        Screen::Playback | Screen::Idle => String::new(),
    }
}

pub(crate) fn screen_item_texts(m: &Model) -> Vec<String> {
    screen_items(m).into_iter().map(item_text).collect()
}

pub(crate) fn screen_text_px(l: &Layout) -> u32 {
    ((12.0 * l.factor).round() as u32).max(8)
}

fn screen_instruction_text(m: &Model) -> String {
    let tr = |key| i18n::tr(lang(), key);
    match &m.screen {
        Screen::SignIn if m.sign_in_pending => tr(i18n::Key::SignInWaiting),
        Screen::SignIn => tr(i18n::Key::SignIn),
        Screen::Pairing => tr(i18n::Key::Pairing),
        Screen::Setup(SetupStep::SpotifyApp) => tr(i18n::Key::SetupAppActions),
        Screen::Setup(SetupStep::ClientId) => tr(i18n::Key::SetupClientId),
        Screen::Setup(SetupStep::SoloistKey) => tr(i18n::Key::SetupSoloistKey),
        Screen::Browse(BrowseView::PlaylistEditor(editor)) => {
            let field = match editor.active_field {
                EditorField::Name => "NAME",
                EditorField::Description => "DESCRIPTION",
            };
            format!("{field}: {}", editor.active_text())
        }
        _ => String::new(),
    }
}

fn link_label(m: &Model) -> &'static str {
    if m.spotify_installed {
        "OPEN SPOTIFY"
    } else {
        "GET SPOTIFY FREE"
    }
}

fn label_shaped(text: &mut Text, label: &str, px: u32) -> std::sync::Arc<crate::text::Line> {
    text.line(label, px, Weight::SemiBold)
}

#[allow(clippy::too_many_arguments)]
fn screen_button(
    text: &mut Text,
    canvas: &mut Canvas,
    r: Rect,
    hit: Hit,
    label: &str,
    m: &Model,
    palette: &Palette,
    enabled: bool,
) {
    arcade_text_button(text, canvas, r, hit, label, m, palette, enabled, false);
}

#[allow(clippy::too_many_arguments)]
fn screen_toggle(
    text: &mut Text,
    canvas: &mut Canvas,
    r: Rect,
    hit: Hit,
    label: &str,
    m: &Model,
    palette: &Palette,
    on: bool,
) {
    arcade_text_button(text, canvas, r, hit, label, m, palette, true, on);
}

/// Chunky 16-bit arcade text button with hard pixel drop shadow, crisp 2px
/// outline and top specular highlight strip.
#[allow(clippy::too_many_arguments)]
fn arcade_text_button(
    text: &mut Text,
    canvas: &mut Canvas,
    r: Rect,
    hit: Hit,
    label: &str,
    m: &Model,
    palette: &Palette,
    enabled: bool,
    active: bool,
) {
    if r.w <= 0 || r.h <= 0 || label.is_empty() {
        return;
    }
    let pressed = m.pressed == Some(hit);
    let hovered = m.hover == Some(hit);
    let shadow = if r.h >= 20 { 3 } else { 2 };
    let (dx, dy) = if pressed { (shadow, shadow) } else { (0, 0) };
    if !pressed {
        canvas.rect(r.translate(shadow, shadow), opaque(palette.well));
    }
    let face = if active {
        palette.accent
    } else if hovered {
        palette.bg[3]
    } else {
        palette.bg[2]
    };
    let border = if active || hovered {
        palette.ink[3]
    } else {
        palette.ink[1]
    };
    let fg = if !enabled {
        palette.ink[1]
    } else if active {
        palette.accent_ink
    } else {
        palette.ink[3]
    };
    let body = r.translate(dx, dy);
    canvas.rect(body, opaque(face));
    let bw = if body.h >= 16 { 2 } else { 1 };
    canvas.thick_frame(body, bw, opaque(border));
    if body.w > 6 && body.h >= 14 {
        let shine = mixed_towards(face, WHITE, 0.28);
        canvas.rect(
            Rect::new(
                body.x + bw + 1,
                body.y + bw,
                body.w - 2 * bw - 2,
                2.min(body.h / 4).max(1),
            ),
            opaque(shine),
        );
    }
    let px = (body.h * 48 / 100).clamp(8, 13) as u32;
    let shaped = label_shaped(text, label, px);
    let x = body.x + (body.w - shaped.width) / 2;
    let baseline = body.y + (body.h + (px as i32 * 3 / 4)) / 2;
    text.draw(canvas, &shaped, x, baseline, opaque(fg), Some(body));
}

fn hit_label(hit: Hit) -> &'static str {
    match hit {
        Hit::Prev => "PREV",
        Hit::Play => "PLAY",
        Hit::Next => "NEXT",
        Hit::Shuffle => "SHUFFLE",
        Hit::Repeat => "REPEAT",
        Hit::Hp => "",
        Hit::MediaFormat(fmt) => fmt.short_label(),
        Hit::MediaCycle => "MEDIA",
        Hit::SignIn => "SIGN IN",
        Hit::Logout => "LOGOUT",
        Hit::Pair => "PAIR",
        Hit::CancelPair => "CANCEL PAIR",
        Hit::SoloistKey => "API KEY",
        Hit::LinkBack => "",
        Hit::PlaybackTab => "PLAYBACK",
        Hit::BrowseTab(crate::model::BrowseTab::Search) => "SEARCH",
        Hit::BrowseTab(crate::model::BrowseTab::Library) => "LIBRARY",
        Hit::BrowseTab(crate::model::BrowseTab::Queue) => "QUEUE",
        Hit::MusicTab(MusicKind::Track) => "TRACKS",
        Hit::MusicTab(MusicKind::Album) => "ALBUMS",
        Hit::MusicTab(MusicKind::Artist) => "ARTISTS",
        Hit::MusicTab(MusicKind::Playlist) => "PLAYLISTS",
        Hit::TagNew => "TAG:NEW",
        Hit::TagHipster => "TAG:HIPSTER",
        Hit::BrowseItem(_) => "",
        Hit::PagePrev => "PREV",
        Hit::PageNext => "NEXT",
        Hit::PageSize(5) => "5",
        Hit::PageSize(10) => "10",
        Hit::PageSize(_) => "PAGE",
        Hit::Back => "BACK",
        Hit::Key(_) => "",
        Hit::Backspace => "DEL",
        Hit::Submit => "GO",
        Hit::EditorName => "NAME",
        Hit::EditorDescription => "DESCRIPTION",
        Hit::TogglePublic => "PUBLIC",
        Hit::ToggleCollaborative => "COLLAB",
        Hit::TrackPlay => "PLAY",
        Hit::TrackQueue => "QUEUE",
        Hit::TrackSaveToggle => "SAVE",
        Hit::TrackRemoveToggle => "REMOVE",
        Hit::TrackAddPlaylist => "ADD TO PLAYLIST",
        Hit::AlbumPlay => "PLAY",
        Hit::AlbumSaveToggle => "SAVE",
        Hit::AlbumRemoveToggle => "REMOVE",
        Hit::ArtistFollowToggle => "FOLLOW",
        Hit::ArtistUnfollowToggle => "UNFOLLOW",
        Hit::PlaylistPlay => "PLAY",
        Hit::PlaylistSaveToggle => "SAVE",
        Hit::PlaylistRemoveToggle => "REMOVE",
        Hit::PlaylistEdit => "EDIT",
        Hit::PlaylistDelete => "DELETE",
        Hit::PlaylistClear => "CLEAR",
        Hit::PlaylistItemRemove(_) => "REMOVE",
        Hit::PlaylistItemMoveUp(_) => "UP",
        Hit::PlaylistItemMoveDown(_) => "DOWN",
        Hit::CreatePlaylist => "CREATE",
        Hit::EditOwnPlaylist(_) => "EDIT",
        Hit::Confirm => "CONFIRM",
        Hit::ConfirmCancel => "CANCEL",
        Hit::SetupNext => "NEXT",
        Hit::Paste => "PASTE",
        Hit::Skip => "SKIP",
        Hit::OpenAppDashboard | Hit::OpenSoloistDashboard => "OPEN DASHBOARD",
        Hit::CopyUri => "COPY URI",
    }
}

fn action_enabled(m: &Model, hit: Hit) -> bool {
    let caps = m.player.as_ref().map(|p| p.caps).unwrap_or_default();
    match hit {
        Hit::TrackPlay | Hit::AlbumPlay | Hit::PlaylistPlay => caps.can_play,
        Hit::TrackQueue => caps.can_add_to_queue,
        Hit::TrackSaveToggle
        | Hit::TrackRemoveToggle
        | Hit::AlbumSaveToggle
        | Hit::AlbumRemoveToggle
        | Hit::ArtistFollowToggle
        | Hit::ArtistUnfollowToggle
        | Hit::PlaylistSaveToggle
        | Hit::PlaylistRemoveToggle
        | Hit::PlaylistEdit
        | Hit::PlaylistDelete
        | Hit::PlaylistClear
        | Hit::PlaylistItemRemove(_)
        | Hit::PlaylistItemMoveUp(_)
        | Hit::PlaylistItemMoveDown(_)
        | Hit::TrackAddPlaylist
        | Hit::CreatePlaylist
        | Hit::EditOwnPlaylist(_)
        | Hit::Confirm => m.account_signed_in,
        Hit::EditorName
        | Hit::EditorDescription
        | Hit::TogglePublic
        | Hit::ToggleCollaborative
        | Hit::PagePrev
        | Hit::PageNext
        | Hit::PageSize(_)
        | Hit::BrowseTab(_)
        | Hit::MusicTab(_)
        | Hit::TagNew
        | Hit::TagHipster
        | Hit::ConfirmCancel
        | Hit::CancelPair
        | Hit::Paste
        | Hit::Skip
        | Hit::OpenAppDashboard
        | Hit::OpenSoloistDashboard
        | Hit::CopyUri => true,
        // BACK on the Sign In Screen leads to the Client ID step, which a
        // Client ID pinned in config does not have.
        Hit::Back => !matches!(m.screen, Screen::SignIn) || m.client_id_editable,
        Hit::SetupNext => m.setup_next_ready(),
        Hit::PlaybackTab => m.account_signed_in && m.playback_enabled,
        Hit::SignIn => !m.account_signed_in && !m.sign_in_pending,
        Hit::SoloistKey => {
            m.account_signed_in && m.playback_enabled && (m.pair_allowed || m.expired_build)
        }
        Hit::Pair => m.account_signed_in && m.playback_enabled && m.pair_allowed,
        Hit::Logout => m.account_signed_in,
        Hit::LinkBack => true,
        Hit::Prev
        | Hit::Play
        | Hit::Next
        | Hit::Shuffle
        | Hit::Repeat
        | Hit::Hp
        | Hit::MediaFormat(_)
        | Hit::MediaCycle
        | Hit::Key(_)
        | Hit::Backspace
        | Hit::Submit
        | Hit::BrowseItem(_) => true,
    }
}

fn draw_screen(
    m: &Model,
    l: &Layout,
    text: &mut Text,
    canvas: &mut Canvas,
    now: Instant,
    palette: &crate::palette::Palette,
    sl: &ScreenLayout,
) {
    let bg = opaque(palette.bg[0]);
    let ink = |i: usize| opaque(palette.ink[i]);
    let px = screen_text_px(l);
    if sl.metadata.w > 0 {
        let header = screen_header_text(m);
        let color = if header_notice(m).is_some() {
            opaque(palette.status[0].bright)
        } else {
            ink(3)
        };
        line(
            text,
            canvas,
            &header,
            st(px, Weight::SemiBold, color, Align::Left),
            sl.metadata,
            now,
        );
    }
    branding::draw_logo(canvas, sl.logo, bg);
    screen_button(
        text,
        canvas,
        sl.link_back,
        Hit::LinkBack,
        link_label(m),
        m,
        palette,
        true,
    );

    if sl.tabs[0].w > 0 {
        for (index, label) in ["SEARCH", "LIBRARY", "QUEUE"].into_iter().enumerate() {
            screen_button(
                text,
                canvas,
                sl.tabs[index],
                Hit::BrowseTab(match index {
                    0 => crate::model::BrowseTab::Search,
                    1 => crate::model::BrowseTab::Library,
                    _ => crate::model::BrowseTab::Queue,
                }),
                label,
                m,
                palette,
                m.account_signed_in,
            );
        }
    }
    if sl.kinds[0].w > 0 {
        let kinds = [
            (MusicKind::Track, "TRACKS"),
            (MusicKind::Album, "ALBUMS"),
            (MusicKind::Artist, "ARTISTS"),
            (MusicKind::Playlist, "PLAYLISTS"),
        ];
        for (index, (kind, label)) in kinds.into_iter().enumerate() {
            screen_button(
                text,
                canvas,
                sl.kinds[index],
                Hit::MusicTab(kind),
                label,
                m,
                palette,
                true,
            );
        }
    }
    if sl.tags[0].w > 0 {
        screen_button(
            text,
            canvas,
            sl.tags[0],
            Hit::TagNew,
            "TAG:NEW",
            m,
            palette,
            true,
        );
        screen_button(
            text,
            canvas,
            sl.tags[1],
            Hit::TagHipster,
            "TAG:HIPSTER",
            m,
            palette,
            true,
        );
    }
    if sl.instruction.w > 0 {
        let instruction = screen_instruction_text(m);
        line(
            text,
            canvas,
            &instruction,
            st(px, Weight::Regular, ink(2), Align::Left),
            sl.instruction,
            now,
        );
    }
    if sl.setup_uri.w > 0 {
        line(
            text,
            canvas,
            crate::spotify::auth::REGISTERED_REDIRECT_URI,
            st(px, Weight::SemiBold, ink(3), Align::Left),
            sl.setup_uri,
            now,
        );
    }
    if sl.setup_field.w > 0 {
        bevel(
            canvas,
            sl.setup_field,
            opaque(palette.bg[1]),
            opaque(palette.bg[3]),
            opaque(palette.ink[0]),
        );
        // The Soloist API Key is never drawn; the Client ID is not a secret.
        let shown = match &m.screen {
            Screen::Setup(SetupStep::ClientId) => m.setup_client_id.clone(),
            Screen::Setup(SetupStep::SoloistKey) => "*".repeat(m.setup_soloist_key.chars().count()),
            _ => String::new(),
        };
        line(
            text,
            canvas,
            &shown,
            st(px, Weight::Regular, ink(3), Align::Left),
            Rect::new(
                sl.setup_field.x + 2,
                sl.setup_field.y,
                (sl.setup_field.w - 4).max(1),
                sl.setup_field.h,
            ),
            now,
        );
    }
    if sl.cover.w > 0 {
        match &m.browse_art {
            Some(art) => draw_art_square(canvas, sl.cover, art),
            None => {
                let placeholder = crate::album::placeholder(crate::album::ART_SIZE, palette.ink);
                draw_art_square(canvas, sl.cover, &placeholder);
            }
        }
    }
    let row_text = screen_item_texts(m);
    for (index, rect) in sl.items.iter().copied().enumerate() {
        let hit = Hit::BrowseItem(index);
        let pressed = m.pressed == Some(hit);
        let hovered = m.hover == Some(hit);
        let face = if pressed || hovered {
            palette.bg[2]
        } else {
            palette.bg[1]
        };
        bevel(
            canvas,
            rect,
            opaque(face),
            opaque(palette.bg[3]),
            opaque(palette.ink[0]),
        );
        if let Some(label) = row_text.get(index) {
            let item_px = px.min((rect.h.saturating_sub(2)).max(8) as u32);
            line(
                text,
                canvas,
                label,
                st(item_px, Weight::Regular, ink(3), Align::Left),
                Rect::new(rect.x + 2, rect.y, (rect.w - 4).max(1), rect.h),
                now,
            );
        }
    }
    for &(rect, hit) in &sl.keys {
        let mut buf = [0u8; 8];
        let label = match hit {
            Hit::Key(ch) => {
                if ch == ' ' {
                    "SPACE"
                } else {
                    ch.encode_utf8(&mut buf)
                }
            }
            Hit::Backspace => "DEL",
            Hit::Submit => "GO",
            other => hit_label(other),
        };
        screen_button(text, canvas, rect, hit, label, m, palette, true);
    }
    for &(rect, hit) in &sl.actions {
        match hit {
            Hit::TogglePublic => {
                let on = matches!(
                    &m.screen,
                    Screen::Browse(BrowseView::PlaylistEditor(editor)) if editor.public
                );
                screen_toggle(text, canvas, rect, hit, "PUBLIC", m, palette, on);
            }
            Hit::ToggleCollaborative => {
                let on = matches!(
                    &m.screen,
                    Screen::Browse(BrowseView::PlaylistEditor(editor))
                        if editor.collaborative && !editor.public
                );
                screen_toggle(text, canvas, rect, hit, "COLLAB", m, palette, on);
            }
            other => {
                screen_button(
                    text,
                    canvas,
                    rect,
                    hit,
                    hit_label(hit),
                    m,
                    palette,
                    action_enabled(m, hit),
                );
                let _ = other;
            }
        }
    }
    for (rect, hit) in [
        (sl.page_prev, Hit::PagePrev),
        (sl.page_next, Hit::PageNext),
        (sl.page_size_5, Hit::PageSize(5)),
        (sl.page_size_10, Hit::PageSize(10)),
        (sl.back, Hit::Back),
        (sl.playback_tab, Hit::PlaybackTab),
    ] {
        screen_button(
            text,
            canvas,
            rect,
            hit,
            hit_label(hit),
            m,
            palette,
            action_enabled(m, hit),
        );
    }
    screen_button(
        text,
        canvas,
        sl.sign_in,
        Hit::SignIn,
        "SIGN IN",
        m,
        palette,
        !m.account_signed_in,
    );
    screen_button(
        text,
        canvas,
        sl.cancel_pair,
        Hit::CancelPair,
        "CANCEL PAIR",
        m,
        palette,
        true,
    );
    screen_button(
        text,
        canvas,
        sl.confirm,
        Hit::Confirm,
        "CONFIRM",
        m,
        palette,
        m.account_signed_in,
    );
    screen_button(
        text,
        canvas,
        sl.confirm_cancel,
        Hit::ConfirmCancel,
        "CANCEL",
        m,
        palette,
        true,
    );
    screen_button(
        text,
        canvas,
        sl.logout,
        Hit::Logout,
        "LOGOUT",
        m,
        palette,
        m.account_signed_in,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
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

/// One line of text in its box: left, centered or right-aligned, with smooth
/// marquee scrolling when left-aligned or centered text is wider than its box.
fn line(text: &mut Text, canvas: &mut Canvas, s: &str, style: Style, box_: Rect, now: Instant) {
    let Style {
        px,
        weight,
        color,
        align,
    } = style;
    if s.is_empty() || box_.w <= 0 || box_.h <= 0 {
        return;
    }
    let shaped = text.line(s, px, weight);
    let (w, bw) = (shaped.width, box_.w);
    let x = if w <= bw || align == Align::Right {
        match align {
            Align::Left => box_.x,
            Align::Center => box_.x + (bw - w) / 2,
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

/// How a button or toggle looks under the finger and pointer.
#[derive(Clone, Copy)]
struct Look {
    pressed: bool,
    hovered: bool,
    enabled: bool,
}

/// Chunky 16-bit arcade icon button with hard pixel drop shadow, 2px crisp
/// outline, top specular strip, and accent fill when active.
fn arcade_icon_button(
    canvas: &mut Canvas,
    r: Rect,
    icon: &Mask,
    icon_scale: i32,
    palette: &Palette,
    look: Look,
    accent_fill: bool,
) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    let Look {
        pressed,
        hovered,
        enabled,
    } = look;
    let shadow = if r.h >= 24 { 3 } else { 2 };
    let (dx, dy) = if pressed { (shadow, shadow) } else { (0, 0) };
    if !pressed {
        canvas.rect(r.translate(shadow, shadow), opaque(palette.well));
    }
    let face = if accent_fill {
        palette.accent
    } else if hovered {
        palette.bg[3]
    } else {
        palette.bg[2]
    };
    let border = if accent_fill || hovered {
        palette.ink[3]
    } else {
        palette.ink[1]
    };
    let icon_color = if !enabled {
        palette.ink[1]
    } else if accent_fill {
        palette.accent_ink
    } else {
        palette.ink[3]
    };
    let body = r.translate(dx, dy);
    canvas.rect(body, opaque(face));
    canvas.thick_frame(body, 2, opaque(border));
    if body.w > 6 && body.h >= 14 {
        let shine = mixed_towards(face, WHITE, 0.28);
        canvas.rect(
            Rect::new(body.x + 3, body.y + 2, body.w - 6, 2),
            opaque(shine),
        );
    }
    let size = 16 * icon_scale;
    let scaled = icon.scaled(icon_scale);
    canvas.mask(
        &scaled,
        body.x + (body.w - size) / 2,
        body.y + (body.h - size) / 2,
        Some(body),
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

/// Full-height 16-bit RPG mirror-reflection Spectrum Analyzer:
/// beat-reactive RPG frame, dithered header bar, 3-band colour-graded bars
/// with gravity peak caps, glowing horizon line, and dimmed mirror reflection.
fn visualizer(
    m: &Model,
    l: &Layout,
    text: &mut Text,
    canvas: &mut Canvas,
    palette: &Palette,
    now: Instant,
) {
    let v = l.viz;
    if v.w < 12 || v.h < 12 {
        return;
    }
    let outer = if m.is_playing() && m.beat_pulse > 0.52 {
        opaque(palette.accent)
    } else {
        opaque(palette.ink[2])
    };
    canvas.rpg_frame(
        v,
        opaque(palette.well),
        outer,
        opaque(palette.bg[0]),
        opaque(palette.bg[3]),
    );

    // Dithered top header strip inside the RPG frame when tall enough.
    let show_hdr = v.h >= 68;
    let hdr_h = if show_hdr {
        (v.h / 11).clamp(14, 20)
    } else {
        0
    };
    if show_hdr {
        let hdr = Rect::new(v.x + 6, v.y + 6, (v.w - 12).max(1), hdr_h);
        canvas.dither(hdr, opaque(palette.bg[1]), opaque(palette.bg[2]));
        let hdr_px = (hdr_h - 4).clamp(8, 12) as u32;
        line(
            text,
            canvas,
            "STEREO SPECTRUM",
            st(
                hdr_px,
                Weight::SemiBold,
                opaque(palette.ink[3]),
                Align::Left,
            ),
            Rect::new(hdr.x + 6, hdr.y, (hdr.w - 72).max(1), hdr.h),
            now,
        );
        let badge = if m.is_playing() && m.has_track() {
            m.media.short_label()
        } else {
            "IDLE"
        };
        line(
            text,
            canvas,
            badge,
            st(
                hdr_px,
                Weight::SemiBold,
                opaque(palette.accent),
                Align::Right,
            ),
            Rect::new(hdr.right() - 62, hdr.y, 56, hdr.h),
            now,
        );
    }

    let n = crate::audio::BANDS as i32;
    let pad_x = (v.w / 32).clamp(6, 14);
    let top_y = v.y + 6 + hdr_h + 4;
    let bot_y = v.bottom() - 8;
    if bot_y <= top_y + 4 {
        return;
    }
    let total_h = bot_y - top_y;
    let horizon_y = top_y + (total_h * 72 / 100);
    let up_h = (horizon_y - top_y - 4).max(4);
    let down_h = (bot_y - horizon_y - 2).max(2);

    let avail_w = (v.w - 2 * pad_x).max(n);
    let pitch = (avail_w / n).max(2);
    let gap = (pitch / 4).max(1);
    let bar_w = (pitch - gap).max(1);
    let x0 = v.x + (v.w - pitch * n) / 2;

    // Glowing horizon baseline.
    canvas.rect_alpha(
        Rect::new(v.x + 8, horizon_y, (v.w - 16).max(1), 2),
        palette.accent,
        140,
    );

    let cell = (up_h / 16).clamp(3, 8);
    let step = cell + 1;
    for i in 0..n {
        let x = x0 + i * pitch;
        let val = m.viz[i as usize];
        let h = ((val * up_h as f32).round() as i32).max(i32::from(val > 0.02));
        let mut y = horizon_y - 2;
        while y > horizon_y - 2 - h {
            let frac = (horizon_y - y) as f32 / up_h as f32;
            let col = if frac > 0.76 {
                palette.status[5].bright
            } else if frac > 0.48 {
                palette.status[3].bright
            } else {
                palette.accent
            };
            let ch = cell.min(y - (horizon_y - 2 - h)).max(1);
            canvas.rect(Rect::new(x, y - ch, bar_w, ch), opaque(col));
            y -= step;
        }
        // Sparkling gravity peak cap.
        let peak = m.peaks[i as usize];
        if peak > 0.03 {
            let py = (horizon_y - 2 - (peak * up_h as f32).round() as i32 - 3).max(top_y);
            canvas.rect(Rect::new(x, py, bar_w, 3.min(up_h)), opaque(palette.ink[3]));
        }
        // Dimmed inverted mirror reflection below horizon.
        let rh = (val * down_h as f32 * 0.85).round() as i32;
        if rh > 1 {
            canvas.rect_alpha(
                Rect::new(x, horizon_y + 3, bar_w, rh.min(down_h)),
                palette.accent,
                66,
            );
        }
    }
}
