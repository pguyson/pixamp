//! The two Canvas arrangements: the **Wide Layout** and the **Standard Layout**.
//!
//! Each layout is designed once, in a fixed design grid (1280 by 360 for the
//! Wide Layout, 1280 by 720 for the Standard Layout), and then scaled to the
//! Host Monitor's grid. Because a Fat Pixel has the same physical size on every
//! monitor, the scale factor is simply how many times bigger the monitor is.

use crate::canvas::Rect;
use crate::model::{BrowseTab, BrowseView, Screen, SetupStep};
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
    // Playback transport and HP Bar.
    Prev,
    Play,
    Next,
    Shuffle,
    Repeat,
    Hp,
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
    /// Physical pixels per Fat Pixel.
    pub scale: i32,
    pub grid_w: i32,
    pub grid_h: i32,
    /// Design grid units per Fat Pixel, one over the scale factor from design.
    pub factor: f32,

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
    /// Status strip text box in the footer strip.
    pub status: Rect,
    /// Dedicated official Spotify logo slot (70x19 Canvas pixels: full logo).
    pub logo: Rect,
    /// Spotify link-back touch button adjacent to the logo slot.
    pub link_back: Rect,
    /// Playback Canvas Search/Library/Queue touch tabs in the header strip.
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

    /// One column, for a window the user shaped tall or narrow.
    fn narrow(gw: i32, gh: i32, scale: i32) -> Layout {
        // The column's design height is about 950 units with the Record at its
        // largest, so the height budget caps the scale on short windows.
        let f = (gw as f32 / 480.0).min(gh as f32 / 970.0).clamp(0.2, 4.0);
        let s = |v: i32| (v as f32 * f).round() as i32;
        let m = s(16);
        let w = gw - 2 * m;
        let header_h = m.max(16);
        // Reserve the rows below first, then give the Record what is left, so
        // the column always ends inside the window and below the footer logo
        // exclusion zone. These are the same individually rounded offsets
        // walked below; grouping them before rounding drifts on compact grids.
        let bottom = s(20) + s(24) + s(64) + s(12);
        let vh = s(96);
        let transport_h = s(64) + s(16);
        let below = s(44)
            + s(32)
            + s(26)
            + s(32)
            + s(24)
            + s(16)
            + s(24)
            + transport_h
            + vh
            + s(12)
            + s(64)
            + bottom;
        // Reserve footer strip space for the logo slot and link-back button;
        // content boxes stay clear of the footer logo exclusion zone.
        let footer_h = 28;
        let header_h = header_h.max(m);
        let available_record = gh - m - footer_h - header_h - s(24) - below;
        let r = (w as f32 * 0.42)
            .min((available_record / 2) as f32)
            .max(s(40) as f32)
            .round() as i32;
        let cx = gw / 2;
        let mut y = r + header_h;
        let record = Circle { cx, cy: y, r };
        y += r + s(24);
        let title = Rect::new(m, y, w, s(40));
        y += s(44);
        let artist = Rect::new(m, y, w, s(28));
        y += s(32);
        let album = Rect::new(m, y, w, s(22));
        y += s(26);
        let hp = Rect::new(m, y, w, s(28));
        y += s(32);
        let time_left = Rect::new(m, y, w / 2 - s(8), s(20));
        let time_right = Rect::new(m + w / 2, y, w / 2 - s(8), s(20));
        y += s(24);
        let xp = Rect::new(m, y, w, s(12));
        y += s(16);
        let level_left = Rect::new(m, y, w / 2 - s(8), s(20));
        let level_right = Rect::new(m + w / 2, y, w / 2 - s(8), s(20));
        y += s(24);
        let t = s(64);
        let g = s(24);
        let total = 3 * t + 2 * g;
        let x0 = (gw - total) / 2;
        let prev = Rect::new(x0, y, t, t);
        let play = Rect::new(x0 + t + g, y, t, t);
        let next = Rect::new(x0 + 2 * (t + g), y, t, t);
        let aux = s(48);
        let ay = y + (t - aux) / 2;
        let shuffle = Rect::new(m.max(x0 - aux - g), ay, aux, aux);
        let repeat = Rect::new((x0 + total + g).min(gw - m - aux), ay, aux, aux);
        y += t + s(16);
        let viz = Rect::new(m, y, w, vh);
        y += vh + s(12);
        let clock = Rect::new(m, y, w, s(60));
        y += s(64);
        let date = Rect::new(m, y, w / 2, s(20));
        let zones = Rect::new(m + w / 2, y, w / 2, s(20));
        let (status, logo, link_back) = footer_rects(m, w, gh, 120, 136);
        let playback_tabs = playback_tabs(gw, header_h, header_h);
        Layout {
            wide: false,
            scale,
            grid_w: gw,
            grid_h: gh,
            factor: f,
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
            artist_px: px(24, f),
            album_px: px(20, f),
            small_px: px(16, f),
            clock_px: px(56, f),
            icon_scale: (t * 3 / 4 / 16).max(1),
            aux_icon_scale: (aux * 3 / 4 / 16).max(1),
        }
    }

    fn wide(gw: i32, gh: i32, scale: i32) -> Layout {
        let f = gh as f32 / 360.0;
        let s = |v: i32| (v as f32 * f).round() as i32;
        let m = s(16);
        let left_w = s(368);
        let right_w = s(368);
        let gap = s(16);
        let lx = m;
        let cx = lx + left_w + gap;
        let rx = gw - m - right_w;
        let cw = (rx - gap - cx).max(s(200));
        let half = cw / 2;

        let t = s(64);
        let g = s(32);
        let total = 3 * t + 2 * g;
        let x0 = cx + (cw - total) / 2;
        let aux = s(48);
        let aux_y = gh - m - s(8) - aux;

        Layout {
            wide: true,
            scale,
            grid_w: gw,
            grid_h: gh,
            factor: f,
            record: Circle {
                cx: lx + left_w / 2,
                cy: gh / 2,
                r: s(160),
            },
            title: Rect::new(cx + s(16), s(36), cw - s(32), s(40)),
            artist: Rect::new(cx + s(16), s(84), cw - s(32), s(28)),
            album: Rect::new(cx + s(16), s(116), cw - s(32), s(22)),
            hp: Rect::new(cx + s(16), s(152), cw - s(32), s(28)),
            time_left: Rect::new(cx + s(16), s(188), half - s(16), s(20)),
            time_right: Rect::new(cx + half, s(188), half - s(16), s(20)),
            xp: Rect::new(cx + s(16), s(216), cw - s(32), s(12)),
            level_left: Rect::new(cx + s(16), s(232), half - s(16), s(20)),
            level_right: Rect::new(cx + half, s(232), half - s(16), s(20)),
            prev: Rect::new(x0, gh - m - t, t, t),
            play: Rect::new(x0 + t + g, gh - m - t, t, t),
            next: Rect::new(x0 + 2 * (t + g), gh - m - t, t, t),
            shuffle: Rect::new(cx + s(32), aux_y, aux, aux),
            repeat: Rect::new(rx - gap - s(32) - aux, aux_y, aux, aux),
            viz: Rect::new(rx, m, right_w, s(216)),
            clock: Rect::new(rx, s(236), right_w, s(60)),
            date: Rect::new(rx, s(300), right_w / 2, s(20)),
            zones: Rect::new(rx + right_w / 2, s(300), right_w / 2, s(20)),
            status: footer_rects(rx, right_w, gh, 120, 136).0,
            logo: footer_rects(rx, right_w, gh, 120, 136).1,
            link_back: footer_rects(rx, right_w, gh, 120, 136).2,
            playback_tabs: playback_tabs(gw, m, m),
            title_px: px(28, f),
            artist_px: px(24, f),
            album_px: px(20, f),
            small_px: px(16, f),
            clock_px: px(56, f),
            icon_scale: (t * 3 / 4 / 16).max(1),
            aux_icon_scale: (aux * 3 / 4 / 16).max(1),
        }
    }

    fn standard(gw: i32, gh: i32, scale: i32) -> Layout {
        let f = gh as f32 / 720.0;
        let s = |v: i32| (v as f32 * f).round() as i32;
        let m = s(16);
        let left_w = s(608);
        let gap = s(16);
        let lx = m;
        let rx = lx + left_w + gap;
        let rw = gw - rx - m;
        let info_x = lx + s(392);
        let info_w = lx + left_w - info_x - s(16);
        let half = left_w / 2;

        let t = s(96);
        let aux = s(64);
        let g = s(32);
        let total = 2 * aux + 3 * t + 4 * g;
        let x0 = (gw - total) / 2;
        let footer_h = 24;
        let ty = gh - m - t - footer_h;
        let ay = gh - m - s(16) - aux;

        Layout {
            wide: false,
            scale,
            grid_w: gw,
            grid_h: gh,
            factor: f,
            record: Circle {
                cx: lx + s(200),
                cy: s(200),
                r: s(160),
            },
            title: Rect::new(info_x, s(76), info_w, s(40)),
            artist: Rect::new(info_x, s(124), info_w, s(28)),
            album: Rect::new(info_x, s(156), info_w, s(22)),
            hp: Rect::new(lx, s(400), left_w, s(28)),
            time_left: Rect::new(lx, s(436), half - s(16), s(20)),
            time_right: Rect::new(lx + half, s(436), half - s(16), s(20)),
            xp: Rect::new(lx, s(464), left_w, s(12)),
            level_left: Rect::new(lx, s(484), half - s(16), s(20)),
            level_right: Rect::new(lx + half, s(484), half - s(16), s(20)),
            prev: Rect::new(x0 + aux + g, ty, t, t),
            play: Rect::new(x0 + aux + g + t + g, ty, t, t),
            next: Rect::new(x0 + aux + g + 2 * (t + g), ty, t, t),
            shuffle: Rect::new(x0, ay, aux, aux),
            repeat: Rect::new(x0 + aux + g + 3 * (t + g), ay, aux, aux),
            viz: Rect::new(rx, m, rw, s(384)),
            clock: Rect::new(rx, s(416), rw, s(60)),
            date: Rect::new(rx, s(480), rw / 2, s(20)),
            zones: Rect::new(rx + rw / 2, s(480), rw / 2, s(20)),
            status: footer_rects(rx, rw, gh, 120, 136).0,
            logo: footer_rects(rx, rw, gh, 120, 136).1,
            link_back: footer_rects(rx, rw, gh, 120, 136).2,
            playback_tabs: playback_tabs(gw, m, m),
            title_px: px(28, f),
            artist_px: px(24, f),
            album_px: px(20, f),
            small_px: px(16, f),
            clock_px: px(56, f),
            icon_scale: (t * 3 / 4 / 16).max(1),
            aux_icon_scale: (aux * 3 / 4 / 16).max(1),
        }
    }
}

