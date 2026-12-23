// SPDX-License-Identifier: GPL-3.0-or-later
//! The station's system stats for the platform (`POST /metrics`): CPU,
//! memory, the disks the launcher writes to, temperatures, GPU and network.
//!
//! The `remote-metrics` thread takes a sample every
//! `remote.metricsIntervalSecs` (default 30 s, `0` turns it off) and sends it
//! right away; the platform keeps the history. A sample that can't be sent is
//! dropped - these are live readings, not records like sessions. Everything
//! is read from `/proc` and `/sys`, so a reading the machine doesn't offer
//! (no AMD GPU, no sensors) is simply left out. Each sample also names the
//! game that was running, so the platform can set the readings against it.
//!
//! Cost: a dozen small `/proc` and `/sys` reads and one small HTTPS request
//! per interval, on a thread that sleeps in between. No process is spawned
//! and nothing is kept between samples but two counters.

use super::client::StationClient;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// More often than this would only load the platform.
pub const MIN_INTERVAL_SECS: u32 = 10;
const MAX_SENSORS: usize = 16;
const MAX_DISKS: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuStats {
    /// Busy share of all cores since the previous sample, 0-100.
    pub percent: f64,
    pub cores: u32,
    pub load1: f64,
    pub load5: f64,
    pub load15: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStats {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_free_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskStats {
    /// What the launcher keeps there: `games`, `launcher data`, `system`.
    pub label: String,
    pub path: String,
    pub total_bytes: u64,
    /// Available to the launcher's user (not counting root's reserve).
    pub free_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Temperature {
    /// `<driver> <sensor>`, e.g. `k10temp Tctl`, `amdgpu edge`.
    pub label: String,
    pub celsius: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuStats {
    pub busy_percent: Option<f64>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStats {
    pub rx_bytes_per_sec: u64,
    pub tx_bytes_per_sec: u64,
}

/// The game running when the sample was taken.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningGame {
    pub id: String,
    /// How long it has been running.
    pub secs: u64,
}

/// `POST /metrics` body.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsReport {
    pub cpu: Option<CpuStats>,
    pub memory: Option<MemoryStats>,
    pub disks: Vec<DiskStats>,
    pub temperatures: Vec<Temperature>,
    pub gpu: Option<GpuStats>,
    pub network: Option<NetworkStats>,
    pub uptime_secs: Option<u64>,
    pub game: Option<RunningGame>,
}

/// `/proc/stat` CPU totals: (busy, total) jiffies over all cores, and the
/// number of cores.
fn parse_cpu_times(stat: &str) -> Option<(u64, u64, u32)> {
    let mut lines = stat.lines();
    let first = lines.next()?;
    let mut fields = first.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let values: Vec<u64> = fields.filter_map(|v| v.parse().ok()).collect();
    if values.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest is in user).
    let total: u64 = values.iter().take(8).sum();
    let idle = values[3] + values.get(4).copied().unwrap_or(0);
    let cores = lines
        .filter(|l| l.starts_with("cpu") && l.as_bytes().get(3).is_some_and(u8::is_ascii_digit))
        .count() as u32;
    Some((total - idle, total, cores.max(1)))
}

fn cpu_percent(before: (u64, u64), after: (u64, u64)) -> f64 {
    let busy = after.0.saturating_sub(before.0) as f64;
    let total = after.1.saturating_sub(before.1) as f64;
    if total <= 0.0 {
        0.0
    } else {
        (busy / total * 100.0).clamp(0.0, 100.0)
    }
}

fn parse_loadavg(text: &str) -> Option<(f64, f64, f64)> {
    let mut f = text.split_whitespace().map(|v| v.parse::<f64>().ok());
    Some((f.next()??, f.next()??, f.next()??))
}

pub(crate) fn parse_meminfo(text: &str) -> Option<MemoryStats> {
    let kib = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .map(|v| v * 1024)
    };
    Some(MemoryStats {
        total_bytes: kib("MemTotal")?,
        available_bytes: kib("MemAvailable")?,
        swap_total_bytes: kib("SwapTotal").unwrap_or(0),
        swap_free_bytes: kib("SwapFree").unwrap_or(0),
    })
}

/// `/proc/net/dev` byte counters (received, sent) over every interface but
/// the loopback.
fn parse_net_dev(text: &str) -> Option<(u64, u64)> {
    let mut rx = 0u64;
    let mut tx = 0u64;
    let mut any = false;
    for line in text.lines().skip(2) {
        let Some((name, counters)) = line.split_once(':') else {
            continue;
        };
        if name.trim() == "lo" {
            continue;
        }
        let v: Vec<u64> = counters
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        if v.len() >= 9 {
            rx += v[0];
            tx += v[8];
            any = true;
        }
    }
    any.then_some((rx, tx))
}

fn parse_uptime(text: &str) -> Option<u64> {
    text.split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .map(|s| s as u64)
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Total and available bytes of the filesystem holding `path`, and its
/// device (to report each filesystem once).
pub(super) fn filesystem(path: &Path) -> Option<(u64, u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(path).ok()?.dev();
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid NUL-terminated path and a statvfs the call fills in.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let block = st.f_frsize as u64;
    Some((st.f_blocks as u64 * block, st.f_bavail as u64 * block, dev))
}

fn disks(places: &[(&str, PathBuf)]) -> Vec<DiskStats> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (label, path) in places {
        let Some((total, free, dev)) = filesystem(path) else {
            continue;
        };
        if seen.contains(&dev) || out.len() >= MAX_DISKS {
            continue;
        }
        seen.push(dev);
        out.push(DiskStats {
            label: (*label).to_string(),
            path: path.to_string_lossy().into_owned(),
            total_bytes: total,
            free_bytes: free,
        });
    }
    out
}

/// hwmon sensors (`/sys/class/hwmon/hwmon*/temp*_input`).
fn temperatures(hwmon: &Path) -> Vec<Temperature> {
    let mut out = Vec::new();
    let Ok(devices) = std::fs::read_dir(hwmon) else {
        return out;
    };
    let mut devices: Vec<PathBuf> = devices.flatten().map(|e| e.path()).collect();
    devices.sort();
    for dev in devices {
        let driver = read(dev.join("name"))
            .map(|n| n.trim().to_string())
            .unwrap_or_else(|| "sensor".into());
        let Ok(entries) = std::fs::read_dir(&dev) else {
            continue;
        };
        let mut inputs: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("temp") && n.ends_with("_input"))
            .collect();
        inputs.sort();
        for input in inputs {
            let Some(milli) = read(dev.join(&input)).and_then(|v| v.trim().parse::<i64>().ok())
            else {
                continue;
            };
            let base = input.trim_end_matches("_input");
            let sensor = read(dev.join(format!("{base}_label")))
                .map(|l| l.trim().to_string())
                .unwrap_or_else(|| base.to_string());
            let celsius = milli as f64 / 1000.0;
            // Unplugged or broken sensors read 0 or absurd values.
            if (1.0..=150.0).contains(&celsius) && out.len() < MAX_SENSORS {
                out.push(Temperature {
                    label: format!("{driver} {sensor}"),
                    celsius,
                });
            }
        }
    }
    out
}

