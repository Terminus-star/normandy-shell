use chrono::{Datelike, Local, Timelike};
use gdk_pixbuf::Pixbuf;
use gtk::gdk::prelude::GdkCairoContextExt;
use gtk::cairo::{Context, FontSlant, FontWeight};
use gtk::prelude::*;
use gtk::{gdk, glib, Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const APP_ID: &str = "io.github.terminus_star.MassEffectHud";
const ASSET_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets");

// Layer-shell exclusive zone for every HUD window. 0 means "stay clear of whatever space
// other surfaces have reserved", which pushes the whole HUD upward whenever the desktop
// panel is pinned (always visible) and lets it drop back when the panel auto-hides. -1
// means "ignore other surfaces' zones and sit against the true output edge", so the HUD
// never moves when the panel does. The cost is that a visible bottom panel overlaps the
// clock bar's lowest ~40px, which draw_clock_bar's text placement already accounts for.
const EXCLUSIVE_ZONE: i32 = -1;

const BAR_HEIGHT: i32 = 90;
const CPU_PANEL_W: i32 = 235;
const CPU_PANEL_H: i32 = 230;

// How many mounted drives we track at once. The original skin's Drive1/2/3 buttons
// only went up to 3; this machine alone has 4 drives worth showing (root, the
// Windows partition, and two external/removable drives), so this port goes one
// further.
const MAX_DRIVES: usize = 4;

// Deliberate display order for this machine's drives, most-used first. This is a
// personal preference, not something derivable generically — a fresh machine with
// different drives just falls back to encounter order (see refresh_storage).
const DRIVE_ORDER: &[&str] = &["root", "OS", "PortableSSD", "Transcend"];

// Storage panel's icon row geometry — shared between drawing and click hit-testing
// (drive_button_at, logo_icon_hit) so hit-testing can't drift out of sync with what's
// actually drawn. The background art's opaque interior spans nearly the panel's full
// 235px width at this row (measured directly against the real asset), so this row —
// and the label/value/bar columns below it — sit shifted right of a naive left-margin
// layout to actually use that width, rather than leaving it empty on the right.
const LOGO_ICON_X: f64 = 34.0;
const LOGO_ICON_Y: f64 = 66.0;
const LOGO_ICON_SIZE: f64 = 32.0;
const DRIVE_BUTTON_Y: f64 = 66.0;
const DRIVE_BUTTON_SIZE: f64 = 31.0;
const DRIVE_BUTTON_X: [f64; MAX_DRIVES] = [70.0, 107.0, 144.0, 181.0];

// Network panel geometry, matching the original skin's own coordinates directly —
// unlike the other panels, this background art's native size (300x130) is exactly
// what's used on screen, no rescaling to reconcile against a differently-shaped
// canvas, so there's no need to re-derive these from scratch.
const NET_PANEL_W: i32 = 300;
const NET_PANEL_H: i32 = 130;
const NET_GRAPH_X: f64 = 15.0;
const NET_GRAPH_Y: f64 = 45.0;
const NET_GRAPH_W: f64 = 270.0;
const NET_GRAPH_H: f64 = 56.0;
// One sample per pixel of graph width, at the shared 1-second refresh rate (the
// original ran its network meters twice as fast, Update=500 — not worth a second
// timer just for finer graph resolution).
const NET_HISTORY_LEN: usize = NET_GRAPH_W as usize;

#[derive(Clone)]
struct Assets {
    clock_bg: Pixbuf,
    cpu_bg: Pixbuf,
    core: Pixbuf,
    empty_core: Pixbuf,
    amd_logo: Pixbuf,
    intel_logo: Pixbuf,
    storage_bg: Pixbuf,
    // The original skin's 4 cycle-able drive-logo icons — clicking the logo (see
    // draw_storage_panel, logo_icon_hit) advances through these, per drive.
    storage_logo_icons: [Pixbuf; 4],
    // The original HDDButton.png (drawn dimmed for an unselected slot, see
    // draw_storage_panel) got dropped: it's a 2-state sprite sheet with no clean gap
    // between frames, and slicing it produced a "double icon" artifact. One real
    // asset drawn at two opacities is simpler and can't have that problem.
    storage_drive_button: Pixbuf,
    network_bg: Pixbuf,
    network_grid: Pixbuf,
}

impl Assets {
    fn load() -> Self {
        let dir = Path::new(ASSET_DIR);
        Self {
            clock_bg: load_pixbuf(dir.join("clock-background.png")),
            cpu_bg: load_pixbuf(dir.join("cpu-background.png")),
            core: load_pixbuf(dir.join("core.png")),
            empty_core: load_pixbuf(dir.join("empty-core.png")),
            amd_logo: load_pixbuf(dir.join("amd-logo.png")),
            intel_logo: load_pixbuf(dir.join("intel-logo.png")),
            storage_bg: load_pixbuf(dir.join("storage-background.png")),
            storage_logo_icons: [
                load_pixbuf(dir.join("storage-logo-1.png")),
                load_pixbuf(dir.join("storage-logo-2.png")),
                load_pixbuf(dir.join("storage-logo-3.png")),
                load_pixbuf(dir.join("storage-logo-4.png")),
            ],
            storage_drive_button: load_pixbuf(dir.join("storage-drive-button.png")),
            network_bg: load_pixbuf(dir.join("network-background.png")),
            network_grid: load_pixbuf(dir.join("network-grid.png")),
        }
    }
}

fn load_pixbuf(path: PathBuf) -> Pixbuf {
    Pixbuf::from_file(&path).unwrap_or_else(|err| {
        panic!("failed to load asset {}: {err}", path.display());
    })
}

#[derive(Clone, Copy)]
struct Rgb(u8, u8, u8);

const COLOR_BAR: Rgb = Rgb(82, 226, 128);
const COLOR_FONT: Rgb = Rgb(204, 255, 255);
const COLOR_ROUND: Rgb = Rgb(71, 187, 228);
const COLOR_DARK: Rgb = Rgb(5, 27, 52);
// Network panel's upload/download line-graph colors. Upload reuses COLOR_ROUND —
// the original skin's own Upload.png swatch and upload LineColor are that exact
// blue (71,187,228) already, not a coincidence worth a separate constant for.
const COLOR_DOWNLOAD: Rgb = Rgb(255, 156, 91);

#[derive(Clone, Copy, Default)]
struct CpuSnap {
    total: u64,
    idle: u64,
}

#[derive(Clone, Copy, Default)]
struct DiskSnap {
    read_sectors: u64,
    write_sectors: u64,
}

#[derive(Clone, Copy, Default)]
struct NetSnap {
    rx_bytes: u64,
    tx_bytes: u64,
}

#[derive(Clone, Default)]
struct DriveStats {
    /// What the panel displays as the drive's name — the filesystem's real label
    /// when it has one (read from /dev/disk/by-label, the same thing a partition
    /// manager or file manager's sidebar shows), since that's the actual Linux
    /// equivalent of a Windows drive letter. "root" for an unlabeled "/", or the
    /// mount point's last path component otherwise. See label_for_drive().
    label: String,
    /// Real mount path, e.g. "/" or "/mnt/PortableSSD" — used for statvfs, not shown.
    /// Like `device`, only read transiently while building this struct; kept here
    /// too since it's the obvious place to look when debugging a `label`.
    #[allow(dead_code)]
    mount_point: String,
    /// Kernel device name as it appears in /proc/diskstats, e.g. "nvme0n1p3". Only
    /// used transiently while building this struct (read_drive_temp_c, diskstats
    /// lookups) — kept on the struct too since it's cheap and genuinely useful for
    /// debugging which physical device a panel entry maps to.
    #[allow(dead_code)]
    device: String,
    total: u64,
    used: u64,
    free: u64,
    used_percent: f64,
    read_bps: f64,
    write_bps: f64,
    temp_c: Option<f64>,
}

/// Sensor file paths found once by the find_* discovery walks and then reused every tick.
/// Rediscovering them each second was the HUD's whole CPU cost: the walk reads every
/// hwmon chip's temperature files, and a few chips on this machine are slow to read
/// (Wi-Fi ~2.6ms, each NVMe temp ~1.3ms per read) while the sensors actually wanted
/// (amdgpu, k10temp, battery, gpu_busy_percent) take ~0.015-0.04ms. A path that stops
/// reading (module reload, device removed) is dropped and rediscovered; a sensor that
/// was never found is retried only every SENSOR_RESCAN_TICKS ticks, so a machine
/// without one doesn't pay for a full walk every second either.
#[derive(Default)]
struct SensorPaths {
    cpu_temp: Option<PathBuf>,
    gpu_temp: Option<PathBuf>,
    gpu_device: Option<PathBuf>,
    power: Option<PathBuf>,
    resolve_in: u32,
}

const SENSOR_RESCAN_TICKS: u32 = 60;

#[derive(Default)]
struct Stats {
    sensors: SensorPaths,
    cpu_vendor: CpuVendor,
    cpu_count: usize,
    cpu_percent: f64,
    core_percent: Vec<f64>,
    cpu_ghz: f64,
    cpu_temp_c: Option<f64>,
    mem_total: u64,
    mem_used: u64,
    mem_percent: f64,
    swap_total: u64,
    swap_used: u64,
    swap_percent: f64,
    /// None (not just 0.0) when this machine has no GPU busy/temp sensor to read —
    /// same "sensor may not exist" reasoning as cpu_temp_c, since a dual usage/temp
    /// bar needs to render a partial/no-op fill rather than a confident 0% for
    /// hardware it can't actually see.
    gpu_percent: Option<f64>,
    gpu_temp_c: Option<f64>,
    vram_used: u64,
    vram_total: u64,
    power_watts: Option<f64>,
    last_cpu: Vec<CpuSnap>,
    drives: Vec<DriveStats>,
    last_disk: HashMap<String, DiskSnap>,
    /// Which entry in `drives` the storage panel currently shows — set by clicking
    /// one of its selector buttons. Clamped against `drives.len()` at draw time
    /// rather than here, since the drive list itself can change size on refresh.
    selected_drive: usize,
    /// Drive label -> which of the 4 storage_logo_icons it's showing, matching the
    /// original skin's per-drive HDD#LogoNumber. Persisted to disk (see
    /// load_logo_presets/save_logo_presets) so a choice survives a restart, and keyed
    /// by label (not index) so it stays attached to "PortableSSD" even if drives are
    /// detected in a different order or one is temporarily unplugged.
    logo_presets: HashMap<String, usize>,
    download_bps: f64,
    upload_bps: f64,
    /// Rolling per-second samples for the scrolling graph, oldest first, capped at
    /// NET_HISTORY_LEN (one sample per pixel of graph width).
    download_history: VecDeque<f64>,
    upload_history: VecDeque<f64>,
    last_net: NetSnap,
    /// False until the first refresh_network() call establishes a baseline. Without
    /// this, that first call would compute rx_bytes_since_boot - 0 as if all of it
    /// arrived in one second — the same trap refresh_cpu (via last_cpu.len()) and
    /// refresh_storage (via last_disk.get()) already avoid for their own counters.
    has_net_baseline: bool,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum CpuVendor {
    Intel,
    Amd,
    #[default]
    Unknown,
}

impl Stats {
    fn new() -> Self {
        let mut stats = Self::default();
        stats.cpu_vendor = read_cpu_vendor();
        stats.logo_presets = load_logo_presets();
        stats.refresh();
        stats
    }

    fn refresh(&mut self) {
        self.refresh_cpu();
        self.refresh_memory();
        self.cpu_ghz = read_cpu_ghz().unwrap_or(0.0);
        self.refresh_sensors();
        self.refresh_storage();
        self.refresh_network();
    }

    /// CPU/GPU temperature, GPU usage/VRAM and battery power, read from the paths cached
    /// in self.sensors (see SensorPaths for why they're cached, not rediscovered).
    fn refresh_sensors(&mut self) {
        let s = &mut self.sensors;

        if s.cpu_temp.is_none() || s.gpu_temp.is_none() || s.gpu_device.is_none() || s.power.is_none() {
            if s.resolve_in == 0 {
                if s.cpu_temp.is_none() {
                    s.cpu_temp = find_cpu_temp_path();
                }
                if s.gpu_temp.is_none() {
                    s.gpu_temp = find_gpu_temp_path();
                }
                if s.gpu_device.is_none() {
                    s.gpu_device = find_gpu_device();
                }
                if s.power.is_none() {
                    s.power = find_power_path();
                }
                s.resolve_in = SENSOR_RESCAN_TICKS;
            } else {
                s.resolve_in -= 1;
            }
        }

        self.cpu_temp_c = read_or_drop(&mut s.cpu_temp, &mut s.resolve_in, |p| read_temp_c(p));
        self.gpu_temp_c = read_or_drop(&mut s.gpu_temp, &mut s.resolve_in, |p| read_temp_c(p));
        self.power_watts = read_or_drop(&mut s.power, &mut s.resolve_in, |p| read_power_watts(p));

        let (percent, vram) = match s.gpu_device.as_deref() {
            Some(dev) => (read_gpu_usage_percent(dev), read_gpu_vram(dev)),
            None => (None, None),
        };
        if s.gpu_device.is_some() && percent.is_none() && vram.is_none() {
            s.gpu_device = None;
            s.resolve_in = 0;
        }
        self.gpu_percent = percent;
        let (used, total) = vram.unwrap_or((0, 0));
        self.vram_used = used;
        self.vram_total = total;
    }

    fn refresh_cpu(&mut self) {
        let snaps = read_cpu_snaps();
        if snaps.is_empty() {
            return;
        }

        self.cpu_count = snaps.len().saturating_sub(1);

        if self.last_cpu.len() == snaps.len() {
            let mut usage = Vec::with_capacity(snaps.len());
            for (old, new) in self.last_cpu.iter().zip(snaps.iter()) {
                let total_delta = new.total.saturating_sub(old.total);
                let idle_delta = new.idle.saturating_sub(old.idle);
                let used = total_delta.saturating_sub(idle_delta);
                let pct = if total_delta == 0 {
                    0.0
                } else {
                    used as f64 * 100.0 / total_delta as f64
                };
                usage.push(pct.clamp(0.0, 100.0));
            }
            self.cpu_percent = usage.first().copied().unwrap_or(0.0);
            self.core_percent = usage.into_iter().skip(1).collect();
        }

        self.last_cpu = snaps;
    }

    fn refresh_memory(&mut self) {
        let mem = read_meminfo();
        self.mem_total = mem.mem_total;
        self.mem_used = mem.mem_total.saturating_sub(mem.mem_available);
        self.mem_percent = percent(self.mem_used, self.mem_total);

        self.swap_total = mem.swap_total;
        self.swap_used = mem.swap_total.saturating_sub(mem.swap_free);
        self.swap_percent = percent(self.swap_used, self.swap_total);
    }

    fn refresh_storage(&mut self) {
        let diskstats = read_diskstats();
        let labels = read_disk_labels();

        let mut drives = Vec::with_capacity(MAX_DRIVES);
        for (mount_point, device) in read_mounted_drives(&labels) {
            let (total, used, free) = read_disk_usage(&mount_point).unwrap_or((0, 0, 0));
            let label = label_for_drive(&mount_point, &device, &labels);

            // Bytes/sec: the timer that drives refresh() fires once a second, so a
            // one-tick sector delta already IS a per-second rate (same assumption
            // refresh_cpu()'s jiffy deltas make — no wall-clock timing needed).
            let (read_bps, write_bps) = match (diskstats.get(&device), self.last_disk.get(&device)) {
                (Some(new), Some(old)) => (
                    new.read_sectors.saturating_sub(old.read_sectors) as f64 * 512.0,
                    new.write_sectors.saturating_sub(old.write_sectors) as f64 * 512.0,
                ),
                _ => (0.0, 0.0),
            };

            drives.push(DriveStats {
                temp_c: read_drive_temp_c(&device),
                used_percent: percent(used, total),
                label,
                mount_point,
                device,
                total,
                used,
                free,
                read_bps,
                write_bps,
            });
        }

        // A fixed, deliberate display order rather than whatever order /proc/mounts
        // happens to list things in — anything not in the list keeps its relative
        // encounter order, appended after the ones that are.
        drives.sort_by_key(|d| DRIVE_ORDER.iter().position(|&l| l == d.label).unwrap_or(usize::MAX));

        self.last_disk = diskstats;
        self.drives = drives;
    }

    fn refresh_network(&mut self) {
        // Re-scanned every tick rather than cached once, so a newly-connected
        // Ethernet cable gets summed in immediately, not just after a restart.
        let interfaces = read_physical_interfaces();
        let totals = read_net_totals(&interfaces);

        // Same one-tick-is-one-second assumption as refresh_cpu/refresh_storage —
        // except on the very first tick, where there's no prior sample to diff
        // against yet (see has_net_baseline's doc comment).
        if self.has_net_baseline {
            self.download_bps = totals.rx_bytes.saturating_sub(self.last_net.rx_bytes) as f64;
            self.upload_bps = totals.tx_bytes.saturating_sub(self.last_net.tx_bytes) as f64;
        }
        self.last_net = totals;
        self.has_net_baseline = true;

        push_history(&mut self.download_history, self.download_bps);
        push_history(&mut self.upload_history, self.upload_bps);
    }
}

fn push_history(history: &mut VecDeque<f64>, value: f64) {
    history.push_back(value);
    while history.len() > NET_HISTORY_LEN {
        history.pop_front();
    }
}

fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        used as f64 * 100.0 / total as f64
    }
}

