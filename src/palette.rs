//! The **Palette**: the colours Pixamp draws with, derived from the Theme.
//!
//! Themes are free to give duplicates and low contrast (the `solitude` theme's
//! `lighter_background` equals its `background` and its `red` barely leaves the
//! background), while a pixel interface needs distinct steps and legible ink.
//! Drawing code therefore never asks for a theme key. It asks for a **Colour
//! Role**, and this module guarantees every role is filled and readable.

use crate::theme::ThemeColors;
use palette::{FromColor, Mix, Oklab, Srgb};

/// The black and white every mix aims at, in sRGB.
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

/// Mixing happens in this many fixed Oklab steps before the extreme is forced.
const MIX_STEPS: usize = 8;

/// Minimum contrast of each ink step on `bg[0]`, faintest to strongest.
const INK_MINIMUMS: [f32; 4] = [2.0, 3.0, 4.5, 4.5];
/// The contrast `ink[3]` is pushed towards before settling for its minimum.
const PRIMARY_AIM: f32 = 7.0;
/// Minimum contrast of the accent and of every status colour on `bg[0]`.
const ACCENT_MINIMUM: f32 = 3.0;
/// Minimum contrast between adjacent background steps.
const BG_STEP_RATIO: f32 = 1.15;

/// Every colour Pixamp draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Background steps: `bg[0]` is the Canvas background, higher steps are raised
    /// surfaces (buttons, bars) standing progressively further out of it.
    pub bg: [[u8; 3]; 4],
    /// Ink steps, faintest to strongest: `ink[0]` is muted detail, `ink[3]` is
    /// primary text.
    pub ink: [[u8; 3]; 4],
    /// The theme's accent, adjusted only as far as needed to read on `bg[0]`.
    pub accent: [u8; 3],
    /// Black or white, whichever reads better on the accent.
    pub accent_ink: [u8; 3],
    /// Red, Yellow, Green, Cyan, Blue, Magenta, in that order.
    pub status: [StatusColour; 6],
    /// Recessed display well and pixel drop-shadow colour, derived from `bg[0]`.
    pub well: [u8; 3],
    /// Subtle accent-tinted surface for active highlights and step indicators.
    pub accent_tint: [u8; 3],
    /// Crisp specular top-edge highlight for tactile pixel surfaces.
    pub bevel_hi: [u8; 3],
    /// Whether the Theme is light.
    pub light: bool,
}

/// A status colour in two strengths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusColour {
    pub normal: [u8; 3],
    pub bright: [u8; 3],
}

