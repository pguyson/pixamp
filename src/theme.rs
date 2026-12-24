//! The Omarchy **Theme**: reading its colours and noticing when they change.
//!
//! Omarchy keeps the current theme in `~/.local/state/omarchy/current/`. On every
//! switch `omarchy-theme-set` does `rm -rf` on `theme/` and `mv` on the staged copy,
//! so only the parent directory survives; a watcher must live there and re-arm.
//!
//! Omarchy's own apps parse `colors.toml` leniently: values are quoted, bare, or
//! followed by a comment, and older or hand-made themes name some colours
//! differently. This module resolves colours the same way, so Pixamp and the rest
//! of the desktop agree on every theme.

use std::collections::BTreeMap;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};

/// The colours of the current Theme, resolved the way Omarchy resolves them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeColors {
    /// sRGB colours by canonical key, aliases already applied (`bg` becomes `background`).
    pub colors: BTreeMap<String, [u8; 3]>,
    /// Whether the Theme is light.
    pub light: bool,
    /// The Theme's name from `theme.name`, when known.
    pub name: Option<String>,
}

/// Every canonical key, in the order Omarchy's resolver considers them, with the
/// aliases each answers to. The first alias present in the file wins.
const ALIASES: &[(&str, &[&str])] = &[
    ("accent", &["accent"]),
    ("background", &["background", "bg", "color0"]),
    ("foreground", &["foreground", "fg", "color7"]),
    ("red", &["red", "color1"]),
    ("green", &["green", "color2"]),
    ("yellow", &["yellow", "color3"]),
    ("orange", &["orange", "yellow"]),
    ("blue", &["blue", "color4"]),
    ("magenta", &["magenta", "color5", "purple"]),
    ("cyan", &["cyan", "color6"]),
    ("muted", &["muted", "color8", "dark_foreground"]),
    (
        "selection",
        &["selection_background", "color8", "background"],
    ),
];

/// Parse the text of a `colors.toml`.
///
/// A line counts when it is `key = value`, where value is `#rrggbb` (quoted or
/// bare) optionally followed by a comment, or `light` / `dark` for a mode. Keys
/// take Omarchy's aliases: `background` also answers to `bg` and `color0`,
/// `foreground` to `fg` and `color7`, `red` to `color1`, `green` to `color2`,
/// `yellow` to `color3`, `blue` to `color4`, `magenta` to `color5` and `purple`,
/// `cyan` to `color6`, `muted` to `color8` and `dark_foreground`, `selection` to
/// `selection_background`, `color8` and `background`, `orange` to `yellow`; a key
/// takes the first of its names the theme has. Anything else on a line is ignored.
///
/// The Theme is light when a `mode` or `theme_type` key says so, else when
/// `light_mode_file` is set (a `light.mode` file beside `colors.toml`), else when
/// the background's red, green and blue sum to more than 382.
pub fn parse_colors(text: &str, light_mode_file: bool) -> ThemeColors {
    // Every `[a-z0-9_]+` key the file mentions, first occurrence only.
    let mut entries: BTreeMap<&str, &str> = BTreeMap::new();
    let mut mode: Option<bool> = None;

    for line in text.lines() {
        let Some((key, value)) = parse_line(line) else {
            continue;
        };
        if key == "mode" || key == "theme_type" {
            if mode.is_none() {
                mode = Some(value == "light");
            }
        } else {
            entries.entry(key).or_insert(value);
        }
    }

    let mut colors = BTreeMap::new();
    for (canonical, names) in ALIASES {
        for name in *names {
            if let Some(value) = entries.get(*name) {
                if let Some(rgb) = hex_rgb(value) {
                    colors.insert((*canonical).to_string(), rgb);
                }
                break;
            }
        }
    }

    let light = match mode {
        Some(light) => light,
        None if light_mode_file => true,
        None => match colors.get("background") {
            Some([r, g, b]) => u32::from(*r) + u32::from(*g) + u32::from(*b) > 382,
            None => false,
        },
    };

    ThemeColors {
        colors,
        light,
        name: None,
    }
}