/// AMD GPUs expose their load and VRAM in sysfs; others (NVIDIA) don't.
pub(crate) fn gpu(drm: &Path) -> Option<GpuStats> {
    let mut cards: Vec<PathBuf> = std::fs::read_dir(drm)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("card") && !n.contains('-'))
        })
        .collect();
    cards.sort();
    cards.into_iter().find_map(|card| {
        let dev = card.join("device");
        let num = |f: &str| read(dev.join(f)).and_then(|v| v.trim().parse::<u64>().ok());
        let stats = GpuStats {
            busy_percent: num("gpu_busy_percent").map(|v| v as f64),
            vram_used_bytes: num("mem_info_vram_used"),
            vram_total_bytes: num("mem_info_vram_total"),
        };
        (stats.busy_percent.is_some() || stats.vram_total_bytes.is_some()).then_some(stats)
    })
}

/// Readings that need the previous sample (CPU busy share, network rates).
struct Counters {
    cpu: Option<(u64, u64)>,
    net: Option<(u64, u64)>,
    at: Instant,
}

fn counters() -> Counters {
    Counters {
        cpu: read("/proc/stat")
            .and_then(|s| parse_cpu_times(&s))
            .map(|(b, t, _)| (b, t)),
        net: read("/proc/net/dev").and_then(|s| parse_net_dev(&s)),
        at: Instant::now(),
    }
}