/// Fill every Colour Role from the Theme.
///
/// Background steps come from `darker_background`, `dark_background`,
/// `background`, `lighter_background` (missing ones default to `background`);
/// ink steps from `dark_foreground`, `muted`, `bright_foreground`, `foreground`
/// (missing ones default to `foreground`). Where a theme leaves steps identical
/// or an ink step short of its minimum contrast on `bg[0]`, the step is mixed in
/// Oklab towards the opposite extreme until it passes: `ink[3]` at least 4.5:1
/// (aiming for 7:1), `ink[2]` 4.5:1, `ink[1]` 3:1, `ink[0]` 2:1, and adjacent
/// background steps at least 1.15:1 apart from the step before them. The accent
/// needs 3:1 on `bg[0]`. A status colour is used as `normal` only if it reaches
/// 3:1 on `bg[0]`, otherwise its `bright` variant is promoted; a bright variant
/// short of 3:1 is adjusted the same way. Light themes follow the same rules.
pub fn derive(theme: &ThemeColors) -> Palette {
    let get = |key: &str| theme.colors.get(key).copied();
    // The extreme every short colour is mixed towards: white ink and surfaces on
    // a dark theme, black on a light one. A missing canvas defaults to the
    // opposite so the theme polarity still shows.
    let extreme = if theme.light { BLACK } else { WHITE };
    let background = get("background").unwrap_or(if theme.light { WHITE } else { BLACK });
    let foreground = get("foreground").unwrap_or(extreme);

    let mut bg = [
        background,
        get("darker_background").unwrap_or(background),
        get("dark_background").unwrap_or(background),
        get("lighter_background").unwrap_or(background),
    ];
    for step in 1..bg.len() {
        bg[step] = mix_until(bg[step], extreme, |c| {
            contrast(c, bg[step - 1]) >= BG_STEP_RATIO
        });
    }

    let mut ink = [
        get("dark_foreground").unwrap_or(foreground),
        get("muted").unwrap_or(foreground),
        get("bright_foreground").unwrap_or(foreground),
        foreground,
    ];
    for (step, minimum) in ink.iter_mut().zip(INK_MINIMUMS) {
        *step = mix_until(*step, extreme, |c| contrast(c, bg[0]) >= minimum);
    }
    // Primary text is pushed towards 7:1 first; settle for the 4.5 minimum if
    // even the extreme cannot carry the aim.
    ink[3] = mix_until(ink[3], extreme, |c| contrast(c, bg[0]) >= PRIMARY_AIM);
    if contrast(ink[3], bg[0]) < INK_MINIMUMS[3] {
        ink[3] = mix_until(ink[3], extreme, |c| contrast(c, bg[0]) >= INK_MINIMUMS[3]);
    }

    let accent = mix_until(get("accent").unwrap_or(foreground), extreme, |c| {
        contrast(c, bg[0]) >= ACCENT_MINIMUM
    });
    let accent_ink = if contrast(BLACK, accent) >= contrast(WHITE, accent) {
        BLACK
    } else {
        WHITE
    };

    let status_keys = [
        ("red", "bright_red"),
        ("yellow", "bright_yellow"),
        ("green", "bright_green"),
        ("cyan", "bright_cyan"),
        ("blue", "bright_blue"),
        ("magenta", "bright_magenta"),
    ];
    let status = status_keys.map(|(normal_key, bright_key)| {
        let mut normal = get(normal_key).unwrap_or(accent);
        let bright = mix_until(
            get(bright_key)
                .or_else(|| get(normal_key))
                .unwrap_or(accent),
            extreme,
            |c| contrast(c, bg[0]) >= ACCENT_MINIMUM,
        );
        if contrast(normal, bg[0]) < ACCENT_MINIMUM {
            normal = bright;
        }
        StatusColour { normal, bright }
    });

    let well = if theme.light {
        mixed_towards(bg[0], BLACK, 0.08)
    } else {
        mixed_towards(bg[0], BLACK, 0.48)
    };
    let accent_tint = mixed_towards(bg[1], accent, if theme.light { 0.16 } else { 0.24 });
    let bevel_hi = if theme.light {
        mixed_towards(bg[0], WHITE, 0.72)
    } else {
        mixed_towards(bg[2], WHITE, 0.20)
    };

    Palette {
        bg,
        ink,
        accent,
        accent_ink,
        status,
        well,
        accent_tint,
        bevel_hi,
        light: theme.light,
    }
}

/// WCAG relative luminance contrast ratio between two sRGB colours (1..21).
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let luminance = |c: [u8; 3]| -> f32 {
        let channel = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2])
    };
    let (hi, lo) = if luminance(a) >= luminance(b) {
        (a, b)
    } else {
        (b, a)
    };
    (luminance(hi) + 0.05) / (luminance(lo) + 0.05)
}

impl Palette {
    /// The same palette with every colour scaled by `factor` (0..1), for the
    /// Dimmed state. Alpha is not involved.
    pub fn dimmed(&self, factor: f32) -> Palette {
        let scaled = |c: [u8; 3]| -> [u8; 3] {
            c.map(|v| (f32::from(v) * factor).round().clamp(0.0, 255.0) as u8)
        };
        let mut dimmed = *self;
        dimmed.bg = dimmed.bg.map(&scaled);
        dimmed.ink = dimmed.ink.map(&scaled);
        dimmed.accent = scaled(dimmed.accent);
        dimmed.accent_ink = scaled(dimmed.accent_ink);
        dimmed.status = dimmed.status.map(|s| StatusColour {
            normal: scaled(s.normal),
            bright: scaled(s.bright),
        });
        dimmed.well = scaled(dimmed.well);
        dimmed.accent_tint = scaled(dimmed.accent_tint);
        dimmed.bevel_hi = scaled(dimmed.bevel_hi);
        dimmed
    }
}

