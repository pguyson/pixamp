//! Text on the Canvas: shaped with harfrust, rasterised monochrome by FreeType.
//!
//! Pixamp bundles Mali (OFL) for Thai and Latin and draws it as 1-bit pixels at
//! whole Fat Pixel sizes. Thai needs OpenType shaping (contextual forms and
//! mark-to-mark offsets) or its vowels float, so every run goes through harfrust
//! before FreeType rasterises each glyph. Scripts Mali lacks fall back to the
//! desktop's fonts through fontconfig's directories (via fontdb), drawn the same
//! way, and right-to-left text is reordered by unicode-bidi.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use freetype::{Library, bitmap::PixelMode, face::LoadFlag};
use harfrust::{Buffer, Direction, Font as ShaperFontSource, ShapeOptions, ShaperFont};
use unicode_bidi::BidiInfo;
use unicode_script::{Script, UnicodeScript};

use crate::canvas::{Canvas, Mask, Rect, Rgba};

pub const MALI_REGULAR: &[u8] = include_bytes!("../assets/fonts/Mali-Regular.ttf");
pub const MALI_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Mali-SemiBold.ttf");

/// The two weights Pixamp ships.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    SemiBold,
}

/// One rasterised glyph, positioned by its top-left corner relative to the pen.
#[derive(Debug)]
struct Glyph {
    mask: Mask,
    left: i32,
    top: i32,
}

#[derive(Debug)]
struct Placed {
    glyph: Arc<Glyph>,
    x: i32,
    y: i32,
}

/// A line of text, shaped and rasterised, ready to draw.
#[derive(Debug)]
pub struct Line {
    placed: Vec<Placed>,
    /// The advance width in Fat Pixels.
    pub width: i32,
}

/// One font: FreeType rasterises it, harfrust shapes with it.
struct Face {
    ft: freetype::Face,
    hb: ShaperFontSource,
    upem: i32,
}

impl Face {
    fn load(lib: &Library, bytes: &[u8], index: u32) -> anyhow::Result<Face> {
        let ft = lib.new_memory_face(bytes.to_vec(), index as isize)?;
        let hb = ShaperFontSource::new(bytes.to_vec(), index)
            .ok_or_else(|| anyhow::anyhow!("font has no tables"))?;
        let upem = i32::from(hb.units_per_em());
        Ok(Face { ft, hb, upem })
    }

    /// Whether every visible character of `s` has a glyph here.
    fn covers(&self, s: &str) -> bool {
        s.chars()
            .filter(|c| !c.is_whitespace() && !c.is_control())
            .all(|c| self.index(c).is_some())
    }

    fn index(&self, c: char) -> Option<u32> {
        self.ft.get_char_index(c as usize)
    }

    /// Set the `wght` variation axis to Regular (400) for variable fallback
    /// fonts whose default axis is Thin (like `NotoSansCJK-VF.otf.ttc`), so
    /// monochrome 1-bit glyphs stay legible instead of vanishing.
    fn set_default_weight(&mut self, lib: &Library) {
        use freetype::ffi;
        unsafe {
            let raw_face = self.ft.raw_mut();
            let mut mm_var: *mut ffi::FT_MM_Var = std::ptr::null_mut();
            if ffi::FT_Get_MM_Var(raw_face, &mut mm_var) != 0 || mm_var.is_null() {
                return;
            }
            let num_axis = (*mm_var).num_axis as usize;
            let mut coords = vec![0 as ffi::FT_Fixed; num_axis];
            let mut has_wght = false;
            let wght_tag = u32::from_be_bytes(*b"wght") as ffi::FT_ULong;
            for (i, coord) in coords.iter_mut().enumerate().take(num_axis) {
                let axis = &*(*mm_var).axis.add(i);
                *coord = axis.def;
                if axis.tag == wght_tag {
                    let target = (400i64 << 16) as ffi::FT_Fixed;
                    if axis.def < target {
                        *coord = target.clamp(axis.minimum, axis.maximum);
                        has_wght = true;
                    }
                }
            }
            if has_wght {
                let _ = ffi::FT_Set_Var_Design_Coordinates(
                    raw_face,
                    num_axis as ffi::FT_UInt,
                    coords.as_ptr(),
                );
            }
            let _ = ffi::FT_Done_MM_Var(lib.raw() as *mut _, mm_var);
        }
    }
}

