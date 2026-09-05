use chrono::{Datelike, Local, Timelike};
use gdk_pixbuf::Pixbuf;
use gtk::gdk::prelude::GdkCairoContextExt;
use gtk::cairo::{Context, FontSlant, FontWeight};
use gtk::prelude::*;
use gtk::{gdk, glib, Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const APP_ID: &str = "io.github.terminus_star.MassEffectHud";
const ASSET_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets");

const BAR_HEIGHT: i32 = 90;
const CPU_PANEL_W: i32 = 235;
const CPU_PANEL_H: i32 = 230;

#[derive(Clone)]
struct Assets {
    clock_bg: Pixbuf,
    cpu_bg: Pixbuf,
    core: Pixbuf,
    empty_core: Pixbuf,
    amd_logo: Pixbuf,
    intel_logo: Pixbuf,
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

#[derive(Clone, Copy, Default)]
struct CpuSnap {
    total: u64,
    idle: u64,
}

#[derive(Default)]
struct Stats {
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
    last_cpu: Vec<CpuSnap>,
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
        stats.refresh();
        stats
    }

    fn refresh(&mut self) {
        self.refresh_cpu();
        self.refresh_memory();
        self.cpu_ghz = read_cpu_ghz().unwrap_or(0.0);
        self.cpu_temp_c = read_cpu_temp_c();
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

fn read_cpu_temp_c() -> Option<f64> {
    let mut fallback: Option<f64> = None;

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
                return Some(c);
            }
            fallback = fallback.or(Some(c));
        }
    }

    fallback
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

fn main() -> glib::ExitCode {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}

fn build_ui(app: &Application) {
    install_css();

    let assets = Rc::new(Assets::load());
    let stats = Rc::new(RefCell::new(Stats::new()));

    let bar_area = create_bar_window(app, Rc::clone(&assets), Rc::clone(&stats));
    let cpu_area = create_cpu_window(app, Rc::clone(&assets), Rc::clone(&stats));

    let weak_bar = bar_area.downgrade();
    let weak_cpu = cpu_area.downgrade();
    let stats_for_timer = Rc::clone(&stats);

    glib::timeout_add_seconds_local(1, move || {
        stats_for_timer.borrow_mut().refresh();
        if let Some(area) = weak_bar.upgrade() {
            area.queue_draw();
        }
        if let Some(area) = weak_cpu.upgrade() {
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
    window.set_exclusive_zone(0);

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
    window.set_anchor(Edge::Right, true);
    window.set_margin(Edge::Bottom, BAR_HEIGHT + 12);
    window.set_margin(Edge::Right, 24);
    window.set_exclusive_zone(0);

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

    // y_top values below center the text block vertically in the 90px bar using the
    // font's actual ascent/descent (27.0/7.0 at this size, measured directly — Cairo/
    // FreeType metrics for "Slider" don't match the GDI+ metrics the original Rainmeter
    // skin was tuned against, so its Y=10 comes in noticeably high once ported as-is):
    // baseline = (BAR_HEIGHT + ascent - descent) / 2 = 55, and y_top = baseline + y_bearing
    // (y_bearing measured as -20.0 for this font/size) = 35.
    draw_text(cr, &day, w / 2.0 - w / 4.5, 35.0, font_size, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, month, w / 2.03, 35.0, font_size, Align::Center, font, COLOR_FONT, 1.0);
    draw_text(cr, &date, w / 2.03 - 40.0, 35.0, font_size, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &year, w / 2.03 + 40.0, 35.0, font_size, Align::Left, font, COLOR_FONT, 1.0);

    let time_x = w / 2.0 + w / 6.82;
    draw_text(cr, &hour_12, time_x, 35.0, font_size, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, colon, time_x + 2.0, 29.0, font_size, Align::Center, font, COLOR_FONT, 1.0);
    draw_text(cr, &minute, time_x + 5.0, 35.0, font_size, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &second, time_x + 97.0, 38.0, font_size / 2.1, Align::Center, font, COLOR_FONT, 1.0);
    draw_text(cr, am_pm, time_x + 97.0, 56.0, font_size / 2.1, Align::Center, font, COLOR_FONT, 1.0);
}

fn draw_cpu_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    draw_scaled_pixbuf(cr, &assets.cpu_bg, 0.0, 0.0, CPU_PANEL_W as f64, CPU_PANEL_H as f64);

    let logo = match stats.cpu_vendor {
        CpuVendor::Intel => &assets.intel_logo,
        CpuVendor::Amd | CpuVendor::Unknown => &assets.amd_logo,
    };
    draw_scaled_pixbuf(cr, logo, 19.0, 61.0, 32.0, 32.0);

    let font = "Slider";
    draw_text(cr, "CPU:", 20.0, 30.0, 13.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, "CPU Speed:", 150.0, 24.0, 8.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, "Total RAM:", 150.0, 34.0, 8.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, "Total Swap:", 150.0, 44.0, 8.0, Align::Right, font, COLOR_FONT, 1.0);

    draw_text(cr, &format!("{:.2} Ghz", stats.cpu_ghz), 198.0, 24.0, 8.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_bytes(stats.mem_total), 194.0, 34.0, 8.0, Align::Right, font, COLOR_FONT, 1.0);
    draw_text(cr, &format_bytes(stats.swap_total), 194.0, 44.0, 8.0, Align::Right, font, COLOR_FONT, 1.0);

    draw_core_cluster(cr, assets, stats);

    draw_text(cr, "CPU Temperature", 22.0, 99.0, 9.0, Align::Left, font, COLOR_FONT, 1.0);
    let temp_c = stats.cpu_temp_c.unwrap_or(0.0);
    let temp_label = if stats.cpu_temp_c.is_some() {
        format!("{temp_c:.0} C")
    } else {
        "N/A".to_string()
    };
    draw_text(cr, &temp_label, 68.0, 114.0, 11.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_bar(cr, 72.0, 114.0, 125.0, 19.0, (temp_c / 100.0).clamp(0.0, 1.0));

    draw_text(cr, "Physical Memory", 22.0, 135.0, 9.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.0}%", stats.mem_percent), 68.0, 151.0, 11.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_bar(cr, 72.0, 151.0, 125.0, 19.0, (stats.mem_percent / 100.0).clamp(0.0, 1.0));

    draw_text(cr, "Virtual Memory", 22.0, 171.0, 9.0, Align::Left, font, COLOR_FONT, 1.0);
    draw_text(cr, &format!("{:.0}%", stats.swap_percent), 68.0, 187.0, 11.0, Align::Right, font, COLOR_BAR, 1.0);
    draw_bar(cr, 72.0, 187.0, 125.0, 19.0, (stats.swap_percent / 100.0).clamp(0.0, 1.0));
}

fn draw_core_cluster(cr: &Context, assets: &Assets, stats: &Stats) {
    let y = 60.0;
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
        draw_round_meter(cr, center_x, 75.0, pct.clamp(0.0, 1.0));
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

fn draw_scaled_pixbuf(cr: &Context, pixbuf: &Pixbuf, x: f64, y: f64, w: f64, h: f64) {
    let _ = cr.save();
    cr.translate(x, y);
    cr.scale(w / pixbuf.width() as f64, h / pixbuf.height() as f64);
    cr.set_source_pixbuf(pixbuf, 0.0, 0.0);
    let _ = cr.paint();
    let _ = cr.restore();
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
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