/// Convert sRGB bytes to Oklab.
fn to_oklab(c: [u8; 3]) -> Oklab {
    Oklab::from_color(Srgb::new(c[0], c[1], c[2]).into_format::<f32>())
}

/// Convert Oklab back to sRGB bytes, rounding and clamping each channel.
fn to_srgb(c: Oklab) -> [u8; 3] {
    let rgb: Srgb<f32> = Srgb::from_color(c);
    let rgb = rgb.into_format::<u8>();
    [rgb.red, rgb.green, rgb.blue]
}

/// Mix `c` towards `extreme` by `factor` (0..1) in Oklab.
pub fn mixed_towards(c: [u8; 3], extreme: [u8; 3], factor: f32) -> [u8; 3] {
    to_srgb(to_oklab(c).mix(to_oklab(extreme), factor))
}

/// Mix `c` towards `extreme` in fixed Oklab steps until `good` holds. The
/// schedule ends at `extreme` itself and that is what is returned when no step
/// passes, so a colour is never left short of the best the extreme can do.
fn mix_until(mut c: [u8; 3], extreme: [u8; 3], good: impl Fn([u8; 3]) -> bool) -> [u8; 3] {
    if good(c) {
        return c;
    }
    for step in 1..=MIX_STEPS {
        c = mixed_towards(c, extreme, step as f32 / MIX_STEPS as f32);
        if good(c) {
            return c;
        }
    }
    extreme
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Build a theme from `#rrggbb` pairs, like a parsed `colors.toml`.
    fn theme(colors: &[(&str, &str)], light: bool) -> ThemeColors {
        ThemeColors {
            colors: colors
                .iter()
                .map(|(k, v)| (k.to_string(), hex(v)))
                .collect::<BTreeMap<_, _>>(),
            light,
            name: None,
        }
    }

    fn hex(s: &str) -> [u8; 3] {
        [
            u8::from_str_radix(&s[1..3], 16).unwrap(),
            u8::from_str_radix(&s[3..5], 16).unwrap(),
            u8::from_str_radix(&s[5..7], 16).unwrap(),
        ]
    }

    fn solitude() -> ThemeColors {
        theme(
            &[
                ("background", "#101315"),
                ("dark_background", "#0c0e10"),
                ("darker_background", "#080a0b"),
                ("lighter_background", "#101315"),
                ("foreground", "#cacccc"),
                ("dark_foreground", "#4b4e55"),
                ("muted", "#4b4e55"),
                ("bright_foreground", "#a5aeb4"),
                ("light_foreground", "#cbc2be"),
                ("accent", "#798186"),
                ("selection", "#343d41"),
                ("red", "#565d60"),
                ("yellow", "#d9dbdc"),
                ("green", "#9fa5a9"),
                ("cyan", "#707070"),
                ("blue", "#798186"),
                ("magenta", "#aeaeae"),
                ("bright_red", "#de6145"),
                ("bright_yellow", "#c9c2b4"),
                ("bright_green", "#343d41"),
                ("bright_cyan", "#707070"),
                ("bright_blue", "#5d6367"),
                ("bright_magenta", "#9a9a9a"),
            ],
            false,
        )
    }

    fn latte() -> ThemeColors {
        theme(
            &[
                ("background", "#eff1f5"),
                ("foreground", "#4c4f69"),
                ("accent", "#8839ef"),
                ("muted", "#9ca0b0"),
                ("red", "#d20f39"),
                ("yellow", "#df8e1d"),
                ("green", "#40a02b"),
                ("cyan", "#04a5e5"),
                ("blue", "#1e66f5"),
                ("magenta", "#ea76cb"),
            ],
            true,
        )
    }

    /// The contrast guarantees every palette must hold, dark or light.
    fn assert_legible(p: &Palette) {
        let minimums = [2.0, 3.0, 4.5, 4.5];
        for (step, minimum) in p.ink.iter().zip(minimums) {
            assert!(
                contrast(*step, p.bg[0]) >= minimum,
                "ink {step:?} on {:?} is {}, needs {minimum}",
                p.bg[0],
                contrast(*step, p.bg[0])
            );
        }
        for step in 1..p.bg.len() {
            assert!(
                contrast(p.bg[step], p.bg[step - 1]) >= BG_STEP_RATIO,
                "bg steps {step} and {} are only {} apart",
                step - 1,
                contrast(p.bg[step], p.bg[step - 1])
            );
        }
        assert!(contrast(p.accent, p.bg[0]) >= ACCENT_MINIMUM);
        for s in p.status {
            assert!(contrast(s.normal, p.bg[0]) >= ACCENT_MINIMUM);
            assert!(contrast(s.bright, p.bg[0]) >= ACCENT_MINIMUM);
        }
        assert!(p.accent_ink == BLACK || p.accent_ink == WHITE);
    }

    #[test]
    fn solitude_keeps_good_steps_and_fixes_the_rest() {
        let p = derive(&solitude());
        assert!(!p.light);
        assert_eq!(p.bg[0], hex("#101315"));
        assert_legible(&p);
        // Steps the theme already provides well survive untouched.
        assert_eq!(p.ink[3], hex("#cacccc"));
        assert_eq!(p.ink[2], hex("#a5aeb4"));
        assert_eq!(p.accent, hex("#798186"));
        assert_eq!(p.accent_ink, BLACK);
        // A red that never leaves the background promotes its bright variant.
        assert_eq!(p.status[0].normal, hex("#de6145"));
        // Muted ink is lifted to its 3:1 minimum.
        assert!(contrast(p.ink[1], p.bg[0]) >= 3.0);
    }

    #[test]
    fn light_theme_reads_the_same_way() {
        let p = derive(&latte());
        assert!(p.light);
        assert_eq!(p.bg[0], hex("#eff1f5"));
        assert!(contrast(p.ink[3], p.bg[0]) >= 4.5);
        assert_legible(&p);
    }

    #[test]
    fn bare_theme_fills_every_role() {
        let p = derive(&theme(
            &[
                ("background", "#1a1b26"),
                ("foreground", "#c0caf5"),
                ("accent", "#7aa2f7"),
            ],
            false,
        ));
        assert_legible(&p);
        // Missing status colours fall back to the accent, already legible.
        assert_eq!(p.status[0].normal, p.accent);
        assert_eq!(p.status[5].bright, p.accent);
        // Missing background steps are pushed out of the canvas one by one.
        assert!(contrast(p.bg[3], p.bg[0]) >= BG_STEP_RATIO);
        assert_ne!(p.bg[3], p.bg[0]);
    }

    #[test]
    fn contrast_matches_wcag() {
        let ratio = contrast(BLACK, WHITE);
        assert!(
            (ratio - 21.0).abs() < 1e-3,
            "black on white is {ratio}, expected 21"
        );
        assert_eq!(contrast(hex("#798186"), hex("#798186")), 1.0);
        // The ratio does not depend on order.
        assert_eq!(
            contrast(hex("#101315"), WHITE),
            contrast(WHITE, hex("#101315"))
        );
    }

    #[test]
    fn dimming_scales_every_colour() {
        let p = derive(&solitude());
        let d = p.dimmed(0.2);
        assert_eq!(d.light, p.light);
        let all = |palette: &Palette| -> Vec<[u8; 3]> {
            let mut colours = palette.bg.to_vec();
            colours.extend(palette.ink);
            colours.push(palette.accent);
            colours.push(palette.accent_ink);
            colours.extend(palette.status.iter().flat_map(|s| [s.normal, s.bright]));
            colours
        };
        for (dim, full) in all(&d).into_iter().zip(all(&p)) {
            for (dim, full) in dim.into_iter().zip(full) {
                let fifth = f32::from(full) * 0.2;
                assert!(
                    (f32::from(dim) - fifth).abs() <= 1.0,
                    "channel {full} dimmed to {dim}, expected about {fifth}"
                );
            }
        }
        // White scales to 51 exactly; black stays black.
        assert_eq!(
            WHITE.map(|v| (f32::from(v) * 0.2).round() as u8),
            [51, 51, 51]
        );
        assert_eq!(p.accent_ink, BLACK);
        assert_eq!(d.accent_ink, BLACK);
    }
}