struct Run {
    text: String,
    rtl: bool,
    face: usize,
}

/// Shapes, rasterises and caches every line Pixamp draws. Lives on the compositor
/// thread: FreeType faces are not `Send`.
pub struct Text {
    lib: Library,
    /// 0 is Mali Regular, 1 is Mali SemiBold, the rest are fallbacks.
    faces: Vec<Face>,
    glyphs: HashMap<(usize, u32, u16), Arc<Glyph>>,
    lines: HashMap<(String, u32, Weight), Arc<Line>>,
    /// The desktop's fonts, built on a background thread so the compositor never
    /// waits for a fontconfig scan.
    system: Arc<Mutex<Option<fontdb::Database>>>,
    /// Which fallback face (if any) serves a script.
    fallback: HashMap<Script, Option<usize>>,
    /// Set while a line needed a fallback font before the scan had finished.
    pending_fallback: bool,
}

impl Text {
    pub fn new() -> anyhow::Result<Text> {
        let lib = Library::init()?;
        let faces = vec![
            Face::load(&lib, MALI_REGULAR, 0)?,
            Face::load(&lib, MALI_SEMIBOLD, 0)?,
        ];
        let system = Arc::new(Mutex::new(None));
        {
            let system = Arc::clone(&system);
            std::thread::Builder::new()
                .name("pixamp-fonts".into())
                .spawn(move || {
                    let mut db = fontdb::Database::new();
                    db.load_system_fonts();
                    *system.lock().unwrap() = Some(db);
                })?;
        }
        Ok(Text {
            lib,
            faces,
            glyphs: HashMap::new(),
            lines: HashMap::new(),
            system,
            fallback: HashMap::new(),
            pending_fallback: false,
        })
    }

    /// Whether the desktop's fonts have been scanned.
    pub fn fonts_ready(&self) -> bool {
        self.system.lock().unwrap().is_some()
    }

    /// Wait for the desktop's font scan, for tests and the look harness.
    pub fn wait_for_fonts(&self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while !self.fonts_ready() {
            if std::time::Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }

    /// A shaped line. Lines are cached by text, size and weight; Pixamp draws the
    /// same few strings every frame.
    pub fn line(&mut self, text: &str, px: u32, weight: Weight) -> Arc<Line> {
        let key = (text.to_string(), px, weight);
        if let Some(line) = self.lines.get(&key) {
            return Arc::clone(line);
        }
        self.pending_fallback = false;
        let line = Arc::new(self.layout(text, px, weight));
        // A line drawn with placeholder boxes before the font scan finished must
        // not stay cached.
        if !self.pending_fallback {
            if self.lines.len() >= 1024 {
                self.lines.clear();
            }
            self.lines.insert(key, Arc::clone(&line));
        }
        line
    }

    /// Draw a line with its baseline at `y`, clipped to `clip` (for marquees).
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        line: &Line,
        x: i32,
        baseline: i32,
        color: Rgba,
        clip: Option<Rect>,
    ) {
        for p in &line.placed {
            let (gx, gy) = (x + p.x + p.glyph.left, baseline + p.y - p.glyph.top);
            canvas.mask(&p.glyph.mask, gx, gy, clip, color);
        }
    }

    fn layout(&mut self, text: &str, px: u32, weight: Weight) -> Line {
        let primary = match weight {
            Weight::Regular => 0,
            Weight::SemiBold => 1,
        };
        let mut placed = Vec::new();
        let mut pen = 0;
        for run in self.runs(text, primary) {
            self.shape(run.face, &run.text, run.rtl, px, &mut placed, &mut pen);
        }
        Line { placed, width: pen }
    }