fn read_cpu_snaps() -> Vec<CpuSnap> {
    let Ok(contents) = fs::read_to_string("/proc/stat") else {
        return Vec::new();
    };

    contents
        .lines()
        .filter(|line| line.starts_with("cpu"))
        .take_while(|line| {
            let name = line.split_whitespace().next().unwrap_or_default();
            name == "cpu" || name[3..].chars().all(|c| c.is_ascii_digit())
        })
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let _name = parts.next()?;
            let nums: Vec<u64> = parts.filter_map(|x| x.parse::<u64>().ok()).collect();
            if nums.len() < 4 {
                return None;
            }
            let idle = nums.get(3).copied().unwrap_or(0) + nums.get(4).copied().unwrap_or(0);
            let total = nums.iter().sum();
            Some(CpuSnap { total, idle })
        })
        .collect()
}

fn read_cpu_vendor() -> CpuVendor {
    let Ok(contents) = fs::read_to_string("/proc/cpuinfo") else {
        return CpuVendor::Unknown;
    };

    for line in contents.lines() {
        if let Some(vendor) = line.strip_prefix("vendor_id") {
            if vendor.contains("GenuineIntel") {
                return CpuVendor::Intel;
            }
            if vendor.contains("AuthenticAMD") {
                return CpuVendor::Amd;
            }
        }
    }
    CpuVendor::Unknown
}

fn read_cpu_ghz() -> Option<f64> {
    // Prefer cpufreq because it is cheap and does not require parsing the whole cpuinfo file.
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with("cpu") || !name[3..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let p = entry.path().join("cpufreq/scaling_cur_freq");
            if let Ok(raw) = fs::read_to_string(p) {
                if let Ok(khz) = raw.trim().parse::<f64>() {
                    return Some(khz / 1_000_000.0);
                }
            }
        }
    }

    let contents = fs::read_to_string("/proc/cpuinfo").ok()?;
    for line in contents.lines() {
        if let Some(mhz) = line.split(':').nth(1).filter(|_| line.starts_with("cpu MHz")) {
            return mhz.trim().parse::<f64>().ok().map(|v| v / 1000.0);
        }
    }
    None
}

