//! The "me1" visual style of the HUD: the same panels, positions, hit areas and behaviour as the classic style, drawn
//! after Mass Effect 1's own HUD on top of the same panel backgrounds. Only DRAWING lives here; lib.rs calls these
//! functions from the matching classic ones when `Assets::style` is `HudStyle::Me1`, so both styles share every
//! geometry constant (the MEDIA_* rectangles, the storage button columns, ...) and cannot drift apart.
//!
//! Where the values come from (the game's files stay private; only the numbers are here):
//! - panel body: the same background image as classic, drawn with the same call at the same rect, so only the content
//!   differs. Assets::load_with swaps in a private higher-resolution render of the game's art from
//!   `~/.local/share/normandy-shell/me1-art/` when one is installed. The earlier procedural info-bar plate (`plate`)
//!   is kept for the render_hud_compare preview only, so it is compiled in tests only.
//! - text #8CDBDC, small labels #99CCCC, titles #DAFCFC, lines #7DD3E8 (survey 3.2 "HUD text colours").
//! - bars: the squad health bar's recipe (crops/squad_health_bar_full.png): thin, square ended, a gradient that ends
//!   in a 2.5 px bright leading edge, the track a dark navy (#012343 a0.60, the stat-bar track, 1 px #818BA4 a0.486).
//! - buttons, hover and selection: the loot screen's buttons (loot/elements.md): centre radial #184867 -> #2E95C0,
//!   hairline #00CCFF, end caps #246997 -> #84C6E1; hover orange (#BA4A01 -> #FE944E, frame #FF9C5B, label white);
//!   selected cyan (caps #479BD1 -> #BCDFED, centre #0D2637, label white, text #99FFFF).
//! - fonts: titles "Biomass_jpn", body "Tigensu_jpn" (fallback "Slider" when the game fonts are not installed).

use super::*;
use gtk::cairo::{Format, ImageSurface, LinearGradient};
use std::sync::OnceLock;

// ---- palette (see the module comment for the sources) ----
const TEXT: Rgb = Rgb(0x8C, 0xDB, 0xDC);
const TITLE: Rgb = Rgb(0xDA, 0xFC, 0xFC);
const LABEL: Rgb = Rgb(0x99, 0xCC, 0xCC);
const LINE: Rgb = Rgb(0x7D, 0xD3, 0xE8);
const HOVER: Rgb = Rgb(0xFF, 0x9C, 0x5B);
const SELECTED: Rgb = Rgb(0x99, 0xFF, 0xFF);
const MENU_TEXT: Rgb = Rgb(0x31, 0x99, 0xC6);
const ACTIVE_GREEN: Rgb = Rgb(0x50, 0xE2, 0x80);
const SHIELD_BLUE: Rgb = Rgb(0x50, 0xB0, 0xF5);
/// The ME1 disabled text colour is #666666; that is 3.4:1 on the plate, so it is lightened (contrast bump).
const DISABLED_TEXT: Rgb = Rgb(0x8A, 0x9A, 0x9A);
#[cfg(test)]
const PLATE: Rgb = Rgb(0x0A, 0x10, 0x2C);
#[cfg(test)]
const PLATE_ALPHA: f64 = 0.90;
const TRACK: Rgb = Rgb(0x01, 0x23, 0x43);
const TRACK_RIM: Rgb = Rgb(0x81, 0x8B, 0xA4);
/// "CPU / upload / VRAM" use the shield blue, "RAM / download / CPU" the activated green; orange stays for hover.
pub(crate) const SERIES_A: Rgb = ACTIVE_GREEN;
pub(crate) const SERIES_B: Rgb = SHIELD_BLUE;

// ---- fonts ----

/// True when fontconfig resolves `family` to something other than its default fallback face: the name is measured
/// against a family that cannot exist, and two different widths mean the family is really installed.
fn font_installed(family: &str) -> bool {
    let Ok(surface) = ImageSurface::create(Format::ARgb32, 1, 1) else { return false };
    let Ok(cr) = Context::new(&surface) else { return false };
    let probe = "Mmmmmm iiiii 0123456 WWWW";
    measure_text_width(&cr, probe, family, 20.0) != measure_text_width(&cr, probe, "NoSuchFamily-normandy", 20.0)
}

fn pick(preferred: &'static str) -> &'static str {
    if font_installed(preferred) { preferred } else { "Slider" }
}

/// Body font: Tigensu_jpn, or Slider (nearly the same design) when it is not installed.
fn body() -> &'static str {
    static F: OnceLock<&'static str> = OnceLock::new();
    F.get_or_init(|| pick("Tigensu_jpn"))
}

/// Title font: Biomass_jpn, or Slider when it is not installed.
fn title_font() -> &'static str {
    static F: OnceLock<&'static str> = OnceLock::new();
    F.get_or_init(|| pick("Biomass_jpn"))
}

fn text(cr: &Context, s: &str, x: f64, y: f64, size: f64, align: Align, color: Rgb) {
    draw_text(cr, s, x, y, size, align, body(), color, 1.0);
}

/// A title: Biomass in capitals (the game's titles and button labels are all capitals).
fn title(cr: &Context, s: &str, x: f64, y: f64, size: f64, align: Align, color: Rgb) {
    draw_text(cr, &s.to_uppercase(), x, y, size, align, title_font(), color, 1.0);
}

