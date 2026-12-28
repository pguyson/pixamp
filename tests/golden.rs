//! Golden images: the Canvas for both layouts, the fixture Player states, and
//! the Sign In and Setup Screens.
//!
//! Regenerate with `PIXAMP_UPDATE_GOLDEN=1 cargo test --test golden` after an
//! intentional visual change; the comparison allows half a percent of pixels
//! to differ so hinting drift does not fail the suite.

use pixamp::look::{self, Fixture};
use pixamp::theme;

const CASES: &[(&str, (u32, u32), Fixture)] = &[
    ("wide-playing", (2560, 720), Fixture::Playing),
    ("wide-cassette", (2560, 720), Fixture::Cassette),
    ("wide-laserdisc", (2560, 720), Fixture::LaserDisc),
    ("wide-cd", (2560, 720), Fixture::Cd),
    ("wide-idle", (2560, 720), Fixture::Idle),
    ("wide-light", (2560, 720), Fixture::Light),
    ("wide-sign-in", (2560, 720), Fixture::SignIn),
    ("wide-setup-app", (2560, 720), Fixture::SetupApp),
    ("wide-setup-client-id", (2560, 720), Fixture::SetupClientId),
    (
        "wide-setup-soloist-key",
        (2560, 720),
        Fixture::SetupSoloistKey,
    ),
    ("narrow-setup-app", (1402, 1708), Fixture::SetupApp),
    (
        "narrow-setup-client-id",
        (1402, 1708),
        Fixture::SetupClientId,
    ),
    ("standard-playing", (3840, 2160), Fixture::Playing),
    ("narrow-playing", (1402, 1708), Fixture::Playing),
    ("narrow-notice", (1402, 1708), Fixture::Notice),
];

#[test]
fn canvases_match_golden_images() {
    let theme = theme::fallback();
    for (name, size, fixture) in CASES {
        let now = std::time::Instant::now();
        let img = look::render(*size, &theme, "en", *fixture, now).unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(format!("{name}.png"));
        if std::env::var("PIXAMP_UPDATE_GOLDEN").is_ok() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            img.save(&path).unwrap();
            continue;
        }
        let golden = image::open(&path).unwrap_or_else(|e| {
            panic!(
                "missing golden {name} ({e}): run PIXAMP_UPDATE_GOLDEN=1 cargo test --test golden"
            )
        });
        let golden = golden.to_rgba8();
        assert_eq!(
            golden.dimensions(),
            img.dimensions(),
            "{name}: size changed"
        );
        let diff = golden
            .pixels()
            .zip(img.pixels())
            .filter(|(a, b)| a.0 != b.0)
            .count();
        let total = (img.width() * img.height()) as usize;
        assert!(
            diff * 200 <= total,
            "{name}: {diff} of {total} pixels differ"
        );
    }
}
