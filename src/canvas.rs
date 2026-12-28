//! The **Canvas**: the picture Pixamp draws, at Fat Pixel resolution.
//!
//! Everything is rasterised on the CPU into an RGBA8 buffer of Fat Pixels; the
//! GPU only scales that buffer up to the Host Monitor. Drawing here is plain and
//! testable without a GPU, and a Palette change costs nothing extra.

/// One pixel: red, green, blue, alpha. Alpha 0 means "see through".
pub type Rgba = [u8; 4];

/// An opaque pixel of an sRGB colour.
pub fn opaque(c: [u8; 3]) -> Rgba {
    [c[0], c[1], c[2], 255]
}

/// An axis-aligned rectangle in Fat Pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    pub const fn right(self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub const fn center(self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    /// The rectangle moved by `(dx, dy)`.
    pub fn translate(self, dx: i32, dy: i32) -> Self {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// The rectangle with `d` Fat Pixels removed on every side.
    pub fn inset(self, d: i32) -> Self {
        Rect::new(self.x + d, self.y + d, self.w - 2 * d, self.h - 2 * d)
    }

    /// The same rectangle in a grid scaled by `f` on both axes.
    pub fn scaled(self, f: f32) -> Self {
        let s = |v: i32| (v as f32 * f).round() as i32;
        // Round the far edges first so adjacent rectangles stay adjacent.
        Rect::new(
            s(self.x),
            s(self.y),
            s(self.right()) - s(self.x),
            s(self.bottom()) - s(self.y),
        )
    }
}

/// A 1-bit image: glyphs and sprites.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mask {
    pub w: i32,
    pub h: i32,
    /// `w * h` flags, row by row.
    pub bits: Vec<bool>,
}

impl Mask {
    pub fn new(w: i32, h: i32) -> Self {
        Mask {
            w,
            h,
            bits: vec![false; (w * h) as usize],
        }
    }

    /// A mask from rows of characters, where `on` marks a set pixel.
    pub fn from_rows(rows: &[&str], on: char) -> Self {
        let w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0) as i32;
        let mut mask = Mask::new(w, rows.len() as i32);
        for (y, row) in rows.iter().enumerate() {
            for (x, ch) in row.chars().enumerate() {
                if ch == on {
                    mask.set(x as i32, y as i32);
                }
            }
        }
        mask
    }

    pub fn get(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.w && y < self.h && self.bits[(y * self.w + x) as usize]
    }

    pub fn set(&mut self, x: i32, y: i32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.bits[(y * self.w + x) as usize] = true;
        }
    }

    /// Fill a rectangle.
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.set(xx, yy);
            }
        }
    }

    /// Draw a one-pixel line between two pixels (Bresenham).
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        loop {
            self.set(x, y);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Fill a filled disc whose centre and radius are in pixel units, so a
    /// centre of `(8.0, 8.0)` sits on the corner between pixels.
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32) {
        let (x0, x1) = ((cx - r).floor() as i32, (cx + r).ceil() as i32);
        let (y0, y1) = ((cy - r).floor() as i32, (cy + r).ceil() as i32);
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                if px * px + py * py <= r * r {
                    self.set(x, y);
                }
            }
        }
    }

    /// Fill a simple polygon given in pixel units, by scanline.
    pub fn poly(&mut self, pts: &[(f32, f32)]) {
        if pts.len() < 3 {
            return;
        }
        let min_y = pts
            .iter()
            .map(|p| p.1)
            .fold(f32::MAX, f32::min)
            .floor()
            .max(0.0) as i32;
        let max_y = pts
            .iter()
            .map(|p| p.1)
            .fold(f32::MIN, f32::max)
            .ceil()
            .min(self.h as f32) as i32;
        let n = pts.len();
        for y in min_y..max_y {
            let cy = y as f32 + 0.5;
            let mut xs = Vec::with_capacity(4);
            for i in 0..n {
                let (x0, y0) = pts[i];
                let (x1, y1) = pts[(i + 1) % n];
                if (y0 <= cy && y1 > cy) || (y1 <= cy && y0 > cy) {
                    xs.push(x0 + (cy - y0) / (y1 - y0) * (x1 - x0));
                }
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            for pair in xs.chunks(2) {
                if let [a, b] = pair {
                    for x in a.round().max(0.0) as i32..b.round().min(self.w as f32) as i32 {
                        self.set(x, y);
                    }
                }
            }
        }
    }

    /// The mirror image, flipped left to right.
    pub fn mirrored(&self) -> Mask {
        let mut out = Mask::new(self.w, self.h);
        for y in 0..self.h {
            for x in 0..self.w {
                if self.get(x, y) {
                    out.set(self.w - 1 - x, y);
                }
            }
        }
        out
    }

    /// The same mask with every pixel grown to `s` by `s` Fat Pixels.
    pub fn scaled(&self, s: i32) -> Mask {
        let mut out = Mask::new(self.w * s, self.h * s);
        for y in 0..self.h {
            for x in 0..self.w {
                if self.get(x, y) {
                    out.rect(x * s, y * s, s, s);
                }
            }
        }
        out
    }
}

