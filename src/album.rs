//! **Album Art**: loading Spotify cover art and reducing it to the Pixel Canvas
//! grid in its original colours, without palette reduction or Bayer dithering.
//!
//! Covers stay square and uncropped; only vinyl grooves/body spin around a
//! static label. The cover cache is bounded to a 30-day TTL and 100 MiB and is
//! cleared on logout.

#[cfg(test)]
use std::fs::FileTimes;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, bail};

/// A square pixel image in its own colours, ready to blit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Art {
    pub size: u32,
    /// `size * size` RGBA pixels, row by row.
    pub px: Vec<[u8; 4]>,
}

/// The edge length in Fat Pixels that covers are reduced to.
pub const ART_SIZE: u32 = 64;

/// Album Art cache freshness window.
pub const ART_CACHE_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Album Art cache total-size cap (100 MiB).
pub const ART_CACHE_LIMIT: u64 = 100 * 1024 * 1024;

/// Blocking HTTPS fetch: total deadline per cover.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Blocking HTTPS fetch: largest cover body accepted.
const FETCH_LIMIT: u64 = 8 * 1024 * 1024;
/// Bounded decode: largest accepted cover dimension.
const DECODE_MAX_DIMENSION: u32 = 4096;
/// Bounded decode: largest decoder allocation budget.
const DECODE_MAX_ALLOC: u64 = 64 * 1024 * 1024;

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

/// Turn encoded image bytes (PNG, JPEG or WebP) into [`Art`]: decode with
/// bounded dimensions/allocation and downsample only onto the `size` Pixel
/// Canvas grid, preserving original RGBA colours and alpha. No palette cut or
/// dithering is applied. Fails only if the bytes are not a decodable image.
pub fn decode(bytes: &[u8], size: u32) -> anyhow::Result<Art> {
    if size == 0 {
        bail!("art size must be at least one pixel");
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("not a decodable image")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(DECODE_MAX_DIMENSION);
    limits.max_image_height = Some(DECODE_MAX_DIMENSION);
    limits.max_alloc = Some(DECODE_MAX_ALLOC);
    reader.limits(limits);
    let img = reader.decode().context("not a decodable image")?;
    let rgba = img
        .resize_exact(size, size, image::imageops::FilterType::Nearest)
        .to_rgba8();
    let px: Vec<[u8; 4]> = rgba.pixels().map(|pixel| pixel.0).collect();
    Ok(Art { size, px })
}

/// The cover at `url`: a `file://` path is read from disk, an `http(s)://` URL
/// is fetched (10 s timeout, 8 MiB at most) through [`fetch`]. Fetched bytes are
/// cached under `~/.cache/pixamp/art/` by [`cache_path`]; a fresh cached copy is
/// used when the network fails. The cache is pruned to 30 days and 100 MiB.
pub fn load(url: &str, size: u32) -> anyhow::Result<Art> {
    if let Some(path) = file_url_path(url) {
        return read_file(&path, size).with_context(|| format!("no readable cover at {url}"));
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        bail!("unsupported cover URL {url}");
    }

    let dir = cache_dir();
    let cache = cache_path_in(&dir, url);
    let bytes = match fetch(url) {
        Ok(bytes) => {
            if let Some(parent) = cache.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            write_cache(&cache, &bytes);
            prune_cache_in(&dir, SystemTime::now(), ART_CACHE_TTL, ART_CACHE_LIMIT);
            bytes
        }
        Err(err) => {
            prune_cache_in(&dir, SystemTime::now(), ART_CACHE_TTL, ART_CACHE_LIMIT);
            match cache_bytes_if_fresh(&cache, SystemTime::now()) {
                Some(bytes) => bytes,
                None => {
                    return Err(err)
                        .context("cover fetch failed and there is no fresh cached copy");
                }
            }
        }
    };
    decode(&bytes, size).with_context(|| format!("cover at {url} is not a decodable image"))
}

fn write_cache(cache: &Path, bytes: &[u8]) {
    use std::io::Write;
    let tmp = cache.with_extension("tmp");
    let write_result = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.flush()
        });
    if write_result.is_ok() {
        if std::fs::rename(&tmp, cache).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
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

/// Pixamp's Album Art cache directory: `$XDG_CACHE_HOME/pixamp/art`.
pub fn cache_dir() -> PathBuf {
    let cache_home = match std::env::var_os("XDG_CACHE_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => std::env::home_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join(".cache"),
    };
    cache_home.join("pixamp").join("art")
}

/// `$XDG_CACHE_HOME/pixamp/art/<hash>.img` for `url`, created on demand.
pub fn cache_path(url: &str) -> PathBuf {
    cache_path_in(&cache_dir(), url)
}

/// The cache file for `url` inside `cache_dir`: the hex of a `DefaultHasher`
/// over the URL with the `.img` suffix. Stable across runs.
pub fn cache_path_in(cache_dir: &Path, url: &str) -> PathBuf {
    let mut hasher = std::hash::DefaultHasher::new();
    url.hash(&mut hasher);
    cache_dir.join(format!("{:016x}.img", hasher.finish()))
}

fn cache_bytes_if_fresh(cache: &Path, now: SystemTime) -> Option<Vec<u8>> {
    let modified = std::fs::metadata(cache).ok()?.modified().ok()?;
    if now.duration_since(modified).unwrap_or(Duration::ZERO) > ART_CACHE_TTL {
        return None;
    }
    std::fs::read(cache).ok().filter(|bytes| !bytes.is_empty())
}

/// Delete cache files older than `ttl`, then the oldest files until the total
/// remaining regular-file bytes are within `limit`. Returns the number deleted.
pub fn prune_cache_in(cache_dir: &Path, now: SystemTime, ttl: Duration, limit: u64) -> usize {
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return 0;
    };
    let threshold = now.checked_sub(ttl).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut files: Vec<(PathBuf, SystemTime, u64)> = Vec::new();
    let mut deleted = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let len = meta.len();
        if modified < threshold {
            if std::fs::remove_file(&path).is_ok() {
                deleted += 1;
            }
            continue;
        }
        files.push((path, modified, len));
    }
    let mut total: u64 = files.iter().map(|(_, _, len)| *len).sum();
    if total > limit {
        files.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        for (path, _, len) in files {
            if total <= limit {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                deleted += 1;
                total = total.saturating_sub(len);
            }
        }
    }
    deleted
}

