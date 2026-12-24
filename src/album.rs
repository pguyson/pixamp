//! **Album Art**: loading a cover and turning it into a small pixel image.
//!
//! The cover keeps its own colours (about sixteen, found by median cut) and is
//! dithered with a 4x4 Bayer matrix, so it stays recognisable on a monochrome
//! theme while the interface around it follows the Theme.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail};
use palette::{IntoColor, Oklab, Srgb};

/// A square pixel image in its own colours, ready to blit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Art {
    pub size: u32,
    /// `size * size` RGBA pixels, row by row.
    pub px: Vec<[u8; 4]>,
}

/// The edge length in Fat Pixels that covers are reduced to.
pub const ART_SIZE: u32 = 64;

/// Palette entries found by median cut.
const PALETTE_SIZE: usize = 16;

/// Pixels with less alpha than this take no part in the palette and stay
/// transparent in the output.
const TRANSPARENT: u8 = 8;

/// The Bayer offset is this fraction of the palette's spread.
const DITHER_FRACTION: f32 = 0.05;

/// Blocking HTTPS fetch: total deadline per cover.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Blocking HTTPS fetch: largest cover body accepted.
const FETCH_LIMIT: u64 = 8 * 1024 * 1024;

/// 4x4 Bayer matrix in 0..16, the classical row-swapped order.
const BAYER: [[f32; 4]; 4] = [
    [0.0, 8.0, 2.0, 10.0],
    [12.0, 4.0, 14.0, 6.0],
    [3.0, 11.0, 1.0, 9.0],
    [15.0, 7.0, 13.0, 5.0],
];

/// An eighth note, 9 wide and 12 tall. Each digit is an ink strength of the
/// placeholder ramp, `1` faintest to `4` strongest; spaces stay transparent.
const NOTE: [&str; 12] = [
    "    44   ",
    "    4 44 ",
    "    4  44",
    "    4  4 ",
    "    4 4  ",
    "    4    ",
    "    4    ",
    "    4    ",
    "  234    ",
    " 2344    ",
    "444444   ",
    " 4321    ",
];

/// Turn encoded image bytes (PNG, JPEG or WebP) into [`Art`]: decode, downscale
/// to `size` with a triangle filter, cut to 16 colours by median cut in Oklab,
/// and dither with a 4x4 Bayer matrix. Fails only if the bytes are not an image.
pub fn decode(bytes: &[u8], size: u32) -> anyhow::Result<Art> {
    if size == 0 {
        bail!("art size must be at least one pixel");
    }
    let img = image::load_from_memory(bytes).context("not a decodable image")?;
    let resized = img.resize_exact(size, size, image::imageops::FilterType::Triangle);
    let rgba = resized.to_rgba8();

    let n = size as usize;
    let mut labs = vec![Oklab::new(0.0, 0.0, 0.0); n * n];
    let mut samples = Vec::with_capacity(n * n);
    for (i, px) in rgba.pixels().enumerate() {
        let [r, g, b, a] = px.0;
        if a < TRANSPARENT {
            continue;
        }
        let lab: Oklab = Srgb::new(r, g, b).into_format::<f32>().into_color();
        labs[i] = lab;
        samples.push(lab);
    }

    let palette = median_cut(&samples, PALETTE_SIZE);
    let spread = palette_spread(&palette);

    let mut px = Vec::with_capacity(n * n);
    for (i, decoded) in rgba.pixels().enumerate() {
        let [_, _, _, a] = decoded.0;
        if a < TRANSPARENT {
            px.push([0, 0, 0, 0]);
            continue;
        }
        let (x, y) = (i % n, i / n);
        let offset = (BAYER[y % 4][x % 4] - 7.5) / 16.0 * spread * DITHER_FRACTION;
        let lab = labs[i];
        let ink = nearest(
            &palette,
            Oklab::new(lab.l + offset, lab.a + offset, lab.b + offset),
        );
        px.push([ink[0], ink[1], ink[2], a]);
    }
    Ok(Art { size, px })
}

/// The cover at `url`, which is an MPRIS `mpris:artUrl`: a `file://` path is
/// read from disk, an `http(s)://` URL is fetched (10 s timeout, 8 MiB at most)
/// through [`fetch`]. Fetched bytes are cached under `~/.cache/pixamp/art/` by
/// [`cache_path`]; a cached copy is used when the network fails.
pub fn load(url: &str, size: u32) -> anyhow::Result<Art> {
    if let Some(path) = file_url_path(url) {
        return read_file(&path, size).with_context(|| format!("no readable cover at {url}"));
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        bail!("unsupported cover URL {url}");
    }

    let cache = cache_path(url);
    let bytes = match fetch(url) {
        Ok(bytes) => {
            if let Some(dir) = cache.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&cache, &bytes);
            bytes
        }
        Err(err) => match std::fs::read(&cache).ok().filter(|bytes| !bytes.is_empty()) {
            Some(bytes) => bytes,
            None => return Err(err).context("cover fetch failed and there is no cached copy"),
        },
    };
    decode(&bytes, size).with_context(|| format!("cover at {url} is not a decodable image"))
}