/// An RGBA8 image of Fat Pixels, with every drawing operation Pixamp needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    /// `w * h` pixels, row by row, four bytes each.
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        Canvas {
            w,
            h,
            px: vec![0; (w * h * 4) as usize],
        }
    }

    pub fn get(&self, x: i32, y: i32) -> Rgba {
        let i = ((y * self.w + x) * 4) as usize;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    /// Set one pixel, unless it falls outside `clip` or the Canvas.
    pub fn set_clipped(&mut self, x: i32, y: i32, c: Rgba, clip: Option<Rect>) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        if let Some(r) = clip
            && !r.contains(x, y)
        {
            return;
        }
        let i = ((y * self.w + x) * 4) as usize;
        self.px[i..i + 4].copy_from_slice(&c);
    }

    pub fn set(&mut self, x: i32, y: i32, c: Rgba) {
        self.set_clipped(x, y, c, None);
    }

    /// Alpha-blend an sRGB colour over one pixel (`alpha` 0..255).
    pub fn blend_set(&mut self, x: i32, y: i32, c: [u8; 3], alpha: u8) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || alpha == 0 {
            return;
        }
        let i = ((y * self.w + x) * 4) as usize;
        if alpha == 255 {
            self.px[i] = c[0];
            self.px[i + 1] = c[1];
            self.px[i + 2] = c[2];
            self.px[i + 3] = 255;
            return;
        }
        let a = u32::from(alpha);
        let inv = 255 - a;
        self.px[i] = ((u32::from(c[0]) * a + u32::from(self.px[i]) * inv + 127) / 255) as u8;
        self.px[i + 1] =
            ((u32::from(c[1]) * a + u32::from(self.px[i + 1]) * inv + 127) / 255) as u8;
        self.px[i + 2] =
            ((u32::from(c[2]) * a + u32::from(self.px[i + 2]) * inv + 127) / 255) as u8;
        self.px[i + 3] = 255;
    }

    /// Paint an alpha-blended rectangle, clipped to the Canvas.
    pub fn rect_alpha(&mut self, r: Rect, c: [u8; 3], alpha: u8) {
        if alpha == 0 || r.w <= 0 || r.h <= 0 {
            return;
        }
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = r.right().min(self.w);
        let y1 = r.bottom().min(self.h);
        for y in y0..y1 {
            for x in x0..x1 {
                self.blend_set(x, y, c, alpha);
            }
        }
    }

    /// Paint a crisp `t`-pixel-thick rectangular outline.
    pub fn thick_frame(&mut self, r: Rect, t: i32, c: Rgba) {
        let t = t.max(1);
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        self.rect(Rect::new(r.x, r.y, r.w, t.min(r.h)), c);
        self.rect(Rect::new(r.x, r.bottom() - t.min(r.h), r.w, t.min(r.h)), c);
        self.rect(Rect::new(r.x, r.y, t.min(r.w), r.h), c);
        self.rect(Rect::new(r.right() - t.min(r.w), r.y, t.min(r.w), r.h), c);
    }

    /// Paint a 2x2 pixel checkerboard dither pattern (used for retro HUD chrome,
    /// never on Album Art).
    pub fn dither(&mut self, r: Rect, c1: Rgba, c2: Rgba) {
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = r.right().min(self.w);
        let y1 = r.bottom().min(self.h);
        for y in y0..y1 {
            let row_parity = ((y - r.y) >> 1) & 1;
            for x in x0..x1 {
                let col_parity = ((x - r.x) >> 1) & 1;
                let col = if row_parity == col_parity { c1 } else { c2 };
                let i = ((y * self.w + x) * 4) as usize;
                self.px[i..i + 4].copy_from_slice(&col);
            }
        }
    }

    /// Paint a 16-bit RPG double-framed box with notched 2px corners and corner rivets.
    pub fn rpg_frame(&mut self, r: Rect, fill: Rgba, outer: Rgba, gap: Rgba, inner: Rgba) {
        if r.w < 12 || r.h < 12 {
            self.rect(r, fill);
            self.frame(r, outer);
            return;
        }
        // Notched outer silhouette
        self.rect(Rect::new(r.x + 2, r.y, r.w - 4, r.h), outer);
        self.rect(Rect::new(r.x, r.y + 2, r.w, r.h - 4), outer);
        // Dark gap
        self.rect(Rect::new(r.x + 3, r.y + 2, r.w - 6, r.h - 4), gap);
        self.rect(Rect::new(r.x + 2, r.y + 3, r.w - 4, r.h - 6), gap);
        // Inner border
        self.rect(Rect::new(r.x + 4, r.y + 3, r.w - 8, r.h - 6), inner);
        self.rect(Rect::new(r.x + 3, r.y + 4, r.w - 6, r.h - 8), inner);
        // Fill body
        self.rect(Rect::new(r.x + 5, r.y + 5, r.w - 10, r.h - 10), fill);
        // Four 2x2 corner pixel rivets
        self.rect(Rect::new(r.x + 6, r.y + 6, 2, 2), outer);
        self.rect(Rect::new(r.right() - 8, r.y + 6, 2, 2), outer);
        self.rect(Rect::new(r.x + 6, r.bottom() - 8, 2, 2), outer);
        self.rect(Rect::new(r.right() - 8, r.bottom() - 8, 2, 2), outer);
    }

    /// Paint a chamfered pixel rectangle (cut corners) with 1px bevel highlights.
    pub fn chamfer_rect(&mut self, r: Rect, cut: i32, fill: Rgba, hi: Rgba, lo: Rgba) {
        let c = cut.max(0).min(r.w / 3).min(r.h / 3);
        self.rect(Rect::new(r.x + c, r.y, r.w - 2 * c, r.h), fill);
        self.rect(Rect::new(r.x, r.y + c, r.w, r.h - 2 * c), fill);
        self.rect(Rect::new(r.x + c, r.y, r.w - 2 * c, 1), hi);
        self.rect(Rect::new(r.x, r.y + c, 1, r.h - 2 * c), hi);
        self.rect(Rect::new(r.x + c, r.bottom() - 1, r.w - 2 * c, 1), lo);
        self.rect(Rect::new(r.right() - 1, r.y + c, 1, r.h - 2 * c), lo);
    }

    /// Paint an alpha-blended ring (used for beat halos and optical shimmer rings).
    pub fn ring_alpha(
        &mut self,
        cx: f32,
        cy: f32,
        r_outer: f32,
        r_inner: f32,
        c: [u8; 3],
        alpha: u8,
    ) {
        if alpha == 0 || r_outer <= r_inner {
            return;
        }
        let (x0, x1) = ((cx - r_outer).floor() as i32, (cx + r_outer).ceil() as i32);
        let (y0, y1) = ((cy - r_outer).floor() as i32, (cy + r_outer).ceil() as i32);
        let ro2 = r_outer * r_outer;
        let ri2 = r_inner * r_inner;
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d2 = px * px + py * py;
                if d2 <= ro2 && d2 >= ri2 {
                    self.blend_set(x, y, c, alpha);
                }
            }
        }
    }

    /// Paint an alpha-blended angular wedge of a ring between angles `a0` and `a1`
    /// (in radians, `a1 > a0`), used for LaserDisc and CD holographic reflections.
    #[allow(clippy::too_many_arguments)]
    pub fn ring_sector_alpha(
        &mut self,
        cx: f32,
        cy: f32,
        r_outer: f32,
        r_inner: f32,
        a0: f32,
        a1: f32,
        c: [u8; 3],
        alpha: u8,
    ) {
        if alpha == 0 || r_outer <= r_inner || a1 <= a0 {
            return;
        }
        let span = (a1 - a0).min(std::f32::consts::TAU);
        let base = a0.rem_euclid(std::f32::consts::TAU);
        let (x0, x1) = ((cx - r_outer).floor() as i32, (cx + r_outer).ceil() as i32);
        let (y0, y1) = ((cy - r_outer).floor() as i32, (cy + r_outer).ceil() as i32);
        let ro2 = r_outer * r_outer;
        let ri2 = r_inner * r_inner;
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d2 = px * px + py * py;
                if d2 <= ro2 && d2 >= ri2 {
                    let ang = py.atan2(px).rem_euclid(std::f32::consts::TAU);
                    let delta = (ang - base).rem_euclid(std::f32::consts::TAU);
                    if delta <= span {
                        self.blend_set(x, y, c, alpha);
                    }
                }
            }
        }
    }

    /// Paint a crisp thick line between `(x0, y0)` and `(x1, y1)` using a square brush of `radius`.
    pub fn thick_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, radius: i32, c: Rgba) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        let size = (radius * 2 + 1).max(1);
        loop {
            self.rect(Rect::new(x - radius, y - radius, size, size), c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Paint the whole Canvas.
    pub fn fill(&mut self, c: Rgba) {
        for p in self.px.as_chunks_mut::<4>().0 {
            *p = c;
        }
    }

    /// Paint a rectangle, clipped to the Canvas.
    pub fn rect(&mut self, r: Rect, c: Rgba) {
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = r.right().min(self.w);
        let y1 = r.bottom().min(self.h);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * self.w + x) * 4) as usize;
                self.px[i..i + 4].copy_from_slice(&c);
            }
        }
    }

    /// Paint the one-pixel outline of a rectangle.
    pub fn frame(&mut self, r: Rect, c: Rgba) {
        self.rect(Rect::new(r.x, r.y, r.w, 1), c);
        self.rect(Rect::new(r.x, r.bottom() - 1, r.w, 1), c);
        self.rect(Rect::new(r.x, r.y, 1, r.h), c);
        self.rect(Rect::new(r.right() - 1, r.y, 1, r.h), c);
    }

    /// Paint a one-pixel horizontal line from `x0` to `x1`, both inclusive.
    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, c: Rgba) {
        self.rect(Rect::new(x0, y, x1 - x0 + 1, 1), c);
    }

    /// Paint a one-pixel vertical line from `y0` to `y1`, both inclusive.
    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, c: Rgba) {
        self.rect(Rect::new(x, y0, 1, y1 - y0 + 1), c);
    }

    /// Paint a filled disc whose centre and radius are in Fat Pixels.
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, c: Rgba) {
        let mut mask = Mask::new(self.w, self.h);
        mask.disc(cx, cy, r);
        self.mask(&mask, 0, 0, None, c);
    }

    /// Paint the ring between two radii, in Fat Pixels around a centre.
    pub fn ring(&mut self, cx: f32, cy: f32, r_outer: f32, r_inner: f32, c: Rgba) {
        let (x0, x1) = ((cx - r_outer).floor() as i32, (cx + r_outer).ceil() as i32);
        let (y0, y1) = ((cy - r_outer).floor() as i32, (cy + r_outer).ceil() as i32);
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d2 = px * px + py * py;
                if d2 <= r_outer * r_outer && d2 >= r_inner * r_inner {
                    self.set(x, y, c);
                }
            }
        }
    }

    /// Paint the set pixels of a mask in one colour.
    pub fn mask(&mut self, m: &Mask, x: i32, y: i32, clip: Option<Rect>, c: Rgba) {
        for my in 0..m.h {
            for mx in 0..m.w {
                if m.get(mx, my) {
                    self.set_clipped(x + mx, y + my, c, clip);
                }
            }
        }
    }

    /// The Canvas as a PNG image for tests and the look harness.
    pub fn to_image(&self) -> image::RgbaImage {
        image::RgbaImage::from_raw(self.w as u32, self.h as u32, self.px.clone())
            .expect("canvas dimensions are positive")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_is_clipped_to_the_canvas() {
        let mut c = Canvas::new(4, 3);
        c.rect(Rect::new(-2, -2, 5, 5), opaque([1, 2, 3]));
        for y in 0..3 {
            for x in 0..3 {
                assert_eq!(c.get(x, y), [1, 2, 3, 255]);
            }
        }
        assert_eq!(
            c.get(3, 0)[3],
            0,
            "the rect stops two pixels short of the right edge"
        );
    }

    #[test]
    fn mask_respects_clip() {
        let mut m = Mask::new(3, 1);
        m.rect(0, 0, 3, 1);
        let mut c = Canvas::new(3, 1);
        c.mask(&m, 0, 0, Some(Rect::new(1, 0, 1, 1)), opaque([9, 9, 9]));
        assert_eq!(c.get(0, 0)[3], 0);
        assert_eq!(c.get(1, 0), [9, 9, 9, 255]);
        assert_eq!(c.get(2, 0)[3], 0);
    }

    #[test]
    fn poly_fills_a_triangle() {
        let mut m = Mask::new(8, 8);
        m.poly(&[(1.0, 1.0), (7.0, 4.0), (1.0, 7.0)]);
        assert!(m.get(1, 1));
        // The widest row reaches exactly to the tip's column, half-open.
        assert!(m.get(5, 4));
        assert!(!m.get(6, 4));
        assert!(!m.get(6, 1));
        assert!(!m.get(1, 7));
    }

    #[test]
    fn scaled_and_mirrored_masks() {
        let m = Mask::from_rows(&["#.", ".."], '#');
        assert!(m.scaled(2).get(1, 1));
        assert!(!m.scaled(2).get(2, 0));
        assert!(m.mirrored().get(1, 0));
    }

    #[test]
    fn scaled_rects_round_at_the_far_edges() {
        let r = Rect::new(3, 5, 10, 7).scaled(0.5);
        assert_eq!(r, Rect::new(2, 3, 5, 3));
    }
}
