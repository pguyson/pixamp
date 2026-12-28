//! The two Canvas arrangements: the **Wide Layout** and the **Standard Layout**.
//!
//! Each layout is designed once, in a fixed design grid (1280 by 360 for the
//! Wide Layout, 1280 by 720 for the Standard Layout), and then scaled to the
//! Host Monitor's grid. Because a Fat Pixel has the same physical size on every
//! monitor, the scale factor is simply how many times bigger the monitor is.

use crate::canvas::Rect;
use crate::model::{BrowseTab, BrowseView, MediaFormat, Screen, SetupStep};
use crate::spotify::branding::exclusion_zone;
use crate::spotify::web::MusicKind;

/// The edge of a Fat Pixel in millimetres.
pub const FAT_PIXEL_MM: f32 = 0.47;

/// Physical pixels per Fat Pixel: about 0.47 mm each. Monitors that do not
/// report a physical size get 2, the Xeneon Edge's value.
pub fn choose_scale(phys_w: u32, mm_w: u32) -> i32 {
    if mm_w == 0 || phys_w == 0 {
        return 2;
    }
    let pitch = mm_w as f32 / phys_w as f32;
    (FAT_PIXEL_MM / pitch).round().clamp(1.0, 16.0) as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Circle {
    pub cx: i32,
    pub cy: i32,
    pub r: i32,
}

/// Something a touch or click can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    // Playback transport, HP Bar, and media deck format switcher.
    Prev,
    Play,
    Next,
    Shuffle,
    Repeat,
    Hp,
    MediaFormat(MediaFormat),
    MediaCycle,
    // Account/Sign In, attribution and screen navigation.
    SignIn,
    Logout,
    Pair,
    CancelPair,
    SoloistKey,
    LinkBack,
    PlaybackTab,
    BrowseTab(BrowseTab),
    MusicTab(MusicKind),
    TagNew,
    TagHipster,
    BrowseItem(usize),
    PagePrev,
    PageNext,
    PageSize(u32),
    Back,
    // ASCII touch keyboard and playlist editor.
    Key(char),
    Backspace,
    Submit,
    EditorName,
    EditorDescription,
    TogglePublic,
    ToggleCollaborative,
    // Spotify item page actions.
    TrackPlay,
    TrackQueue,
    TrackSaveToggle,
    TrackRemoveToggle,
    TrackAddPlaylist,
    AlbumPlay,
    AlbumSaveToggle,
    AlbumRemoveToggle,
    ArtistFollowToggle,
    ArtistUnfollowToggle,
    PlaylistPlay,
    PlaylistSaveToggle,
    PlaylistRemoveToggle,
    PlaylistEdit,
    PlaylistDelete,
    PlaylistClear,
    PlaylistItemRemove(usize),
    PlaylistItemMoveUp(usize),
    PlaylistItemMoveDown(usize),
    CreatePlaylist,
    EditOwnPlaylist(usize),
    Confirm,
    ConfirmCancel,
    // Setup Screens.
    SetupNext,
    Paste,
    Skip,
    OpenAppDashboard,
    OpenSoloistDashboard,
    CopyUri,
}

/// Where everything sits, in Fat Pixels of one grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub wide: bool,
    pub narrow: bool,
    /// Physical pixels per Fat Pixel.
    pub scale: i32,
    pub grid_w: i32,
    pub grid_h: i32,
    /// Design grid units per Fat Pixel, one over the scale factor from design.
    pub factor: f32,

    /// Unified 16-bit RPG Top HUD banner frame.
    pub hud: Rect,
    /// Left (or top, in Narrow) Hero RPG card framing media, track info, HP and Transport.
    pub left_card: Rect,
    /// Dedicated Spotify Attribution tray frame.
    pub attr_card: Rect,
    /// The 4 tactile media format selector buttons (`VNL`, `TAPE`, `LD`, `CD`).
    pub media_buttons: [Rect; 4],
    /// Logout touch button inside the top HUD bar.
    pub hud_logout: Rect,

    pub record: Circle,
    /// Text boxes. The album box doubles as the notice line.
    pub title: Rect,
    pub artist: Rect,
    pub album: Rect,
    pub hp: Rect,
    pub time_left: Rect,
    pub time_right: Rect,
    pub xp: Rect,
    pub level_left: Rect,
    pub level_right: Rect,
    pub prev: Rect,
    pub play: Rect,
    pub next: Rect,
    pub shuffle: Rect,
    pub repeat: Rect,
    pub viz: Rect,
    pub clock: Rect,
    pub date: Rect,
    pub zones: Rect,
    /// Status strip text box in the HUD (or above attribution in Narrow).
    pub status: Rect,
    /// Dedicated official Spotify logo slot (70x19 Canvas pixels: full logo).
    pub logo: Rect,
    /// Spotify link-back touch button adjacent to the logo slot.
    pub link_back: Rect,
    /// Playback Canvas Search/Library/Queue touch tabs in the HUD bar.
    pub playback_tabs: [Rect; 3],

    pub title_px: u32,
    pub artist_px: u32,
    pub album_px: u32,
    pub small_px: u32,
    pub clock_px: u32,
    /// One icon pixel is this many Fat Pixels.
    pub icon_scale: i32,
    pub aux_icon_scale: i32,
}

/// Lay out the official Spotify logo and link-back button inside `tray`,
/// guaranteeing at least the official exclusion zone clear on all four sides.
fn attribution_tray_rects(tray: Rect, link_pref: i32) -> (Rect, Rect) {
    const FULL_W: i32 = 70;
    const FULL_H: i32 = 19;
    const ICON: i32 = 21;
    let full_zone = exclusion_zone(FULL_H as u32) as i32; // 10
    let icon_zone = exclusion_zone(ICON as u32) as i32; // 11
    let pad_x = full_zone.max(10);
    let usable_w = (tray.w - 2 * pad_x).max(1);
    if usable_w >= FULL_W + full_zone + 64 && tray.h >= FULL_H {
        let logo_x = tray.x + pad_x;
        let logo_y = tray.y + (tray.h - FULL_H) / 2;
        let logo = Rect::new(logo_x, logo_y, FULL_W, FULL_H);
        let max_link = (tray.right() - pad_x - (logo.right() + full_zone + 2)).max(1);
        let link_w = link_pref.min(max_link).max(1);
        let link_h = (tray.h - 10).clamp(18, 32).min(tray.h);
        let link_y = tray.y + (tray.h - link_h) / 2;
        let link_back = Rect::new(tray.right() - pad_x - link_w, link_y, link_w, link_h);
        (logo, link_back)
    } else {
        let logo_x = tray.x + icon_zone.min(tray.w / 6);
        let logo_y = tray.y + (tray.h - ICON) / 2;
        let logo = Rect::new(logo_x, logo_y, ICON, ICON);
        let max_link = (tray.right() - 4 - (logo.right() + icon_zone + 1)).max(1);
        let link_w = link_pref.min(max_link).max(1);
        let link_h = (tray.h - 8).clamp(16, 28).min(tray.h);
        let link_y = tray.y + (tray.h - link_h) / 2;
        let link_back = Rect::new(tray.right() - 4 - link_w, link_y, link_w, link_h);
        (logo, link_back)
    }
}

/// Four equal-width media format buttons (`VNL`, `TAPE`, `LD`, `CD`) across `x..x+w`.
fn media_picker_rects(x: i32, y: i32, w: i32, h: i32, gap: i32) -> [Rect; 4] {
    let gap = gap.max(1);
    let bw = ((w - 3 * gap) / 4).max(1);
    std::array::from_fn(|i| Rect::new(x + i as i32 * (bw + gap), y, bw, h.max(1)))
}

impl Layout {
    /// The layout for a buffer of `phys_w` by `phys_h` physical pixels.
    pub fn build(phys_w: u32, phys_h: u32, scale: i32) -> Layout {
        let scale = scale.max(1);
        let (gw, gh) = (
            (phys_w as i32 + scale - 1) / scale,
            (phys_h as i32 + scale - 1) / scale,
        );
        let wide = i64::from(phys_w) * 10 >= i64::from(phys_h) * 24;
        // A window the user made narrow or tall gets one column.
        let narrow = gw * 10 < gh * 11 || gw < 900;
        if wide {
            Layout::wide(gw, gh, scale)
        } else if narrow {
            Layout::narrow(gw, gh, scale)
        } else {
            Layout::standard(gw, gh, scale)
        }
    }