/// Which hwmon temp file holds the CPU temperature. Walks every chip, and reading each
/// candidate's value is what makes this expensive on some machines (measured here: the
/// Wi-Fi chip's temp1_input alone costs ~2.6ms per read, each NVMe temp ~1.3ms) —
/// so this runs once (and again only if a cached path stops working, see
/// SensorPaths), and every later tick reads just the one file it found via read_temp_c.
fn find_cpu_temp_path() -> Option<PathBuf> {
    let mut fallback: Option<PathBuf> = None;

    let hwmon = fs::read_dir("/sys/class/hwmon").ok()?;
    for dir in hwmon.flatten() {
        let base = dir.path();
        let chip_name = fs::read_to_string(base.join("name")).unwrap_or_default().to_lowercase();

        for i in 1..=16 {
            let input_path = base.join(format!("temp{i}_input"));
            let Ok(raw) = fs::read_to_string(&input_path) else {
                continue;
            };
            let Ok(milli_c) = raw.trim().parse::<f64>() else {
                continue;
            };
            let c = milli_c / 1000.0;
            if !(0.0..=130.0).contains(&c) {
                continue;
            }

            let label = fs::read_to_string(base.join(format!("temp{i}_label")))
                .unwrap_or_default()
                .to_lowercase();

            let likely_cpu = chip_name.contains("k10temp")
                || chip_name.contains("coretemp")
                || chip_name.contains("zenpower")
                || label.contains("tctl")
                || label.contains("tdie")
                || label.contains("package")
                || label.contains("cpu");

            if likely_cpu {
                return Some(input_path);
            }
            fallback = fallback.or(Some(input_path));
        }
    }

    fallback
}

/// Reads through a cached sensor path; if the read fails, drops the path and asks for an
/// immediate rediscovery next tick (resolve_in = 0) instead of failing forever.
fn read_or_drop<T>(slot: &mut Option<PathBuf>, resolve_in: &mut u32, read: impl Fn(&Path) -> Option<T>) -> Option<T> {
    let value = read(slot.as_deref()?);
    if value.is_none() {
        *slot = None;
        *resolve_in = 0;
    }
    value
}

/// Reads one hwmon temp file (millidegrees C), rejecting out-of-range junk the same way
/// the discovery walk does.
fn read_temp_c(path: &Path) -> Option<f64> {
    let milli_c: f64 = fs::read_to_string(path).ok()?.trim().parse().ok()?;
    let c = milli_c / 1000.0;
    (0.0..=130.0).contains(&c).then_some(c)
}

/// The `device` symlink target for each real GPU under /sys/class/drm — filters out
/// the connector subdirectories (`card1-DP-1`, `card1-eDP-1`, ...) that share the
/// `card*` prefix but aren't GPU devices themselves: their names carry a `-` after
/// the card number, a plain GPU's doesn't.
fn drm_gpu_device_dirs() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let rest = name.strip_prefix("card")?;
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let device = entry.path().join("device");
            device.exists().then_some(device)
        })
        .collect()
}

/// AMD's `gpu_busy_percent` (amdgpu driver) — this machine's only GPU. A card without
/// this file (most non-AMD drivers) is skipped rather than guessed at; there's no
/// portable sysfs equivalent to fall back to the way read_cpu_temp_c can fall back to
/// "some hwmon temp, even an unlabeled one" for CPU temperature.
fn find_gpu_device() -> Option<PathBuf> {
    drm_gpu_device_dirs()
        .into_iter()
        .find(|device| device.join("gpu_busy_percent").exists())
}

fn read_gpu_usage_percent(device: &Path) -> Option<f64> {
    let pct: f64 = fs::read_to_string(device.join("gpu_busy_percent")).ok()?.trim().parse().ok()?;
    Some(pct.clamp(0.0, 100.0))
}

/// (used, total) VRAM in bytes, from amdgpu's own `mem_info_vram_*` files — these
/// already report bytes directly, unlike /proc/meminfo's kiB lines.
fn read_gpu_vram(device: &Path) -> Option<(u64, u64)> {
    let used: u64 = fs::read_to_string(device.join("mem_info_vram_used")).ok()?.trim().parse().ok()?;
    let total: u64 = fs::read_to_string(device.join("mem_info_vram_total")).ok()?.trim().parse().ok()?;
    (total > 0).then_some((used, total))
}

/// Same hwmon-walking shape as read_cpu_temp_c, but matched against the GPU driver's
/// own chip name/label instead — amdgpu labels its main sensor "edge" (die-edge
/// temperature) rather than anything containing the word "gpu", so that's matched
/// explicitly alongside the more obvious chip-name check.
fn find_gpu_temp_path() -> Option<PathBuf> {
    let mut fallback: Option<PathBuf> = None;

    let hwmon = fs::read_dir("/sys/class/hwmon").ok()?;
    for dir in hwmon.flatten() {
        let base = dir.path();
        let chip_name = fs::read_to_string(base.join("name")).unwrap_or_default().to_lowercase();
        let likely_gpu_chip = chip_name.contains("amdgpu") || chip_name.contains("nouveau") || chip_name.contains("nvidia");

        for i in 1..=16 {
            let input_path = base.join(format!("temp{i}_input"));
            let Ok(raw) = fs::read_to_string(&input_path) else {
                continue;
            };
            let Ok(milli_c) = raw.trim().parse::<f64>() else {
                continue;
            };
            let c = milli_c / 1000.0;
            if !(0.0..=130.0).contains(&c) {
                continue;
            }

            let label = fs::read_to_string(base.join(format!("temp{i}_label")))
                .unwrap_or_default()
                .to_lowercase();

            let likely_gpu = likely_gpu_chip
                && (label.contains("edge") || label.contains("gpu") || label.contains("junction") || label.is_empty());

            if likely_gpu {
                return Some(input_path);
            }
            if likely_gpu_chip {
                fallback = fallback.or(Some(input_path));
            }
        }
    }

    fallback
}

/// Battery discharge rate from whichever hwmon chip reports itself as a battery
/// (`BAT0`, `BAT1`, ...) — the same sensor KDE's own system-monitor plasmoid reads
/// (`lmsensors/BAT0-acpi-0/power1`, confirmed in this machine's own applet config).
/// Reads as 0 while on AC power with the battery neither charging nor discharging —
/// that's a real reading, not a missing one, so this returns Some(0.0) rather than
/// None in that case; only an unreadable/absent sensor returns None.
fn find_power_path() -> Option<PathBuf> {
    let hwmon = fs::read_dir("/sys/class/hwmon").ok()?;
    for dir in hwmon.flatten() {
        let base = dir.path();
        let chip_name = fs::read_to_string(base.join("name")).unwrap_or_default().to_lowercase();
        if !chip_name.starts_with("bat") {
            continue;
        }
        let path = base.join("power1_input");
        if path.exists() {
            return Some(path);
        }
    }
    None
}

fn read_power_watts(path: &Path) -> Option<f64> {
    let micro_w: f64 = fs::read_to_string(path).ok()?.trim().parse().ok()?;
    Some(micro_w / 1_000_000.0)
}

#[derive(Default)]
struct MemInfo {
    mem_total: u64,
    mem_available: u64,
    swap_total: u64,
    swap_free: u64,
}

fn read_meminfo() -> MemInfo {
    let Ok(contents) = fs::read_to_string("/proc/meminfo") else {
        return MemInfo::default();
    };

    let mut out = MemInfo::default();
    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let key = parts.next().unwrap_or_default().trim_end_matches(':');
        let value_kib = parts
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let value = value_kib * 1024;

        match key {
            "MemTotal" => out.mem_total = value,
            "MemAvailable" => out.mem_available = value,
            "SwapTotal" => out.swap_total = value,
            "SwapFree" => out.swap_free = value,
            _ => {}
        }
    }
    out
}

// Filesystem types that never correspond to a physical drive worth showing.
const IGNORED_FSTYPES: &[&str] = &[
    "proc", "sysfs", "tmpfs", "devtmpfs", "devpts", "cgroup", "cgroup2", "mqueue", "debugfs",
    "tracefs", "configfs", "fusectl", "pstore", "bpf", "autofs", "hugetlbfs", "securityfs",
    "ramfs", "overlay", "squashfs", "binfmt_misc", "rpc_pipefs", "nsfs", "efivarfs",
];

// Mount points that are real, mounted filesystems but not something a file manager
// would ever list as "a drive" — boot/firmware partitions a user never browses to.
const IGNORED_MOUNTS: &[&str] = &["/boot", "/boot/efi", "/efi"];

/// Real, de-duplicated (mount_point, kernel_device_name) pairs, root filesystem first
/// (matching the original skin's Drive1 default), capped at MAX_DRIVES.
///
/// A single physical device is very often mounted at several paths at once (btrfs
/// subvolumes: "/", "/home", "/var/log", ... all the same underlying device) — those
/// collapse to one entry here, keyed by the device's canonical name, so the same disk
/// doesn't show up three times over. If none of a device's mount points is "/", the
/// first one seen is kept as its label.
///
/// `labels` filters out EFI system partitions specifically (see is_esp_like) — done
/// here, before the MAX_DRIVES cap, so an incidentally-mounted ESP can't crowd out a
/// real drive purely by chance of /proc/mounts ordering.
fn read_mounted_drives(labels: &HashMap<String, String>) -> Vec<(String, String)> {
    let Ok(contents) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };

    let mut by_device: Vec<(String, String)> = Vec::new(); // (device, label)
    for line in contents.lines() {
        let mut fields = line.split_whitespace();
        let (Some(source), Some(mount_point), Some(fstype)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };

        if !source.starts_with("/dev/") || IGNORED_FSTYPES.contains(&fstype) {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(source) else {
            continue;
        };
        let Some(device) = canonical.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let mount_point = unescape_mount_field(mount_point);
        if IGNORED_MOUNTS.contains(&mount_point.as_str()) {
            continue;
        }
        if labels.get(&device).is_some_and(|l| is_esp_like(l)) {
            continue;
        }

        match by_device.iter_mut().find(|(d, _)| *d == device) {
            Some((_, label)) if mount_point == "/" => *label = mount_point,
            Some(_) => {}
            None => by_device.push((device, mount_point)),
        }
    }

    by_device.sort_by_key(|(_, label)| if label == "/" { 0 } else { 1 });
    by_device.truncate(MAX_DRIVES);
    by_device.into_iter().map(|(device, label)| (label, device)).collect()
}