/// Fetch `url` with a blocking HTTPS client: 10 s timeout, 8 MiB at most.
pub fn fetch(url: &str) -> anyhow::Result<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(FETCH_TIMEOUT))
        .build()
        .new_agent();
    let mut response = agent.get(url).call().context("cover request failed")?;
    response
        .body_mut()
        .with_config()
        .limit(FETCH_LIMIT)
        .read_to_vec()
        .context("cover response could not be read")
}

/// `$XDG_CACHE_HOME/pixamp/art/<hash>.img` for `url`, created on demand.
pub fn cache_path(url: &str) -> PathBuf {
    let cache_home = match std::env::var_os("XDG_CACHE_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => std::env::home_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join(".cache"),
    };
    cache_path_in(&cache_home.join("pixamp").join("art"), url)
}

/// The cache file for `url` inside `cache_dir`: the hex of a `DefaultHasher`
/// over the URL with the `.img` suffix. Stable across runs.
pub fn cache_path_in(cache_dir: &Path, url: &str) -> PathBuf {
    let mut hasher = std::hash::DefaultHasher::new();
    url.hash(&mut hasher);
    cache_dir.join(format!("{:016x}.img", hasher.finish()))
}

/// The built-in cover shown when the Player gives none: a pixel note sprite in
/// the four ink strengths of `mono` (faintest to strongest).
pub fn placeholder(size: u32, mono: [[u8; 3]; 4]) -> Art {
    let n = size as usize;
    let mut art = Art {
        size,
        px: vec![[0, 0, 0, 0]; n * n],
    };
    if size == 0 {
        return art;
    }

    let scale = ((n * 9 / 10) / NOTE.len()).max(1);
    let width = NOTE[0].len() * scale;
    let height = NOTE.len() * scale;
    let ox = ((n as isize - width as isize) / 2).max(0) as usize;
    let oy = ((n as isize - height as isize) / 2).max(0) as usize;
    for (sy, row) in NOTE.iter().enumerate() {
        for (sx, ch) in row.chars().enumerate() {
            let Some(level) = ch.to_digit(10).map(|d| d as usize) else {
                continue;
            };
            if !(1..=4).contains(&level) {
                continue;
            }
            let ink = mono[level - 1];
            for dy in 0..scale {
                for dx in 0..scale {
                    let (x, y) = (ox + sx * scale + dx, oy + sy * scale + dy);
                    if x < n && y < n {
                        art.px[y * n + x] = [ink[0], ink[1], ink[2], 255];
                    }
                }
            }
        }
    }
    art
}

/// Read `path`, which may be any image file. Returns `None` when it is empty,
/// unreadable or not an image; Chrome writes its cover file asynchronously, so a
/// half-written file is normal and must not be an error.
pub fn read_file(path: &Path, size: u32) -> Option<Art> {
    let bytes = std::fs::read(path).ok()?;
    decode(&bytes, size).ok()
}

/// The path behind a `file://` MPRIS art URL, percent-decoded. `file:///p` and
/// `file://localhost/p` are both accepted.
fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    Some(PathBuf::from(percent_decode(rest)))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Median cut: repeatedly split the bucket with the widest per-axis range at its
/// median along that axis, then average each bucket. The palette entry is the
/// mean Oklab colour, back through sRGB so it is displayable.
fn median_cut(samples: &[Oklab], want: usize) -> Vec<(Oklab, [u8; 3])> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut buckets: Vec<Vec<Oklab>> = vec![samples.to_vec()];
    while buckets.len() < want {
        let mut split = None; // (bucket index, axis, range)
        for (i, bucket) in buckets.iter().enumerate() {
            if bucket.len() < 2 {
                continue;
            }
            for axis in 0..3 {
                let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
                for c in bucket {
                    let v = axis_value(*c, axis);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
                let range = hi - lo;
                if split.is_none_or(|(_, _, best)| range > best) {
                    split = Some((i, axis, range));
                }
            }
        }
        let Some((i, axis, _)) = split else { break };
        let mut bucket = buckets.swap_remove(i);
        bucket.sort_by(|a, b| axis_value(*a, axis).total_cmp(&axis_value(*b, axis)));
        let hi = bucket.split_off(bucket.len() / 2);
        buckets.push(bucket);
        buckets.push(hi);
    }
    buckets.iter().map(|b| mean_entry(b)).collect()
}