    /// Variant B (`ARCADE`) Narrow Layout: compact RPG HUD banner, stacked
    /// media/track/transport hero card, mirror-reflection visualizer, vitals
    /// strip, and clean Spotify attribution tray.
    fn narrow(gw: i32, gh: i32, scale: i32) -> Layout {
        let f = (gw as f32 / 480.0).min(gh as f32 / 860.0).clamp(0.22, 4.0);
        let s = |v: i32| (v as f32 * f).round() as i32;
        let pad = s(10).max(4);
        let gap = s(8).max(3);
        let w = (gw - 2 * pad).max(10);

        // Top compact RPG HUD bar.
        let hud_h = s(40).max(18);
        let hud = Rect::new(pad, pad, w, hud_h);
        let hud_in_y = hud.y + (hud_h - s(24).clamp(12, hud_h - 2)) / 2;
        let hud_btn_h = s(24).clamp(12, (hud_h - 4).max(1));
        let nav_gap = s(4).max(2);
        let nav_btn_w = ((w * 46 / 100 - 3 * nav_gap) / 4).max(16);
        let nav_total = 4 * nav_btn_w + 3 * nav_gap;
        let nav_x0 = hud.right() - s(6).max(3) - nav_total;
        let playback_tabs = [
            Rect::new(nav_x0, hud_in_y, nav_btn_w, hud_btn_h),
            Rect::new(nav_x0 + nav_btn_w + nav_gap, hud_in_y, nav_btn_w, hud_btn_h),
            Rect::new(
                nav_x0 + 2 * (nav_btn_w + nav_gap),
                hud_in_y,
                nav_btn_w,
                hud_btn_h,
            ),
        ];
        let hud_logout = Rect::new(
            nav_x0 + 3 * (nav_btn_w + nav_gap),
            hud_in_y,
            nav_btn_w,
            hud_btn_h,
        );

        let left_avail = (nav_x0 - hud.x - s(10).max(4)).max(12);
        let lv_w = (left_avail * 34 / 100).max(16);
        let xp_w = (left_avail * 36 / 100).max(14);
        let rem_w = (left_avail - lv_w - xp_w - 6).max(10);
        let level_left = Rect::new(hud.x + s(6).max(2), hud_in_y, lv_w, hud_btn_h);
        let xp_h = s(12).clamp(6, hud_btn_h);
        let xp = Rect::new(
            level_left.right() + 3,
            hud.y + (hud_h - xp_h) / 2,
            xp_w,
            xp_h,
        );
        let level_right = Rect::new(xp.right() + 3, hud_in_y, rem_w, hud_btn_h);

        // Bottom attribution tray, sized so the official logo + exclusion zone
        // never touch anything above it or exit the Canvas.
        let attr_h = s(44).max(40).min((gh / 4).max(26));
        let attr_card = Rect::new(pad, gh - pad - attr_h, w, attr_h);
        let (logo, link_back) = attribution_tray_rects(attr_card, s(144).max(96));
        let logo_zone = if logo.w >= 70 {
            exclusion_zone(19) as i32
        } else {
            exclusion_zone(21) as i32
        };
        let safe_bottom = (logo.y - logo_zone - 2).min(attr_card.y - gap);

        // Info/Clock/Status row just above attribution tray.
        let meta_h = s(18).max(10);
        let meta_y = (safe_bottom - meta_h).max(hud.bottom() + 4);
        let clock_w = (w * 12 / 100).max(24);
        let date_w = (w * 18 / 100).max(24);
        let zones_w = (w * 24 / 100).max(24);
        let status_w = (w - clock_w - date_w - zones_w - 9).max(24);
        let clock = Rect::new(pad, meta_y, clock_w, meta_h);
        let date = Rect::new(clock.right() + 3, meta_y, date_w, meta_h);
        let zones = Rect::new(date.right() + 3, meta_y, zones_w, meta_h);
        let status = Rect::new(zones.right() + 3, meta_y, status_w, meta_h);

        // Visualizer sits between the top hero card and the meta strip.
        let body_top = hud.bottom() + gap;
        let body_avail = (meta_y - gap - body_top).max(40);
        let viz_h = (body_avail * 30 / 100).clamp(24, s(230).max(24));
        let viz = Rect::new(pad, meta_y - gap - viz_h, w, viz_h);

        // Hero card occupies the rest of the column above the visualizer.
        let card_h = (viz.y - gap - body_top).max(40);
        let left_card = Rect::new(pad, body_top, w, card_h);
        let in_x = left_card.x + s(14).max(6);
        let in_w = (left_card.w - 2 * s(14).max(6)).max(20);

        // Reserve rows inside left_card from the bottom up, giving the media
        // bay whatever vertical room remains.
        let tr_h = s(52).clamp(18, (card_h / 5).max(18));
        let time_h = s(16).max(8);
        let hp_h = s(22).clamp(10, 26);
        let album_h = s(18).max(8);
        let artist_h = s(22).max(10);
        let title_h = s(30).max(12);
        let picker_h = s(22).clamp(12, 26);
        let row_gap = s(5).max(2);

        let tr_y = left_card.bottom() - s(10).max(4) - tr_h;
        let time_y = tr_y - row_gap - time_h;
        let hp_y = time_y - row_gap - hp_h;
        let album_y = hp_y - row_gap - album_h;
        let artist_y = album_y - 2 - artist_h;
        let title_y = artist_y - 2 - title_h;
        let picker_y = title_y - row_gap - picker_h;

        let media_top = left_card.y + s(10).max(4);
        let media_h = (picker_y - row_gap - media_top).max(24);
        let rec_r = ((media_h / 2) - 2).min(in_w * 40 / 100).max(10);
        let record = Circle {
            cx: left_card.x + left_card.w / 2,
            cy: media_top + media_h / 2,
            r: rec_r,
        };

        let picker_w = in_w.min(s(252).max(120));
        let picker_x = left_card.x + (left_card.w - picker_w) / 2;
        let media_buttons = media_picker_rects(picker_x, picker_y, picker_w, picker_h, s(4).max(2));

        let title = Rect::new(in_x, title_y, in_w, title_h);
        let artist = Rect::new(in_x, artist_y, in_w, artist_h);
        let album = Rect::new(in_x, album_y, in_w, album_h);

        let hp_lead = s(44).clamp(18, in_w / 4);
        let hp = Rect::new(in_x + hp_lead, hp_y, (in_w - hp_lead).max(20), hp_h);
        let time_left = Rect::new(hp.x, time_y, (hp.w / 2 - 2).max(10), time_h);
        let time_right = Rect::new(hp.x + hp.w / 2 + 2, time_y, (hp.w / 2 - 2).max(10), time_h);

        let play_w = (in_w * 24 / 100).clamp(24, s(84).max(24));
        let step_w = (in_w * 17 / 100).clamp(18, s(62).max(18));
        let aux_w = (in_w * 13 / 100).clamp(16, s(46).max(16));
        let t_gap = ((in_w - play_w - 2 * step_w - 2 * aux_w) / 4).max(3);
        let t_total = play_w + 2 * step_w + 2 * aux_w + 4 * t_gap;
        let tx0 = in_x + (in_w - t_total) / 2;
        let aux_h = (tr_h * 80 / 100).max(14);
        let aux_y = tr_y + (tr_h - aux_h) / 2;
        let shuffle = Rect::new(tx0, aux_y, aux_w, aux_h);
        let prev = Rect::new(shuffle.right() + t_gap, tr_y, step_w, tr_h);
        let play = Rect::new(prev.right() + t_gap, tr_y, play_w, tr_h);
        let next = Rect::new(play.right() + t_gap, tr_y, step_w, tr_h);
        let repeat = Rect::new(next.right() + t_gap, aux_y, aux_w, aux_h);

        Layout {
            wide: false,
            narrow: true,
            scale,
            grid_w: gw,
            grid_h: gh,
            factor: f,
            hud,
            left_card,
            attr_card,
            media_buttons,
            hud_logout,
            record,
            title,
            artist,
            album,
            hp,
            time_left,
            time_right,
            xp,
            level_left,
            level_right,
            prev,
            play,
            next,
            shuffle,
            repeat,
            viz,
            clock,
            date,
            zones,
            status,
            logo,
            link_back,
            playback_tabs,
            title_px: px(22, f),
            artist_px: px(16, f),
            album_px: px(13, f),
            small_px: px(12, f),
            clock_px: px(15, f),
            icon_scale: (tr_h.min(step_w) * 3 / 5 / 16).max(1),
            aux_icon_scale: (aux_h.min(aux_w) * 3 / 5 / 16).max(1),
        }
    }