/// /proc/mounts escapes space, tab, newline and backslash as octal — undo that for the
/// handful of escapes that actually show up in real mount points.
fn unescape_mount_field(field: &str) -> String {
    field
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// Kernel device name -> real filesystem label, read from /dev/disk/by-label — the
/// same udev-maintained symlink farm a partition manager or file manager's sidebar
/// reads from, so this is the actual Linux equivalent of a Windows drive letter, not
/// something this app invents on its own.
fn read_disk_labels() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(entries) = fs::read_dir("/dev/disk/by-label") else {
        return map;
    };
    for entry in entries.flatten() {
        let Ok(target) = fs::canonicalize(entry.path()) else {
            continue;
        };
        let Some(device) = target.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        map.insert(device, unescape_udev_label(&entry.file_name().to_string_lossy()));
    }
    map
}

/// udev escapes bytes that can't appear directly in a filename (space, /, ...) in
/// by-label/by-id/... symlink names as \xNN hex sequences — e.g. a label containing
/// "/" becomes "\x2f". Undo that for display.
fn unescape_udev_label(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'x'))
            .then(|| s.get(i + 2..i + 4))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether a filesystem label looks like an EFI System Partition's. There's no
/// standardized label for these (unlike the partition type GUID a real partition
/// manager would check), but installers overwhelmingly draw from a small pool —
/// "SYSTEM" (Windows's default), "EFI", or anything containing "efi" (this machine's
/// "MAIN_EFI"). File managers hide the ESP from their sidebar for the same reason
/// this app hides it here: it's a real, often-mounted filesystem that's never what
/// anyone means by "one of my drives".
fn is_esp_like(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower.contains("efi") || lower == "system" || lower == "esp"
}

/// The name the panel shows for a drive: its real filesystem label when it has one
/// (see read_disk_labels), "root" for an unlabeled "/" (this machine's own root btrfs
/// volume has no label at all — "root" is the common Linux term for it, not a Windows
/// convention borrowed verbatim), or the mount point's last path component otherwise.
fn label_for_drive(mount_point: &str, device: &str, labels: &HashMap<String, String>) -> String {
    if let Some(label) = labels.get(device) {
        return label.clone();
    }
    if mount_point == "/" {
        return "root".to_string();
    }
    mount_point
        .rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or(mount_point)
        .to_string()
}

/// `$XDG_CONFIG_HOME/mass-effect-hud`, or `~/.config/mass-effect-hud` if that's
/// unset — the standard place a Linux app keeps small bits of its own state.
fn config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("mass-effect-hud");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config").join("mass-effect-hud")
}

fn logo_presets_path() -> PathBuf {
    config_dir().join("storage-logos.txt")
}

/// Per-drive logo choice, persisted as plain `label=index` lines — this is the one
/// piece of state in the whole app that needs to survive a restart, so a tiny
/// hand-rolled format is simpler than pulling in a config/serde crate for it.
fn load_logo_presets() -> HashMap<String, usize> {
    let mut map = HashMap::new();
    let Ok(contents) = fs::read_to_string(logo_presets_path()) else {
        return map;
    };
    for line in contents.lines() {
        if let Some((label, idx)) = line.split_once('=') {
            if let Ok(idx) = idx.trim().parse::<usize>() {
                map.insert(label.trim().to_string(), idx % 4);
            }
        }
    }
    map
}

fn save_logo_presets(presets: &HashMap<String, usize>) {
    let dir = config_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut contents = String::new();
    for (label, idx) in presets {
        contents.push_str(&format!("{label}={idx}\n"));
    }
    if let Err(err) = fs::write(logo_presets_path(), contents) {
        eprintln!("warning: couldn't save drive logo presets: {err}");
    }
}

/// (total, used, free) bytes for the filesystem mounted at `path`, via statvfs(3).
/// There's no std API for this, and pulling in a whole disk-usage crate for one
/// syscall felt like exactly the kind of dependency this project has otherwise
/// avoided (see read_cpu_temp_c, read_meminfo, ...) — so it's a direct libc FFI call.
fn read_disk_usage(path: &str) -> Option<(u64, u64, u64)> {
    let c_path = std::ffi::CString::new(path).ok()?;
    let mut buf: std::mem::MaybeUninit<libc::statvfs> = std::mem::MaybeUninit::uninit();

    // SAFETY: c_path is a valid NUL-terminated string for the duration of the call,
    // and buf is a validly-aligned, appropriately-sized out-parameter that statvfs()
    // fully initializes on success (the only case its result is read).
    let ok = unsafe { libc::statvfs(c_path.as_ptr(), buf.as_mut_ptr()) == 0 };
    if !ok {
        return None;
    }
    let buf = unsafe { buf.assume_init() };

    let frsize = buf.f_frsize as u64;
    let total = buf.f_blocks as u64 * frsize;
    let free = buf.f_bavail as u64 * frsize; // space available to an unprivileged user
    let used = total.saturating_sub(buf.f_bfree as u64 * frsize); // matches `df`'s Used column
    Some((total, used, free))
}

/// Cumulative read/write sector counts per block device, from /proc/diskstats.
/// Sectors there are always 512 bytes regardless of the device's actual block size —
/// that's a kernel ABI guarantee, not this device's real sector size.
fn read_diskstats() -> HashMap<String, DiskSnap> {
    let mut map = HashMap::new();
    let Ok(contents) = fs::read_to_string("/proc/diskstats") else {
        return map;
    };

    for line in contents.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(name) = fields.get(2) else { continue };
        let read_sectors = fields.get(5).and_then(|v| v.parse().ok()).unwrap_or(0);
        let write_sectors = fields.get(9).and_then(|v| v.parse().ok()).unwrap_or(0);
        map.insert(name.to_string(), DiskSnap { read_sectors, write_sectors });
    }
    map
}

/// Real, hardware-backed network interfaces — /sys/class/net/<iface>/device exists
/// only when there's an actual device behind the interface, so this naturally
/// excludes loopback, docker bridges, veth pairs, and VPN tunnels (tailscale0,
/// wireguard, ...) without needing to guess at name patterns for any of them.
/// Re-scanned every refresh rather than cached, so plugging in Ethernet gets picked
/// up and summed alongside Wi-Fi immediately.
fn read_physical_interfaces() -> Vec<String> {
    let Ok(entries) = fs::read_dir("/sys/class/net") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.path().join("device").exists())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Summed RX/TX byte counters across the given interfaces, from /proc/net/dev.
fn read_net_totals(interfaces: &[String]) -> NetSnap {
    let mut totals = NetSnap::default();
    let Ok(contents) = fs::read_to_string("/proc/net/dev") else {
        return totals;
    };

    for line in contents.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if !interfaces.iter().any(|i| i == name.trim()) {
            continue;
        }
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let rx_bytes: u64 = fields.first().and_then(|v| v.parse().ok()).unwrap_or(0);
        let tx_bytes: u64 = fields.get(8).and_then(|v| v.parse().ok()).unwrap_or(0);
        totals.rx_bytes += rx_bytes;
        totals.tx_bytes += tx_bytes;
    }
    totals
}

/// Best-effort drive temperature via hwmon, mirroring read_cpu_temp_c's approach.
/// NVMe controllers register an "nvme" hwmon chip; SATA/USB drives need the kernel's
/// drivetemp module (often not loaded, and not all USB-SATA bridges even pass SMART
/// through) — either way, if there's more than one drive of the same kind, this
/// can't tell their hwmon chips apart and just reports the first match found.
fn read_drive_temp_c(device: &str) -> Option<f64> {
    let wanted_chip = if device.starts_with("nvme") { "nvme" } else { "drivetemp" };

    let hwmon = fs::read_dir("/sys/class/hwmon").ok()?;
    for dir in hwmon.flatten() {
        let base = dir.path();
        let chip_name = fs::read_to_string(base.join("name")).unwrap_or_default().to_lowercase();
        if !chip_name.contains(wanted_chip) {
            continue;
        }

        for i in 1..=8 {
            let Ok(raw) = fs::read_to_string(base.join(format!("temp{i}_input"))) else {
                continue;
            };
            let Ok(milli_c) = raw.trim().parse::<f64>() else {
                continue;
            };
            let c = milli_c / 1000.0;
            if (0.0..=130.0).contains(&c) {
                return Some(c);
            }
        }
    }
    None
}

fn format_rate(bytes_per_sec: f64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;

    if bytes_per_sec >= MIB {
        format!("{:.1}MB/s", bytes_per_sec / MIB)
    } else if bytes_per_sec >= KIB {
        format!("{:.0}KB/s", bytes_per_sec / KIB)
    } else {
        format!("{bytes_per_sec:.0}B/s")
    }
}

// Set (async-signal-safe: only an atomic store) by the SIGTERM/SIGINT handler below, polled on
// the main loop to request a clean app.quit(). This process installed no signal handler at all
// before this change, relying on the OS default disposition for SIGTERM (immediate termination,
// no GTK/GLib/Wayland teardown) - confirmed that a raw `kill -TERM` against both the old and new
// binary exits within ~100-200ms either way, so this change alone isn't proven to be the cause of
// a reported logout/shutdown delay (that symptom didn't reproduce against a plain signal in
// isolation - most likely explanation is something at the Plasma session-management or compositor
// level that behaves differently from a bare `kill`, which would need a real end-to-end logout to
// diagnose further). Still worth doing regardless: app.quit() drops every window - and the
// layer-shell surfaces + Wayland objects owned by them - through their normal Drop/dispose path
// before the process exits, an explicit clean teardown instead of relying on the compositor to
// infer one from a dead socket. If the delay persists after this, it isn't this process's signal
// handling.
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn request_shutdown(_signum: libc::c_int) {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
}

