//! Rendering the Canvas without a compositor: the `omarchy agent look app`
//! harness (`omarchy agent look app -- pixamp`) and the golden-image tests.
//!
//! The harness sets `OMARCHY_LOOK_SCREENSHOT` to a file path and, optionally,
//! `OMARCHY_LOOK_SIZE` (`WxH`, physical pixels) and `OMARCHY_LOOK_DELAY_MS`. It
//! redirects `HOME` so `--theme` and `--language` take effect through the normal
//! config paths. Pixamp draws a fixture Player and writes the PNG; it has no
//! keyboard shortcuts, so `OMARCHY_LOOK_KEYS` is accepted and ignored.

use std::time::{Duration, Instant};

use crate::album::{self, Art};
use crate::audio::{BANDS, Spectrum};
use crate::canvas::Canvas;
use crate::clock;
use crate::draw;
use crate::layout::Layout;
use crate::model::{MediaFormat, Model, Screen, SetupStep};
use crate::mpris::{Caps, Snapshot, Status as Playback, Track};
use crate::palette;
use crate::status::Status;
use crate::text::Text;
use crate::theme::{self, ThemeColors};

/// The Player states the Canvas is drawn in by the harness and the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixture {
    Playing,
    Cassette,
    LaserDisc,
    Cd,
    Paused,
    Idle,
    Notice,
    Light,
    /// The Sign In Screen with nothing awaited yet.
    SignIn,
    /// The three Setup Screens with their fields filled.
    SetupApp,
    SetupClientId,
    SetupSoloistKey,
}

/// Whether this process was started by the look harness.
pub fn requested() -> bool {
    std::env::var_os("OMARCHY_LOOK_SCREENSHOT").is_some()
}

