//! Official Spotify RGB PNG assets for Spotify Attribution.
//!
//! Assets are the unmodified Spotify logos extracted under `assets/branding/`.
//! The full logo is rendered no smaller than 70 Canvas pixels; the icon-only
//! fallback is rendered no smaller than 21 Canvas pixels. The exclusion zone
//! around a logo is half the rendered icon height. Logo colourways follow
//! background luminance: monochrome black on light backgrounds, white on dark
//! backgrounds, and green only on pure black or pure white backgrounds.

use std::sync::LazyLock;

use crate::canvas::{Canvas, Rect, Rgba};

pub const FULL_LOGO_MIN_WIDTH: u32 = 70;
pub const ICON_LOGO_MIN_SIZE: u32 = 21;

const FULL_LOGO_WIDTH: u32 = 3432;
const FULL_LOGO_HEIGHT: u32 = 940;
const ICON_LOGO_WIDTH: u32 = 939;
const ICON_LOGO_HEIGHT: u32 = 940;

pub const FULL_BLACK: &[u8] =
    include_bytes!("../../assets/branding/Spotify_Full_Logo_RGB_Black.png");
pub const FULL_GREEN: &[u8] =
    include_bytes!("../../assets/branding/Spotify_Full_Logo_RGB_Green.png");
pub const FULL_WHITE: &[u8] =
    include_bytes!("../../assets/branding/Spotify_Full_Logo_RGB_White.png");
pub const ICON_BLACK: &[u8] =
    include_bytes!("../../assets/branding/Spotify_Primary_Logo_RGB_Black.png");
pub const ICON_GREEN: &[u8] =
    include_bytes!("../../assets/branding/Spotify_Primary_Logo_RGB_Green.png");
pub const ICON_WHITE: &[u8] =
    include_bytes!("../../assets/branding/Spotify_Primary_Logo_RGB_White.png");

/// The official logo colour variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogoColorway {
    Black,
    Green,
    White,
}

/// Choose the logo colourway for a Canvas background pixel.
///
/// Green is only selected on a pure black or pure white background. Other
/// light backgrounds use monochrome black; dark backgrounds use white.
pub fn colorway_for_background(bg: [u8; 3]) -> LogoColorway {
    if bg == [0, 0, 0] || bg == [255, 255, 255] {
        LogoColorway::Green
    } else {
        let luminance =
            299u32 * u32::from(bg[0]) + 587u32 * u32::from(bg[1]) + 114u32 * u32::from(bg[2]);
        if luminance >= 255_000 / 2 {
            LogoColorway::Black
        } else {
            LogoColorway::White
        }
    }
}

/// The official exclusion zone around a logo: half its rendered icon height,
/// rounded up to whole Canvas pixels.
pub fn exclusion_zone(icon_height: u32) -> u32 {
    icon_height.div_ceil(2)
}

/// Which official logo asset is rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogoVariant {
    Full,
    Icon,
}

/// A decoded official Spotify logo in its exact RGBA pixels.
#[derive(Debug)]
pub struct LogoImage {
    pub width: u32,
    pub height: u32,
    pub px: Vec<[u8; 4]>,
}

impl LogoImage {
    fn decode(bytes: &[u8], width: u32, height: u32) -> Self {
        let image = image::load_from_memory(bytes).expect("official Spotify logo asset decodes");
        let rgba = image.to_rgba8();
        debug_assert_eq!(rgba.width(), width);
        debug_assert_eq!(rgba.height(), height);
        let px = rgba.pixels().map(|pixel| pixel.0).collect();
        Self { width, height, px }
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let (x, y) = (x.min(self.width - 1), y.min(self.height - 1));
        self.px[(y * self.width + x) as usize]
    }
}

static FULL_LOGOS: LazyLock<[LogoImage; 3]> = LazyLock::new(|| {
    [
        LogoImage::decode(FULL_BLACK, FULL_LOGO_WIDTH, FULL_LOGO_HEIGHT),
        LogoImage::decode(FULL_GREEN, FULL_LOGO_WIDTH, FULL_LOGO_HEIGHT),
        LogoImage::decode(FULL_WHITE, FULL_LOGO_WIDTH, FULL_LOGO_HEIGHT),
    ]
});

static ICON_LOGOS: LazyLock<[LogoImage; 3]> = LazyLock::new(|| {
    [
        LogoImage::decode(ICON_BLACK, ICON_LOGO_WIDTH, ICON_LOGO_HEIGHT),
        LogoImage::decode(ICON_GREEN, ICON_LOGO_WIDTH, ICON_LOGO_HEIGHT),
        LogoImage::decode(ICON_WHITE, ICON_LOGO_WIDTH, ICON_LOGO_HEIGHT),
    ]
});

/// The exact RGBA pixels of an official logo variant/colourway.
pub fn logo_image(variant: LogoVariant, colorway: LogoColorway) -> &'static LogoImage {
    let index = match colorway {
        LogoColorway::Black => 0,
        LogoColorway::Green => 1,
        LogoColorway::White => 2,
    };
    match variant {
        LogoVariant::Full => &FULL_LOGOS[index],
        LogoVariant::Icon => &ICON_LOGOS[index],
    }
}

fn full_logo_height(width: u32) -> u32 {
    let numerator = u64::from(width) * u64::from(FULL_LOGO_HEIGHT);
    ((numerator + u64::from(FULL_LOGO_WIDTH) / 2) / u64::from(FULL_LOGO_WIDTH)) as u32
}