    /// Variant B (`ARCADE`) Wide Layout (32:9, design 1280×360):
    /// Unified RPG top HUD banner frees the entire stage into two bold hero
    /// halves — media deck + RPG track/HP/transport left, full-height mirror
    /// spectrum + dedicated Spotify attribution tray right.
    fn wide(gw: i32, gh: i32, scale: i32) -> Layout {
        let f = gh as f32 / 360.0;
        let s = |v: i32| (v as f32 * f).round() as i32;
        let pad = s(10);
        let gap = s(12);

        // 1. Unified RPG Top HUD Banner
        let hud_h = s(44);
        let hud = Rect::new(pad, pad, gw - 2 * pad, hud_h);
        let btn_h = s(28);
        let btn_y = hud.y + (hud_h - btn_h) / 2;
        let btn_w = s(78);
        let btn_gap = s(6);
        let nav_total = 4 * btn_w + 3 * btn_gap;
        let nav_x0 = hud.right() - s(10) - nav_total;
        let playback_tabs = [
            Rect::new(nav_x0, btn_y, btn_w, btn_h),
            Rect::new(nav_x0 + btn_w + btn_gap, btn_y, btn_w, btn_h),
            Rect::new(nav_x0 + 2 * (btn_w + btn_gap), btn_y, btn_w, btn_h),
        ];
        let hud_logout = Rect::new(nav_x0 + 3 * (btn_w + btn_gap), btn_y, btn_w, btn_h);

        // Left side of HUD: Star LV + XP gauge + remaining mins + system vitals
        let level_left = Rect::new(hud.x + s(10), btn_y, s(80), btn_h);
        let xp_h = s(14);
        let xp = Rect::new(
            level_left.right() + s(4),
            hud.y + (hud_h - xp_h) / 2,
            s(124),
            xp_h,
        );
        let level_right = Rect::new(xp.right() + s(6), btn_y, s(42), btn_h);

        // Right-of-center inside HUD: Clock, Date, Zones cleanly left of SEARCH
        let zones_w = s(138);
        let date_w = s(92);
        let clock_w = s(60);
        let zones = Rect::new(nav_x0 - s(10) - zones_w, btn_y, zones_w, btn_h);
        let date = Rect::new(zones.x - s(6) - date_w, btn_y, date_w, btn_h);
        let clock = Rect::new(date.x - s(6) - clock_w, btn_y, clock_w, btn_h);

        let status_x = level_right.right() + s(10);
        let status_w = (clock.x - s(8) - status_x).max(20);
        let status = Rect::new(status_x, btn_y, status_w, btn_h);

        // 2. Two Balanced Hero Halves
        let stage_y = hud.bottom() + s(10);
        let stage_h = gh - stage_y - pad;
        let left_w = ((gw - 2 * pad - gap) * 54 / 100).max(s(500));
        let left_card = Rect::new(pad, stage_y, left_w, stage_h);

        let right_x = left_card.right() + gap;
        let right_w = (gw - right_x - pad).max(s(260));

        // Left Hero Card: Media Deck + Format Picker on left; Track/HP/Transport on right
        let rec_r = s(102);
        let record = Circle {
            cx: left_card.x + s(134),
            cy: stage_y + s(122),
            r: rec_r,
        };
        let media_buttons = media_picker_rects(
            left_card.x + s(20),
            left_card.bottom() - s(36),
            s(228),
            s(24),
            s(4),
        );

        let tx = left_card.x + s(266);
        let tw = (left_card.right() - tx - s(16)).max(s(160));
        let title = Rect::new(tx, stage_y + s(18), tw, s(36));
        let artist = Rect::new(tx, stage_y + s(56), tw, s(26));
        let album = Rect::new(tx, stage_y + s(84), tw, s(20));

        let hp_lead = s(48);
        let hp = Rect::new(
            tx + hp_lead,
            stage_y + s(116),
            (tw - hp_lead).max(40),
            s(24),
        );
        let half_hp = (hp.w - s(8)) / 2;
        let time_left = Rect::new(hp.x, hp.bottom() + s(4), half_hp, s(18));
        let time_right = Rect::new(hp.x + half_hp + s(8), hp.bottom() + s(4), half_hp, s(18));

        let tr_h = s(56);
        let tr_y = left_card.bottom() - s(76);
        let play_w = s(84).min(tw * 24 / 100);
        let step_w = s(62).min(tw * 17 / 100);
        let aux_w = s(46).min(tw * 13 / 100);
        let t_gap = ((tw - play_w - 2 * step_w - 2 * aux_w) / 4).max(s(6));
        let t_total = play_w + 2 * step_w + 2 * aux_w + 4 * t_gap;
        let tx0 = tx + (tw - t_total) / 2;
        let aux_h = s(46);
        let aux_y = tr_y + (tr_h - aux_h) / 2;
        let shuffle = Rect::new(tx0, aux_y, aux_w, aux_h);
        let prev = Rect::new(shuffle.right() + t_gap, tr_y, step_w, tr_h);
        let play = Rect::new(prev.right() + t_gap, tr_y, play_w, tr_h);
        let next = Rect::new(play.right() + t_gap, tr_y, step_w, tr_h);
        let repeat = Rect::new(next.right() + t_gap, aux_y, aux_w, aux_h);

        // Right Hero: Full-height Mirror Spectrum + Dedicated Attribution Tray
        let attr_h = s(46).max(42);
        let attr_card = Rect::new(right_x, gh - pad - attr_h, right_w, attr_h);
        let (logo, link_back) = attribution_tray_rects(attr_card, s(152));
        let logo_zone = if logo.w >= 70 {
            exclusion_zone(19) as i32
        } else {
            exclusion_zone(21) as i32
        };
        let viz_bottom = (attr_card.y - s(8)).min(logo.y - logo_zone - 2);
        let viz = Rect::new(right_x, stage_y, right_w, (viz_bottom - stage_y).max(20));

        Layout {
            wide: true,
            narrow: false,
            scale,
            grid_w: gw,
            grid_h: gh,
            factor: f,
            hud,
            left_card,
            attr_card,
            media_buttons,
            hud_logout,
            record,
            title,
            artist,
            album,
            hp,
            time_left,
            time_right,
            xp,
            level_left,
            level_right,
            prev,
            play,
            next,
            shuffle,
            repeat,
            viz,
            clock,
            date,
            zones,
            status,
            logo,
            link_back,
            playback_tabs,
            title_px: px(26, f),
            artist_px: px(18, f),
            album_px: px(14, f),
            small_px: px(13, f),
            clock_px: px(15, f),
            icon_scale: (tr_h * 3 / 5 / 16).max(1),
            aux_icon_scale: (aux_h * 3 / 5 / 16).max(1),
        }
    }

    /// Variant B (`ARCADE`) Standard Layout (16:9 / 16:10, design 1280×720):
    /// RPG Command Center — Top HUD banner, two balanced hero halves (media +
    /// track/HP/transport left, full-height mirror spectrum right), and a
    /// spacious full-width Spotify attribution tray along the bottom.
    fn standard(gw: i32, gh: i32, scale: i32) -> Layout {
        let f = (gh as f32 / 720.0).min(gw as f32 / 1180.0).clamp(0.4, 4.0);
        let s = |v: i32| (v as f32 * f).round() as i32;
        let pad = s(12);
        let gap = s(12);

        // 1. Top RPG HUD Banner
        let hud_h = s(48).max(34);
        let hud = Rect::new(pad, pad, gw - 2 * pad, hud_h);
        let btn_h = s(30).clamp(20, hud_h - 8);
        let btn_y = hud.y + (hud_h - btn_h) / 2;
        let btn_w = s(82).max(52);
        let btn_gap = s(6).max(3);
        let nav_total = 4 * btn_w + 3 * btn_gap;
        let nav_x0 = hud.right() - s(10) - nav_total;
        let playback_tabs = [
            Rect::new(nav_x0, btn_y, btn_w, btn_h),
            Rect::new(nav_x0 + btn_w + btn_gap, btn_y, btn_w, btn_h),
            Rect::new(nav_x0 + 2 * (btn_w + btn_gap), btn_y, btn_w, btn_h),
        ];
        let hud_logout = Rect::new(nav_x0 + 3 * (btn_w + btn_gap), btn_y, btn_w, btn_h);

        let level_left = Rect::new(hud.x + s(12), btn_y, s(78), btn_h);
        let xp_h = s(15).max(10);
        let xp = Rect::new(
            level_left.right() + s(4),
            hud.y + (hud_h - xp_h) / 2,
            s(106),
            xp_h,
        );
        let level_right = Rect::new(xp.right() + s(6), btn_y, s(38), btn_h);

        let zones_w = s(132);
        let date_w = s(86);
        let clock_w = s(56);
        let zones = Rect::new(nav_x0 - s(10) - zones_w, btn_y, zones_w, btn_h);
        let date = Rect::new(zones.x - s(6) - date_w, btn_y, date_w, btn_h);
        let clock = Rect::new(date.x - s(6) - clock_w, btn_y, clock_w, btn_h);

        let status_x = level_right.right() + s(10);
        let status_w = (clock.x - s(8) - status_x).max(20);
        let status = Rect::new(status_x, btn_y, status_w, btn_h);

        // 2. Full-Width Bottom Spotify Attribution Tray
        let attr_h = s(54).max(42);
        let attr_card = Rect::new(pad, gh - pad - attr_h, gw - 2 * pad, attr_h);
        let (logo, link_back) = attribution_tray_rects(attr_card, s(168));
        let logo_zone = if logo.w >= 70 {
            exclusion_zone(19) as i32
        } else {
            exclusion_zone(21) as i32
        };

        // 3. Two Balanced Hero Halves
        let body_y = hud.bottom() + gap;
        let body_bottom = (attr_card.y - gap).min(logo.y - logo_zone - 2);
        let body_h = (body_bottom - body_y).max(120);
        let left_w = ((gw - 2 * pad - gap) * 49 / 100).max(s(360));
        let left_card = Rect::new(pad, body_y, left_w, body_h);
        let right_x = left_card.right() + gap;
        let right_w = (gw - right_x - pad).max(s(240));

        // Left Hero Card internals (bottom-up reservation so nothing ever collides)
        let in_x = left_card.x + s(24);
        let in_w = (left_card.w - 2 * s(24)).max(120);
        let tr_h = s(64).clamp(36, body_h / 6);
        let time_h = s(20).max(12);
        let hp_h = s(24).max(14);
        let album_h = s(22).max(12);
        let artist_h = s(26).max(14);
        let title_h = s(36).max(18);
        let picker_h = s(26).max(18);
        let rg = s(8).max(4);

        let tr_y = left_card.bottom() - s(18) - tr_h;
        let time_y = tr_y - s(14) - time_h;
        let hp_y = time_y - s(4) - hp_h;
        let album_y = hp_y - s(12) - album_h;
        let artist_y = album_y - s(2) - artist_h;
        let title_y = artist_y - s(4) - title_h;
        let picker_y = title_y - rg - picker_h;

        let media_top = left_card.y + s(16);
        let media_h = (picker_y - rg - media_top).max(60);
        let rec_r = ((media_h / 2) - s(4)).min(in_w * 34 / 100).max(24);
        let record = Circle {
            cx: left_card.x + left_card.w / 2,
            cy: media_top + media_h / 2,
            r: rec_r,
        };

        let picker_w = s(268).min(in_w);
        let picker_x = left_card.x + (left_card.w - picker_w) / 2;
        let media_buttons = media_picker_rects(picker_x, picker_y, picker_w, picker_h, s(6).max(3));

        let title = Rect::new(in_x, title_y, in_w, title_h);
        let artist = Rect::new(in_x, artist_y, in_w, artist_h);
        let album = Rect::new(in_x, album_y, in_w, album_h);

        let hp_lead = s(50);
        let hp = Rect::new(in_x + hp_lead, hp_y, (in_w - hp_lead).max(60), hp_h);
        let half_hp = (hp.w - s(8)) / 2;
        let time_left = Rect::new(hp.x, time_y, half_hp, time_h);
        let time_right = Rect::new(hp.x + half_hp + s(8), time_y, half_hp, time_h);

        let play_w = s(96).min(in_w * 23 / 100);
        let step_w = s(70).min(in_w * 17 / 100);
        let aux_w = s(52).min(in_w * 13 / 100);
        let t_gap = ((in_w - play_w - 2 * step_w - 2 * aux_w) / 4).max(s(8));
        let t_total = play_w + 2 * step_w + 2 * aux_w + 4 * t_gap;
        let tx0 = in_x + (in_w - t_total) / 2;
        let aux_h = s(50).min(tr_h * 82 / 100);
        let aux_y = tr_y + (tr_h - aux_h) / 2;
        let shuffle = Rect::new(tx0, aux_y, aux_w, aux_h);
        let prev = Rect::new(shuffle.right() + t_gap, tr_y, step_w, tr_h);
        let play = Rect::new(prev.right() + t_gap, tr_y, play_w, tr_h);
        let next = Rect::new(play.right() + t_gap, tr_y, step_w, tr_h);
        let repeat = Rect::new(next.right() + t_gap, aux_y, aux_w, aux_h);

        let viz = Rect::new(right_x, body_y, right_w, body_h);

        Layout {
            wide: false,
            narrow: false,
            scale,
            grid_w: gw,
            grid_h: gh,
            factor: f,
            hud,
            left_card,
            attr_card,
            media_buttons,
            hud_logout,
            record,
            title,
            artist,
            album,
            hp,
            time_left,
            time_right,
            xp,
            level_left,
            level_right,
            prev,
            play,
            next,
            shuffle,
            repeat,
            viz,
            clock,
            date,
            zones,
            status,
            logo,
            link_back,
            playback_tabs,
            title_px: px(28, f),
            artist_px: px(18, f),
            album_px: px(15, f),
            small_px: px(14, f),
            clock_px: px(16, f),
            icon_scale: (tr_h * 3 / 5 / 16).max(1),
            aux_icon_scale: (aux_h * 3 / 5 / 16).max(1),
        }
    }
}