/// Draw the fixture and write the PNG the harness asked for.
pub fn run() -> anyhow::Result<i32> {
    let out =
        std::path::PathBuf::from(std::env::var_os("OMARCHY_LOOK_SCREENSHOT").unwrap_or_default());
    let size = std::env::var("OMARCHY_LOOK_SIZE")
        .ok()
        .and_then(|s| parse_size(&s))
        .unwrap_or((2560, 720));
    let delay: u64 = std::env::var("OMARCHY_LOOK_DELAY_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1500);
    let theme = theme::load_current();
    let image = render(
        size,
        &theme,
        crate::i18n::language(),
        Fixture::Playing,
        Instant::now(),
    )?;
    std::thread::sleep(Duration::from_millis(delay));
    image.save(&out)?;
    println!("{}", out.display());
    Ok(0)
}

fn parse_size(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// The light theme of the fixtures (catppuccin-latte's colours).
pub fn light_theme() -> ThemeColors {
    theme::parse_colors(
        "mode = \"light\"\nbackground = \"#eff1f5\"\nforeground = \"#4c4f69\"\naccent = \"#8839ef\"\nmuted = \"#9ca0b0\"\nred = \"#d20f39\"\nyellow = \"#df8e1d\"\ngreen = \"#40a02b\"\ncyan = \"#04a5e5\"\nblue = \"#1e66f5\"\nmagenta = \"#ea76cb\"\n",
        false,
    )
}

/// Draw one fixture on a monitor of `size` physical pixels, assuming the Xeneon
/// Edge's pixel pitch, and scale it to physical pixels with nearest neighbours.
pub fn render(
    size: (u32, u32),
    theme: &ThemeColors,
    lang: &str,
    fixture: Fixture,
    now: Instant,
) -> anyhow::Result<image::RgbaImage> {
    let theme = if fixture == Fixture::Light {
        &light_theme()
    } else {
        theme
    };
    let palette = palette::derive(theme);
    let (w, h) = size;
    let mm_w = (w as f32 * 0.2335).round() as u32;
    let scale = crate::layout::choose_scale(w, mm_w);
    let layout = Layout::build(w, h, scale);
    let model = fixture_model(fixture, palette, lang, now);
    let mut text = Text::new()?;
    text.wait_for_fonts(Duration::from_secs(20));
    let mut canvas = Canvas::new(layout.grid_w, layout.grid_h);
    draw::draw(&model, &layout, &mut text, &mut canvas, now);
    Ok(upscale(&canvas, scale, w, h))
}

/// A deterministic Player for the fixtures: a Thai rock song, 1:23 into 4:05.
pub fn fixture_model(
    fixture: Fixture,
    palette: palette::Palette,
    lang: &str,
    now: Instant,
) -> Model {
    let mut m = Model::new(palette, 3.0 * crate::model::LEVEL_SECONDS + 400.0, now);
    m.dim_after = Duration::from_secs(5 * 60);
    m.account_signed_in = true;
    m.playback_enabled = true;
    // The Spotify App and Client ID steps and the Sign In Screen are drawn
    // while signed out; the Soloist API Key step follows a sign-in.
    let setup = matches!(
        fixture,
        Fixture::SetupApp | Fixture::SetupClientId | Fixture::SetupSoloistKey | Fixture::SignIn
    );
    m.media = match fixture {
        Fixture::Cassette => MediaFormat::Cassette,
        Fixture::LaserDisc => MediaFormat::LaserDisc,
        Fixture::Cd => MediaFormat::Cd,
        _ => MediaFormat::Vinyl,
    };
    m.screen = match fixture {
        Fixture::Idle => Screen::Idle,
        Fixture::SetupApp => Screen::Setup(SetupStep::SpotifyApp),
        Fixture::SetupClientId => Screen::Setup(SetupStep::ClientId),
        Fixture::SetupSoloistKey => Screen::Setup(SetupStep::SoloistKey),
        Fixture::SignIn => Screen::SignIn,
        _ => Screen::Playback,
    };
    if matches!(
        fixture,
        Fixture::SetupApp | Fixture::SetupClientId | Fixture::SignIn
    ) {
        m.account_signed_in = false;
        m.playback_enabled = false;
    }
    match fixture {
        Fixture::SetupClientId => m.setup_client_id = "0f1e2d3c4b5a69788796a5b4c3d2e1f0".into(),
        Fixture::SetupSoloistKey => m.setup_soloist_key = "soloist-api-key-0123456789abcdef".into(),
        _ => {}
    }
    let evening = chrono::DateTime::parse_from_rfc3339("2026-12-24T14:05:00+07:00").unwrap();
    m.clock = vec![clock::format(evening, lang)];
    m.zones = vec!["Los Angeles 23:05".to_string()];
    m.status = Some(Status {
        battery_pct: Some(84),
        charging: Some(true),
        cpu_pct: 12.3,
        mem_pct: 47.0,
        temp_c: Some(45.0),
    });
    if !setup && fixture != Fixture::Idle {
        m.apply_event(
            &crate::mpris::Event::Player(Snapshot {
                name: "org.mpris.MediaPlayer2.chromium.instance40893".into(),
                identity: "Chrome".into(),
                track: Track {
                    title: Some("ฟ้าจางจำ (Morning's fading)".into()),
                    artists: vec!["โมเดิร์นด็อก".into(), "Modern Dog".into()],
                    album: Some("ตาสว่าง".into()),
                    length_us: Some(245_000_000),
                    art_url: Some("file:///fixture/cover.png".into()),
                    ratings: Vec::new(),
                },
                status: if fixture == Fixture::Paused {
                    Playback::Paused
                } else {
                    Playback::Playing
                },
                rate: 1.0,
                caps: Caps {
                    can_go_next: true,
                    can_previous: true,
                    can_play: true,
                    can_pause: true,
                    can_seek: true,
                    can_add_to_queue: true,
                    can_shuffle: true,
                    can_repeat: true,
                },
                shuffle: if matches!(
                    fixture,
                    Fixture::Playing | Fixture::Cassette | Fixture::LaserDisc | Fixture::Cd
                ) {
                    Some(true)
                } else {
                    None
                },
                loop_status: if matches!(
                    fixture,
                    Fixture::Playing | Fixture::Cassette | Fixture::LaserDisc | Fixture::Cd
                ) {
                    Some("Track".into())
                } else {
                    None
                },
                position_us: 83_000_000,
                position_at: now,
            }),
            now,
        );
        m.art_for = Some("file:///fixture/cover.png".into());
        m.art = Some(fixture_art());
    }
    if fixture == Fixture::Notice {
        m.notice = Some(("Player: Chrome did not answer the command".into(), now));
    }
    // Two seconds of a steady synthetic spectrum so bars and peaks settle, and
    // the Record turns to a fixed angle.
    m.spectrum = Spectrum {
        level: synthetic_bands(),
        silent: false,
    };
    for _ in 0..120 {
        m.tick(now, 1.0 / 60.0);
    }
    if fixture == Fixture::Idle || fixture == Fixture::Paused {
        m.spectrum = Spectrum {
            level: [0.0; BANDS],
            silent: true,
        };
        for _ in 0..240 {
            m.tick(now, 1.0 / 60.0);
        }
    }
    m
}

fn synthetic_bands() -> [f32; BANDS] {
    let mut level = [0.0; BANDS];
    for (i, v) in level.iter_mut().enumerate() {
        *v = (0.25
            + 0.55 * ((i as f32 * 0.37).sin().abs())
            + 0.2 * ((i as f32 * 0.11 + 1.0).cos().abs()))
        .min(1.0);
    }
    level
}

/// A deterministic cover: a sunset disc over a gradient.
fn fixture_art() -> Art {
    let img = image::RgbImage::from_fn(128, 128, |x, y| {
        let (fx, fy) = (x as f32 / 127.0, y as f32 / 127.0);
        let sun = (fx - 0.5).hypot(fy - 0.62) < 0.22;
        if sun {
            image::Rgb([250, 200, 70])
        } else {
            image::Rgb([
                (240.0 * (1.0 - fy)) as u8,
                (90.0 + 80.0 * fx) as u8,
                (120.0 + 100.0 * fy) as u8,
            ])
        }
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("encode fixture cover");
    album::decode(bytes.get_ref(), album::ART_SIZE).expect("fixture cover decodes")
}

/// Grow a Canvas by a whole factor into a physical-pixel image, cropped to
/// `w` by `h`.
fn upscale(canvas: &Canvas, scale: i32, w: u32, h: u32) -> image::RgbaImage {
    let mut img = image::RgbaImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let c = canvas.get((x / scale as u32) as i32, (y / scale as u32) as i32);
        *px = image::Rgba(c);
    }
    img
}