/// One syntactically valid `key = value` line: the key and the raw value token.
fn parse_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let (key, rest) = line.split_once('=')?;
    let key = key.trim_end();
    if key.is_empty()
        || !key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    let rest = rest.trim_start();
    let value = if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let quoted = &rest[1..];
        let end = quoted.find(q)?;
        let after = quoted[end + 1..].trim_start();
        // Only a trailing comment may follow the closing quote.
        if !after.is_empty() && !after.starts_with('#') {
            return None;
        }
        &quoted[..end]
    } else {
        // Bare value: one token, then nothing but a comment.
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let after = rest[end..].trim_start();
        if !after.is_empty() && !after.starts_with('#') {
            return None;
        }
        &rest[..end]
    };
    // A line counts only when the value is a colour or a mode word; anything
    // else is ignored, exactly like Omarchy's own resolver.
    if hex_rgb(value).is_none() && value != "light" && value != "dark" {
        return None;
    }
    Some((key, value))
}

/// `#rrggbb` as an RGB triple.
fn hex_rgb(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..], 16).ok()?,
    ])
}

/// Omarchy's fallback palette, used without Omarchy: a dark surface and Omarchy's
/// fallback yellow.
pub fn fallback() -> ThemeColors {
    let mut colors = BTreeMap::new();
    for (key, hex) in [
        ("accent", "#FFD60A"),
        ("background", "#0e0e10"),
        ("foreground", "#e6e6e9"),
        ("selection", "#3a3a40"),
        ("muted", "#5c5c66"),
        ("red", "#f7768e"),
        ("green", "#9ece6a"),
        ("yellow", "#e0af68"),
        ("orange", "#ff9e64"),
        ("blue", "#7aa2f7"),
        ("magenta", "#bb9af7"),
        ("cyan", "#7dcfff"),
    ] {
        colors.insert(key.to_string(), hex_rgb(hex).unwrap());
    }
    ThemeColors {
        colors,
        light: false,
        name: None,
    }
}

/// Load the Theme from `current_dir` (`theme/colors.toml`, `theme/light.mode`,
/// `theme.name`).
///
/// Never fails: a missing, unreadable or colourless theme gives [`fallback`].
pub fn load_from(current_dir: &Path) -> ThemeColors {
    let theme_dir = current_dir.join("theme");
    let text = std::fs::read_to_string(theme_dir.join("colors.toml")).unwrap_or_default();
    let light_mode_file = theme_dir.join("light.mode").exists();
    let theme = parse_colors(&text, light_mode_file);
    if theme.colors.is_empty() {
        return fallback();
    }
    let name = std::fs::read_to_string(current_dir.join("theme.name"))
        .ok()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    ThemeColors { name, ..theme }
}

/// Load the current Theme from `$HOME/.local/state/omarchy/current/`
/// (`theme/colors.toml`, `theme/light.mode`, `theme.name`).
///
/// Never fails: a missing, unreadable or colourless file gives [`fallback`].
pub fn load_current() -> ThemeColors {
    let Some(home) = std::env::var_os("HOME") else {
        return fallback();
    };
    load_from(&PathBuf::from(home).join(".local/state/omarchy/current"))
}

/// Notices every change of the current Theme.
///
/// Watches `$HOME/.local/state/omarchy/current` (which is never replaced), plus
/// `theme` and `theme/colors.toml` while they exist, with one non-blocking inotify
/// descriptor that the compositor loop polls. Omarchy can be installed later, so
/// the nearest existing ancestor is watched until the directory appears.
pub struct ThemeWatcher {
    inotify: Inotify,
    // Paths we hold a watch descriptor for; re-armed on every poll.
    watches: Vec<(PathBuf, WatchDescriptor)>,
    // The directory the watcher was created for; re-arming recomputes the
    // watch set relative to it.
    root: PathBuf,
}

/// Everything that can move during a theme switch: the theme directory is
/// removed and its replacement moved in, and `colors.toml` can be rewritten in
/// place at any time.
const MASK: WatchMask = WatchMask::CREATE
    .union(WatchMask::DELETE)
    .union(WatchMask::MODIFY)
    .union(WatchMask::CLOSE_WRITE)
    .union(WatchMask::MOVED_FROM)
    .union(WatchMask::MOVED_TO)
    .union(WatchMask::DELETE_SELF)
    .union(WatchMask::MOVE_SELF);