/// One sample, the counter-based readings relative to `previous`.
fn sample(previous: &Counters, places: &[(&str, PathBuf)]) -> (MetricsReport, Counters) {
    let now = counters();
    let stat = read("/proc/stat").and_then(|s| parse_cpu_times(&s));
    let load = read("/proc/loadavg").and_then(|s| parse_loadavg(&s));
    let cpu = match (previous.cpu, now.cpu, stat) {
        (Some(before), Some(after), Some((_, _, cores))) => {
            let (load1, load5, load15) = load.unwrap_or_default();
            Some(CpuStats {
                percent: (cpu_percent(before, after) * 10.0).round() / 10.0,
                cores,
                load1,
                load5,
                load15,
            })
        }
        _ => None,
    };
    let secs = now.at.duration_since(previous.at).as_secs_f64();
    let network = match (previous.net, now.net) {
        (Some(before), Some(after)) if secs > 0.0 => Some(NetworkStats {
            rx_bytes_per_sec: (after.0.saturating_sub(before.0) as f64 / secs) as u64,
            tx_bytes_per_sec: (after.1.saturating_sub(before.1) as f64 / secs) as u64,
        }),
        _ => None,
    };
    let report = MetricsReport {
        cpu,
        memory: read("/proc/meminfo").and_then(|s| parse_meminfo(&s)),
        disks: disks(places),
        temperatures: temperatures(Path::new("/sys/class/hwmon")),
        gpu: gpu(Path::new("/sys/class/drm")),
        network,
        uptime_secs: read("/proc/uptime").and_then(|s| parse_uptime(&s)),
        game: None,
    };
    (report, now)
}

/// Asked at every sample for the game that is running, if any.
pub type RunningGameFn = Box<dyn Fn() -> Option<RunningGame> + Send>;