/// Clear Pixamp's Album Art cache on logout.
pub fn clear_cache() -> Result<(), String> {
    clear_cache_in(&cache_dir())
}

/// Clear a specific Album Art cache directory.
pub fn clear_cache_in(cache_dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(cache_dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "removing Album Art cache {}: {error}",
            cache_dir.display()
        )),
    }
}

/// The built-in cover shown when Spotify gives none: a pixel note sprite in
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

/// Test helper: set a file's modification timestamp without an external crate.
#[cfg(test)]
fn set_modified(path: &Path, time: SystemTime) -> std::io::Result<()> {
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.set_times(FileTimes::new().set_modified(time))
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
    fn decode_gradient_keeps_original_colours_not_a_sixteen_colour_palette() {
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
        assert!(seen.len() > 16, "original gradient colours must survive");
        assert!(seen.len() <= 64 * 64);
    }

    #[test]
    fn decode_preserves_rgba_alpha_and_colours_exactly() {
        let mut img = image::RgbaImage::new(4, 4);
        for (x, y, px) in img.enumerate_pixels_mut() {
            let alpha = match (x + y) % 3 {
                0 => 0,
                1 => 128,
                _ => 255,
            };
            *px = image::Rgba([(x * 60) as u8, (y * 70) as u8, 90, alpha]);
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img.clone())
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let art = decode(&png, 4).unwrap();
        let original: Vec<[u8; 4]> = img.pixels().map(|pixel| pixel.0).collect();
        assert_eq!(art.px, original);
        assert!(art.px.iter().any(|pixel| pixel[3] == 0));
        assert!(art.px.iter().any(|pixel| pixel[3] == 128));
        assert!(art.px.iter().any(|pixel| pixel[3] == 255));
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
        assert!(decode(b"surely not an image", 0).is_err());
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

    #[test]
    fn prune_cache_deletes_stale_and_oldest_over_limit() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path();
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(40 * 24 * 60 * 60);
        let stale = cache_dir.join("stale.img");
        std::fs::write(&stale, vec![1u8; 5]).unwrap();
        set_modified(&stale, base - Duration::from_secs(31 * 24 * 60 * 60)).unwrap();
        let oldest_fresh = cache_dir.join("old.img");
        std::fs::write(&oldest_fresh, vec![2u8; 10]).unwrap();
        set_modified(&oldest_fresh, base - Duration::from_secs(10 * 24 * 60 * 60)).unwrap();
        let newest = cache_dir.join("new.img");
        std::fs::write(&newest, vec![3u8; 10]).unwrap();
        set_modified(&newest, base - Duration::from_secs(24 * 60 * 60)).unwrap();
        let deleted = prune_cache_in(cache_dir, base, ART_CACHE_TTL, 15);
        assert_eq!(deleted, 2);
        assert!(!stale.exists(), "31-day stale file deleted");
        assert!(
            !oldest_fresh.exists(),
            "oldest fresh file deleted over 15-byte cap"
        );
        assert!(newest.exists(), "newest file retained within cap");
        assert_eq!(std::fs::metadata(&newest).unwrap().len(), 10);
    }

    #[test]
    fn clear_cache_in_removes_art_directory() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().join("art");
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(cache_dir.join("a.img"), b"x").unwrap();
        clear_cache_in(&cache_dir).unwrap();
        assert!(!cache_dir.exists());
        clear_cache_in(&cache_dir).unwrap();
    }
}