/// The paths worth watching under `current_dir`: its nearest existing ancestor
/// while `current_dir` itself is missing, then `current_dir`, `theme` and
/// `theme/colors.toml` while each exists.
fn watch_paths(current_dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if current_dir.is_dir() {
        paths.push(current_dir.to_path_buf());
        let theme = current_dir.join("theme");
        if theme.is_dir() {
            paths.push(theme.clone());
            let toml = theme.join("colors.toml");
            if toml.is_file() {
                paths.push(toml);
            }
        }
    } else {
        // Omarchy may not be installed yet: watch the nearest ancestor that
        // exists so we notice when `current_dir` appears.
        let mut ancestor = current_dir;
        while let Some(parent) = ancestor.parent() {
            ancestor = parent;
            if ancestor.exists() {
                break;
            }
        }
        paths.push(ancestor.to_path_buf());
    }
    paths
}

impl ThemeWatcher {
    pub fn new() -> std::io::Result<Self> {
        Self::watch(&{
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(".local/state/omarchy/current"))
                // Unusable without a home directory; still return a watcher so
                // the loop keeps polling and picks Omarchy up if it appears.
                .unwrap_or_else(|| PathBuf::from("/nonexistent"))
        })
    }

    /// Watch `current_dir` (or its nearest existing ancestor until it appears),
    /// plus `theme` and `theme/colors.toml` while they exist.
    pub fn watch(current_dir: &Path) -> std::io::Result<Self> {
        let inotify = Inotify::init()?;
        let mut watcher = ThemeWatcher {
            inotify,
            watches: Vec::new(),
            root: current_dir.to_path_buf(),
        };
        watcher.arm(current_dir);
        Ok(watcher)
    }

    fn arm(&mut self, current_dir: &Path) {
        for path in watch_paths(current_dir) {
            // The path may vanish between `exists` and `add`; the next poll
            // re-arms with whatever is there then.
            if let Ok(wd) = self.inotify.watches().add(&path, MASK) {
                self.watches.push((path, wd));
            }
        }
    }

    /// The inotify descriptor, for the compositor loop to poll.
    pub fn fd(&self) -> std::os::unix::io::RawFd {
        self.inotify.as_raw_fd()
    }

    /// Drain pending events and re-arm the watches. Returns whether anything
    /// changed since the previous call.
    pub fn poll(&mut self) -> bool {
        let mut any = false;
        // inotify event structs are at most 16 bytes of fixed header plus the
        // name; 4 KiB covers a burst comfortably. The fd is non-blocking, so an
        // empty queue is an EWOULDBLOCK error, not a hang.
        let mut buffer = [0u8; 4096];
        // Draining repeatedly until the queue is empty; `read_events` on the
        // non-blocking fd ends the loop with EWOULDBLOCK (or, if the fd
        // vanished, an error the re-arm below cannot fix but must not crash on).
        while let Ok(events) = self.inotify.read_events(&mut buffer) {
            let mut changed = false;
            for event in events {
                // Dropping a watch on re-arm queues an IN_IGNORED for
                // it; that is our own bookkeeping, not a theme change.
                changed |= !event.mask.contains(EventMask::IGNORED);
            }
            if !changed {
                break;
            }
            any = true;
        }
        for (_, wd) in self.watches.drain(..) {
            // Errors mean the watch is already gone (its inode was removed or
            // replaced), which is exactly the case re-arming handles.
            let _ = self.inotify.watches().remove(wd);
        }
        let root = self.root.clone();
        self.arm(&root);
        any
    }
}