    /// Split `text`, in visual order, into pieces that one font can shape with
    /// one direction: bidi runs, then script runs.
    fn runs(&mut self, text: &str, primary: usize) -> Vec<Run> {
        let bidi = BidiInfo::new(text, Some(unicode_bidi::Level::ltr()));
        let Some(paragraph) = bidi.paragraphs.first() else {
            return Vec::new();
        };
        let line = paragraph.range.clone();
        let (levels, ranges) = bidi.visual_runs(paragraph, line.clone());
        let mut runs = Vec::new();
        for (level, range) in levels.iter().zip(ranges) {
            let run_text = &text[range.clone()];
            let mut start = 0;
            let mut script = None;
            for (i, ch) in run_text.char_indices() {
                let s = ch.script();
                let joins = match script {
                    None => true,
                    Some(prev) => s == prev || s == Script::Common || s == Script::Inherited,
                };
                if !joins {
                    runs.push(self.run(
                        run_text[start..i].to_string(),
                        level.is_rtl(),
                        primary,
                        script.unwrap_or(Script::Common),
                    ));
                    start = i;
                }
                if script.is_none() || !(s == Script::Common || s == Script::Inherited) {
                    script = Some(s);
                }
            }
            if start < run_text.len() {
                runs.push(self.run(
                    run_text[start..].to_string(),
                    level.is_rtl(),
                    primary,
                    script.unwrap_or(Script::Common),
                ));
            }
        }
        runs
    }

    fn run(&mut self, text: String, rtl: bool, primary: usize, script: Script) -> Run {
        Run {
            face: self.face_for(primary, script, &text),
            text,
            rtl,
        }
    }

    /// The face that draws a piece of text: the Mali weight when it covers
    /// every character, else a desktop font that does.
    fn face_for(&mut self, primary: usize, script: Script, text: &str) -> usize {
        if self.faces[primary].covers(text) {
            return primary;
        }
        if let Some(found) = self.fallback.get(&script).copied() {
            match found {
                Some(idx) if self.faces[idx].covers(text) => return idx,
                None => return primary,
                Some(_) => {}
            }
        }
        let found = {
            let system = Arc::clone(&self.system);
            let guard = system.lock().unwrap();
            match guard.as_ref() {
                // The fontconfig scan is still running; try again on a later line.
                None => {
                    self.pending_fallback = true;
                    return primary;
                }
                Some(db) => self.find_fallback(db, script, text),
            }
        };
        if found.is_some() || !self.fallback.contains_key(&script) {
            self.fallback.insert(script, found);
        }
        found.unwrap_or(primary)
    }

    /// Load the first desktop font, in a stable preference order, that covers
    /// `text`. Noto faces come first because Omarchy ships them for every script,
    /// with script-appropriate CJK variants ranked ahead of others.
    fn find_fallback(
        &mut self,
        db: &fontdb::Database,
        script: Script,
        text: &str,
    ) -> Option<usize> {
        let preferred_tags: &[&str] = match script {
            Script::Hangul => &["kr", "KR", "Korean"],
            Script::Hiragana | Script::Katakana | Script::Han => {
                &["jp", "JP", "Japanese", "sc", "SC"]
            }
            _ => &[],
        };
        let mut candidates: Vec<&fontdb::FaceInfo> = db
            .faces()
            .filter(|info| {
                let name = &info.post_script_name;
                let skip = ["Emoji", "Color", "Mono", "Music", "Math", "Symbols"];
                !skip.iter().any(|s| name.contains(s)) && !info.monospaced
            })
            .collect();
        candidates.sort_by(|a, b| {
            let rank = |info: &fontdb::FaceInfo| {
                let name = &info.post_script_name;
                let family = info.families.first().map(|(f, _)| f.as_str()).unwrap_or("");
                let is_noto = name.starts_with("Noto") || family.starts_with("Noto");
                let is_sans = name.contains("Sans") || family.contains("Sans");
                let script_match = preferred_tags
                    .iter()
                    .position(|tag| name.contains(tag) || family.contains(tag))
                    .unwrap_or(preferred_tags.len());
                let regular = name.contains("Regular")
                    || name.ends_with("-Regular")
                    || info.weight == fontdb::Weight::NORMAL;
                (
                    u8::from(!is_noto),
                    u8::from(!is_sans),
                    script_match,
                    u8::from(!regular),
                    name.clone(),
                )
            };
            rank(a).cmp(&rank(b))
        });
        for info in candidates {
            let found = db.with_face_data(info.id, |data, index| {
                let mut face = Face::load(&self.lib, data, index).ok()?;
                if face.ft.num_glyphs() == 0 || !face.covers(text) {
                    return None;
                }
                face.set_default_weight(&self.lib);
                Some(face)
            });
            if let Some(face) = found.flatten() {
                self.faces.push(face);
                return Some(self.faces.len() - 1);
            }
        }
        None
    }