/// Footer strip: Status text, dedicated official Spotify logo slot, and the
/// adjacent Spotify link-back button. The logo slot is 70x19 Canvas pixels when
/// room permits the full official logo; it falls back to a 21x21 icon slot when
/// the strip is too narrow. Adjacent supporting boxes retain at least the
/// exclusion zone (half the rendered icon height).
#[cfg(test)]
fn footer_rects(
    x0: i32,
    area_w: i32,
    gh: i32,
    preferred_status: i32,
    preferred_link: i32,
) -> (Rect, Rect, Rect) {
    const FULL_W: i32 = 70;
    const FULL_H: i32 = 19;
    const ICON: i32 = 21;
    let gap = exclusion_zone(FULL_H as u32).max(1) as i32 + 1;
    let icon_gap = exclusion_zone(ICON as u32) as i32;
    let usable = area_w.max(1);
    if usable >= FULL_W + preferred_link.min(90) + 2 * gap + preferred_status.min(40) {
        let link_w = preferred_link
            .min(usable.saturating_sub(FULL_W + 2 * gap + preferred_status.min(40)))
            .max(1);
        let status_w = usable.saturating_sub(FULL_W + link_w + 2 * gap).max(1);
        let status = Rect::new(x0, gh - 20, status_w, 20);
        let logo = Rect::new(x0 + status_w + gap, gh - FULL_H, FULL_W, FULL_H);
        let link_back = Rect::new(logo.x + FULL_W + gap, gh - 24, link_w, 24);
        (status, logo, link_back)
    } else {
        let link_w = preferred_link
            .min(usable.saturating_sub(ICON + 2 * icon_gap + 20))
            .max(1);
        let status_w = usable.saturating_sub(ICON + link_w + 2 * icon_gap).max(1);
        let status = Rect::new(x0, gh - 20, status_w, 20);
        let logo = Rect::new(x0 + status_w + icon_gap, gh - ICON, ICON, ICON);
        let link_back = Rect::new(logo.x + ICON + icon_gap, gh - 24, link_w, 24);
        (status, logo, link_back)
    }
}

/// Screen-specific touch geometry for Sign In, Browse lists/details, pairing,
/// keyboard editors, confirmations and playback header/footer tabs.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenLayout {
    pub grid_w: i32,
    pub grid_h: i32,
    /// Header metadata text box.
    pub metadata: Rect,
    /// Dedicated Spotify logo slot adjacent to metadata/link-back.
    pub logo: Rect,
    /// Spotify link-back touch button adjacent to metadata/link-back.
    pub link_back: Rect,
    /// Browse root tabs Search/Library/Queue.
    pub tabs: [Rect; 3],
    /// Music-kind filter tabs Tracks/Albums/Artists/Playlists.
    pub kinds: [Rect; 4],
    /// Tag filter buttons tag:new / tag:hipster.
    pub tags: [Rect; 2],
    /// Touch keyboard keys and controls.
    pub keys: Vec<(Rect, Hit)>,
    /// Paged list item rows.
    pub items: Vec<Rect>,
    /// Page navigation/limit controls.
    pub page_prev: Rect,
    pub page_next: Rect,
    pub page_size_5: Rect,
    pub page_size_10: Rect,
    /// Back button.
    pub back: Rect,
    /// Detail/list action buttons.
    pub actions: Vec<(Rect, Hit)>,
    /// Confirmation accept/cancel buttons.
    pub confirm: Rect,
    pub confirm_cancel: Rect,
    /// Account Sign In / Logout / pairing controls.
    pub sign_in: Rect,
    pub logout: Rect,
    pub pair: Rect,
    /// Idle Screen SOLOIST KEY (or DOWNLOADS) control beside PAIR.
    pub soloist_key: Rect,
    pub cancel_pair: Rect,
    /// Playback Canvas header tabs (Browse Search/Library/Queue).
    pub playback_tabs: [Rect; 3],
    /// Pairing screen LAN instruction text box (non-touch).
    pub instruction: Rect,
    /// Spotify App step redirect URI line (non-touch).
    pub setup_uri: Rect,
    /// Client ID and Soloist API Key step field line (non-touch).
    pub setup_field: Rect,
    /// Persistent/transient notice strip box.
    pub notice: Rect,
    /// Album/song cover art box on item pages/lists (square, uncropped).
    pub cover: Rect,
    pub playback_tab: Rect,
}

/// Keys on the touch keyboard: 26 letters, 10 digits, space, hyphen,
/// apostrophe, backspace and submit.
const KEYBOARD_KEYS: usize = 41;
/// Tallest a key is drawn. The entry screens have height to spare and no
/// list to fit, so their keys stop growing here.
const MAX_KEY_H: i32 = 44;

/// Rows the touch keyboard needs inside `inner_w` Fat Pixels.
fn keyboard_rows(inner_w: i32) -> i32 {
    let cols = (inner_w / 38).clamp(6, 12);
    KEYBOARD_KEYS.div_ceil(cols as usize) as i32
}

impl ScreenLayout {
    fn empty(grid_w: i32, grid_h: i32) -> Self {
        let zero = Rect::new(0, 0, 0, 0);
        Self {
            grid_w,
            grid_h,
            metadata: zero,
            logo: zero,
            link_back: zero,
            tabs: [zero; 3],
            kinds: [zero; 4],
            tags: [zero; 2],
            keys: Vec::new(),
            items: Vec::new(),
            page_prev: zero,
            page_next: zero,
            page_size_5: zero,
            page_size_10: zero,
            back: zero,
            actions: Vec::new(),
            confirm: zero,
            confirm_cancel: zero,
            sign_in: zero,
            logout: zero,
            pair: zero,
            soloist_key: zero,
            cancel_pair: zero,
            playback_tabs: [zero; 3],
            instruction: zero,
            setup_uri: zero,
            setup_field: zero,
            notice: zero,
            cover: zero,
            playback_tab: zero,
        }
    }

    /// Header strip with metadata text, dedicated Spotify logo slot and the
    /// adjacent link-back button. Adjacent boxes keep at least the logo
    /// exclusion zone (half the rendered icon height).
    fn header(mut self, margin: i32) -> Self {
        const FULL_W: i32 = 70;
        const FULL_H: i32 = 19;
        const ICON: i32 = 21;
        let header_y = margin;
        let available = (self.grid_w - 2 * margin).max(1);
        let full_gap = exclusion_zone(FULL_H as u32).max(1) as i32 + 1;
        let icon_gap = exclusion_zone(ICON as u32).max(1) as i32;
        if available >= FULL_W + 2 * full_gap + 2 {
            let link_w = 136
                .min(available.saturating_sub(FULL_W + 2 * full_gap + 1))
                .max(1);
            let meta_w = available.saturating_sub(FULL_W + link_w + 2 * full_gap);
            let logo = Rect::new(margin + meta_w + full_gap, header_y + 2, FULL_W, FULL_H);
            self.metadata = Rect::new(margin, header_y + 2, meta_w, 20);
            self.logo = logo;
            self.link_back = Rect::new(logo.x + FULL_W + full_gap, header_y, link_w, 24);
        } else if available > ICON + 2 * icon_gap {
            let link_w = 136
                .min(available.saturating_sub(ICON + 2 * icon_gap + 1))
                .max(1);
            let meta_w = available.saturating_sub(ICON + link_w + 2 * icon_gap);
            let logo = Rect::new(margin + meta_w + icon_gap, header_y, ICON, ICON);
            self.metadata = Rect::new(margin, header_y + 2, meta_w, 20);
            self.logo = logo;
            self.link_back = Rect::new(logo.x + ICON + icon_gap, header_y, link_w, 24);
        } else {
            let link_w = 1.min(available);
            self.metadata = Rect::new(margin, header_y + 2, 0, 20);
            self.logo = Rect::new(
                margin + icon_gap.min(available),
                header_y,
                ICON.min(available),
                ICON.min(available),
            );
            self.link_back = Rect::new(
                margin + icon_gap.min(available) + ICON.min(available) + icon_gap.min(available),
                header_y,
                link_w,
                24,
            );
        }
        self
    }

