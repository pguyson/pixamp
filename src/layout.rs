//! The two Canvas arrangements: the **Wide Layout** and the **Standard Layout**.
//!
//! Each layout is designed once, in a fixed design grid (1280 by 360 for the
//! Wide Layout, 1280 by 720 for the Standard Layout), and then scaled to the
//! Host Monitor's grid. Because a Fat Pixel has the same physical size on every
//! monitor, the scale factor is simply how many times bigger the monitor is.

use crate::canvas::Rect;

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
    Prev,
    Play,
    Next,
    Shuffle,
    Repeat,
    Hp,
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
    pub status: Rect,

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
        // Reserve the rows below first, then give the Record what is left, so
        // the column always ends inside the window.
        let bottom = s(20) + s(24) + s(64) + s(12);
        let vh = s(96);
        let transport_h = s(64) + s(16);
        let mid = s(44 + 32 + 26 + 32 + 24 + 16 + 24);
        let top = gh - m - bottom - vh - transport_h - mid - s(24);
        let r = ((w as f32 * 0.42)
            .min(top as f32 / 2.0 - s(6) as f32)
            .max(s(40) as f32))
        .round() as i32;
        let cx = gw / 2;
        let mut y = m + r;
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
        y += s(24);
        let status = Rect::new(m, y, w, s(20));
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
            status: Rect::new(rx, s(326), right_w, s(20)),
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
        let ty = gh - m - t;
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
            status: Rect::new(rx, s(506), rw, s(20)),
            title_px: px(28, f),
            artist_px: px(24, f),
            album_px: px(20, f),
            small_px: px(16, f),
            clock_px: px(56, f),
            icon_scale: (t * 3 / 4 / 16).max(1),
            aux_icon_scale: (aux * 3 / 4 / 16).max(1),
        }
    }

    /// What a point in Fat Pixels touches.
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
}