/// Spawns the `remote-metrics` thread. `places`: the folders whose
/// filesystems are reported, with their labels.
pub fn start(
    client: StationClient,
    interval_secs: u32,
    places: Vec<(&'static str, PathBuf)>,
    running_game: RunningGameFn,
) {
    if interval_secs == 0 {
        log::info!("remote: system stats reporting is off (metricsIntervalSecs: 0)");
        return;
    }
    let every = Duration::from_secs(u64::from(interval_secs.max(MIN_INTERVAL_SECS)));
    let spawned = std::thread::Builder::new()
        .name("remote-metrics".into())
        .spawn(move || {
            let mut previous = counters();
            let mut failing = false;
            loop {
                std::thread::sleep(every);
                let (mut report, now) = sample(&previous, &places);
                previous = now;
                report.game = running_game();
                match client.post_metrics(&report) {
                    Ok(()) if failing => {
                        log::info!("remote: system stats reach the platform again");
                        failing = false;
                    }
                    Ok(()) => {}
                    Err(e) if !failing => {
                        log::warn!("remote: cannot send system stats: {e}");
                        failing = true;
                    }
                    Err(_) => {}
                }
            }
        });
    if let Err(e) = spawned {
        log::error!("remote: cannot spawn the metrics thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_share_comes_from_two_readings_of_proc_stat() {
        let before = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 50 0 25 400 25 0 0 0 0 0\ncpu1 50 0 25 400 25 0 0 0 0 0\nintr 1\n";
        let after =
            "cpu  200 0 100 850 50 0 0 0 0 0\ncpu0 1 0 0 0 0 0 0 0 0 0\ncpu1 1 0 0 0 0 0 0 0 0 0\n";
        let (b_busy, b_total, cores) = parse_cpu_times(before).unwrap();
        assert_eq!((b_busy, b_total, cores), (150, 1000, 2));
        let (a_busy, a_total, _) = parse_cpu_times(after).unwrap();
        // 150 more busy jiffies out of 200 more in total.
        assert_eq!(cpu_percent((b_busy, b_total), (a_busy, a_total)), 75.0);
        assert_eq!(cpu_percent((1, 1), (1, 1)), 0.0);
        assert!(parse_cpu_times("intr 1\n").is_none());
    }

    #[test]
    fn memory_load_network_and_uptime_parse() {
        let mem = "MemTotal:       16000000 kB\nMemFree:  1 kB\nMemAvailable:    8000000 kB\nSwapTotal: 2048 kB\nSwapFree: 1024 kB\n";
        assert_eq!(
            parse_meminfo(mem).unwrap(),
            MemoryStats {
                total_bytes: 16_000_000 * 1024,
                available_bytes: 8_000_000 * 1024,
                swap_total_bytes: 2048 * 1024,
                swap_free_bytes: 1024 * 1024,
            }
        );
        assert!(parse_meminfo("MemTotal: 1 kB\n").is_none());
        assert_eq!(
            parse_loadavg("0.52 0.40 0.30 1/234 5678\n"),
            Some((0.52, 0.40, 0.30))
        );
        let net = "Inter-|   Receive |  Transmit\n face |bytes packets errs drop fifo frame compressed multicast|bytes\n    lo: 999 1 0 0 0 0 0 0 999 1 0 0 0 0 0 0\n  eth0: 1000 5 0 0 0 0 0 0 200 3 0 0 0 0 0 0\n wlan0: 10 1 0 0 0 0 0 0 20 1 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(net), Some((1010, 220)));
        assert_eq!(parse_uptime("12345.67 99999.00\n"), Some(12345));
    }

    #[test]
    fn sensors_are_read_from_hwmon_and_implausible_ones_skipped() {
        let dir = tempfile::TempDir::new().unwrap();
        let cpu = dir.path().join("hwmon0");
        std::fs::create_dir(&cpu).unwrap();
        std::fs::write(cpu.join("name"), "k10temp\n").unwrap();
        std::fs::write(cpu.join("temp1_input"), "54250\n").unwrap();
        std::fs::write(cpu.join("temp1_label"), "Tctl\n").unwrap();
        std::fs::write(cpu.join("temp2_input"), "0\n").unwrap();
        assert_eq!(
            temperatures(dir.path()),
            [Temperature {
                label: "k10temp Tctl".into(),
                celsius: 54.25
            }]
        );
        assert!(temperatures(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn a_sample_of_this_machine_has_the_basics() {
        let before = counters();
        std::thread::sleep(Duration::from_millis(50));
        let (report, _) = sample(&before, &[("system", PathBuf::from("/"))]);
        let json = serde_json::to_value(&report).unwrap();
        assert!(report.memory.is_some_and(|m| m.total_bytes > 0));
        assert!(report
            .cpu
            .is_some_and(|c| c.cores > 0 && c.percent <= 100.0));
        assert_eq!(report.disks.len(), 1);
        assert!(report.uptime_secs.is_some());
        assert!(json.get("uptimeSecs").is_some(), "camelCase on the wire");
    }

    #[test]
    fn each_filesystem_is_reported_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = dir.path().join("a");
        std::fs::create_dir(&a).unwrap();
        let found = disks(&[("games", a.clone()), ("launcher data", dir.path().into())]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "games");
        assert!(found[0].total_bytes > 0 && found[0].free_bytes <= found[0].total_bytes);
    }
}