fn main() -> glib::ExitCode {
    load_bundled_font();
    unsafe {
        libc::signal(libc::SIGTERM, request_shutdown as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, request_shutdown as *const () as libc::sighandler_t);
    }
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    let quit_app = app.clone();
    glib::timeout_add_local(Duration::from_millis(200), move || {
        if SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
            quit_app.quit();
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
    app.run()
}

// Minimal FFI for FcConfigAppFontAddFile: registers a font file with Fontconfig for
// this process only, without needing it installed system-wide. Cairo's toy font API
// (cairo_select_font_face, used throughout draw_text) resolves "Slider" through
// Fontconfig, so once this succeeds every select_font_face("Slider", ...) call in the
// process finds it reliably.
//
// This is also the fix for font rendering being inconsistent between windows: with no
// explicit registration, whether "Slider" resolved correctly depended on incidental
// timing of each window's first draw relative to Fontconfig's own state — usually fine,
// but not guaranteed, and evidently not guaranteed enough in practice (the storage
// panel silently fell back to a default font while the CPU panel, in the same
// process, did not). One explicit, unconditional registration before any window is
// created removes that inconsistency.
//
// Not worth a whole crate for one function — same reasoning as read_disk_usage's raw
// statvfs FFI.
// Cairo/Pango pull libfontconfig in transitively, but that doesn't put it on the
// final link line — it has to be named explicitly to call into it directly.
#[link(name = "fontconfig")]
extern "C" {
    fn FcConfigAppFontAddFile(config: *mut std::ffi::c_void, file: *const std::os::raw::c_char) -> i32;
}

fn load_bundled_font() {
    let path = Path::new(ASSET_DIR).join("Slider.TTF");
    let (Some(path_str), true) = (path.to_str(), path.exists()) else {
        eprintln!("warning: bundled font not found at {}", path.display());
        return;
    };
    let Ok(c_path) = std::ffi::CString::new(path_str) else {
        return;
    };

    // SAFETY: c_path is a valid NUL-terminated string for the duration of this call.
    // Passing a null FcConfig* tells Fontconfig to register the font against its
    // current default config, which is what every other Fontconfig-backed lookup
    // (including Cairo's) reads from.
    let ok = unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), c_path.as_ptr()) };
    if ok == 0 {
        eprintln!("warning: FcConfigAppFontAddFile failed for {}", path.display());
    }
}

fn build_ui(app: &Application) {
    install_css();

    let assets = Rc::new(Assets::load());
    let stats = Rc::new(RefCell::new(Stats::new()));

    let bar_area = create_bar_window(app, Rc::clone(&assets), Rc::clone(&stats));
    let cpu_area = create_cpu_window(app, Rc::clone(&assets), Rc::clone(&stats));
    let storage_area = create_storage_window(app, Rc::clone(&assets), Rc::clone(&stats));
    let network_area = create_network_window(app, Rc::clone(&assets), Rc::clone(&stats));

    let weak_bar = bar_area.downgrade();
    let weak_cpu = cpu_area.downgrade();
    let weak_storage = storage_area.downgrade();
    let weak_network = network_area.downgrade();
    let stats_for_timer = Rc::clone(&stats);

    glib::timeout_add_seconds_local(1, move || {
        stats_for_timer.borrow_mut().refresh();
        if let Some(area) = weak_bar.upgrade() {
            area.queue_draw();
        }
        if let Some(area) = weak_cpu.upgrade() {
            area.queue_draw();
        }
        if let Some(area) = weak_storage.upgrade() {
            area.queue_draw();
        }
        if let Some(area) = weak_network.upgrade() {
            area.queue_draw();
        }
        glib::ControlFlow::Continue
    });
}