impl std::fmt::Debug for ThemeWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThemeWatcher").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(map: &BTreeMap<String, [u8; 3]>, key: &str) -> Option<[u8; 3]> {
        map.get(key).copied()
    }

    #[test]
    fn quoted_bare_and_commented_values() {
        let text = "background = \"#112233\"\nfg = '#aabbcc'\naccent = #00ff00 # the yellow\n";
        let t = parse_colors(text, false);
        assert_eq!(got(&t.colors, "background"), Some([0x11, 0x22, 0x33]));
        assert_eq!(got(&t.colors, "foreground"), Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(got(&t.colors, "accent"), Some([0x00, 0xff, 0x00]));
    }

    #[test]
    fn every_alias_resolves() {
        let text = "\
            bg = #010101\n\
            fg = #020202\n\
            color1 = #030303\n\
            color2 = #040404\n\
            color3 = #050505\n\
            color4 = #060606\n\
            purple = #070707\n\
            color6 = #080808\n\
            color8 = #090909\n\
            selection_background = #0a0a0a\n\
            orange = #0b0b0b\n\
            accent = #0c0c0c\n";
        let t = parse_colors(text, false);
        assert_eq!(got(&t.colors, "background"), Some([1, 1, 1]));
        assert_eq!(got(&t.colors, "foreground"), Some([2, 2, 2]));
        assert_eq!(got(&t.colors, "red"), Some([3, 3, 3]));
        assert_eq!(got(&t.colors, "green"), Some([4, 4, 4]));
        assert_eq!(got(&t.colors, "yellow"), Some([5, 5, 5]));
        assert_eq!(got(&t.colors, "blue"), Some([6, 6, 6]));
        assert_eq!(got(&t.colors, "magenta"), Some([7, 7, 7]));
        assert_eq!(got(&t.colors, "cyan"), Some([8, 8, 8]));
        assert_eq!(got(&t.colors, "muted"), Some([9, 9, 9]));
        assert_eq!(got(&t.colors, "selection"), Some([10, 10, 10]));
        assert_eq!(got(&t.colors, "orange"), Some([11, 11, 11]));
        assert_eq!(got(&t.colors, "accent"), Some([12, 12, 12]));
    }

    #[test]
    fn canonical_name_beats_alias() {
        // `background` comes before `bg` in the alias order, and `selection`
        // lists `color8` before `background`.
        let text = "bg = #111111\nbackground = #222222\ncolor8 = #333333\nselection_background = #444444\n";
        let t = parse_colors(text, false);
        assert_eq!(got(&t.colors, "background"), Some([0x22, 0x22, 0x22]));
        assert_eq!(got(&t.colors, "muted"), Some([0x33, 0x33, 0x33]));
        assert_eq!(got(&t.colors, "selection"), Some([0x44, 0x44, 0x44]));
    }

    #[test]
    fn garbage_lines_are_ignored() {
        let text = "# comment\n\n  \nkey = value\nWeird = #12345\nshort = #1234567\n= #112233\n\
                    quoted = \"#112233\" extra\nmode = flapping\n";
        let t = parse_colors(text, false);
        assert!(t.colors.is_empty());
        // An unset mode falls through to the background-sum rule.
        assert!(!t.light);
    }

    #[test]
    fn light_rule_three_steps() {
        // Step 1: mode / theme_type decides outright.
        assert!(parse_colors("mode = light\n", false).light);
        assert!(!parse_colors("theme_type = dark\n", false).light);
        assert!(!parse_colors("mode = dark\n", true).light);

        // Step 2: with no mode key, light.mode decides, even for a dark surface.
        assert!(parse_colors("background = #0e0e10\n", true).light);
        assert!(!parse_colors("background = #0e0e10\n", false).light);

        // Step 3: otherwise the background brightness does.
        assert!(parse_colors("background = #ffffff\n", false).light);
        assert!(parse_colors("background = #808080\n", false).light); // 384, more than 382
        assert!(parse_colors("background = #7f7f81\n", false).light); // 383, just over
        assert!(!parse_colors("background = #7f7f80\n", false).light); // 382, not more
    }

    #[test]
    fn fallback_palette() {
        let f = fallback();
        assert!(!f.light);
        assert_eq!(f.name, None);
        assert_eq!(got(&f.colors, "accent"), Some([0xFF, 0xD6, 0x0A]));
        assert_eq!(got(&f.colors, "background"), Some([0x0e, 0x0e, 0x10]));
        assert_eq!(got(&f.colors, "foreground"), Some([0xe6, 0xe6, 0xe9]));
        assert_eq!(got(&f.colors, "selection"), Some([0x3a, 0x3a, 0x40]));
        assert_eq!(got(&f.colors, "muted"), Some([0x5c, 0x5c, 0x66]));
        assert_eq!(got(&f.colors, "red"), Some([0xf7, 0x76, 0x8e]));
        assert_eq!(got(&f.colors, "green"), Some([0x9e, 0xce, 0x6a]));
        assert_eq!(got(&f.colors, "yellow"), Some([0xe0, 0xaf, 0x68]));
        assert_eq!(got(&f.colors, "orange"), Some([0xff, 0x9e, 0x64]));
        assert_eq!(got(&f.colors, "blue"), Some([0x7a, 0xa2, 0xf7]));
        assert_eq!(got(&f.colors, "magenta"), Some([0xbb, 0x9a, 0xf7]));
        assert_eq!(got(&f.colors, "cyan"), Some([0x7d, 0xcf, 0xff]));
    }

    #[test]
    fn load_from_missing_dir_gives_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let t = load_from(dir.path().join("nope").as_path());
        assert_eq!(t, fallback());
    }

    #[test]
    fn load_from_real_theme() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("theme")).unwrap();
        std::fs::write(
            dir.path().join("theme/colors.toml"),
            "bg = \"#112233\"\nfg = \"#ddeeff\"\nmode = dark\n",
        )
        .unwrap();
        let t = load_from(dir.path());
        assert_eq!(got(&t.colors, "background"), Some([0x11, 0x22, 0x33]));
        assert_eq!(got(&t.colors, "foreground"), Some([0xdd, 0xee, 0xff]));
        assert!(!t.light);
        assert_eq!(t.name, None);
    }

    #[test]
    fn load_from_reads_theme_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("theme")).unwrap();
        std::fs::write(dir.path().join("theme/colors.toml"), "bg = \"#112233\"\n").unwrap();
        std::fs::write(dir.path().join("theme.name"), "Tokyo Night\n").unwrap();
        let t = load_from(dir.path());
        assert_eq!(t.name.as_deref(), Some("Tokyo Night"));
    }

    #[test]
    fn colourless_theme_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("theme")).unwrap();
        std::fs::write(
            dir.path().join("theme/colors.toml"),
            "nonsense = whatever\n",
        )
        .unwrap();
        assert_eq!(load_from(dir.path()), fallback());
    }

    fn settle() {
        std::thread::sleep(std::time::Duration::from_millis(150));
    }

    #[test]
    fn watcher_sees_first_write() {
        let dir = tempfile::tempdir().unwrap();
        let theme = dir.path().join("theme");
        std::fs::create_dir(&theme).unwrap();
        std::fs::write(theme.join("colors.toml"), "bg = \"#111111\"\n").unwrap();

        let mut w = ThemeWatcher::watch(dir.path()).unwrap();
        let _ = w.poll(); // nothing pending
        assert!(!w.poll());

        std::fs::write(theme.join("colors.toml"), "bg = \"#222222\"\n").unwrap();
        settle();
        assert!(w.poll());
        assert!(!w.poll());
    }

    #[test]
    fn watcher_survives_theme_removal_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let theme = dir.path().join("theme");
        std::fs::create_dir(&theme).unwrap();
        std::fs::write(theme.join("colors.toml"), "bg = \"#111111\"\n").unwrap();

        let mut w = ThemeWatcher::watch(dir.path()).unwrap();
        let _ = w.poll();

        // A theme switch: rm -rf theme, then mv a staged directory into place.
        std::fs::remove_dir_all(&theme).unwrap();
        settle();
        assert!(w.poll(), "rm -rf of theme must be noticed");
        assert!(!w.poll());

        let staged = dir.path().join("theme.staged");
        std::fs::create_dir(&staged).unwrap();
        std::fs::write(staged.join("colors.toml"), "bg = \"#333333\"\n").unwrap();
        std::fs::rename(&staged, &theme).unwrap();
        settle();
        assert!(w.poll(), "the mv of the new theme must be noticed");

        // And the watch on the recreated colors.toml still delivers writes.
        std::fs::write(theme.join("colors.toml"), "bg = \"#444444\"\n").unwrap();
        settle();
        assert!(w.poll(), "writes after the switch must be noticed");
        assert!(!w.poll());
    }

    #[test]
    fn watcher_watches_nearest_existing_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("current");
        let mut w = ThemeWatcher::watch(&current).unwrap();
        let _ = w.poll();

        std::fs::create_dir(&current).unwrap();
        settle();
        assert!(w.poll(), "the appearance of current must be noticed");

        let theme = current.join("theme");
        std::fs::create_dir(&theme).unwrap();
        settle();
        assert!(w.poll(), "the appearance of theme must be noticed");
    }

    #[test]
    fn fd_is_valid_and_new_uses_home() {
        let mut w = ThemeWatcher::new().unwrap();
        assert!(w.fd() >= 0);
        let _ = w.poll();
    }
}