fn axis_value(c: Oklab, axis: usize) -> f32 {
    match axis {
        0 => c.l,
        1 => c.a,
        _ => c.b,
    }
}

fn mean_entry(bucket: &[Oklab]) -> (Oklab, [u8; 3]) {
    let n = bucket.len() as f32;
    let (mut l, mut a, mut b) = (0.0, 0.0, 0.0);
    for c in bucket {
        l += c.l;
        a += c.a;
        b += c.b;
    }
    let mean = Oklab::new(l / n, a / n, b / n);
    let rgb: Srgb = mean.into_color();
    let rgb = rgb.into_format::<u8>();
    (mean, [rgb.red, rgb.green, rgb.blue])
}

/// Largest distance between any two palette entries, the spread the dither
/// offset is scaled by.
fn palette_spread(palette: &[(Oklab, [u8; 3])]) -> f32 {
    let mut spread = 0.0_f32;
    for (i, (a, _)) in palette.iter().enumerate() {
        for (b, _) in &palette[i + 1..] {
            spread = spread.max(dist_sq(*a, *b));
        }
    }
    spread.sqrt()
}

fn dist_sq(a: Oklab, b: Oklab) -> f32 {
    let dl = a.l - b.l;
    let da = a.a - b.a;
    let db = a.b - b.b;
    dl * dl + da * da + db * db
}

fn nearest(palette: &[(Oklab, [u8; 3])], c: Oklab) -> [u8; 3] {
    let mut best = palette[0].1;
    let mut best_d = f32::INFINITY;
    for (lab, rgb) in palette {
        let d = dist_sq(*lab, c);
        if d < best_d {
            best_d = d;
            best = *rgb;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::io::Cursor;

    /// A red-to-blue horizontal gradient with no alpha channel.
    fn gradient_png() -> Vec<u8> {
        let mut img = image::RgbImage::new(256, 256);
        for (x, _, px) in img.enumerate_pixels_mut() {
            let t = x as f32 / 255.0;
            *px = image::Rgb([(255.0 * (1.0 - t)) as u8, 0, (255.0 * t) as u8]);
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn decode_gradient_to_sixty_four() {
        let png = gradient_png();
        let art = decode(&png, 64).unwrap();
        assert_eq!(art.size, 64);
        assert_eq!(art.px.len(), 64 * 64);

        let mut seen = HashSet::new();
        for p in &art.px {
            if p[3] == 255 {
                seen.insert([p[0], p[1], p[2]]);
            }
        }
        assert!(!seen.is_empty());
        assert!(seen.len() > 1, "a gradient must survive as several colours");
        assert!(seen.len() <= 16);
    }

    #[test]
    fn decode_is_deterministic() {
        let png = gradient_png();
        assert_eq!(decode(&png, 64).unwrap(), decode(&png, 64).unwrap());
    }

    #[test]
    fn garbage_bytes_fail() {
        assert!(decode(b"surely not an image", 64).is_err());
        assert!(decode(&[], 64).is_err());
    }

    #[test]
    fn placeholder_uses_only_the_four_inks() {
        let mono = [[10, 20, 30], [40, 50, 60], [70, 80, 90], [100, 110, 120]];
        let art = placeholder(64, mono);
        assert_eq!(art.size, 64);
        assert_eq!(art.px.len(), 64 * 64);

        let mut allowed = HashSet::new();
        allowed.insert([0, 0, 0, 0]);
        for ink in mono {
            allowed.insert([ink[0], ink[1], ink[2], 255]);
        }
        let (mut inked, mut clear) = (0, 0);
        for p in &art.px {
            assert!(allowed.contains(p), "unexpected pixel {p:?}");
            if p[3] == 255 {
                inked += 1;
            } else {
                clear += 1;
            }
        }
        assert!(inked > 0, "the note sprite must be drawn");
        assert!(clear > 0, "the sprite must not fill the square");
    }

    #[test]
    fn cache_paths_are_stable_per_url() {
        let dir = Path::new("/tmp/pixamp-art-test");
        let a = "https://example.com/a.jpg";
        assert_eq!(cache_path_in(dir, a), cache_path_in(dir, a));
        assert_ne!(
            cache_path_in(dir, a),
            cache_path_in(dir, "https://example.com/b.jpg")
        );
        assert_eq!(
            cache_path_in(dir, a).extension(),
            Some(std::ffi::OsStr::new("img"))
        );
    }

    #[test]
    fn read_file_tolerates_missing_and_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_file(&dir.path().join("missing.png"), 64).is_none());

        let empty = dir.path().join("empty.png");
        std::fs::write(&empty, []).unwrap();
        assert!(read_file(&empty, 64).is_none());
    }
}