/// Footer strip: Status text, dedicated official Spotify logo slot, and the
/// adjacent Spotify link-back button. The logo slot is 70x19 Canvas pixels when
/// room permits the full official logo; it falls back to a 21x21 icon slot when
/// the strip is too narrow. Adjacent supporting boxes retain at least the
/// exclusion zone (half the rendered icon height).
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

/// Playback Canvas header tabs for opening Browse Search/Library/Queue.
fn playback_tabs(gw: i32, m: i32, header_h: i32) -> [Rect; 3] {
    let gap = 4.min(m / 4);
    let available = (gw - 2 * m - 2 * gap).max(3);
    let width = available / 3;
    let x0 = m;
    [
        Rect::new(x0, 0, width, header_h),
        Rect::new(x0 + width + gap, 0, width, header_h),
        Rect::new(x0 + 2 * (width + gap), 0, width, header_h),
    ]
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
            let status = layout.status;
            let footer_y = layout.grid_h - 24;
            if matches!(screen, Screen::Idle) {
                // Split the Status strip before the logo slot. Keep the usual
                // 40 px Logout and 4 px gaps when room permits; pack smaller
                // buttons inside narrow strips so every box stays disjoint.
                let strip = status.w.max(1);
                let (gap, logout_w, pair_w, dash_w, logout_x) = if strip >= 50 {
                    let logout_w = 40.min(strip);
                    let left_w = strip - logout_w - 4;
                    (
                        4,
                        logout_w,
                        (left_w - 4) / 2,
                        left_w - ((left_w - 4) / 2) - 4,
                        status.x + strip - logout_w,
                    )
                } else if strip >= 6 {
                    let gap = 1;
                    let logout_w = strip.saturating_sub(2 + 2 * gap).clamp(1, 40);
                    let left_w = strip.saturating_sub(logout_w + gap);
                    (
                        gap,
                        logout_w,
                        (left_w - gap) / 2,
                        left_w - ((left_w - gap) / 2) - gap,
                        status.x + strip - logout_w,
                    )
                } else {
                    let gap = 0;
                    let logout_w = strip.saturating_sub(2).clamp(1, 40);
                    let left_w = strip.saturating_sub(logout_w);
                    (
                        gap,
                        logout_w,
                        (left_w - gap) / 2,
                        left_w - ((left_w - gap) / 2) - gap,
                        status.x + strip - logout_w,
                    )
                };
                screen_layout.logout = Rect::new(logout_x, footer_y, logout_w, 24);
                if strip >= 3 {
                    screen_layout.pair = Rect::new(status.x, footer_y, pair_w.max(1), 24);
                    screen_layout.soloist_key =
                        Rect::new(status.x + pair_w.max(1) + gap, footer_y, dash_w.max(1), 24);
                } else {
                    screen_layout.pair = Rect::new(0, 0, 0, 0);
                    screen_layout.soloist_key = Rect::new(0, 0, 0, 0);
                }
            } else {
                let logout_w = 40.min(status.w);
                screen_layout.logout =
                    Rect::new(status.x + status.w - logout_w, footer_y, logout_w, 24);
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
        assert_eq!((l.grid_w, l.grid_h), (1280, 360));
        assert_eq!(l.factor, 1.0);
        assert_eq!(l.record.r, 160);
        assert_eq!(l.title_px, 28);
        assert_eq!(l.icon_scale, 3);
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
        let narrow = |l: &Layout| l.viz.w >= l.grid_w - 2 * (l.grid_w / 30).max(8);
        assert!(narrow(&Layout::build(1402, 1708, 2)));
        assert!(narrow(&Layout::build(700, 900, 2)));
        assert!(!narrow(&Layout::build(1920, 1080, 2)));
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