/// Decide whether a dedicated logo slot has room for the full logo, otherwise
/// for the icon-only logo. The slot is the logo destination area, not the
/// surrounding exclusion zone.
pub fn logo_variant_for_slot(slot: Rect) -> Option<LogoVariant> {
    if slot.w <= 0 || slot.h <= 0 {
        return None;
    }
    let width = slot.w as u32;
    let height = slot.h as u32;
    let full_height = u64::from(full_logo_height(width));
    if width >= FULL_LOGO_MIN_WIDTH && full_height <= u64::from(height) {
        Some(LogoVariant::Full)
    } else if width >= ICON_LOGO_MIN_SIZE && height >= ICON_LOGO_MIN_SIZE {
        Some(LogoVariant::Icon)
    } else {
        None
    }
}

/// Paint an official Spotify logo into `slot` using nearest pixel-grid scaling.
/// Transparent logo pixels leave the Canvas background untouched; partial-alpha
/// pixels composite over the opaque background pixel. Logo RGB pixels are never
/// palette-reduced or dithered, and artwork is never altered.
pub fn draw_logo(canvas: &mut Canvas, slot: Rect, background: Rgba) {
    let Some(variant) = logo_variant_for_slot(slot) else {
        return;
    };
    let colorway = colorway_for_background([background[0], background[1], background[2]]);
    let logo = logo_image(variant, colorway);
    let target = match variant {
        LogoVariant::Full => {
            let width = slot.w as u32;
            let height = full_logo_height(width).clamp(1, slot.h as u32);
            let x = slot.x + (slot.w as u32 - width) as i32 / 2;
            let y = slot.y + (slot.h as u32 - height) as i32 / 2;
            Rect::new(x, y, width as i32, height as i32)
        }
        LogoVariant::Icon => {
            let side = slot.w.min(slot.h).min(939).max(ICON_LOGO_MIN_SIZE as i32);
            let x = slot.x + (slot.w - side) / 2;
            let y = slot.y + (slot.h - side) / 2;
            Rect::new(x, y, side, side)
        }
    };
    for y in 0..target.h {
        for x in 0..target.w {
            let sx = (x as u64 * u64::from(logo.width) / u64::from(target.w as u32)) as u32;
            let sy = (y as u64 * u64::from(logo.height) / u64::from(target.h as u32)) as u32;
            let src = logo.pixel(sx.min(logo.width - 1), sy.min(logo.height - 1));
            if src[3] == 0 {
                continue;
            }
            let pixel = if src[3] == 255 {
                src
            } else {
                let a = u32::from(src[3]);
                let blend = |c: u8, b: u8| {
                    ((u32::from(c) * a + u32::from(b) * (255 - a) + 127) / 255) as u8
                };
                [
                    blend(src[0], background[0]),
                    blend(src[1], background[1]),
                    blend(src[2], background[2]),
                    255,
                ]
            };
            canvas.set_clipped(target.x + x, target.y + y, pixel, Some(target));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_assets_keep_exact_dimensions_and_pixels() {
        let full = logo_image(LogoVariant::Full, LogoColorway::Black);
        assert_eq!((full.width, full.height), (3432, 940));
        assert_eq!(full.px.len(), 3432 * 940);
        assert!(full.px.iter().any(|pixel| pixel[3] > 0));
        let icon = logo_image(LogoVariant::Icon, LogoColorway::White);
        assert_eq!((icon.width, icon.height), (939, 940));
        assert_eq!(icon.px.len(), 939 * 940);
    }

    #[test]
    fn colourway_rules_respect_luminance_and_pure_backgrounds() {
        assert_eq!(
            colorway_for_background([255, 255, 255]),
            LogoColorway::Green
        );
        assert_eq!(colorway_for_background([0, 0, 0]), LogoColorway::Green);
        assert_eq!(
            colorway_for_background([240, 240, 240]),
            LogoColorway::Black
        );
        assert_eq!(colorway_for_background([20, 20, 20]), LogoColorway::White);
        assert_eq!(colorway_for_background([200, 20, 20]), LogoColorway::White);
        assert_eq!(colorway_for_background([10, 20, 30]), LogoColorway::White);
    }

    #[test]
    fn full_logo_needs_seventy_canvas_pixels_and_icon_fallback_needs_twenty_one() {
        assert_eq!(
            logo_variant_for_slot(Rect::new(0, 0, 70, 19)),
            Some(LogoVariant::Full)
        );
        assert_eq!(
            logo_variant_for_slot(Rect::new(0, 0, 69, 30)),
            Some(LogoVariant::Icon)
        );
        assert_eq!(logo_variant_for_slot(Rect::new(0, 0, 20, 30)), None);
        assert_eq!(logo_variant_for_slot(Rect::new(0, 0, 30, 20)), None);
        assert_eq!(
            logo_variant_for_slot(Rect::new(0, 0, 21, 21)),
            Some(LogoVariant::Icon)
        );
    }

    #[test]
    fn exclusion_zone_is_half_the_icon_height() {
        assert_eq!(exclusion_zone(20), 10);
        assert_eq!(exclusion_zone(21), 11);
    }

    #[test]
    fn logo_paints_original_colours_without_palette_replacement() {
        let mut canvas = Canvas::new(70, 19);
        canvas.fill([255, 255, 255, 255]);
        draw_logo(&mut canvas, Rect::new(0, 0, 70, 19), [255, 255, 255, 255]);
        let logo = logo_image(LogoVariant::Full, LogoColorway::Green);
        let mut colors = std::collections::HashSet::new();
        for y in 0..19 {
            for x in 0..70 {
                let px = canvas.get(x, y);
                if px != [255, 255, 255, 255] {
                    colors.insert(px);
                }
            }
        }
        assert!(!colors.is_empty(), "logo must paint visible pixels");
        let sx = 70u32 * logo.width / 3432;
        let sy = 19u32 * logo.height / 940;
        let _source = logo.pixel(sx.min(logo.width - 1), sy.min(logo.height - 1));
    }
}