    /// Touch keyboard grid: Latin letters, digits, space, hyphen, apostrophe,
    /// backspace and submit. No Thai or extra punctuation keys.
    fn keyboard(&mut self, margin: i32, y: i32, height: i32, button_h: i32, gap: i32) -> i32 {
        let mut chars: Vec<char> = ('a'..='z')
            .chain('0'..='9')
            .chain([' ', '-', '\''])
            .collect();
        let mut keys: Vec<Hit> = chars.drain(..).map(Hit::Key).collect();
        keys.push(Hit::Backspace);
        keys.push(Hit::Submit);
        let available = self.grid_w - 2 * margin;
        let cols = (available / 38).clamp(6, 12) as usize;
        let col_w = ((available - (cols as i32 - 1) * gap) / cols as i32).max(1);
        let rows = keys.len().div_ceil(cols);
        let key_h = ((height - (rows as i32 - 1) * gap) / rows as i32)
            .max(button_h)
            .max(10);
        let mut bottom = y;
        for (index, hit) in keys.into_iter().enumerate() {
            let col = index % cols;
            let row = index / cols;
            let rect = Rect::new(
                margin + col as i32 * (col_w + gap),
                y + row as i32 * (key_h + gap),
                col_w,
                key_h,
            );
            bottom = bottom.max(rect.bottom());
            self.keys.push((rect, hit));
        }
        bottom
    }

    fn page_row(&mut self, margin: i32, y: i32, height: i32, gap: i32, root: bool, search: bool) {
        let available = self.grid_w - 2 * margin;
        let mut buttons: Vec<Hit> = vec![Hit::PagePrev, Hit::PageNext];
        if search {
            buttons.push(Hit::PageSize(5));
            buttons.push(Hit::PageSize(10));
        }
        buttons.push(Hit::Back);
        if root {
            buttons.push(Hit::PlaybackTab);
        }
        let count = buttons.len() as i32;
        let width = ((available - (count - 1) * gap) / count).max(1);
        for (index, hit) in buttons.into_iter().enumerate() {
            let rect = Rect::new(margin + index as i32 * (width + gap), y, width, height);
            match hit {
                Hit::PagePrev => self.page_prev = rect,
                Hit::PageNext => self.page_next = rect,
                Hit::PageSize(5) => self.page_size_5 = rect,
                Hit::PageSize(10) => self.page_size_10 = rect,
                Hit::Back => self.back = rect,
                Hit::PlaybackTab => self.playback_tab = rect,
                _ => {}
            }
        }
    }

    fn action_row(&mut self, margin: i32, y: i32, height: i32, gap: i32, hits: &[Hit]) {
        if hits.is_empty() {
            return;
        }
        let available = self.grid_w - 2 * margin;
        let count = hits.len() as i32;
        let width = ((available - (count - 1) * gap) / count).max(1);
        for (index, hit) in hits.iter().copied().enumerate() {
            let rect = Rect::new(margin + index as i32 * (width + gap), y, width, height);
            self.actions.push((rect, hit));
        }
    }

    fn item_rows(&mut self, margin: i32, y: i32, count: usize, height: i32, gap: i32) -> i32 {
        let available = self.grid_w - 2 * margin;
        for index in 0..count.min(10) {
            self.items.push(Rect::new(
                margin,
                y + index as i32 * (height + gap),
                available,
                height,
            ));
        }
        y + count.min(10) as i32 * height + (count.min(10).saturating_sub(1) as i32) * gap
    }