/// Text centred (both ways, by its ink) in `rect`.
fn centered_title(cr: &Context, s: &str, rect: (f64, f64, f64, f64), size: f64, color: Rgb) {
    let s = s.to_uppercase();
    cr.select_font_face(title_font(), gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
    cr.set_font_size(size);
    let ink_h = cr.text_extents(&s).map(|e| e.height()).unwrap_or(size * 0.7);
    draw_text(cr, &s, rect.0 + rect.2 / 2.0, rect.1 + (rect.3 - ink_h) / 2.0, size, Align::Center, title_font(), color, 1.0);
}

// ---- shared pieces ----

fn rgba(cr: &Context, Rgb(r, g, b): Rgb, a: f64) {
    cr.set_source_rgba(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, a);
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let m = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round().clamp(0.0, 255.0) as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

// The procedural plate below (sides L/R/T/B, the per-size cache, the smoothstep falloff) is only used by the
// render_hud_compare preview now that the panels draw their background images, hence #[cfg(test)].
#[cfg(test)]
const L: u8 = 1;
#[cfg(test)]
const R: u8 = 2;
#[cfg(test)]
const T: u8 = 4;
#[cfg(test)]
const B: u8 = 8;

#[cfg(test)]
thread_local! {
    /// (device width, device height, feather x * 10, feather y * 10, sides) -> the rendered plate.
    static PLATES: RefCell<HashMap<(i32, i32, i32, i32, u8), ImageSurface>> = RefCell::new(HashMap::new());
}

#[cfg(test)]
fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The HUD's panel body: a navy-black shade whose alpha falls off smoothly over `fx` / `fy` logical px at the chosen
/// `sides` (the others stay solid, e.g. the clock bar's bottom, which is the screen edge). No rim, like the game's
/// info-bar plate. Rendered once per size at device resolution and blitted afterwards.
#[cfg(test)]
pub(crate) fn plate(cr: &Context, (x, y, w, h): (f64, f64, f64, f64), fx: f64, fy: f64, sides: u8) {
    let (sx, sy) = cr.target().device_scale();
    let (pw, ph) = ((w * sx).round().max(1.0) as i32, (h * sy).round().max(1.0) as i32);
    let key = (pw, ph, (fx * 10.0) as i32, (fy * 10.0) as i32, sides);
    let surface = PLATES.with(|c| c.borrow().get(&key).cloned()).or_else(|| {
        let mut surface = ImageSurface::create(Format::ARgb32, pw, ph).ok()?;
        let stride = surface.stride() as usize;
        {
            let mut data = surface.data().ok()?;
            for j in 0..ph as usize {
                let ly = (j as f64 + 0.5) / sy;
                let dy = [(T, ly), (B, h - ly)].iter().filter(|(s, _)| sides & s != 0).map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
                let fy_amount = if dy.is_finite() { smoothstep(dy / fy.max(0.1)) } else { 1.0 };
                for i in 0..pw as usize {
                    let lx = (i as f64 + 0.5) / sx;
                    let dx = [(L, lx), (R, w - lx)].iter().filter(|(s, _)| sides & s != 0).map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
                    let fx_amount = if dx.is_finite() { smoothstep(dx / fx.max(0.1)) } else { 1.0 };
                    let a = PLATE_ALPHA * fx_amount * fy_amount;
                    let px = &mut data[j * stride + i * 4..j * stride + i * 4 + 4];
                    // premultiplied BGRA (little-endian ARGB32)
                    px[0] = (PLATE.2 as f64 * a).round() as u8;
                    px[1] = (PLATE.1 as f64 * a).round() as u8;
                    px[2] = (PLATE.0 as f64 * a).round() as u8;
                    px[3] = (255.0 * a).round() as u8;
                }
            }
        }
        PLATES.with(|c| c.borrow_mut().insert(key, surface.clone()));
        Some(surface)
    });
    let Some(surface) = surface else { return };
    surface.set_device_scale(sx, sy);
    let _ = cr.save();
    let _ = cr.set_source_surface(&surface, x, y);
    let _ = cr.paint();
    let _ = cr.restore();
}

/// A 1 px horizontal HUD line (#7DD3E8) from x0 to x1 at row y, at `alpha`.
fn hline(cr: &Context, x0: f64, x1: f64, y: f64, alpha: f64) {
    let _ = cr.save();
    rgba(cr, LINE, alpha);
    cr.rectangle(x0, y, x1 - x0, 1.0);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// A thin square-ended bar on its dark track. The fill is the squad-health-bar recipe: it darkens towards its start
/// and ends in a 2.5 px bright leading edge. `value` 0..1 runs left to right.
pub(crate) fn bar(cr: &Context, x: f64, y: f64, w: f64, h: f64, value: f64, color: Rgb) {
    track(cr, x, y, w, h);
    fill(cr, x + 1.0, y + 1.0, w - 2.0, h - 2.0, value, color);
}

fn track(cr: &Context, x: f64, y: f64, w: f64, h: f64) {
    let _ = cr.save();
    rgba(cr, TRACK_RIM, 0.486);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
    rgba(cr, TRACK, 0.85);
    cr.rectangle(x + 1.0, y + 1.0, w - 2.0, h - 2.0);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// The fill alone, inside an already drawn track.
fn fill(cr: &Context, x: f64, y: f64, w: f64, h: f64, value: f64, color: Rgb) {
    let fw = (w * value.clamp(0.0, 1.0)).max(0.0);
    if fw < 0.5 || h <= 0.0 {
        return;
    }
    let _ = cr.save();
    let g = LinearGradient::new(x, 0.0, x + fw, 0.0);
    let dark = mix(color, TRACK, 0.55);
    for (offset, c) in [(0.0, dark), (1.0, color)] {
        g.add_color_stop_rgba(offset, c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0, 1.0);
    }
    let _ = cr.set_source(&g);
    cr.rectangle(x, y, fw, h);
    let _ = cr.fill();
    // the leading edge
    let edge = 2.5_f64.min(fw);
    rgba(cr, mix(color, Rgb(255, 255, 255), 0.6), 1.0);
    cr.rectangle(x + fw - edge, y, edge, h);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// A vertical track with a fill from the bottom and the bright edge at its top end.
fn vertical_fill(cr: &Context, x: f64, y: f64, w: f64, h: f64, value: f64, color: Rgb) {
    let fh = (h * value.clamp(0.0, 1.0)).max(0.0);
    if fh < 0.5 {
        return;
    }
    let _ = cr.save();
    let g = LinearGradient::new(0.0, y + h, 0.0, y + h - fh);
    let dark = mix(color, TRACK, 0.55);
    for (offset, c) in [(0.0, dark), (1.0, color)] {
        g.add_color_stop_rgba(offset, c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0, 1.0);
    }
    let _ = cr.set_source(&g);
    cr.rectangle(x, y + h - fh, w, fh);
    let _ = cr.fill();
    let edge = 2.5_f64.min(fh);
    rgba(cr, mix(color, Rgb(255, 255, 255), 0.6), 1.0);
    cr.rectangle(x, y + h - fh, w, edge);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// One bar of the row `y..y+17` the classic bars occupy, thickness `th`, centred.
fn row_bar(cr: &Context, x: f64, y: f64, w: f64, value: f64, color: Rgb) {
    bar(cr, x, y + 4.5, w, 8.0, value, color);
}

/// Two thin bars stacked in the 17 px row (top series, bottom series).
fn row_dual_bar(cr: &Context, x: f64, y: f64, w: f64, top: (f64, Rgb), bottom: (f64, Rgb)) {
    bar(cr, x, y + 1.0, w, 7.0, top.0, top.1);
    bar(cr, x, y + 9.0, w, 7.0, bottom.0, bottom.1);
}

fn ring_meter(cr: &Context, cx: f64, cy: f64, radius: f64, value: f64, color: Rgb) {
    let _ = cr.save();
    cr.set_line_cap(gtk::cairo::LineCap::Butt);
    cr.set_line_width(3.0);
    rgba(cr, TRACK_RIM, 0.45);
    cr.new_sub_path();
    cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
    let _ = cr.stroke();
    let start = -std::f64::consts::FRAC_PI_2;
    let sweep = std::f64::consts::TAU * value.clamp(0.0, 1.0);
    if sweep > 0.01 {
        set_source(cr, color, 1.0);
        cr.new_sub_path();
        cr.arc(cx, cy, radius, start, start + sweep);
        let _ = cr.stroke();
        // the bright leading edge: 2.5 px of arc at the end
        let edge = (2.5 / radius).min(sweep);
        set_source(cr, mix(color, Rgb(255, 255, 255), 0.6), 1.0);
        cr.new_sub_path();
        cr.arc(cx, cy, radius, start + sweep - edge, start + sweep);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
}

// ---- the five panels ----

pub fn draw_clock_bar(cr: &Context, width: i32, height: i32, assets: &Assets, _stats: &Stats) {
    let w = width as f64;
    // the background exactly as classic draws it (a private hi-res game render when installed, see Assets::load_with)
    draw_scaled_pixbuf(cr, assets.clock_bg(), 0.0, 0.0, w, height as f64);

    let now = Local::now();
    let day = now.format("%A").to_string();
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][now.month0() as usize];
    let date = format!("{:02}", now.day());
    let year = now.year().to_string();
    let hour_12 = format!("{:02}", now.hour12().1);
    let minute = format!("{:02}", now.minute());
    let second = format!("{:02}", now.second());
    let am_pm = if now.hour12().0 { "PM" } else { "AM" };
    // popup.conf clock_seconds off: no seconds figure and a steady colon (as in the classic bar)
    let show_seconds = assets.clock_seconds();
    let colon = if !show_seconds || now.second() % 2 == 0 { ":" } else { "" };

    // Same anchors as the classic bar, so the text sits on the same line above the panel that can cover the
    // bottom 40 px. The date row is body text, the time is the title colour.
    let size = 29.0;
    text(cr, &day, w / 2.0 - w / 4.5, 17.0, size, Align::Left, TEXT);
    text(cr, month, w / 2.03, 17.0, size, Align::Center, TEXT);
    text(cr, &date, w / 2.03 - 40.0, 17.0, size, Align::Right, TEXT);
    text(cr, &year, w / 2.03 + 40.0, 17.0, size, Align::Left, TEXT);

    let time_x = w / 2.0 + w / 6.82;
    text(cr, &hour_12, time_x, 17.0, size, Align::Right, TITLE);
    text(cr, colon, time_x + 2.0, 21.5, size, Align::Center, TITLE);
    text(cr, &minute, time_x + 5.0, 17.0, size, Align::Left, TITLE);
    if show_seconds {
        text(cr, &second, time_x + 85.0, 19.0, size / 2.1, Align::Center, LABEL);
        text(cr, am_pm, time_x + 85.0, 31.0, size / 2.1, Align::Center, LABEL);
    } else {
        // AM/PM alone, centred in the span the two stacked lines share (the classic bar does the same)
        text(cr, am_pm, time_x + 85.0, 25.0, size / 2.1, Align::Center, LABEL);
    }
    // a hairline under the text row, the HUD's line colour
    hline(cr, w / 2.0 - w / 4.5, w / 2.0 + w / 6.82 + 100.0, 50.0, 0.55);
}

pub fn draw_cpu_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    draw_scaled_pixbuf(cr, assets.cpu_bg(), 0.0, 0.0, CPU_PANEL_W as f64, CPU_PANEL_H as f64);

    let logo = match stats.cpu_vendor {
        CpuVendor::Intel => &assets.intel_logo,
        CpuVendor::Amd | CpuVendor::Unknown => &assets.amd_logo,
    };
    let (lx, ly, lw, lh) = crate::CPU_LOGO_RECT; // same spot as classic: clicking it switches the style
    draw_scaled_pixbuf(cr, logo, lx, ly, lw, lh);

    title(cr, "APU:", 20.0, 32.0, 11.0, Align::Left, TITLE);
    text(cr, "Power Drain:", 150.0, 39.0, 10.0, Align::Right, LABEL);

    let total_ram = if stats.vram_total > 0 {
        format!("{}GB+{}GB", gib_label(stats.vram_total), gib_label(stats.mem_total))
    } else {
        format_bytes(stats.mem_total)
    };
    text(cr, &total_ram, 198.0, 26.0, 10.0, Align::Right, TEXT);
    let total_ram_x = 198.0 - measure_text_width(cr, &total_ram, body(), 10.0) - 4.0;
    text(cr, "Total RAM:", total_ram_x, 26.0, 10.0, Align::Right, LABEL);
    let power_label = match stats.power_watts {
        Some(w) => format!("{w:.1} W"),
        None => "N/A".to_string(),
    };
    text(cr, &power_label, 198.0, 39.0, 10.0, Align::Right, TEXT);

    let freq_label = "CPU/GPU Frequency:";
    text(cr, freq_label, 22.0, 52.0, 10.0, Align::Left, LABEL);
    let mut freq_x = 22.0 + measure_text_width(cr, freq_label, body(), 10.0) + 4.0;
    let cpu_clock = format!("{:.2}GHz", stats.cpu_ghz);
    text(cr, &cpu_clock, freq_x, 53.5, 8.0, Align::Left, SERIES_A);
    freq_x += measure_text_width(cr, &cpu_clock, body(), 8.0) + 3.0;
    if let Some(ghz) = stats.gpu_ghz {
        text(cr, &format!("{:.2}GHz", ghz), freq_x, 53.5, 8.0, Align::Left, SERIES_B);
    }
    // (No separator lines: the classic background drawn underneath already carries the panel's divider.)
    draw_core_cluster(cr, stats);

    text(cr, "CPU/GPU Usage (%)", 22.0, 106.0, 11.0, Align::Left, TEXT);
    text(cr, &format!("{:.1}", stats.cpu_percent), 68.0, 122.0, 8.0, Align::Right, SERIES_A);
    text(cr, &format!("{:.1}", stats.gpu_percent.unwrap_or(0.0)), 68.0, 131.0, 8.0, Align::Right, SERIES_B);
    row_dual_bar(
        cr, 72.0, 120.0, 125.0,
        ((stats.cpu_percent / 100.0).clamp(0.0, 1.0), SERIES_A),
        ((stats.gpu_percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0), SERIES_B),
    );

    text(cr, "CPU/GPU Temperature (\u{b0}C)", 22.0, 138.0, 11.0, Align::Left, TEXT);
    text(cr, &format!("{:.1}", stats.cpu_temp_c.unwrap_or(0.0)), 68.0, 154.0, 8.0, Align::Right, SERIES_A);
    text(cr, &format!("{:.1}", stats.gpu_temp_c.unwrap_or(0.0)), 68.0, 163.0, 8.0, Align::Right, SERIES_B);
    row_dual_bar(
        cr, 72.0, 152.0, 125.0,
        (temp_bar_fill(stats.cpu_temp_c), SERIES_A),
        (temp_bar_fill(stats.gpu_temp_c), SERIES_B),
    );

    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let memory_label = "Memory Usage (GiB)";
    text(cr, memory_label, 22.0, 170.0, 11.0, Align::Left, TEXT);
    let memory_used = stats.vram_used + stats.mem_used;
    let memory_total = stats.vram_total + stats.mem_total;
    text(
        cr, &format!(":{}/{}", gib_label(memory_used), gib_label(memory_total)),
        22.0 + measure_text_width(cr, memory_label, body(), 11.0) + 1.0, 171.0, 9.0, Align::Left, TEXT,
    );
    let gpu_mem_used = stats.vram_used + stats.gtt_used.unwrap_or(0);
    text(cr, &format!("{:.1}", gpu_mem_used as f64 / GIB), 68.0, 186.0, 8.0, Align::Right, SERIES_B);
    let cpu_ram_used = stats.mem_used.saturating_sub(stats.gtt_used.unwrap_or(0));
    text(cr, &format!("{:.1}", cpu_ram_used as f64 / GIB), 68.0, 195.0, 8.0, Align::Right, SERIES_A);
    let combined_total = (stats.vram_used + stats.mem_total).max(1) as f64;
    let vram_frac = stats.vram_used as f64 / combined_total;
    let ram_used_frac = stats.mem_used as f64 / combined_total;

    // one thin track, VRAM then RAM used, side by side (the free part stays dark)
    let (bx, by, bw, bh) = (72.0, 184.0 + 4.5, 125.0, 8.0);
    track(cr, bx, by, bw, bh);
    let (ix, iw) = (bx + 1.0, bw - 2.0);
    fill(cr, ix, by + 1.0, iw * vram_frac, bh - 2.0, 1.0, SERIES_B);
    fill(cr, ix + iw * vram_frac, by + 1.0, iw * ram_used_frac, bh - 2.0, 1.0, SERIES_A);
    if let Some(gtt) = stats.gtt_used {
        // GTT (GPU use of system RAM): the top half of the RAM chunk in the VRAM colour, starting where VRAM ends
        let gtt_frac = (gtt as f64 / combined_total).min(ram_used_frac);
        fill(cr, ix + iw * vram_frac, by + 1.0, iw * gtt_frac, (bh - 2.0) / 2.0, 1.0, SERIES_B);
    }
    // free RAM: an unlabelled figure and a text-coloured underline under the free part of the bar
    text(cr, &format!("{:.1}", stats.mem_total.saturating_sub(stats.mem_used) as f64 / GIB), 46.0, 190.5, 8.0, Align::Right, TITLE);
    let free_start_x = ix + iw * (vram_frac + ram_used_frac).clamp(0.0, 1.0);
    let _ = cr.save();
    set_source(cr, TITLE, 1.0);
    cr.rectangle(free_start_x, by + bh + 1.5, (ix + iw - free_start_x).max(0.0), 1.0);
    let _ = cr.fill();
    let _ = cr.restore();
}

fn draw_core_cluster(cr: &Context, stats: &Stats) {
    let y = 66.0;
    for i in 0..4 {
        let cx = 70.0 + i as f64 * 37.0;
        let active = i < stats.cpu_count.max(1).min(4);
        if active {
            let pct = stats.core_percent.get(i).copied().unwrap_or(stats.cpu_percent) / 100.0;
            ring_meter(cr, cx, y + 15.0, 11.0, pct, SERIES_B);
            let _ = cr.save();
            set_source(cr, LINE, 1.0);
            cr.rectangle(cx - 3.0, y + 15.0 - 3.0, 6.0, 6.0);
            let _ = cr.fill();
            let _ = cr.restore();
        } else {
            ring_meter(cr, cx, y + 15.0, 11.0, 0.0, SERIES_B);
        }
    }
}

pub fn draw_storage_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    draw_scaled_pixbuf(cr, assets.storage_bg(), 0.0, 0.0, CPU_PANEL_W as f64, CPU_PANEL_H as f64);

    let Some(drive) = stats.drives.first() else {
        title(cr, "Storage:", 35.0, 32.0, 13.0, Align::Left, TITLE);
        text(cr, "No drives found", 35.0, 70.0, 10.0, Align::Left, TEXT);
        return;
    };
    let selected = stats.selected_drive.min(stats.drives.len() - 1);
    let drive = stats.drives.get(selected).unwrap_or(drive);

    // the same 88 px for the name as the classic title (the capitals are wider, so the size is smaller)
    let title_label = fit_label_in(cr, &drive.label, title_font(), 13.0, 88.0);
    title(cr, &format!("{title_label}:"), 35.0, 32.0, 13.0, Align::Left, TITLE);

    for (label, y) in [("Total:", 26.0), ("Used:", 39.0), ("Free:", 52.0)] {
        text(cr, label, 165.0, y, 10.0, Align::Right, LABEL);
    }
    text(cr, &format_bytes(drive.total), 213.0, 26.0, 10.0, Align::Right, TEXT);
    text(cr, &format_bytes(drive.used), 213.0, 39.0, 10.0, Align::Right, TEXT);
    text(cr, &format_bytes(drive.free), 213.0, 52.0, 10.0, Align::Right, TEXT);

    let logo_idx = stats.logo_presets.get(&drive.label).copied().unwrap_or(0).min(3);
    draw_scaled_pixbuf(cr, &assets.storage_logo_icons[logo_idx], LOGO_ICON_X, LOGO_ICON_Y, LOGO_ICON_SIZE, LOGO_ICON_SIZE);
    for (i, &x) in DRIVE_BUTTON_X.iter().enumerate() {
        if i >= stats.drives.len() {
            continue;
        }
        icon_tab(cr, x, DRIVE_BUTTON_Y, DRIVE_BUTTON_SIZE, i == selected);
        let alpha = if i == selected { 1.0 } else { 0.8 };
        draw_scaled_pixbuf_alpha(cr, &assets.storage_drive_button, x + 3.0, DRIVE_BUTTON_Y + 3.0, DRIVE_BUTTON_SIZE - 6.0, DRIVE_BUTTON_SIZE - 6.0, alpha);
    }

    let (row_label, row_value, row_fill) = match (drive.temp_c, drive.health) {
        (Some(c), _) => ("Temperature".to_string(), format!("{c:.0} C"), (c / 100.0).clamp(0.0, 1.0)),
        (None, Some(health)) => health_row(&health, drive.total),
        (None, None) => ("Temperature".to_string(), "N/A".to_string(), 0.0),
    };
    text(cr, &row_label, 37.0, 106.0, 11.0, Align::Left, TEXT);
    text(cr, &row_value, 83.0, 120.0, 13.0, Align::Right, SERIES_A);
    row_bar(cr, 87.0, 120.0, 125.0, row_fill, SERIES_A);

    text(cr, "Capacity Used", 37.0, 138.0, 11.0, Align::Left, TEXT);
    text(cr, &format!("{:.0}%", drive.used_percent), 83.0, 152.0, 13.0, Align::Right, SERIES_A);
    row_bar(cr, 87.0, 152.0, 125.0, (drive.used_percent / 100.0).clamp(0.0, 1.0), SERIES_A);

    text(cr, "Access Rate", 37.0, 170.0, 11.0, Align::Left, TEXT);
    let combined_bps = drive.read_bps + drive.write_bps;
    text(cr, &format_rate(combined_bps), 83.0, 184.0, 13.0, Align::Right, SERIES_A);
    row_bar(cr, 87.0, 184.0, 125.0, (combined_bps / (200.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0), SERIES_A);
}

/// `fit_label` for a string with no prefix: truncated with an ellipsis so `label + ":"` fits `max_width`.
fn fit_label_in(cr: &Context, label: &str, font: &str, size: f64, max_width: f64) -> String {
    let upper = label.to_uppercase();
    let fitted = fit_label(cr, "", &upper, ":", font, size, max_width);
    if fitted == upper { label.to_string() } else { fitted }
}

/// The inventory's icon tab: a 32 px square, #194C65 with a 1 px #288DBA frame; selected is the cyan #54899B -> #92B9C2
/// (a0.4) with a #B5EFF5 frame. (Hover orange is not drawn: the storage panel tracks no pointer position.)
fn icon_tab(cr: &Context, x: f64, y: f64, size: f64, selected: bool) {
    let _ = cr.save();
    if selected {
        let g = LinearGradient::new(0.0, y, 0.0, y + size);
        g.add_color_stop_rgba(0.0, 0x92 as f64 / 255.0, 0xB9 as f64 / 255.0, 0xC2 as f64 / 255.0, 0.55);
        g.add_color_stop_rgba(1.0, 0x54 as f64 / 255.0, 0x89 as f64 / 255.0, 0x9B as f64 / 255.0, 0.55);
        let _ = cr.set_source(&g);
    } else {
        rgba(cr, Rgb(0x19, 0x4C, 0x65), 0.9);
    }
    cr.rectangle(x, y, size, size);
    let _ = cr.fill();
    set_source(cr, if selected { Rgb(0xB5, 0xEF, 0xF5) } else { Rgb(0x28, 0x8D, 0xBA) }, 1.0);
    cr.set_line_width(1.0);
    cr.rectangle(x + 0.5, y + 0.5, size - 1.0, size - 1.0);
    let _ = cr.stroke();
    let _ = cr.restore();
}

pub fn draw_network_panel(cr: &Context, assets: &Assets, stats: &Stats) {
    draw_scaled_pixbuf(cr, assets.network_bg(), 0.0, 0.0, NET_PANEL_W as f64, NET_PANEL_H as f64);

    // the graph's grid: the HUD line colour, faint, in place of the grid PNG
    let _ = cr.save();
    rgba(cr, LINE, 0.22);
    for i in 0..=4 {
        cr.rectangle(NET_GRAPH_X, NET_GRAPH_Y + (NET_GRAPH_H - 1.0) * i as f64 / 4.0, NET_GRAPH_W, 1.0);
    }
    for i in 0..=10 {
        cr.rectangle(NET_GRAPH_X + (NET_GRAPH_W - 1.0) * i as f64 / 10.0, NET_GRAPH_Y, 1.0, NET_GRAPH_H);
    }
    let _ = cr.fill();
    let _ = cr.restore();

    legend_dash(cr, 100.0, 34.0, SERIES_B);
    text(cr, "Upload:", 125.0, 28.0, 12.0, Align::Left, TEXT);
    text(cr, &format_rate(stats.upload_bps), 285.0, 28.0, 12.0, Align::Right, TITLE);

    network_graph(cr, &stats.upload_history, SERIES_B, true);
    network_graph(cr, &stats.download_history, SERIES_A, false);

    text(cr, "Download:", 15.0, 106.0, 12.0, Align::Left, TEXT);
    text(cr, &format_rate(stats.download_bps), 195.0, 106.0, 12.0, Align::Right, TITLE);
    legend_dash(cr, 205.0, 112.0, SERIES_A);
}

fn legend_dash(cr: &Context, x: f64, y: f64, color: Rgb) {
    let _ = cr.save();
    set_source(cr, color, 1.0);
    cr.rectangle(x, y - 1.0, 18.0, 3.0);
    let _ = cr.fill();
    let _ = cr.restore();
}

fn network_graph(cr: &Context, history: &VecDeque<f64>, color: Rgb, flip_from_top: bool) {
    if history.len() < 2 {
        return;
    }
    let max = history.iter().cloned().fold(0.0_f64, f64::max).max(4096.0);
    let _ = cr.save();
    set_source(cr, color, 0.95);
    cr.set_line_width(1.2);
    cr.set_line_join(gtk::cairo::LineJoin::Miter);
    let step = NET_GRAPH_W / (NET_HISTORY_LEN.max(2) - 1) as f64;
    let start_index = NET_HISTORY_LEN - history.len();
    for (i, &value) in history.iter().enumerate() {
        let fraction = (value / max).clamp(0.0, 1.0);
        let x = NET_GRAPH_X + (start_index + i) as f64 * step;
        let y = if flip_from_top { NET_GRAPH_Y + fraction * NET_GRAPH_H } else { NET_GRAPH_Y + NET_GRAPH_H - fraction * NET_GRAPH_H };
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

// ---- the media widget ----

/// Which end of a loot button is cut at 45 degrees: the left end of a row (Prev), the right end (Next), none (Play).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Ends {
    Straight,
    Left,
    Right,
}

/// The state of a loot-screen button: normal cyan, hover orange, selected (also while pressed) light cyan.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Btn {
    Normal,
    Hover,
    Selected,
}

fn vertical_gradient(cr: &Context, y: f64, h: f64, stops: &[(f64, Rgb, f64)]) {
    let g = LinearGradient::new(0.0, y, 0.0, y + h);
    for &(o, c, a) in stops {
        g.add_color_stop_rgba(o, c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0, a);
    }
    let _ = cr.set_source(&g);
}

/// The loot screen's push button at the widget's size: a centre that is dark in the middle and lighter at the top and
/// bottom, a hairline frame and two end caps (the game's caps are 17.8 px on a 321 px button; here 6 px).
pub(crate) fn loot_button(cr: &Context, rect: (f64, f64, f64, f64), label: &str, state: Btn, enabled: bool, ends: Ends) {
    let (x, y, w, h) = rect;
    let cap = 6.0;
    // the cut ends: 45 degrees, the bottom corner removed, depth = the height (as in the classic Prev / Next sprites)
    let cut = h.min(w);
    let (cut_l, cut_r) = (if ends == Ends::Left { cut } else { 0.0 }, if ends == Ends::Right { cut } else { 0.0 });
    let outline = |inset: f64| {
        // top-left, top-right, bottom-right, bottom-left; `inset` pulls the straight sides in (for the hairline)
        cr.new_path();
        cr.move_to(x + inset, y + inset);
        cr.line_to(x + w - inset, y + inset);
        cr.line_to(x + w - cut_r - if cut_r > 0.0 { 0.0 } else { inset }, y + h - inset);
        cr.line_to(x + cut_l + if cut_l > 0.0 { 0.0 } else { inset }, y + h - inset);
        cr.close_path();
    };
    let _ = cr.save();
    let alpha = if enabled { 1.0 } else { MEDIA_DISABLED_ALPHA };
    let (centre_in, centre_out, cap_a, cap_b, frame, label_color) = match state {
        Btn::Normal => (Rgb(0x18, 0x48, 0x67), Rgb(0x2E, 0x95, 0xC0), Rgb(0x24, 0x69, 0x97), Rgb(0x84, 0xC6, 0xE1), Rgb(0x00, 0xCC, 0xFF), Rgb(0xCC, 0xCC, 0xCC)),
        Btn::Hover => (Rgb(0xBA, 0x4A, 0x01), Rgb(0xFE, 0x94, 0x4E), Rgb(0xBA, 0x4A, 0x01), Rgb(0xFE, 0x94, 0x4E), HOVER, Rgb(0xFF, 0xFF, 0xFF)),
        Btn::Selected => (Rgb(0x0D, 0x26, 0x37), Rgb(0x2E, 0x95, 0xC0), Rgb(0x47, 0x9B, 0xD1), Rgb(0xBC, 0xDF, 0xED), Rgb(0x00, 0xCC, 0xFF), Rgb(0xFF, 0xFF, 0xFF)),
    };
    // centre
    let centre_alpha = if state == Btn::Hover { (0.353, 0.714) } else { (0.612, 0.573) };
    vertical_gradient(cr, y, h, &[(0.0, centre_out, centre_alpha.1 * alpha), (0.5, centre_in, centre_alpha.0 * alpha), (1.0, centre_out, centre_alpha.1 * alpha)]);
    // the centre and caps are clipped to the outline; the centre runs under a cut end's strip
    let _ = cr.save();
    outline(0.0);
    cr.clip();
    cr.new_path();
    cr.rectangle(x + if cut_l > 0.0 { 0.0 } else { cap }, y, w - if cut_l > 0.0 { 0.0 } else { cap } - if cut_r > 0.0 { 0.0 } else { cap }, h);
    let _ = cr.fill();
    // caps: straight 6 px bars, or on a cut end a 6 px wide strip along the diagonal
    vertical_gradient(cr, y, h, &[(0.0, cap_b, alpha), (0.5, cap_a, alpha), (1.0, cap_b, alpha)]);
    cr.new_path();
    if cut_l > 0.0 {
        cr.move_to(x, y);
        cr.line_to(x + cap, y);
        cr.line_to(x + cut_l + cap, y + h);
        cr.line_to(x + cut_l, y + h);
        cr.close_path();
    } else {
        cr.rectangle(x, y, cap, h);
    }
    if cut_r > 0.0 {
        cr.move_to(x + w, y);
        cr.line_to(x + w - cap, y);
        cr.line_to(x + w - cut_r - cap, y + h);
        cr.line_to(x + w - cut_r, y + h);
        cr.close_path();
    } else {
        cr.rectangle(x + w - cap, y, cap, h);
    }
    let _ = cr.fill();
    let _ = cr.restore();
    // frame hairline
    set_source(cr, frame, alpha);
    cr.set_line_width(1.0);
    outline(0.5);
    let _ = cr.stroke();
    let _ = cr.restore();
    let label_color = if enabled { label_color } else { DISABLED_TEXT };
    let shift = match ends {
        Ends::Left => cut / 4.0,
        Ends::Right => -cut / 4.0,
        Ends::Straight => 0.0,
    };
    centered_title(cr, label, (x + shift, y, w, h), 9.0, label_color);
}

/// An icon button's colour: normal menu-text blue, hover orange, active or pressed light cyan, unusable grey.
fn icon_color(supported: bool, active: bool, hovered: bool, pressed: bool) -> Rgb {
    if !supported {
        DISABLED_TEXT
    } else if pressed || active {
        SELECTED
    } else if hovered {
        HOVER
    } else {
        MENU_TEXT
    }
}

fn chevrons(cr: &Context, rect: (f64, f64, f64, f64), left: bool, color: Rgb) {
    let (cx, cy) = (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0);
    let d = if left { -1.0 } else { 1.0 };
    let _ = cr.save();
    set_source(cr, color, 1.0);
    cr.set_line_width(1.4);
    cr.set_line_join(gtk::cairo::LineJoin::Miter);
    for off in [-3.5, 1.5] {
        let x = cx + off * 1.0;
        cr.move_to(x - d * 2.0, cy - 3.5);
        cr.line_to(x + d * 2.0, cy);
        cr.line_to(x - d * 2.0, cy + 3.5);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
}

fn loop_icon(cr: &Context, rect: (f64, f64, f64, f64), mode: Option<media::Loop>, hovered: bool, pressed: bool) {
    let active = matches!(mode, Some(media::Loop::Playlist | media::Loop::Track));
    let color = icon_color(mode.is_some(), active, hovered, pressed);
    let _ = cr.save();
    set_source(cr, color, 1.0);
    cr.set_line_width(1.3);
    let o = (rect.0, rect.1);
    draw_arrow_line(cr, o, &[(4.0, 6.5), (4.0, 4.5), (5.0, 3.5), (12.0, 3.5)], (15.0, 3.5), 1.0);
    draw_arrow_line(cr, o, &[(15.0, 5.5), (15.0, 7.5), (14.0, 8.5), (7.0, 8.5)], (4.0, 8.5), -1.0);
    if mode == Some(media::Loop::Track) {
        draw_text(cr, "1", rect.0 + rect.2 / 2.0, rect.1 + 3.2, 6.0, Align::Center, body(), color, 1.0);
    }
    let _ = cr.restore();
    if active {
        outline(cr, rect, SELECTED);
    }
}

fn shuffle_icon(cr: &Context, rect: (f64, f64, f64, f64), state: Option<bool>, hovered: bool, pressed: bool) {
    let active = state == Some(true);
    let color = icon_color(state.is_some(), active, hovered, pressed);
    let _ = cr.save();
    set_source(cr, color, 1.0);
    cr.set_line_width(1.3);
    let o = (rect.0, rect.1);
    draw_arrow_line(cr, o, &[(3.0, 3.5), (6.5, 3.5), (11.0, 8.5), (13.0, 8.5)], (16.0, 8.5), 1.0);
    draw_arrow_line(cr, o, &[(3.0, 8.5), (6.5, 8.5), (11.0, 3.5), (13.0, 3.5)], (16.0, 3.5), 1.0);
    let _ = cr.restore();
    if active {
        outline(cr, rect, SELECTED);
    }
}

fn outline(cr: &Context, rect: (f64, f64, f64, f64), color: Rgb) {
    let _ = cr.save();
    set_source(cr, color, 0.8);
    cr.set_line_width(1.0);
    cr.rectangle(rect.0 + 0.5, rect.1 + 0.5, rect.2 - 1.0, rect.3 - 1.0);
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn selector_arrow(cr: &Context, rect: (f64, f64, f64, f64), points_left: bool, hovered: bool) {
    let (cx, cy) = (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0);
    let dir = if points_left { -1.0 } else { 1.0 };
    let _ = cr.save();
    set_source(cr, if hovered { HOVER } else { MENU_TEXT }, 1.0);
    cr.move_to(cx + dir * 4.0, cy);
    cr.line_to(cx - dir * 3.0, cy - 5.0);
    cr.line_to(cx - dir * 3.0, cy + 5.0);
    cr.close_path();
    let _ = cr.fill();
    let _ = cr.restore();
}

fn tab_button(cr: &Context, rect: (f64, f64, f64, f64), icon: TabIcon, hovered: bool) {
    let (cx, cy) = (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0);
    let _ = cr.save();
    set_source(cr, if hovered { HOVER } else { MENU_TEXT }, 1.0);
    cr.set_line_width(1.2);
    match icon {
        TabIcon::Sleep => {
            cr.move_to(cx - 5.0, cy - 1.0);
            cr.line_to(cx + 1.0, cy - 1.0);
            cr.line_to(cx - 5.0, cy + 5.0);
            cr.line_to(cx + 1.0, cy + 5.0);
            cr.move_to(cx + 2.0, cy - 6.0);
            cr.line_to(cx + 6.0, cy - 6.0);
            cr.line_to(cx + 2.0, cy - 2.0);
            cr.line_to(cx + 6.0, cy - 2.0);
        }
        TabIcon::Remove => {
            cr.move_to(cx - 4.0, cy - 4.0);
            cr.line_to(cx + 4.0, cy + 4.0);
            cr.move_to(cx + 4.0, cy - 4.0);
            cr.line_to(cx - 4.0, cy + 4.0);
        }
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// The presence dot: awake = the HUD's activated green, asleep = a hollow ring, busy = an orange dot with an orbiting
/// circle (attention, as the loot screen uses orange for what wants a decision).
fn presence(cr: &Context, (cx, cy): (f64, f64), phase: &str) {
    let _ = cr.save();
    cr.new_path();
    if media::phase_is_busy(phase) {
        set_source(cr, HOVER, 1.0);
        cr.arc(cx, cy, 2.5, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        let turns = (glib::monotonic_time() as f64 / 1_000_000.0) * 1.3;
        let angle = turns * std::f64::consts::TAU;
        for k in 0..3 {
            let a = angle - k as f64 * 0.55;
            set_source(cr, HOVER, 1.0 - k as f64 * 0.32);
            cr.new_path();
            cr.arc(cx + 7.0 * a.cos(), cy + 7.0 * a.sin(), 1.6 - k as f64 * 0.35, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        }
    } else if phase == "asleep" {
        set_source(cr, LABEL, 1.0);
        cr.set_line_width(1.0);
        cr.arc(cx, cy, 2.6, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
    } else {
        set_source(cr, ACTIVE_GREEN, 1.0);
        cr.arc(cx, cy, 2.8, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
    let _ = cr.restore();
}

/// A tooltip body in the HUD's notification-popup style: navy #040F43 at 0.8 with a 1 px #8CDBDC line.
pub(crate) fn bubble_body(cr: &Context, left: f64, top: f64, width: f64, height: f64) {
    cr.new_path();
    cr.rectangle(left, top, width, height);
    rgba(cr, Rgb(0x04, 0x0F, 0x43), 0.92);
    let _ = cr.fill_preserve();
    set_source(cr, TEXT, 0.9);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

pub fn draw_scrub_bubble(cr: &Context, x: f64, label: &str) {
    let width = measure_text_width(cr, label, body(), MEDIA_SMALL_TEXT_PX) + 10.0;
    let height = 14.0;
    let left = (x - width / 2.0).clamp(2.0, MEDIA_PANEL_W as f64 - width - 2.0);
    let top = MEDIA_SEEK_RECT.1 - height - 7.0;
    let _ = cr.save();
    bubble_body(cr, left, top, width, height);
    let nx = x.clamp(left + 4.0, left + width - 4.0);
    cr.new_path();
    cr.move_to(nx - 3.0, top + height);
    cr.line_to(nx + 3.0, top + height);
    cr.line_to(nx, top + height + 4.0);
    cr.close_path();
    set_source(cr, TEXT, 0.9);
    let _ = cr.fill();
    let _ = cr.restore();
    text(cr, label, left + width / 2.0, top + 2.5, MEDIA_SMALL_TEXT_PX, Align::Center, TEXT);
}

pub fn draw_volume_bubble(cr: &Context, label: &str, w: f64, h: f64) {
    let width = measure_text_width(cr, label, body(), MEDIA_SMALL_TEXT_PX) + 10.0;
    let height = 14.0;
    let right = w - 8.0;
    let left = right - width;
    let top = (h - height) / 2.0;
    let _ = cr.save();
    bubble_body(cr, left, top, width, height);
    cr.new_path();
    cr.move_to(right, h / 2.0 - 3.0);
    cr.line_to(right, h / 2.0 + 3.0);
    cr.line_to(right + 4.0, h / 2.0);
    cr.close_path();
    set_source(cr, TEXT, 0.9);
    let _ = cr.fill();
    let _ = cr.restore();
    text(cr, label, left + width / 2.0, top + 2.5, MEDIA_SMALL_TEXT_PX, Align::Center, TEXT);
}

pub fn draw_media_panel(cr: &Context, assets: &Assets, media: Option<&media::Media>, audio: &audio::Audio, ui: MediaUi) {
    draw_scaled_pixbuf(cr, assets.media_bg(), 0.0, 0.0, MEDIA_PANEL_W as f64, MEDIA_PANEL_H as f64);

    let state = media.map(|m| m.state());
    let view = state.as_ref().and_then(|s| s.current_view());
    let player = view.as_ref();

    // Header strip.
    let (index, count) = state.as_ref().and_then(|s| s.selection()).unwrap_or((0, 0));
    if let Some(p) = player {
        let counter = if count > 1 { format!(" {index}/{count}") } else { String::new() };
        let name = fit_label(cr, "", &p.identity, &counter, body(), MEDIA_BUTTON_TEXT_PX, 150.0);
        text(cr, &format!("{name}{counter}"), 28.0, 10.0, MEDIA_BUTTON_TEXT_PX, Align::Left, TITLE);
    }
    if count > 1 {
        selector_arrow(cr, MEDIA_PLAYER_PREV_RECT, true, ui.hover == Some(MediaHit::PlayerPrev));
        selector_arrow(cr, MEDIA_PLAYER_NEXT_RECT, false, ui.hover == Some(MediaHit::PlayerNext));
    }
    if let Some(p) = player.filter(|p| !p.phase.is_empty()) {
        presence(cr, MEDIA_PRESENCE_POS, &p.phase);
        tab_button(cr, MEDIA_SLEEP_RECT, TabIcon::Sleep, ui.hover == Some(MediaHit::Sleep));
    }
    if player.is_some_and(|p| p.closable) {
        tab_button(cr, MEDIA_FORGET_RECT, TabIcon::Remove, ui.hover == Some(MediaHit::Forget));
    }

    // Track text.
    match player {
        Some(p) => {
            let title_s = fit_label(cr, "Title: ", &p.title, "", body(), MEDIA_TEXT_PX, 280.0);
            let artist = fit_label(cr, "Artist: ", &p.artist, "", body(), MEDIA_TEXT_PX, 210.0);
            let album = fit_label(cr, "Album: ", &p.album, "", body(), MEDIA_TEXT_PX, 210.0);
            text(cr, &format!("Title: {title_s}"), 5.0, 33.0, MEDIA_TEXT_PX, Align::Left, TEXT);
            text(cr, &format!("Artist: {artist}"), 5.0, 49.0, MEDIA_TEXT_PX, Align::Left, TEXT);
            match media::phase_label(&p.phase) {
                Some(label) => text(cr, label, 5.0, 65.0, MEDIA_TEXT_PX, Align::Left, HOVER),
                None => text(cr, &format!("Album: {album}"), 5.0, 65.0, MEDIA_TEXT_PX, Align::Left, TEXT),
            }
        }
        None => text(cr, "No player running", 5.0, 33.0, MEDIA_TEXT_PX, Align::Left, TEXT),
    }

    // Cover: a 1 px line frame round the art; the rings stand in when there is none.
    let (cx, cy, cw, ch) = MEDIA_COVER_RECT;
    let _ = cr.save();
    rgba(cr, TRACK, 0.85);
    cr.rectangle(cx, cy, cw, ch);
    let _ = cr.fill();
    let _ = cr.restore();
    match player.and_then(|p| p.art.as_ref()) {
        Some(art) => draw_scaled_pixbuf(cr, art, cx + 2.0, cy + 2.0, cw - 4.0, ch - 4.0),
        None => {
            let (mx, my) = (cx + cw / 2.0, cy + ch / 2.0);
            let _ = cr.save();
            set_source(cr, LINE, 0.55);
            cr.set_line_width(1.0);
            for r in [31.0_f64, 14.0] {
                cr.new_sub_path();
                cr.arc(mx, my, r.min(cw / 2.0 - 3.0), 0.0, std::f64::consts::TAU);
                let _ = cr.stroke();
            }
            let _ = cr.restore();
        }
    }
    let frame = if ui.hover == Some(MediaHit::Cover) { HOVER } else { LINE };
    let _ = cr.save();
    set_source(cr, frame, if ui.hover == Some(MediaHit::Cover) { 1.0 } else { 0.8 });
    cr.set_line_width(1.0);
    cr.rectangle(cx + 0.5, cy + 0.5, cw - 1.0, ch - 1.0);
    let _ = cr.stroke();
    let _ = cr.restore();

    // System volume: the long line over the top plus the eight stepped ones, filling from the right.
    let volume = audio.volume();
    let level = volume.map_or(0.0, |v| if v.muted { 0.0 } else { v.level.clamp(0.0, 1.0) });
    let _ = cr.save();
    set_source(cr, LINE, 0.9);
    hud_art::draw_top_line(cr, level, hud_art::Anchor::Right);
    let _ = cr.restore();
    let volume_label = match volume {
        Some(v) if v.muted => "Mute".to_string(),
        Some(v) => format!("{}%", (v.level * 100.0).round() as i32),
        None => "--%".to_string(),
    };
    let volume_color = if ui.hover == Some(MediaHit::Mute) { HOVER } else { TEXT };
    text(cr, &volume_label, MEDIA_VOLUME_TEXT_X, MEDIA_VOLUME_TEXT_Y, MEDIA_SMALL_TEXT_PX, Align::Right, volume_color);

    // Progress bar and the loop / seek / shuffle row.
    let (sx, _, sw, _) = MEDIA_SEEK_RECT;
    let progress = ui.scrub.or(player.and_then(|p| p.progress)).unwrap_or(0.0);
    bar(cr, sx, 86.0, sw, 10.0, progress, LINE);
    let can_seek = player.is_some_and(|p| p.can_seek);
    let seek_color = |hit: MediaHit| icon_color(can_seek, false, ui.hover == Some(hit), ui.pressed == Some(hit));
    chevrons(cr, MEDIA_SEEK_BACK_RECT, true, seek_color(MediaHit::SeekBack));
    chevrons(cr, MEDIA_SEEK_FWD_RECT, false, seek_color(MediaHit::SeekForward));
    let clock = match player {
        Some(p) if p.length_us > 0 && ui.scrub.is_some() => scrub_label(ui.scrub.unwrap_or(0.0), p.length_us),
        Some(p) if p.length_us > 0 => format!("{} / {}", media::format_clock(p.position_us), media::format_clock(p.length_us)),
        Some(p) => format!("{} / --:--", media::format_clock(p.position_us)),
        None => "--:-- / --:--".to_string(),
    };
    text(cr, &clock, sx + sw / 2.0, 87.0, MEDIA_SMALL_TEXT_PX, Align::Center, TITLE);
    loop_icon(cr, MEDIA_LOOP_RECT, player.and_then(|p| p.loop_mode), ui.hover == Some(MediaHit::Loop), ui.pressed == Some(MediaHit::Loop));
    shuffle_icon(cr, MEDIA_SHUFFLE_RECT, player.and_then(|p| p.shuffle), ui.hover == Some(MediaHit::Shuffle), ui.pressed == Some(MediaHit::Shuffle));

    // Transport row: loot-screen buttons. Hover is orange, a paused track (or a press) keeps the selected cyan.
    let (can_prev, can_next) = player.map_or((false, false), |p| (p.can_previous, p.can_next));
    let playing = player.is_some_and(|p| p.status == media::Status::Playing);
    let paused = player.is_some_and(|p| p.status == media::Status::Paused);
    let state_of = |hit: MediaHit, lit: bool| {
        if ui.pressed == Some(hit) || lit {
            Btn::Selected
        } else if ui.hover == Some(hit) {
            Btn::Hover
        } else {
            Btn::Normal
        }
    };
    loot_button(cr, MEDIA_PREV_RECT, "Prev", state_of(MediaHit::Prev, false), can_prev, Ends::Left);
    loot_button(cr, MEDIA_PLAY_RECT, if playing { "Pause" } else { "Play" }, state_of(MediaHit::Play, paused), player.is_some(), Ends::Straight);
    loot_button(cr, MEDIA_NEXT_RECT, "Next", state_of(MediaHit::Next, false), can_next, Ends::Right);

    // The player's own volume up the left edge: dark track, fill from the bottom with the bright edge on top;
    // orange while hovered or dragged (the hover colour), cyan otherwise.
    if let Some(volume) = player.and_then(|p| p.volume) {
        let lit = ui.volume_drag || ui.hover == Some(MediaHit::PlayerVolume);
        let (x, w) = if lit { (MEDIA_VOLUME_LINE_X - 1.0, MEDIA_VOLUME_LINE_W + 1.0) } else { (MEDIA_VOLUME_LINE_X, MEDIA_VOLUME_LINE_W) };
        let _ = cr.save();
        rgba(cr, TRACK_RIM, 0.55);
        cr.rectangle(x - 0.5, MEDIA_VOLUME_SLIDER_TOP - 0.5, w + 1.0, MEDIA_VOLUME_SLIDER_H + 1.0);
        let _ = cr.fill();
        rgba(cr, TRACK, 0.95);
        cr.rectangle(x, MEDIA_VOLUME_SLIDER_TOP, w, MEDIA_VOLUME_SLIDER_H);
        let _ = cr.fill();
        let _ = cr.restore();
        vertical_fill(cr, x, MEDIA_VOLUME_SLIDER_TOP, w, MEDIA_VOLUME_SLIDER_H, volume, if lit { HOVER } else { LINE });
    }

    // The time bubble above the progress bar.
    if let Some(p) = player.filter(|p| p.can_seek && p.length_us > 0) {
        let at = match (ui.scrub, ui.hover, ui.pointer) {
            (Some(fraction), _, _) => Some((fraction, MEDIA_SEEK_RECT.0 + fraction * MEDIA_SEEK_RECT.2)),
            (None, Some(MediaHit::Seek), Some((x, _))) => Some((seek_fraction_at(x), x)),
            _ => None,
        };
        if let Some((fraction, x)) = at {
            draw_scrub_bubble(cr, x, &scrub_label(fraction, p.length_us));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(Rgb(r, g, b): Rgb) -> f64 {
        let f = |c: u8| {
            let c = c as f64 / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    }

    fn contrast(a: Rgb, b: Rgb) -> f64 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// The plate's centre over a black wallpaper (the worst case for a dark shade is a light wallpaper, but the
    /// shade is the surface the text sits on; this is the value the contrast bumps were computed against).
    fn plate_centre() -> Rgb {
        mix(Rgb(0, 0, 0), PLATE, PLATE_ALPHA)
    }

    #[test]
    fn every_text_colour_reaches_4_5_to_1_on_the_plate() {
        for (name, c) in [("TEXT", TEXT), ("TITLE", TITLE), ("LABEL", LABEL), ("MENU_TEXT", MENU_TEXT), ("SELECTED", SELECTED), ("HOVER", HOVER), ("SERIES_A", SERIES_A), ("SERIES_B", SERIES_B), ("DISABLED_TEXT", DISABLED_TEXT)] {
            assert!(contrast(c, plate_centre()) >= 4.5, "{name} is {:.2}:1", contrast(c, plate_centre()));
        }
        // the game's own disabled grey is the one that fails, which is why it was lightened
        assert!(contrast(Rgb(0x66, 0x66, 0x66), plate_centre()) < 4.5);
    }
}