fn install_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(
        r#"
        window.mass-effect-hud {
            background: transparent;
        }
        drawingarea.mass-effect-hud-area {
            background: transparent;
        }
        "#,
    );

    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn create_bar_window(
    app: &Application,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Mass Effect HUD - Clock Bar")
        .decorated(false)
        // This window anchors both Left and Right edges so the compositor stretches
        // it to the full screen width — but that stretch arrives as an external
        // layer-shell configure/resize, which a non-resizable GTK window ignores.
        // Without this, the bar stays pinned at its 1px placeholder default_width
        // forever and never becomes visible.
        .resizable(true)
        .default_width(1)
        .default_height(BAR_HEIGHT)
        .build();

    window.add_css_class("mass-effect-hud");
    window.init_layer_shell();
    window.set_namespace(Some("mass-effect-hud-clock-bar"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, true);
    window.set_exclusive_zone(EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("mass-effect-hud-area");
    area.set_content_height(BAR_HEIGHT);
    area.set_draw_func(move |_area, cr, width, _height| {
        let stats = stats.borrow();
        draw_clock_bar(cr, width.max(1), BAR_HEIGHT, &assets, &stats);
    });

    window.set_child(Some(&area));
    window.present();
    area
}

fn create_cpu_window(
    app: &Application,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Mass Effect HUD - CPU/RAM")
        .decorated(false)
        .resizable(false)
        .default_width(CPU_PANEL_W)
        .default_height(CPU_PANEL_H)
        .build();

    window.add_css_class("mass-effect-hud");
    window.init_layer_shell();
    window.set_namespace(Some("mass-effect-hud-cpu-ram"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Bottom, true);
    // Matches the original skin: CPU/RAM sits bottom-left, Storage bottom-right.
    // No Left margin — flush against the true screen edge, same convention as the
    // network panel's top-left corner. Only the Bottom margin stays, since that's
    // what keeps this panel's own vertical position (above the clock bar) unchanged.
    window.set_anchor(Edge::Left, true);
    window.set_margin(Edge::Bottom, BAR_HEIGHT + 12);
    window.set_exclusive_zone(EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("mass-effect-hud-area");
    area.set_content_width(CPU_PANEL_W);
    area.set_content_height(CPU_PANEL_H);
    area.set_draw_func(move |_area, cr, _width, _height| {
        let stats = stats.borrow();
        draw_cpu_panel(cr, &assets, &stats);
    });

    window.set_child(Some(&area));
    window.present();
    area
}

fn create_storage_window(
    app: &Application,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Mass Effect HUD - Storage")
        .decorated(false)
        .resizable(false)
        .default_width(CPU_PANEL_W)
        .default_height(CPU_PANEL_H)
        .build();

    window.add_css_class("mass-effect-hud");
    window.init_layer_shell();
    window.set_namespace(Some("mass-effect-hud-storage"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Bottom, true);
    // Matches the original skin: Storage sits bottom-right, CPU/RAM bottom-left.
    // No Right margin — flush against the true screen edge, mirroring the CPU panel.
    window.set_anchor(Edge::Right, true);
    window.set_margin(Edge::Bottom, BAR_HEIGHT + 12);
    window.set_exclusive_zone(EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("mass-effect-hud-area");
    area.set_content_width(CPU_PANEL_W);
    area.set_content_height(CPU_PANEL_H);

    // Clicking a drive-selector button switches which drive the panel shows. Layer-
    // shell only gates *keyboard* focus (KeyboardMode above) — pointer input reaches
    // the surface normally, the same way clicking a desktop icon does.
    let click_stats = Rc::clone(&stats);
    let click_area = area.downgrade();
    let click = gtk::GestureClick::new();
    click.connect_pressed(move |_gesture, _n_press, x, y| {
        let mut changed = false;

        if let Some(idx) = drive_button_at(x, y) {
            let mut stats = click_stats.borrow_mut();
            if idx < stats.drives.len() {
                stats.selected_drive = idx;
                changed = true;
            }
        } else if logo_icon_hit(x, y) {
            let mut stats = click_stats.borrow_mut();
            let selected = stats.selected_drive;
            if let Some(label) = stats.drives.get(selected).map(|d| d.label.clone()) {
                let next = (stats.logo_presets.get(&label).copied().unwrap_or(0) + 1) % 4;
                stats.logo_presets.insert(label, next);
                save_logo_presets(&stats.logo_presets);
                changed = true;
            }
        }

        // Redraw immediately rather than waiting for the next 1-second refresh tick
        // — a click should feel instant, not laggy.
        if changed {
            if let Some(area) = click_area.upgrade() {
                area.queue_draw();
            }
        }
    });
    area.add_controller(click);

    area.set_draw_func(move |_area, cr, _width, _height| {
        let stats = stats.borrow();
        draw_storage_panel(cr, &assets, &stats);
    });

    window.set_child(Some(&area));
    window.present();
    area
}

fn create_network_window(
    app: &Application,
    assets: Rc<Assets>,
    stats: Rc<RefCell<Stats>>,
) -> DrawingArea {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Mass Effect HUD - Network")
        .decorated(false)
        .resizable(false)
        .default_width(NET_PANEL_W)
        .default_height(NET_PANEL_H)
        .build();

    window.add_css_class("mass-effect-hud");
    window.init_layer_shell();
    window.set_namespace(Some("mass-effect-hud-network"));
    window.set_layer(Layer::Bottom);
    window.set_keyboard_mode(KeyboardMode::None);
    // Matches the original skin: top-left, unlike the other three panels/bar which
    // all anchor to the bottom. No margin here, same as create_bar_window — flush
    // against the true corner rather than offset by an arbitrary gap. Like the other
    // windows it ignores other surfaces' exclusive zones (EXCLUSIVE_ZONE), so a top
    // panel would overlap it instead of pushing it down.
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Left, true);
    window.set_exclusive_zone(EXCLUSIVE_ZONE);

    let area = DrawingArea::new();
    area.add_css_class("mass-effect-hud-area");
    area.set_content_width(NET_PANEL_W);
    area.set_content_height(NET_PANEL_H);
    area.set_draw_func(move |_area, cr, _width, _height| {
        let stats = stats.borrow();
        draw_network_panel(cr, &assets, &stats);
    });

    window.set_child(Some(&area));
    window.present();
    area
}

fn draw_clock_bar(cr: &Context, width: i32, height: i32, assets: &Assets, _stats: &Stats) {
    draw_scaled_pixbuf(cr, &assets.clock_bg, 0.0, 0.0, width as f64, height as f64);

    let now = Local::now();
    let day = now.format("%A").to_string();
    let month = match now.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        _ => "Dec",
    };
    let date = format!("{:02}", now.day());
    let year = now.year().to_string();

    let hour_12 = {
        let h = now.hour12().1;
        format!("{:02}", h)
    };
    let minute = format!("{:02}", now.minute());
    let second = format!("{:02}", now.second());
    let am_pm = if now.hour12().0 { "PM" } else { "AM" };
    let colon = if now.second() % 2 == 0 { ":" } else { "" };

    let w = width as f64;
    let font = "Slider";
    let font_size = 29.0;

    // y_top is the top of each string's own measured ink (draw_text computes
    // draw_y = y_top - text_extents(text).y_bearing(), so this is exact per string,
    // not a generic font-wide ascent/descent guess). A prior pass here pushed the
    // text down flush against this bar's own outer bottom edge (y=90), reading that
    // as what "flush against the bar" meant — that overshot: the intent was flush
    // against a line ~40 logical px above the screen's bottom border (where a visible
    // 40px KDE panel's top edge cuts into this bar, since the bar ignores panel zones
    // — see EXCLUSIVE_ZONE), not flush against the widget's own outer edge.
    // main_y_top=17 puts "Sunday"/the date
    // group — this row's tallest string, 25px of ink measured directly — at 17..42,
    // a 48px gap above the bar's bottom edge at 90: comfortably past the 40px floor,
    // with only a few px to spare above it rather than the ~5px an outer-edge-flush
    // placement would leave.
    draw_text(cr, &day, w / 2.0 - w / 4.5, 17.0, font_size, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, month, w / 2.03, 17.0, font_size, Align::Center, font, COLOR_FONT, 1.0);
    draw_text(cr, &date, w / 2.03 - 40.0, 17.0, font_size, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &year, w / 2.03 + 40.0, 17.0, font_size, Align::Left, font, COLOR_FONT, 1.0);

    let time_x = w / 2.0 + w / 6.82;
    draw_text(cr, &hour_12, time_x, 17.0, font_size, Align::Right, font, COLOR_FONT, 1.0);
    // The colon glyph is tiny compared to a digit (11px of ink vs. 20px, measured
    // directly) and sits differently within its own box, so it needs its own y_top —
    // reusing the digits' offset with a same flat delta (as the previous version did)
    // left it rendering a full line higher than the digits it's supposed to sit between.
    // 21.5 centers the colon's own ink on the same line the digits' ink centers on:
    // (20 - 11) / 2 = 4.5 added to the main row's y_top.
    draw_text(cr, colon, time_x + 2.0, 21.5, font_size, Align::Center, font, COLOR_FONT, 1.0);
    draw_text(cr, &minute, time_x + 5.0, 17.0, font_size, Align::Left, font, COLOR_FONT, 1.0);
    // seconds/AM-PM: two 9px-tall lines stacked within the same 17..42 span as the
    // main row rather than just offset from it — 19/31 splits that 25px span as 2px
    // above, 9px seconds, 3px gap, 9px PM, 2px below, so neither line runs past the
    // main row's own floor. Nudged 12 units left of the previous +97 (still short
    // enough to clear the bar's slanted right edge with room to spare at this
    // height, per a direct scan of the background art's own alpha boundary) so it
    // reads a bit more tucked in rather than crowding that corner.
    draw_text(cr, &second, time_x + 85.0, 19.0, font_size / 2.1, Align::Center, font, COLOR_FONT, 1.0);
    draw_text(cr, am_pm, time_x + 85.0, 31.0, font_size / 2.1, Align::Center, font, COLOR_FONT, 1.0);
}

fn draw_cpu_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    draw_scaled_pixbuf(cr, &assets.cpu_bg, 0.0, 0.0, CPU_PANEL_W as f64, CPU_PANEL_H as f64);

    let logo = match stats.cpu_vendor {
        CpuVendor::Intel => &assets.intel_logo,
        CpuVendor::Amd | CpuVendor::Unknown => &assets.amd_logo,
    };
    draw_scaled_pixbuf(cr, logo, 19.0, 66.0, 32.0, 32.0);

    // Sizes/positions below are bigger and more spread out than a first pass would
    // pick, on purpose — matched against a screenshot of the original Windows skin
    // actually running, whose text fills its panel much more than small,
    // tightly-packed defaults do. Row spacing (40px) and the value/bar offset from
    // its label (+18) grew together so the bars stay aligned with their values.
    let font = "Slider";
    draw_text(cr, "CPU:", 20.0, 32.0, 16.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, "CPU Speed:", 150.0, 26.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, "Total RAM:", 150.0, 39.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    // Power Drain sits right under Total RAM — the slot "Total Swap" used to occupy
    // before the CPU/GPU-bars pass moved it to the panel's bottom; moved back up here
    // per request, same column layout (x=150/198, size 10) as its two neighbors.
    draw_text(cr, "Power Drain:", 150.0, 52.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);

    draw_text(cr, &format!("{:.2} Ghz", stats.cpu_ghz), 198.0, 26.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_bytes(stats.mem_total), 198.0, 39.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    let power_label = match stats.power_watts {
        Some(w) => format!("{w:.1} W"),
        None => "N/A".to_string(),
    };
    draw_text(cr, &power_label, 198.0, 52.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);

    draw_core_cluster(cr, assets, stats);

    // Row Y positions here are bounded by the background art's actual border stroke,
    // not just the panel's declared 230px canvas height — measured directly (RGB, not
    // alpha: the whole canvas is opaque) by scanning cpu-background.png for where its
    // color jumps from a dark, muted interior to the brighter, more saturated blue of
    // the frame itself. That transition sits at y≈210 at the bottom (≈204 on the
    // storage panel, the tighter of the two — both panels share these Y values so
    // they read as one family). The previous pass enlarged these rows enough to run
    // the last bar to y=224, well past that line, into the border itself.
    //
    // Labels now describe each row's actual dual/segmented content, on their own
    // full-width line same as the original single-metric labels — putting a value
    // readout on this same line (an earlier version of this change tried that)
    // collided with the label text itself: "CPU/GPU Temperature (°C)" alone is
    // 143px wide at size 11, already reaching past x=165. Colored value readouts
    // stay where the original single-value readout used to sit instead — the narrow
    // gap between the label column and the bar's own left edge (x=72) — but stacked
    // vertically, one per bar half, rather than a single centered line: top value
    // (green, or this row's first segment color) aligned with the bar's top half,
    // bottom value (orange, or second segment color) aligned with its bottom half.
    // That mirrors the bar's own split instead of competing with the label for
    // horizontal room, and a 4-5 char number (worst case "100.0", 29px at size 11)
    // fits the ~46px gap easily even before shrinking to size 8 for two stacked lines.
    draw_text(cr, "CPU/GPU Usage (%)", 22.0, 106.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.1}", stats.cpu_percent), 68.0, 122.0, 8.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_text(cr, &format!("{:.1}", stats.gpu_percent.unwrap_or(0.0)), 68.0, 131.0, 8.0, Align::Right, font, COLOR_DOWNLOAD, 1.0);
    // Row 1 (was CPU Temperature's bar): CPU usage on top (green), GPU usage on
    // bottom (orange) — "offset the first bar to become the 2nd bar" instruction:
    // this new dual usage bar takes over the row the temperature bar used to occupy.
    draw_dual_bar(
        cr, 72.0, 120.0, 125.0, 17.0,
        (stats.cpu_percent / 100.0).clamp(0.0, 1.0), COLOR_BAR,
        (stats.gpu_percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0), COLOR_DOWNLOAD,
    );

    draw_text(cr, "CPU/GPU Temperature (\u{b0}C)", 22.0, 138.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.1}", stats.cpu_temp_c.unwrap_or(0.0)), 68.0, 154.0, 8.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_text(cr, &format!("{:.1}", stats.gpu_temp_c.unwrap_or(0.0)), 68.0, 163.0, 8.0, Align::Right, font, COLOR_DOWNLOAD, 1.0);
    // Row 2 (was Physical Memory's bar): the temperature bar, offset down from row 1
    // — CPU temp on top (green), GPU temp on bottom (orange), same /100 scale the
    // original single temp bar used.
    draw_dual_bar(
        cr, 72.0, 152.0, 125.0, 17.0,
        (stats.cpu_temp_c.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0), COLOR_BAR,
        (stats.gpu_temp_c.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0), COLOR_DOWNLOAD,
    );

    // Row 3: Physical Memory's and Virtual Memory's old bars merged into one —
    // horizontal chunks of VRAM used | RAM used | (RAM free, left as unpainted dark
    // track — the same "unfilled = COLOR_DARK background" convention draw_bar already
    // uses for the portion past its value, so "unused" doesn't need a 3rd explicit
    // color). Chunk widths are proportional to actual bytes, not three equal thirds:
    // vram_used and mem_used/mem_total are different scales, so they're normalized
    // against one shared total (vram_used + mem_total, since mem_total already
    // accounts for both mem_used and its own free remainder) rather than compared
    // independently. The two readouts reuse this row's own segment colors (cyan for
    // VRAM, green for RAM used) rather than the green/orange CPU/GPU pairing rows 1-2
    // use, since this row isn't a CPU-vs-GPU split — it's GiB, not GHz-scaled bytes
    // (format_bytes's own "GB" suffix is skipped here since the label already states
    // the unit and format_bytes doesn't match GiB's exact 1024^3 wording anyway).
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    draw_text(cr, "Memory Usage (GiB)", 22.0, 170.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.1}", stats.vram_used as f64 / GIB), 68.0, 186.0, 8.0, Align::Right, font, COLOR_ROUND, 1.0);
    draw_text(cr, &format!("{:.1}", stats.mem_used as f64 / GIB), 68.0, 195.0, 8.0, Align::Right, font, COLOR_BAR, 1.0);
    let combined_total = (stats.vram_used + stats.mem_total).max(1) as f64;
    let vram_frac = stats.vram_used as f64 / combined_total;
    let ram_used_frac = stats.mem_used as f64 / combined_total;
    draw_segmented_bar(
        cr, 72.0, 184.0, 125.0, 17.0,
        &[(vram_frac, COLOR_ROUND), (ram_used_frac, COLOR_BAR)],
    );
}

/// Which drive-selector button (if any) contains the point (x, y) in panel-local
/// coordinates. Shared by draw_storage_panel (to know what to highlight) and the
/// click handler in create_storage_window (to know what got clicked) so hit-testing
/// can never disagree with what's actually drawn.
fn drive_button_at(x: f64, y: f64) -> Option<usize> {
    if !(DRIVE_BUTTON_Y..DRIVE_BUTTON_Y + DRIVE_BUTTON_SIZE).contains(&y) {
        return None;
    }
    DRIVE_BUTTON_X
        .iter()
        .position(|&bx| (bx..bx + DRIVE_BUTTON_SIZE).contains(&x))
}

/// Whether (x, y) falls on the drive-logo icon — clicking it cycles the currently
/// selected drive's logo, matching the original skin's ButtonLogo#Set.
fn logo_icon_hit(x: f64, y: f64) -> bool {
    (LOGO_ICON_X..LOGO_ICON_X + LOGO_ICON_SIZE).contains(&x)
        && (LOGO_ICON_Y..LOGO_ICON_Y + LOGO_ICON_SIZE).contains(&y)
}

/// Shows stats.drives[stats.selected_drive] (clamped), which the click handler in
/// create_storage_window changes via one of the drive-selector buttons drawn here —
/// matching the original skin's Drive1/2/3 buttons, minus the drive-brand logo
/// cycling next to them (that stays a fixed decorative icon).
fn draw_storage_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    draw_scaled_pixbuf(cr, &assets.storage_bg, 0.0, 0.0, CPU_PANEL_W as f64, CPU_PANEL_H as f64);

    let font = "Slider";

    let Some(drive) = stats.drives.first() else {
        draw_text(cr, "Storage:", 35.0, 32.0, 16.0, Align::Left, font, COLOR_FONT, 1.0);
        draw_text(cr, "No drives found", 35.0, 70.0, 10.0, Align::Left, font, COLOR_FONT, 1.0);
        return;
    };
    // Clamp rather than trust the stored index as-is: the drive list can shrink
    // (a USB drive unplugged, say) out from under a selection made while it was longer.
    let selected = stats.selected_drive.min(stats.drives.len() - 1);
    let drive = stats.drives.get(selected).unwrap_or(drive);

    // The original's title doubles as the display for whichever drive is currently
    // selected, so there's no separate label for it elsewhere — kept that part, but
    // dropped its "Drive " prefix: that reads naturally in front of a single letter
    // ("Drive C:") but not in front of a real name a file manager would show ("Drive
    // PortableSSD:" is redundant in a way "PortableSSD:" alone isn't), and every
    // character of prefix is one a real filesystem label doesn't get to use before
    // needing to truncate.
    //
    // Sizes/positions below (here and through the rest of the panel) are bigger and
    // more spread out than a first pass would pick, matched against a screenshot of
    // the original Windows skin actually running — mirrors the same treatment
    // draw_cpu_panel got, so the two panels keep reading as one consistent family.
    // 88px, not the naive "gap to the Total/Used/Free block" (30px more): "Total:"
    // right-aligns to 165 and is 42px wide at its own size, so its real left edge is
    // 123 — measured directly, not guessed, after the previous max_width (110) let
    // "PortableSSD:" (102px at this size) visually run into it.
    let title_label = fit_label(cr, "", &drive.label, ":", font, 16.0, 88.0);
    draw_text(cr, &format!("{title_label}:"), 35.0, 32.0, 16.0, Align::Left, font, COLOR_FONT, 1.0);

    draw_text(cr, "Total:", 165.0, 26.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, "Used:", 165.0, 39.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, "Free:", 165.0, 52.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);

    draw_text(cr, &format_bytes(drive.total), 213.0, 26.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_bytes(drive.used), 213.0, 39.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_bytes(drive.free), 213.0, 52.0, 10.0, Align::Right, font, COLOR_FONT, 1.0);

    // Each drive remembers its own logo choice (stats.logo_presets, keyed by label)
    // — clicking the icon (logo_icon_hit) cycles *this* drive's choice only, matching
    // the original skin's per-drive HDD#LogoNumber.
    let logo_idx = stats.logo_presets.get(&drive.label).copied().unwrap_or(0).min(3);
    draw_scaled_pixbuf(cr, &assets.storage_logo_icons[logo_idx], LOGO_ICON_X, LOGO_ICON_Y, LOGO_ICON_SIZE, LOGO_ICON_SIZE);
    for (i, &x) in DRIVE_BUTTON_X.iter().enumerate() {
        if i >= stats.drives.len() {
            continue;
        }
        // Selected: full brightness. Unselected: dimmed, but still clearly present
        // and clickable — same asset either way, just opacity, so there's no risk of
        // two visually-different icon shapes disagreeing with each other.
        let alpha = if i == selected { 1.0 } else { 0.45 };
        draw_scaled_pixbuf_alpha(cr, &assets.storage_drive_button, x, DRIVE_BUTTON_Y, DRIVE_BUTTON_SIZE, DRIVE_BUTTON_SIZE, alpha);
    }

    // Row Y positions match draw_cpu_panel's exactly — see the comment there. Storage's
    // background art has a very slightly tighter bottom border (≈204 vs CPU's ≈210),
    // so these values are the ones both panels are built around.
    draw_text(cr, "Temperature", 37.0, 106.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    let temp_label = match drive.temp_c {
        Some(c) => format!("{c:.0} C"),
        None => "N/A".to_string(),
    };
    draw_text(cr, &temp_label, 83.0, 120.0, 13.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_bar(cr, 87.0, 120.0, 125.0, 17.0, (drive.temp_c.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0));

    draw_text(cr, "Capacity Used", 37.0, 138.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.0}%", drive.used_percent), 83.0, 152.0, 13.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_bar(cr, 87.0, 152.0, 125.0, 17.0, (drive.used_percent / 100.0).clamp(0.0, 1.0));

    draw_text(cr, "Access Rate", 37.0, 170.0, 11.0, Align::Left, font, COLOR_FONT, 1.0);
    // A "R ... W ..." breakdown doesn't fit this column (it's sized for one short
    // number like "88%" or "52 C", not two) — combined throughput instead, matching
    // what the bar below it actually measures.
    let combined_bps = drive.read_bps + drive.write_bps;
    draw_text(cr, &format_rate(combined_bps), 83.0, 184.0, 13.0, Align::Right, font, COLOR_BAR, 1.0);
    // 200 MB/s as the bar's "full" reference — comfortably above typical sustained
    // throughput for the drives this is likely to run against, so the bar mostly
    // reads as burst activity rather than sitting pinned at max.
    draw_bar(cr, 87.0, 184.0, 125.0, 17.0, (combined_bps / (200.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0));
}

/// Positions here come straight from the original's own NetWork.ini: unlike the
/// other panels, this background art's native 300x130 size is used as-is, so the
/// ini's coordinates already describe exactly this canvas — no rescaling to
/// reconcile.
fn draw_network_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    draw_scaled_pixbuf(cr, &assets.network_bg, 0.0, 0.0, NET_PANEL_W as f64, NET_PANEL_H as f64);
    draw_scaled_pixbuf(cr, &assets.network_grid, NET_GRAPH_X, NET_GRAPH_Y, NET_GRAPH_W, NET_GRAPH_H);

    let font = "Slider";

    // Upload row, above the graph: swatch, then label, then value — matching the
    // original's left-to-right order for this row specifically (Download's row
    // below reverses it, matching the original there too).
    //
    // X/Y here are the original NetWork.ini's own values (icon X=100 Y=30, label
    // X=140, value X=280), not a re-derived layout: this background art has a real
    // transparent gap from y=8 to y=20 (confirmed by scanning alpha directly — not a
    // border-brightness illusion like the CPU/storage panels' case, an actual hole),
    // and the first attempt at this row (x=15, y=16) sat right inside it, so whatever
    // was behind the widget showed through with no panel backing at all. The
    // original's own Y=30 already clears that gap with margin (measured: alpha is
    // reliably opaque again from y≈24) — worth trusting over a guessed position.
    draw_swatch(cr, 100.0, 30.0, 18.0, 12.0, COLOR_ROUND);
    draw_text(cr, "Upload:", 125.0, 28.0, 12.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_rate(stats.upload_bps), 285.0, 28.0, 12.0, Align::Right, font, COLOR_FONT, 1.0);

    // Upload's line is drawn flipped (baseline at the top of the rect, dipping down
    // as traffic increases) and download's normally (baseline at the bottom, rising
    // up) — both in the same rect, exactly reproducing the original's overlapping
    // two-sided waveform from two independent Line meters sharing one area.
    draw_network_graph(cr, &stats.upload_history, COLOR_ROUND, true);
    draw_network_graph(cr, &stats.download_history, COLOR_DOWNLOAD, false);

    // Download row, below the graph: label, value, then swatch.
    draw_text(cr, "Download:", 15.0, 106.0, 12.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_rate(stats.download_bps), 195.0, 106.0, 12.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_swatch(cr, 205.0, 108.0, 18.0, 12.0, COLOR_DOWNLOAD);
}

fn draw_swatch(cr: &Context, x: f64, y: f64, w: f64, h: f64, color: Rgb) {
    let _ = cr.save();
    set_source(cr, color, 1.0);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
    let _ = cr.restore();
}

fn draw_network_graph(cr: &Context, history: &VecDeque<f64>, color: Rgb, flip_from_top: bool) {
    if history.len() < 2 {
        return;
    }
    // Auto-scale to the current window's own peak, matching the original's
    // Autoscale=1 — floored so near-idle traffic doesn't get blown up into looking
    // like wild noise filling the whole graph height.
    let max = history.iter().cloned().fold(0.0_f64, f64::max).max(4096.0);

    let _ = cr.save();
    set_source(cr, color, 0.9);
    cr.set_line_width(1.5);

    // New samples enter at the right; until history fills NET_HISTORY_LEN, the
    // unused left portion is simply left blank rather than stretching the sparse
    // early samples across the full width.
    let step = NET_GRAPH_W / (NET_HISTORY_LEN.max(2) - 1) as f64;
    let start_index = NET_HISTORY_LEN - history.len();
    for (i, &value) in history.iter().enumerate() {
        let fraction = (value / max).clamp(0.0, 1.0);
        let x = NET_GRAPH_X + (start_index + i) as f64 * step;
        let y = if flip_from_top {
            NET_GRAPH_Y + fraction * NET_GRAPH_H
        } else {
            NET_GRAPH_Y + NET_GRAPH_H - fraction * NET_GRAPH_H
        };
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn draw_core_cluster(cr: &Context, assets: &Assets, stats: &Stats) {
    let y = 66.0;
    for i in 0..4 {
        let x = 55.0 + i as f64 * 37.0;
        let active = i < stats.cpu_count.max(1).min(4);
        let img = if active { &assets.core } else { &assets.empty_core };
        draw_scaled_pixbuf(cr, img, x, y, 32.0, 31.0);
    }

    for i in 0..4 {
        if i >= stats.cpu_count.max(1).min(4) {
            continue;
        }
        let center_x = 70.0 + i as f64 * 37.0;
        let pct = stats.core_percent.get(i).copied().unwrap_or(stats.cpu_percent) / 100.0;
        draw_round_meter(cr, center_x, y + 15.0, pct.clamp(0.0, 1.0));
    }
}

fn draw_round_meter(cr: &Context, cx: f64, cy: f64, value: f64) {
    let _ = cr.save();
    set_source(cr, COLOR_ROUND, 0.95);
    cr.set_line_width(5.0);
    cr.set_line_cap(gtk::cairo::LineCap::Butt);
    let start = -std::f64::consts::FRAC_PI_2;
    let end = start + std::f64::consts::TAU * value;
    // Without this, cairo connects the arc's start to whatever the current point
    // happens to be left over from the last path/text op (save/restore doesn't
    // preserve the current point), producing a stray diagonal line across the widget.
    cr.new_sub_path();
    cr.arc(cx, cy, 8.5, start, end);
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn draw_bar(cr: &Context, x: f64, y: f64, w: f64, h: f64, value: f64) {
    let _ = cr.save();

    set_source(cr, COLOR_FONT, 0.35);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();

    set_source(cr, COLOR_DARK, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, w - 4.0, h - 4.0);
    let _ = cr.fill();

    set_source(cr, COLOR_BAR, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, (w - 4.0) * value, h - 4.0);
    let _ = cr.fill();

    let _ = cr.restore();
}

/// Same outer frame/track as draw_bar, but the inner area is split into two stacked
/// horizontal halves — each its own independent 0.0..1.0 fill and color, rather than
/// one shared value. Used to show a CPU stat and its GPU counterpart (usage, temp) in
/// the same footprint a single-metric bar used to occupy, instead of giving the GPU
/// side of the panel its own separate row.
fn draw_dual_bar(
    cr: &Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    top_value: f64,
    top_color: Rgb,
    bottom_value: f64,
    bottom_color: Rgb,
) {
    let _ = cr.save();

    set_source(cr, COLOR_FONT, 0.35);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();

    set_source(cr, COLOR_DARK, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, w - 4.0, h - 4.0);
    let _ = cr.fill();

    let inner_w = w - 4.0;
    let inner_h = h - 4.0;
    let half_h = inner_h / 2.0;

    set_source(cr, top_color, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, inner_w * top_value.clamp(0.0, 1.0), half_h);
    let _ = cr.fill();

    set_source(cr, bottom_color, 1.0);
    cr.rectangle(x + 2.0, y + 2.0 + half_h, inner_w * bottom_value.clamp(0.0, 1.0), inner_h - half_h);
    let _ = cr.fill();

    let _ = cr.restore();
}

/// Same outer frame/track as draw_bar, but instead of one value filling from the
/// left, the inner area is divided into contiguous side-by-side chunks — each
/// `(fraction_of_width, color)` pair in `segments`, drawn left to right. Used for the
/// merged memory bar (VRAM used | RAM used | RAM free), which isn't "how full is this
/// one thing" but "how is this budget split three ways" — fractions are expected to
/// sum to <= 1.0 (the caller normalizes against a combined total), any remainder is
/// just unpainted track.
fn draw_segmented_bar(cr: &Context, x: f64, y: f64, w: f64, h: f64, segments: &[(f64, Rgb)]) {
    let _ = cr.save();

    set_source(cr, COLOR_FONT, 0.35);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();

    set_source(cr, COLOR_DARK, 1.0);
    cr.rectangle(x + 2.0, y + 2.0, w - 4.0, h - 4.0);
    let _ = cr.fill();

    let inner_w = w - 4.0;
    let inner_h = h - 4.0;
    let mut cursor_x = x + 2.0;
    for &(fraction, color) in segments {
        let seg_w = inner_w * fraction.clamp(0.0, 1.0);
        set_source(cr, color, 1.0);
        cr.rectangle(cursor_x, y + 2.0, seg_w, inner_h);
        let _ = cr.fill();
        cursor_x += seg_w;
    }

    let _ = cr.restore();
}

fn draw_scaled_pixbuf(cr: &Context, pixbuf: &Pixbuf, x: f64, y: f64, w: f64, h: f64) {
    draw_scaled_pixbuf_alpha(cr, pixbuf, x, y, w, h, 1.0);
}

thread_local! {
    /// Pixbuf (by identity) + target pixel size -> that pixbuf already scaled to that size
    /// and converted to a Cairo surface. See draw_scaled_pixbuf_alpha for why.
    static SCALED_SURFACES: RefCell<HashMap<(usize, i32, i32), gtk::cairo::ImageSurface>> =
        RefCell::new(HashMap::new());
}

/// The pixbuf scaled to exactly `pw` x `ph` device pixels, as a Cairo surface, built once
/// per (pixbuf, size) and reused on every later frame.
fn scaled_surface(pixbuf: &Pixbuf, pw: i32, ph: i32) -> Option<gtk::cairo::ImageSurface> {
    let key = (pixbuf.as_ptr() as usize, pw, ph);
    if let Some(hit) = SCALED_SURFACES.with(|c| c.borrow().get(&key).cloned()) {
        return Some(hit);
    }
    let scaled = pixbuf.scale_simple(pw, ph, gdk_pixbuf::InterpType::Bilinear)?;
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, pw, ph).ok()?;
    {
        let cr = Context::new(&surface).ok()?;
        cr.set_source_pixbuf(&scaled, 0.0, 0.0);
        let _ = cr.paint();
    }
    SCALED_SURFACES.with(|c| c.borrow_mut().insert(key, surface.clone()));
    Some(surface)
}

/// Draws `pixbuf` into the logical rect (x, y, w, h). The previous version scaled the
/// pixbuf with cr.scale() and painted it via set_source_pixbuf on EVERY frame — which
/// makes Cairo convert the whole pixbuf to a fresh surface and resample it from its
/// full source size each time (the clock bar's background is 1679x122 drawn at ~1280x90).
/// GTK4 only records a DrawingArea's draw function and replays it later, so that work
/// never showed up when timing the draw function itself, but it is where the redraw
/// CPU went: this now resamples once per size, and each frame is a plain blit.
fn draw_scaled_pixbuf_alpha(cr: &Context, pixbuf: &Pixbuf, x: f64, y: f64, w: f64, h: f64, alpha: f64) {
    let (sx, sy) = cr.target().device_scale();
    let pw = (w * sx).round().max(1.0) as i32;
    let ph = (h * sy).round().max(1.0) as i32;
    let Some(surface) = scaled_surface(pixbuf, pw, ph) else {
        return;
    };
    surface.set_device_scale(sx, sy);
    let _ = cr.save();
    let _ = cr.set_source_surface(&surface, x, y);
    let _ = cr.paint_with_alpha(alpha);
    let _ = cr.restore();
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

/// Truncates `label` (adding "…" if needed) so `prefix + label + suffix` fits within
/// `max_width` at the given font/size. Windows drive letters are always exactly one
/// character, so the original never had to handle this — but Linux mount points can
/// be arbitrarily long ("/mnt/PortableSSD" already runs into the Total/Used/Free
/// block in the "Drive {label}:" title without this).
fn fit_label(cr: &Context, prefix: &str, label: &str, suffix: &str, font: &str, size: f64, max_width: f64) -> String {
    cr.select_font_face(font, FontSlant::Normal, FontWeight::Normal);
    cr.set_font_size(size);
    let width_of = |s: &str| cr.text_extents(s).map(|e| e.width()).unwrap_or(0.0);

    if width_of(&format!("{prefix}{label}{suffix}")) <= max_width {
        return label.to_string();
    }

    let mut truncated = String::new();
    for ch in label.chars() {
        let candidate = format!("{truncated}{ch}");
        if width_of(&format!("{prefix}{candidate}…{suffix}")) > max_width {
            break;
        }
        truncated = candidate;
    }
    format!("{truncated}…")
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    cr: &Context,
    text: &str,
    x: f64,
    y_top: f64,
    size: f64,
    align: Align,
    font: &str,
    color: Rgb,
    alpha: f64,
) {
    let _ = cr.save();
    cr.select_font_face(font, FontSlant::Normal, FontWeight::Normal);
    cr.set_font_size(size);
    set_source(cr, color, alpha);

    let Ok(extents) = cr.text_extents(text) else {
        cr.move_to(x, y_top + size);
        let _ = cr.show_text(text);
        let _ = cr.restore();
        return;
    };
    let draw_x = match align {
        Align::Left => x - extents.x_bearing(),
        Align::Center => x - extents.width() / 2.0 - extents.x_bearing(),
        Align::Right => x - extents.width() - extents.x_bearing(),
    };
    let draw_y = y_top - extents.y_bearing();

    cr.move_to(draw_x, draw_y);
    let _ = cr.show_text(text);
    let _ = cr.restore();
}

fn set_source(cr: &Context, rgb: Rgb, alpha: f64) {
    cr.set_source_rgba(
        rgb.0 as f64 / 255.0,
        rgb.1 as f64 / 255.0,
        rgb.2 as f64 / 255.0,
        alpha,
    );
}

fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;

    if bytes as f64 >= GIB {
        format!("{:.1}GB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.0}MB", bytes as f64 / MIB)
    } else {
        format!("{}B", bytes)
    }
}