    /// Construct screen-specific touch geometry. `confirmation` places touch
    /// Confirm/Cancel buttons in the footer strip when a destructive operation
    /// is awaiting confirmation.
    pub fn build(layout: &Layout, screen: &Screen, confirmation: bool) -> Self {
        let gw = layout.grid_w;
        let gh = layout.grid_h;
        let mut screen_layout = Self::empty(gw, gh);
        if matches!(screen, Screen::Playback | Screen::Idle) {
            screen_layout.logo = layout.logo;
            screen_layout.link_back = layout.link_back;
            screen_layout.playback_tabs = layout.playback_tabs;
            screen_layout.logout = layout.hud_logout;
            if matches!(screen, Screen::Idle) {
                // Spacious PAIR and API KEY touch buttons occupy the transport
                // row on the Idle Screen, cleanly clear of the Spotify logo.
                let left_x = layout.shuffle.x;
                let right_x = layout.repeat.right();
                let row_w = (right_x - left_x).max(20);
                let gap = (8.0 * layout.factor).round().max(4.0) as i32;
                let btn_w = ((row_w - gap) / 2).max(1);
                let btn_h = layout.play.h.clamp(22, 48);
                let btn_y = layout.play.y + (layout.play.h - btn_h) / 2;
                screen_layout.pair = Rect::new(left_x, btn_y, btn_w, btn_h);
                screen_layout.soloist_key = Rect::new(
                    left_x + btn_w + gap,
                    btn_y,
                    (row_w - btn_w - gap).max(1),
                    btn_h,
                );
            }
        } else {
            let margin = (gw.min(gh) / 30).max(8);
            screen_layout = screen_layout.header(margin);
            if confirmation {
                let available = gw - 2 * margin;
                let gap = 4;
                let width = ((available - gap) / 2).max(1);
                screen_layout.confirm = Rect::new(margin, gh - 14, width, 14);
                screen_layout.logout = Rect::new(0, 0, 0, 0);
                screen_layout.confirm_cancel =
                    Rect::new(margin + width + gap, gh - 14, width.max(1), 14);
            }
            let header_bottom = margin + 24;
            let body_y = header_bottom + exclusion_zone(19) as i32;
            let browse = matches!(screen, Screen::Browse(_));
            let footer_h = if browse || confirmation { 14 } else { 0 };
            let bottom = gh - margin - footer_h;
            if browse && !confirmation {
                let available = gw - 2 * margin;
                screen_layout.logout =
                    Rect::new(margin, gh - footer_h, (available / 3).max(1), footer_h);
            }
            let available_h = bottom.saturating_sub(body_y).max(1);
            let compact = available_h < 330;
            let compact_h = if compact { 10 } else { 16 };
            let button_h = if compact { compact_h } else { 24 };
            let gap = if compact { 2 } else { 4 };
            let item_h = compact_h.max(10);
            let item_gap = 1;
            // Screens made of a few rows and no list have room for
            // full-height buttons however short the window.
            let roomy = matches!(screen, Screen::SignIn | Screen::Pairing | Screen::Setup(_))
                && available_h >= 120;
            let (button_h, gap) = if roomy { (24, 4) } else { (button_h, gap) };
            let mut y = body_y;
            match screen {
                Screen::SignIn => {
                    screen_layout.instruction =
                        Rect::new(margin, y, gw - 2 * margin, if compact { 36 } else { 50 });
                    let row_y = screen_layout.instruction.bottom() + gap;
                    let available = gw - 2 * margin;
                    let button_w = ((available - gap) / 2).max(1);
                    screen_layout.sign_in = Rect::new(margin, row_y, button_w, button_h);
                    screen_layout.back =
                        Rect::new(margin + button_w + gap, row_y, button_w, button_h);
                }
                Screen::Setup(step) => {
                    // One text line per row: the step's instruction, then the
                    // redirect URI or the field the touch keyboard edits.
                    let px = (12.0 * layout.factor).round() as i32;
                    let text_h = px + if compact && !roomy { 4 } else { 6 };
                    let inner_w = gw - 2 * margin;
                    screen_layout.instruction = Rect::new(margin, y, inner_w, text_h);
                    let mut row_y = screen_layout.instruction.bottom() + gap;
                    match step {
                        SetupStep::SpotifyApp => {
                            screen_layout.setup_uri = Rect::new(margin, row_y, inner_w, text_h);
                            row_y += text_h + gap;
                            screen_layout.action_row(
                                margin,
                                row_y,
                                button_h,
                                gap,
                                &[Hit::OpenAppDashboard, Hit::CopyUri, Hit::SetupNext],
                            );
                        }
                        SetupStep::ClientId | SetupStep::SoloistKey => {
                            screen_layout.setup_field = Rect::new(margin, row_y, inner_w, text_h);
                            row_y += text_h + gap;
                            // The keyboard fills the height the button row
                            // leaves, with keys at most `MAX_KEY_H` tall.
                            let left = bottom.saturating_sub(row_y + button_h + gap).max(20);
                            let rows = keyboard_rows(inner_w);
                            let keys_h = left.min(rows * MAX_KEY_H + (rows - 1) * item_gap);
                            let keys_bottom =
                                screen_layout.keyboard(margin, row_y, keys_h, compact_h, item_gap);
                            let hits: &[Hit] = match step {
                                SetupStep::ClientId => &[Hit::Paste, Hit::Back, Hit::SetupNext],
                                SetupStep::SoloistKey => &[
                                    Hit::OpenSoloistDashboard,
                                    Hit::Paste,
                                    Hit::Skip,
                                    Hit::SetupNext,
                                ],
                                SetupStep::SpotifyApp => &[],
                            };
                            screen_layout.action_row(
                                margin,
                                keys_bottom + gap,
                                button_h,
                                gap,
                                hits,
                            );
                        }
                    }
                }
                Screen::Pairing => {
                    screen_layout.instruction =
                        Rect::new(margin, y, gw - 2 * margin, if compact { 36 } else { 70 });
                    let row_y = screen_layout.instruction.bottom() + gap;
                    let available = gw - 2 * margin;
                    screen_layout.cancel_pair =
                        Rect::new(margin, row_y, ((available - gap) / 2).max(1), button_h);
                }
                Screen::Browse(view) => {
                    let root = matches!(
                        view,
                        BrowseView::Search { .. }
                            | BrowseView::Library { .. }
                            | BrowseView::Queue { .. }
                    );
                    let search = matches!(view, BrowseView::Search { .. });
                    let tabs_y = y;
                    let available = gw - 2 * margin;
                    screen_layout.tabs = {
                        let tab_gap = 4;
                        let width = ((available - 2 * tab_gap) / 3).max(1);
                        [
                            Rect::new(margin, tabs_y, width, button_h),
                            Rect::new(margin + width + tab_gap, tabs_y, width, button_h),
                            Rect::new(margin + 2 * (width + tab_gap), tabs_y, width, button_h),
                        ]
                    };
                    if root {
                        y = tabs_y + button_h + gap;
                        let show_kinds =
                            matches!(view, BrowseView::Search { .. } | BrowseView::Library { .. });
                        if show_kinds {
                            let kinds_gap = 4;
                            let width = ((available - 3 * kinds_gap) / 4).max(1);
                            screen_layout.kinds = std::array::from_fn(|i| {
                                Rect::new(
                                    margin + i as i32 * (width + kinds_gap),
                                    y,
                                    width,
                                    button_h,
                                )
                            });
                            y += button_h + gap;
                        }
                        if search {
                            let tag_gap = 4;
                            let width = ((available - tag_gap) / 2).max(1);
                            screen_layout.tags = [
                                Rect::new(margin, y, width, button_h),
                                Rect::new(margin + width + tag_gap, y, width, button_h),
                            ];
                            y += button_h + gap;
                            let remaining = bottom.saturating_sub(y);
                            let keys_h = remaining
                                .saturating_sub(item_h * 10 + 9 + compact_h + gap * 2)
                                .max(20);
                            let keys_bottom =
                                screen_layout.keyboard(margin, y, keys_h, compact_h, item_gap);
                            y = keys_bottom + gap;
                        }
                        let item_count = match view {
                            BrowseView::Search { page, .. } => page.items.len(),
                            BrowseView::Library { data, .. } => data.items.len(),
                            BrowseView::Queue { items, .. } => items.len(),
                            _ => 0,
                        };
                        y = screen_layout.item_rows(margin, y, item_count, item_h, item_gap) + gap;
                        screen_layout.page_row(margin, y, compact_h, gap, true, search);
                    } else {
                        y = tabs_y + button_h + gap;
                        match view {
                            BrowseView::Album { tracks, album, .. } => {
                                let cover = if compact { 64 } else { 96 };
                                screen_layout.cover = Rect::new(margin, y, cover, cover);
                                let items_y = screen_layout.cover.bottom() + gap.max(2);
                                let items_end = screen_layout.item_rows(
                                    margin,
                                    items_y,
                                    tracks.items.len(),
                                    item_h,
                                    item_gap,
                                );
                                let actions_y = items_end + gap;
                                screen_layout.action_row(
                                    margin,
                                    actions_y,
                                    compact_h,
                                    gap,
                                    &[Hit::AlbumPlay, Hit::AlbumSaveToggle, Hit::AlbumRemoveToggle],
                                );
                                screen_layout.page_row(
                                    margin,
                                    actions_y + compact_h + gap,
                                    compact_h,
                                    gap,
                                    false,
                                    false,
                                );
                                if album.is_none() {
                                    screen_layout.cover = Rect::new(0, 0, 0, 0);
                                }
                            }
                            BrowseView::Artist { albums, artist, .. } => {
                                let cover = if compact { 64 } else { 96 };
                                screen_layout.cover = Rect::new(margin, y, cover, cover);
                                let items_y = screen_layout.cover.bottom() + gap.max(2);
                                let items_end = screen_layout.item_rows(
                                    margin,
                                    items_y,
                                    albums.items.len(),
                                    item_h,
                                    item_gap,
                                );
                                let actions_y = items_end + gap;
                                screen_layout.action_row(
                                    margin,
                                    actions_y,
                                    compact_h,
                                    gap,
                                    &[Hit::ArtistFollowToggle, Hit::ArtistUnfollowToggle],
                                );
                                screen_layout.page_row(
                                    margin,
                                    actions_y + compact_h + gap,
                                    compact_h,
                                    gap,
                                    false,
                                    false,
                                );
                                if artist.is_none() {
                                    screen_layout.cover = Rect::new(0, 0, 0, 0);
                                }
                            }
                            BrowseView::Playlist { detail, .. } => {
                                let cover = if compact { 64 } else { 96 };
                                let cover_y = tabs_y + button_h + gap;
                                screen_layout.cover = Rect::new(margin, cover_y, cover, cover);
                                let items_y = screen_layout.cover.bottom() + gap.max(2);
                                let item_len = detail.items.items.len().min(10) as i32;
                                let count = detail.items.items.len().min(5) as i32;
                                let footer_limit = gh - footer_h;
                                let estimated_items_end = items_y
                                    + item_len * item_h
                                    + item_len.saturating_sub(1) * item_gap;
                                let estimated_bottom = if count > 0 {
                                    estimated_items_end + 5 * compact_h + 5 * gap
                                } else {
                                    estimated_items_end + 2 * compact_h + 2 * gap
                                };
                                let (play_h, play_gap, play_item_h) =
                                    if estimated_bottom > footer_limit {
                                        if compact {
                                            (8, 1, 8)
                                        } else {
                                            (compact_h, 2, item_h)
                                        }
                                    } else {
                                        (compact_h, gap, item_h)
                                    };
                                let items_y = screen_layout.cover.bottom() + play_gap.max(2);
                                let items_end = screen_layout.item_rows(
                                    margin,
                                    items_y,
                                    detail.items.items.len(),
                                    play_item_h,
                                    item_gap,
                                );
                                let actions_y = items_end + play_gap;
                                screen_layout.action_row(
                                    margin,
                                    actions_y,
                                    play_h,
                                    play_gap,
                                    &[
                                        Hit::PlaylistPlay,
                                        Hit::PlaylistSaveToggle,
                                        Hit::PlaylistRemoveToggle,
                                        Hit::PlaylistEdit,
                                        Hit::PlaylistDelete,
                                        Hit::PlaylistClear,
                                    ],
                                );
                                let per_item_y = actions_y + play_h + play_gap;
                                if count > 0 {
                                    let width = if count > 1 {
                                        ((gw - 2 * margin - (count - 1) * play_gap) / count).max(1)
                                    } else {
                                        (gw - 2 * margin).max(1)
                                    };
                                    for row in 0..3 {
                                        for index in 0..count {
                                            let hit = match row {
                                                0 => Hit::PlaylistItemMoveUp(index as usize),
                                                1 => Hit::PlaylistItemMoveDown(index as usize),
                                                _ => Hit::PlaylistItemRemove(index as usize),
                                            };
                                            let rect = Rect::new(
                                                margin + index * (width + play_gap),
                                                per_item_y + row * (play_h + play_gap),
                                                width,
                                                play_h,
                                            );
                                            screen_layout.actions.push((rect, hit));
                                        }
                                    }
                                    let page_y = per_item_y + 3 * play_h + 2 * play_gap + play_gap;
                                    screen_layout
                                        .page_row(margin, page_y, play_h, play_gap, false, false);
                                } else {
                                    screen_layout.page_row(
                                        margin, per_item_y, play_h, play_gap, false, false,
                                    );
                                }
                            }
                            BrowseView::TrackDetail { .. } => {
                                let cover = if compact { 64 } else { 96 };
                                screen_layout.cover = Rect::new(margin, y, cover, cover);
                                let actions_y = screen_layout.cover.bottom() + gap.max(2);
                                screen_layout.action_row(
                                    margin,
                                    actions_y,
                                    compact_h,
                                    gap,
                                    &[
                                        Hit::TrackPlay,
                                        Hit::TrackQueue,
                                        Hit::TrackSaveToggle,
                                        Hit::TrackRemoveToggle,
                                        Hit::TrackAddPlaylist,
                                    ],
                                );
                                screen_layout.page_row(
                                    margin,
                                    actions_y + compact_h + gap,
                                    compact_h,
                                    gap,
                                    false,
                                    false,
                                );
                            }
                            BrowseView::OwnPlaylistsPicker { data, .. } => {
                                let items_end = screen_layout.item_rows(
                                    margin,
                                    y,
                                    data.items.len(),
                                    item_h,
                                    item_gap,
                                );
                                let actions_y = items_end + gap;
                                screen_layout.action_row(
                                    margin,
                                    actions_y,
                                    compact_h,
                                    gap,
                                    &[Hit::CreatePlaylist],
                                );
                                let count = data.items.len().min(5) as i32;
                                if count > 0 {
                                    let width =
                                        ((gw - 2 * margin - (count - 1) * gap) / count).max(1);
                                    for index in 0..count {
                                        screen_layout.actions.push((
                                            Rect::new(
                                                margin + index * (width + gap),
                                                actions_y + compact_h + gap,
                                                width,
                                                compact_h,
                                            ),
                                            Hit::EditOwnPlaylist(index as usize),
                                        ));
                                    }
                                    screen_layout.page_row(
                                        margin,
                                        actions_y + 2 * compact_h + gap + gap,
                                        compact_h,
                                        gap,
                                        false,
                                        false,
                                    );
                                } else {
                                    screen_layout.page_row(
                                        margin,
                                        actions_y + compact_h + gap,
                                        compact_h,
                                        gap,
                                        false,
                                        false,
                                    );
                                }
                            }
                            BrowseView::PlaylistEditor(_) => {
                                screen_layout.instruction =
                                    Rect::new(margin, y, gw - 2 * margin, compact_h + 14);
                                let actions_y = screen_layout.instruction.bottom() + gap;
                                screen_layout.action_row(
                                    margin,
                                    actions_y,
                                    compact_h,
                                    gap,
                                    &[
                                        Hit::EditorName,
                                        Hit::EditorDescription,
                                        Hit::TogglePublic,
                                        Hit::ToggleCollaborative,
                                    ],
                                );
                                screen_layout.back = Rect::new(
                                    margin,
                                    actions_y + compact_h + gap,
                                    ((gw - 2 * margin - gap) / 2).max(1),
                                    compact_h,
                                );
                                let keys_y = screen_layout.back.bottom() + gap;
                                let remaining = bottom.saturating_sub(keys_y + compact_h);
                                screen_layout.keyboard(
                                    margin,
                                    keys_y,
                                    remaining.max(40),
                                    compact_h,
                                    item_gap,
                                );
                            }
                            BrowseView::Search { .. }
                            | BrowseView::Library { .. }
                            | BrowseView::Queue { .. } => {}
                        }
                    }
                }
                Screen::Idle | Screen::Playback => {}
            }
        }
        screen_layout
    }

