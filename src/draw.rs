//! Drawing the Canvas: everything the user sees, from the Model and the Layout.

use std::sync::LazyLock;
use std::time::Instant;

/// Where marquee scrolling counts from: process start, so it never jumps.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

use crate::canvas::{Canvas, Mask, Rect, Rgba, opaque};
use crate::i18n;
use crate::layout::{Hit, Layout, ScreenLayout};
use crate::model::{
    BrowseView, EditorField, LEVEL_SECONDS, Model, Screen, SetupStep, State, format_time,
};
use crate::spotify::branding;
use crate::spotify::web::{MusicKind, WebItem};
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
    let screen_layout = l.screen_layout(&m.screen, m.confirmation.is_some());
    if !matches!(m.screen, Screen::Playback | Screen::Idle) {
        draw_screen(m, l, text, canvas, now, &palette, &screen_layout);
        return;
    }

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
            enabled: caps.can_shuffle,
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
            enabled: caps.can_repeat,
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
    if matches!(m.screen, Screen::Playback)
        && let Some(status) = m.status
    {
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
        let status_box = Rect::new(
            l.status.x,
            l.status.y,
            (l.status.w - screen_layout.logout.w - 4).max(0),
            l.status.h,
        );
        if status_box.w > 0 {
            line(
                text,
                canvas,
                &parts.join("   "),
                st(l.small_px, Weight::Regular, color, Align::Left),
                status_box,
                now,
            );
        }
    }

    // Dedicated Spotify attribution slot, adjacent link-back button, and the
    // Account Logout/pairing touches on the footer strip.
    branding::draw_logo(canvas, screen_layout.logo, bg(0));
    screen_button(
        text,
        canvas,
        screen_layout.link_back,
        Hit::LinkBack,
        link_label(m),
        m,
        &palette,
        true,
    );
    screen_button(
        text,
        canvas,
        screen_layout.logout,
        Hit::Logout,
        "LOGOUT",
        m,
        &palette,
        m.account_signed_in,
    );
    if matches!(m.screen, Screen::Idle) {
        screen_button(
            text,
            canvas,
            screen_layout.pair,
            Hit::Pair,
            "PAIR",
            m,
            &palette,
            m.account_signed_in && m.playback_enabled && m.pair_allowed,
        );
        screen_button(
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
        );
    }
    for (index, label) in ["SEARCH", "LIBRARY", "QUEUE"].into_iter().enumerate() {
        screen_button(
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
            &palette,
            m.account_signed_in,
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
    // Only the vinyl grooves/body spin; the Album Art label stays square,
    // uncropped and static.
    let groove_r = (label_r * 1.7).min(r - 6.0);
    if groove_r > label_r + 8.0 {
        let (sin, cos) = m.record_angle.sin_cos();
        canvas.disc(cx + groove_r * cos, cy + groove_r * sin, 3.0, bg(2));
    }
    canvas.disc(cx, cy, 5.0, bg(0));
    canvas.ring(cx, cy, 5.0, 4.0, ink(1));
    let label = Rect::new(
        (cx - label_r).floor() as i32,
        (cy - label_r).floor() as i32,
        (2.0 * label_r).ceil() as i32,
        (2.0 * label_r).ceil() as i32,
    );
    let mono = palette.ink;
    let source = match (&m.art, m.has_track()) {
        (Some(art), true) => art,
        _ => {
            let placeholder = crate::album::placeholder(crate::album::ART_SIZE, mono);
            draw_art_square(canvas, label, &placeholder);
            return;
        }
    };
    draw_art_square(canvas, label, source);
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
    palette: &crate::palette::Palette,
    enabled: bool,
) {
    if r.w <= 0 || r.h <= 0 || label.is_empty() {
        return;
    }
    let pressed = m.pressed == Some(hit);
    let hovered = m.hover == Some(hit);
    let face = if pressed || hovered {
        palette.bg[2]
    } else {
        palette.bg[1]
    };
    bevel(
        canvas,
        r,
        opaque(face),
        opaque(palette.bg[3]),
        opaque(palette.ink[0]),
    );
    let px = (r.h / 2).clamp(8, 12) as u32;
    let shaped = label_shaped(text, label, px);
    let x = r.x + (r.w - shaped.width) / 2;
    let color = opaque(if enabled {
        palette.ink[3]
    } else {
        palette.ink[1]
    });
    text.draw(canvas, &shaped, x, Layout::baseline(r, px), color, Some(r));
}

#[allow(clippy::too_many_arguments)]
fn screen_toggle(
    text: &mut Text,
    canvas: &mut Canvas,
    r: Rect,
    hit: Hit,
    label: &str,
    m: &Model,
    palette: &crate::palette::Palette,
    on: bool,
) {
    let pressed = m.pressed == Some(hit);
    let hovered = m.hover == Some(hit);
    let (face, color) = if on {
        (palette.accent, palette.accent_ink)
    } else if pressed || hovered {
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
    let px = (r.h / 2).clamp(8, 12) as u32;
    let shaped = label_shaped(text, label, px);
    let x = r.x + (r.w - shaped.width) / 2;
    text.draw(
        canvas,
        &shaped,
        x,
        Layout::baseline(r, px),
        opaque(color),
        Some(r),
    );
}

fn hit_label(hit: Hit) -> &'static str {
    match hit {
        Hit::Prev => "PREV",
        Hit::Play => "PLAY",
        Hit::Next => "NEXT",
        Hit::Shuffle => "SHUFFLE",
        Hit::Repeat => "REPEAT",
        Hit::Hp => "",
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
        pressed,
        hovered,
        enabled,
    } = look;
    let (face, icon_color) = if !enabled {
        if pressed || hovered {
            (palette.bg[2], palette.ink[1])
        } else {
            (palette.bg[1], palette.ink[1])
        }
    } else if on {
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