    fn shape(
        &mut self,
        face: usize,
        text: &str,
        rtl: bool,
        px: u32,
        out: &mut Vec<Placed>,
        pen: &mut i32,
    ) {
        let upem = self.faces[face].upem.max(1);
        let shaper = ShaperFont::new(&self.faces[face].hb);
        let mut buffer = Buffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        buffer.set_direction(if rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        });
        if harfrust::shape(&shaper, &mut buffer, ShapeOptions::default()).is_err() {
            return;
        }
        let k = px as f32 / upem as f32;
        let scale = |v: i32| (f64::from(v) * f64::from(k)).round() as i32;
        let infos: Vec<_> = buffer.glyph_infos().iter().map(|i| i.glyph_id).collect();
        let positions: Vec<_> = buffer.glyph_positions().to_vec();
        for (glyph_id, pos) in infos.iter().zip(positions.iter()) {
            let glyph = self.glyph(face, *glyph_id as u16, px);
            out.push(Placed {
                glyph,
                x: *pen + scale(pos.x_offset),
                y: -scale(pos.y_offset),
            });
            *pen += scale(pos.x_advance);
        }
    }

    /// Rasterise one glyph monochrome at a whole pixel size, once.
    fn glyph(&mut self, face: usize, glyph_id: u16, px: u32) -> Arc<Glyph> {
        if let Some(g) = self.glyphs.get(&(face, px, glyph_id)) {
            return Arc::clone(g);
        }
        let ft = &self.faces[face].ft;
        let rendered = ft
            .set_pixel_sizes(0, px)
            .and_then(|()| {
                ft.load_glyph(
                    u32::from(glyph_id),
                    LoadFlag::RENDER | LoadFlag::MONOCHROME | LoadFlag::TARGET_MONO,
                )
            })
            .ok();
        let glyph = match rendered {
            None => Glyph {
                mask: Mask::new(0, 0),
                left: 0,
                top: 0,
            },
            Some(()) => {
                let slot = ft.glyph();
                let bitmap = slot.bitmap();
                let (w, h) = (bitmap.width(), bitmap.rows());
                let mut mask = Mask::new(w, h);
                let (buf, pitch) = (bitmap.buffer(), bitmap.pitch().unsigned_abs() as usize);
                let mono = bitmap
                    .pixel_mode()
                    .is_ok_and(|mode| mode == PixelMode::Mono);
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let on = if mono {
                            buf.get(y * pitch + x / 8)
                                .is_some_and(|byte| byte & (0x80 >> (x % 8)) != 0)
                        } else {
                            buf.get(y * pitch + x).is_some_and(|v| *v >= 128)
                        };
                        if on {
                            mask.set(x as i32, y as i32);
                        }
                    }
                }
                Glyph {
                    mask,
                    left: slot.bitmap_left(),
                    top: slot.bitmap_top(),
                }
            }
        };
        let glyph = Arc::new(glyph);
        self.glyphs.insert((face, px, glyph_id), Arc::clone(&glyph));
        glyph
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thai_shapes_to_real_glyphs_with_marks() {
        let mut text = Text::new().unwrap();
        let line = text.line("สวัสดี กิ กี กี่ น้ำ ปี่ ฝื้น", 24, Weight::Regular);
        assert!(line.width > 150, "width {}", line.width);
        assert!(
            line.placed.iter().all(|p| !p.glyph.mask.bits.is_empty()),
            "a glyph rasterised to nothing"
        );
        // Stacked tone marks rise above the cap height of the consonants.
        let highest = line.placed.iter().map(|p| p.y - p.glyph.top).min().unwrap();
        assert!(highest < -10, "highest tone mark at {highest}");
    }

    #[test]
    fn latin_width_scales_with_size_and_bold_is_wider() {
        let mut text = Text::new().unwrap();
        let small = text.line("Hello Pixamp", 12, Weight::Regular);
        let large = text.line("Hello Pixamp", 24, Weight::Regular);
        // Hinting rounds each glyph's advance, so the doubling is only near-exact.
        assert!(
            (large.width as f32 / small.width as f32 - 2.0).abs() < 0.15,
            "{} vs {}",
            large.width,
            small.width
        );
        let bold = text.line("Hello Pixamp", 24, Weight::SemiBold);
        assert!(bold.width >= large.width);
    }

    #[test]
    fn empty_text_is_an_empty_line() {
        let mut text = Text::new().unwrap();
        assert_eq!(text.line("", 24, Weight::Regular).width, 0);
    }

    #[test]
    fn mali_reports_missing_cjk_glyphs() {
        let text = Text::new().unwrap();
        assert!(text.faces[0].covers("Hello สวัสดี"));
        assert!(!text.faces[0].covers("안녕하세요"));
        assert!(!text.faces[0].covers("ベテルギウス"));
        assert!(!text.faces[0].covers("你好世界"));
    }

    #[test]
    fn cjk_fallback_renders_korean_and_japanese_without_tofu() {
        let mut text = Text::new().unwrap();
        assert!(text.wait_for_fonts(std::time::Duration::from_secs(20)));
        for sample in ["안녕하세요 · BTS", "ベテルギウス · Yuuri", "晴天 · 周杰倫"]
        {
            let line = text.line(sample, 16, Weight::Regular);
            assert!(line.width > 40, "{sample}: width {}", line.width);
            assert!(
                line.placed.iter().all(|p| !p.glyph.mask.bits.is_empty()),
                "{sample}: a glyph rasterised to nothing"
            );
            // Primary Mali must not have been chosen for the CJK prefix.
            let first_ch = sample.chars().next().unwrap();
            assert!(
                text.faces[0].index(first_ch).is_none(),
                "{sample}: expected fallback for {first_ch}"
            );
        }
        assert!(
            text.faces.len() > 2,
            "expected at least one fallback face loaded"
        );
    }

    #[test]
    #[ignore = "writes a sample to eyeball Thai and Latin rasterisation"]
    fn sample_png() {
        let mut text = Text::new().unwrap();
        assert!(text.wait_for_fonts(std::time::Duration::from_secs(20)));
        // A line that needs a fallback font after the scan shows no placeholder boxes.
        let cjk = text.line("こんにちは", 24, Weight::Regular);
        assert!(
            cjk.placed.iter().all(|p| !p.glyph.mask.bits.is_empty()),
            "CJK glyphs rasterised to nothing"
        );
        let mut canvas = Canvas::new(520, 150);
        canvas.fill(crate::canvas::opaque([16, 19, 21]));
        let rows = [
            ("สวัสดีครับ ฟ้าจางจำ Hello Pixamp 12:34", 24, Weight::Regular),
            ("แสงจางจาง น้ำท่วม ปี่ ฝื้น ทั้งหมด", 28, Weight::SemiBold),
            (
                "Hello Pixamp 0123456789 — The Quick Brown Fox",
                16,
                Weight::Regular,
            ),
            ("こんにちは مرحبا Привет", 24, Weight::Regular),
        ];
        for (i, (s, px, weight)) in rows.iter().enumerate() {
            let line = text.line(s, *px, *weight);
            text.draw(
                &mut canvas,
                &line,
                8,
                32 + i as i32 * 36,
                crate::canvas::opaque([202, 204, 204]),
                None,
            );
        }
        canvas
            .to_image()
            .save(std::env::temp_dir().join("pixamp-text-sample.png"))
            .unwrap();
    }
}