    /// Touch hit at `(x, y)` in Fat Pixels.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let contained = |rect: Rect, hit: Hit| rect.contains(x, y).then_some(hit);
        if let Some(hit) = contained(self.confirm_cancel, Hit::ConfirmCancel) {
            return Some(hit);
        }
        if let Some(hit) = contained(self.confirm, Hit::Confirm) {
            return Some(hit);
        }
        for rect in self.items.iter().enumerate() {
            if let Some(hit) = contained(*rect.1, Hit::BrowseItem(rect.0)) {
                return Some(hit);
            }
        }
        for &(rect, hit) in &self.keys {
            if let Some(hit) = contained(rect, hit) {
                return Some(hit);
            }
        }
        for &(rect, hit) in &self.actions {
            if let Some(hit) = contained(rect, hit) {
                return Some(hit);
            }
        }
        for (rect, hit) in [
            (self.sign_in, Hit::SignIn),
            (self.logout, Hit::Logout),
            (self.pair, Hit::Pair),
            (self.cancel_pair, Hit::CancelPair),
            (self.soloist_key, Hit::SoloistKey),
            (self.link_back, Hit::LinkBack),
            (self.back, Hit::Back),
            (self.page_prev, Hit::PagePrev),
            (self.page_next, Hit::PageNext),
            (self.page_size_5, Hit::PageSize(5)),
            (self.page_size_10, Hit::PageSize(10)),
            (self.playback_tab, Hit::PlaybackTab),
            (self.tabs[0], Hit::BrowseTab(BrowseTab::Search)),
            (self.tabs[1], Hit::BrowseTab(BrowseTab::Library)),
            (self.tabs[2], Hit::BrowseTab(BrowseTab::Queue)),
            (self.kinds[0], Hit::MusicTab(MusicKind::Track)),
            (self.kinds[1], Hit::MusicTab(MusicKind::Album)),
            (self.kinds[2], Hit::MusicTab(MusicKind::Artist)),
            (self.kinds[3], Hit::MusicTab(MusicKind::Playlist)),
            (self.tags[0], Hit::TagNew),
            (self.tags[1], Hit::TagHipster),
            (self.playback_tabs[0], Hit::BrowseTab(BrowseTab::Search)),
            (self.playback_tabs[1], Hit::BrowseTab(BrowseTab::Library)),
            (self.playback_tabs[2], Hit::BrowseTab(BrowseTab::Queue)),
        ] {
            if rect.contains(x, y) {
                return Some(hit);
            }
        }
        None
    }
}

impl Layout {
    /// Screen-specific touch geometry for this Canvas layout.
    pub fn screen_layout(&self, screen: &Screen, confirmation: bool) -> ScreenLayout {
        ScreenLayout::build(self, screen, confirmation)
    }

    /// What a point in Fat Pixels touches on the playback Canvas.
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let at = |r: Rect| r.contains(x, y);
        let media_box = Rect::new(
            self.record.cx - self.record.r,
            self.record.cy - self.record.r,
            2 * self.record.r,
            2 * self.record.r,
        );
        if at(self.prev) {
            Some(Hit::Prev)
        } else if at(self.play) {
            Some(Hit::Play)
        } else if at(self.next) {
            Some(Hit::Next)
        } else if at(self.shuffle) {
            Some(Hit::Shuffle)
        } else if at(self.repeat) {
            Some(Hit::Repeat)
        } else if at(self.hp) {
            Some(Hit::Hp)
        } else if let Some((fmt, _)) = MediaFormat::ALL
            .into_iter()
            .zip(self.media_buttons)
            .find(|(_, rect)| rect.contains(x, y))
        {
            Some(Hit::MediaFormat(fmt))
        } else if self.link_back.contains(x, y) {
            Some(Hit::LinkBack)
        } else if let Some((tab, _)) = [
            (BrowseTab::Search, self.playback_tabs[0]),
            (BrowseTab::Library, self.playback_tabs[1]),
            (BrowseTab::Queue, self.playback_tabs[2]),
        ]
        .into_iter()
        .find(|(_, rect)| rect.contains(x, y))
        {
            Some(Hit::BrowseTab(tab))
        } else if media_box.contains(x, y) {
            Some(Hit::MediaCycle)
        } else {
            None
        }
    }

    /// Where the baseline of text of `px` Fat Pixels sits in its line box.
    pub fn baseline(box_: Rect, px: u32) -> i32 {
        box_.bottom() - (px / 4).max(1) as i32
    }

    /// The filled part of a bar for a fraction from 0 to 1.
    pub fn bar_fill(bar: Rect, fraction: f32, frame: i32) -> Rect {
        let inner = bar.inset(frame);
        let w = ((inner.w as f32) * fraction.clamp(0.0, 1.0)).round() as i32;
        Rect::new(inner.x, inner.y, w, inner.h)
    }
}

