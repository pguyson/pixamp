//! The **Status** readouts: battery, CPU load, memory and temperature.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use sysinfo::{Components, MINIMUM_CPU_UPDATE_INTERVAL, System};
use triple_buffer::triple_buffer;

/// One reading of the system.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Status {
    /// Battery charge in percent; `None` on a desktop without a battery.
    pub battery_pct: Option<u8>,
    pub charging: Option<bool>,
    /// CPU use across all cores, percent.
    pub cpu_pct: f32,
    /// Used memory, percent.
    pub mem_pct: f32,
    /// A package or SoC temperature in °C, when the machine exposes one.
    pub temp_c: Option<f32>,
}

/// Battery charge and charging state from one `power_supply` directory.
fn read_battery(dir: &Path) -> Option<(u8, bool)> {
    let pct: u8 = std::fs::read_to_string(dir.join("capacity"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
    Some((pct, status.trim().eq_ignore_ascii_case("Charging")))
}

/// The highest-capacity battery among the directories, if any.
fn battery_from_dirs(dirs: &[PathBuf]) -> Option<(u8, bool)> {
    dirs.iter()
        .filter_map(|d| read_battery(d))
        .max_by_key(|(pct, _)| *pct)
}

/// Battery paths like `/sys/class/power_supply/BAT*`.
fn battery_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("BAT"))
        })
        .collect();
    dirs.sort();
    dirs
}

/// Parse a millidegree reading, keeping only plausible temperatures.
fn millidegrees_c(text: &str) -> Option<f32> {
    let c = text.trim().parse::<f32>().ok()? / 1000.0;
    ((0.0 < c) && (c <= 150.0)).then_some(c)
}

/// Temperature from a `thermal_zone*` directory, in °C.
fn thermal_zone_c(dir: &Path) -> Option<f32> {
    let text = std::fs::read_to_string(dir.join("temp")).ok()?;
    millidegrees_c(&text)
}

/// Temperature from `/sys/class/thermal/thermal_zone*`, first plausible one.
fn thermal_zone_temp(root: &Path) -> Option<f32> {
    let mut zones: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("thermal_zone"))
        })
        .collect();
    zones.sort();
    zones.iter().find_map(|z| thermal_zone_c(z))
}

/// The first sysinfo component reading in a plausible range.
fn component_temp_c(components: &Components) -> Option<f32> {
    components
        .into_iter()
        .filter_map(|c| c.temperature())
        .find(|t| *t > 0.0 && *t <= 150.0)
}

struct Sampler {
    sys: System,
    components: Components,
}

impl Sampler {
    fn new() -> Self {
        let mut sys = System::new().expect("sysinfo System");
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        Self {
            sys,
            components: Components::new_with_refreshed_list().expect("sysinfo Components"),
        }
    }

    /// One reading; call at most once per second, after a refresh.
    fn sample(&mut self) -> Status {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.components.refresh(true);
        let (battery_pct, charging) =
            battery_from_dirs(&battery_dirs(Path::new("/sys/class/power_supply")))
                .map(|(pct, chg)| (Some(pct), Some(chg)))
                .unwrap_or((None, None));
        Status {
            battery_pct,
            charging,
            cpu_pct: self.sys.global_cpu_usage(),
            mem_pct: 100.0 * self.sys.used_memory() as f32 / self.sys.total_memory().max(1) as f32,
            temp_c: component_temp_c(&self.components)
                .or_else(|| thermal_zone_temp(Path::new("/sys/class/thermal"))),
        }
    }
}

/// Read access to the latest Status from the compositor thread.
pub struct Handle {
    output: Mutex<triple_buffer::Output<Option<Status>>>,
    active: Arc<AtomicBool>,
}

impl Handle {
    /// The most recent reading; `None` until the first sample lands.
    pub fn get(&self) -> Option<Status> {
        *self.output.lock().unwrap().read()
    }

    /// Pause or resume sampling. Sampling runs once a second only while active,
    /// and not at all while the Host Monitor is off.
    pub fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Relaxed);
    }
}

/// Start the sampling thread ("pixamp-status") and return the reader.
pub fn spawn() -> Handle {
    let (input, output) = triple_buffer(&None);
    let active = Arc::new(AtomicBool::new(true));
    let handle = Handle {
        output: Mutex::new(output),
        active: Arc::clone(&active),
    };
    thread::Builder::new()
        .name("pixamp-status".into())
        .spawn(move || {
            let mut input = input;
            let mut sampler = Sampler::new();
            thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
            let mut first = true;
            loop {
                thread::sleep(Duration::from_secs(1));
                if !active.load(Ordering::Relaxed) {
                    first = true;
                    continue;
                }
                if first {
                    // The previous sample may be stale after a pause.
                    thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
                    first = false;
                }
                input.write(Some(sampler.sample()));
            }
        })
        .expect("spawn pixamp-status thread");
    handle
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tempdir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pixamp-status-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn battery_from_directory() {
        let dir = tempdir("bat");
        fs::write(dir.join("capacity"), "87\n").unwrap();
        fs::write(dir.join("status"), "Charging\n").unwrap();
        assert_eq!(read_battery(&dir), Some((87, true)));
        fs::write(dir.join("status"), "Discharging").unwrap();
        assert_eq!(read_battery(&dir), Some((87, false)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn picks_highest_battery() {
        let root = tempdir("ps");
        let a = root.join("BAT0");
        let b = root.join("BAT1");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("capacity"), "42").unwrap();
        fs::write(a.join("status"), "Discharging").unwrap();
        fs::write(b.join("capacity"), "90").unwrap();
        fs::write(b.join("status"), "Charging").unwrap();
        assert_eq!(battery_from_dirs(&battery_dirs(&root)), Some((90, true)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_millidegrees() {
        assert_eq!(millidegrees_c("45500\n"), Some(45.5));
        assert_eq!(millidegrees_c("-1000"), None);
        assert_eq!(millidegrees_c("999999"), None);
        assert_eq!(millidegrees_c("junk"), None);
    }

    #[test]
    fn thermal_zone_in_range() {
        let root = tempdir("thermal");
        let bad = root.join("thermal_zone0");
        let good = root.join("thermal_zone1");
        fs::create_dir_all(&bad).unwrap();
        fs::create_dir_all(&good).unwrap();
        fs::write(bad.join("temp"), "0").unwrap();
        fs::write(good.join("temp"), "52300").unwrap();
        assert_eq!(thermal_zone_temp(&root), Some(52.3));
        let _ = fs::remove_dir_all(&root);
    }
}