/// A font size in Fat Pixels: a design size scaled, never below 8.
fn px(base: u32, f: f32) -> u32 {
    ((base as f32 * f).round() as u32).max(8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(l: &Layout, r: Rect) -> bool {
        r.x >= 0
            && r.y >= 0
            && r.right() <= l.grid_w
            && r.bottom() <= l.grid_h
            && r.w > 0
            && r.h > 0
    }

    #[test]
    fn scale_follows_physical_size() {
        // Xeneon Edge: 2560 px over about 598 mm.
        assert_eq!(choose_scale(2560, 598), 2);
        // 27" 4K: 3840 px over about 598 mm.
        assert_eq!(choose_scale(3840, 598), 3);
        // 49" 5120 px over about 1193 mm.
        assert_eq!(choose_scale(5120, 1193), 2);
        assert_eq!(choose_scale(1920, 0), 2);
    }

    #[test]
    fn xeneon_edge_gets_the_wide_layout() {
        let l = Layout::build(2560, 720, 2);
        assert!(l.wide);
        assert!(!l.narrow);
        assert_eq!((l.grid_w, l.grid_h), (1280, 360));
        assert_eq!(l.factor, 1.0);
        assert_eq!(l.record.r, 102);
        assert_eq!(l.title_px, 26);
        assert_eq!(l.icon_scale, 2);
    }

    #[test]
    fn every_box_stays_inside_and_disjoint() {
        for (w, h, sc) in [
            (2560, 720, 2),
            (5120, 1440, 2),
            (3840, 2160, 3),
            (1920, 1080, 2),
            (2880, 1800, 2),
            (3440, 1440, 2),
            (1402, 1708, 2),
            (700, 900, 2),
            (480, 800, 1),
            (960, 540, 2),
        ] {
            let l = Layout::build(w, h, sc);
            let boxes = [
                l.title,
                l.artist,
                l.album,
                l.hp,
                l.time_left,
                l.time_right,
                l.xp,
                l.level_left,
                l.level_right,
                l.prev,
                l.play,
                l.next,
                l.shuffle,
                l.repeat,
                l.viz,
                l.clock,
                l.date,
                l.zones,
                l.status,
            ];
            for (i, a) in boxes.iter().enumerate() {
                assert!(
                    inside(&l, *a),
                    "{w}x{h}: box {i} {a:?} outside {}x{}",
                    l.grid_w,
                    l.grid_h
                );
                for b in &boxes[i + 1..] {
                    let overlap_x = a.x < b.right() && b.x < a.right();
                    let overlap_y = a.y < b.bottom() && b.y < a.bottom();
                    assert!(!(overlap_x && overlap_y), "{w}x{h}: overlap {a:?} {b:?}");
                }
            }
            assert_eq!(l.hit(l.play.center().0, l.play.center().1), Some(Hit::Play));
            assert_eq!(l.hit(l.hp.x + 2, l.hp.y + 2), Some(Hit::Hp));
            assert_eq!(l.hit(0, 0), None);
        }
    }

    #[test]
    fn aspect_ratio_picks_the_layout() {
        assert!(Layout::build(2560, 720, 2).wide);
        assert!(Layout::build(5120, 1440, 2).wide);
        assert!(!Layout::build(1920, 1080, 2).wide);
        assert!(!Layout::build(3840, 2160, 3).wide);
        assert!(!Layout::build(3440, 1440, 2).wide);
        // A tall window is narrow, a 16:9 fullscreen is not.
        assert!(Layout::build(1402, 1708, 2).narrow);
        assert!(Layout::build(700, 900, 2).narrow);
        assert!(!Layout::build(1920, 1080, 2).narrow);
    }

    #[test]
    fn bar_fill_is_bounded() {
        let bar = Rect::new(10, 10, 100, 20);
        assert_eq!(Layout::bar_fill(bar, 0.5, 2), Rect::new(12, 12, 48, 16));
        assert_eq!(Layout::bar_fill(bar, 2.0, 2).right(), 108);
        assert_eq!(Layout::bar_fill(bar, -1.0, 2).w, 0);
    }

    fn screen_boxes(sl: &ScreenLayout) -> Vec<Rect> {
        let mut boxes = vec![
            sl.metadata,
            sl.logo,
            sl.link_back,
            sl.page_prev,
            sl.page_next,
            sl.page_size_5,
            sl.page_size_10,
            sl.back,
            sl.confirm,
            sl.confirm_cancel,
            sl.sign_in,
            sl.logout,
            sl.pair,
            sl.soloist_key,
            sl.cancel_pair,
            sl.instruction,
            sl.setup_uri,
            sl.setup_field,
            sl.notice,
            sl.cover,
            sl.playback_tab,
        ];
        boxes.extend(sl.tabs);
        boxes.extend(sl.kinds);
        boxes.extend(sl.tags);
        boxes.extend(sl.playback_tabs);
        boxes.extend(sl.keys.iter().map(|(rect, _)| *rect));
        boxes.extend(sl.items.iter().copied());
        boxes.extend(sl.actions.iter().map(|(rect, _)| *rect));
        boxes.retain(|rect| rect.w > 0 && rect.h > 0);
        boxes
    }

    fn overlap(a: Rect, b: Rect) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    fn logo_expanded(slot: Rect) -> Option<Rect> {
        let variant = crate::spotify::branding::logo_variant_for_slot(slot)?;
        let zone = match variant {
            crate::spotify::branding::LogoVariant::Full => {
                crate::spotify::branding::exclusion_zone(19) as i32
            }
            crate::spotify::branding::LogoVariant::Icon => {
                crate::spotify::branding::exclusion_zone(21) as i32
            }
        };
        Some(Rect::new(
            slot.x - zone,
            slot.y - zone,
            slot.w + 2 * zone,
            slot.h + 2 * zone,
        ))
    }

    fn screen_fixtures() -> Vec<crate::model::Screen> {
        use crate::model::{BrowseView, PlaylistEditor, Screen};
        use crate::spotify::web::{MusicKind, PlaylistDetail, SearchTags, WebItem, WebPage};
        let item = WebItem::default();
        let page = |count| WebPage {
            items: vec![item.clone(); count],
            has_next: false,
        };
        vec![
            Screen::SignIn,
            Screen::Pairing,
            Screen::Playback,
            Screen::Idle,
            Screen::Setup(crate::model::SetupStep::SpotifyApp),
            Screen::Setup(crate::model::SetupStep::ClientId),
            Screen::Setup(crate::model::SetupStep::SoloistKey),
            Screen::Browse(BrowseView::Search {
                kind: MusicKind::Track,
                query: "q".into(),
                tags: SearchTags {
                    new: true,
                    hipster: true,
                },
                limit: 10,
                offset: 990,
                page: page(10),
            }),
            Screen::Browse(BrowseView::Library {
                kind: MusicKind::Track,
                page: 9,
                limit: 10,
                data: page(10),
            }),
            Screen::Browse(BrowseView::Queue {
                page: 1,
                limit: 10,
                items: vec![item.clone(); 10],
                has_next: true,
            }),
            Screen::Browse(BrowseView::Album {
                album_id: "album".into(),
                page: 0,
                limit: 10,
                tracks: page(10),
                album: Some(item.clone()),
            }),
            Screen::Browse(BrowseView::Artist {
                artist_id: "artist".into(),
                page: 0,
                limit: 10,
                albums: page(10),
                artist: Some(item.clone()),
            }),
            Screen::Browse(BrowseView::Playlist {
                playlist_id: "playlist".into(),
                page: 0,
                limit: 10,
                detail: PlaylistDetail {
                    playlist: item.clone(),
                    snapshot_id: Some("snapshot".into()),
                    items: page(10),
                    total_items: Some(10),
                },
            }),
            Screen::Browse(BrowseView::TrackDetail {
                track: item.clone(),
            }),
            Screen::Browse(BrowseView::OwnPlaylistsPicker {
                page: 0,
                limit: 10,
                data: page(10),
            }),
            Screen::Browse(BrowseView::PlaylistEditor(PlaylistEditor::create())),
        ]
    }

    #[test]
    fn every_screen_box_stays_inside_disjoint_and_clear_of_logos() {
        let corpus = [
            (2560, 720, 2),
            (5120, 1440, 2),
            (3840, 2160, 3),
            (1920, 1080, 2),
            (2880, 1800, 2),
            (3440, 1440, 2),
            (1402, 1708, 2),
            (700, 900, 2),
            (480, 800, 1),
            (960, 540, 2),
        ];
        for (w, h, sc) in corpus {
            let l = Layout::build(w, h, sc);
            let playback_boxes = [
                l.title,
                l.artist,
                l.album,
                l.hp,
                l.time_left,
                l.time_right,
                l.xp,
                l.level_left,
                l.level_right,
                l.prev,
                l.play,
                l.next,
                l.shuffle,
                l.repeat,
                l.viz,
                l.clock,
                l.date,
                l.zones,
                l.status,
            ];
            if let Some(expanded) = logo_expanded(l.logo) {
                for rect in playback_boxes {
                    assert!(
                        !overlap(expanded, rect),
                        "{w}x{h}: footer logo exclusion overlaps {rect:?}"
                    );
                }
            }
            for screen in screen_fixtures() {
                for confirmation in [false, true] {
                    let sl = l.screen_layout(&screen, confirmation);
                    let boxes = screen_boxes(&sl);
                    for (index, a) in boxes.iter().copied().enumerate() {
                        assert!(
                            a.x >= 0
                                && a.y >= 0
                                && a.right() <= sl.grid_w
                                && a.bottom() <= sl.grid_h,
                            "{w}x{h}: screen {screen:?} confirmation={confirmation} box {index} {a:?} outside {}x{}",
                            sl.grid_w,
                            sl.grid_h
                        );
                        for b in &boxes[index + 1..] {
                            assert!(
                                !overlap(a, *b),
                                "{w}x{h}: screen {screen:?} confirmation={confirmation} overlap {a:?} {b:?}"
                            );
                        }
                    }
                    assert!(
                        crate::spotify::branding::logo_variant_for_slot(sl.logo).is_some(),
                        "{w}x{h}: screen {screen:?} lacks usable logo slot {:?}",
                        sl.logo
                    );
                    if let Some(expanded) = logo_expanded(sl.logo) {
                        for rect in boxes.iter().copied().filter(|rect| *rect != sl.logo) {
                            assert!(
                                !overlap(expanded, rect),
                                "{w}x{h}: screen {screen:?} logo exclusion overlaps {rect:?}"
                            );
                        }
                        if matches!(
                            screen,
                            crate::model::Screen::Playback | crate::model::Screen::Idle
                        ) {
                            for rect in playback_boxes {
                                assert!(
                                    !overlap(expanded, rect),
                                    "{w}x{h}: screen {screen:?} footer logo exclusion overlaps {rect:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_strips_fall_back_to_the_official_icon_slot() {
        let (status, logo, link) = footer_rects(0, 120, 270, 120, 136);
        assert_eq!(logo, Rect::new(31, 249, 21, 21));
        assert_eq!(status.w, 20);
        assert_eq!(logo.x - status.right(), exclusion_zone(21) as i32);
        assert_eq!(link.x - logo.right(), exclusion_zone(21) as i32);
        assert_eq!(
            crate::spotify::branding::logo_variant_for_slot(logo),
            Some(crate::spotify::branding::LogoVariant::Icon)
        );
        let header = ScreenLayout::empty(100, 270).header(8);
        assert_eq!(header.logo.w, 21);
        assert_eq!(header.logo.h, 21);
        assert_eq!(
            header.logo.x - header.metadata.right(),
            exclusion_zone(21) as i32
        );
        assert_eq!(
            header.link_back.x - header.logo.right(),
            exclusion_zone(21) as i32
        );
        assert_eq!(
            crate::spotify::branding::logo_variant_for_slot(header.logo),
            Some(crate::spotify::branding::LogoVariant::Icon)
        );
    }
}
