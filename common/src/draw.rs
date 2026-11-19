//! Drawing helpers shared by the HUD, the panel and (part B) the tab indicator: colours, text with per-character
//! font fallbacks, measuring and fitting text, images drawn at full output resolution, the bundled Slider font, and
//! the CSS that makes the windows transparent. Moved out of the HUD's main.rs unchanged (only made public).

use gdk_pixbuf::Pixbuf;
use gtk::cairo::{Context, FontSlant, FontWeight};
use gtk::gdk::prelude::GdkCairoContextExt;
use gtk::gdk;
use gtk::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

/// The HUD's assets (the Slider font lives here): the repository's top-level assets/ folder.
pub const ASSET_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets");

#[derive(Clone, Copy)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub fn draw_scaled_pixbuf(cr: &Context, pixbuf: &Pixbuf, x: f64, y: f64, w: f64, h: f64) {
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
pub fn scaled_surface(pixbuf: &Pixbuf, pw: i32, ph: i32) -> Option<gtk::cairo::ImageSurface> {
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
pub fn draw_scaled_pixbuf_alpha(cr: &Context, pixbuf: &Pixbuf, x: f64, y: f64, w: f64, h: f64, alpha: f64) {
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
pub enum Align {
    Left,
    Center,
    Right,
}

/// Truncates `label` (adding "…" if needed) so `prefix + label + suffix` fits within
/// `max_width` at the given font/size. Windows drive letters are always exactly one
/// character, so the original never had to handle this — but Linux mount points can
/// be arbitrarily long ("/mnt/PortableSSD" already runs into the Total/Used/Free
/// block in the "Drive {label}:" title without this).
pub fn fit_label(cr: &Context, prefix: &str, label: &str, suffix: &str, font: &str, size: f64, max_width: f64) -> String {
    let width_of = |s: &str| measure_text_width(cr, s, font, size);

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

/// The characters the bundled Slider font (`/usr/local/share/fonts/s/SLIDER.ttf`) has glyphs for, as inclusive
/// ranges: `fc-query --format='%{charset}' SLIDER.ttf` (checked 2026-11-12). Latin only, plus a few punctuation marks.
pub const SLIDER_COVERAGE: &[(u32, u32)] = &[
    (0x20, 0x7e), (0xa0, 0xff), (0x131, 0x131), (0x141, 0x142), (0x152, 0x153), (0x160, 0x161), (0x178, 0x178),
    (0x17d, 0x17e), (0x192, 0x192), (0x2c6, 0x2c7), (0x2d8, 0x2d8), (0x2da, 0x2da), (0x2dc, 0x2dc),
    (0x2013, 0x2014), (0x2018, 0x201a), (0x201c, 0x201e), (0x2020, 0x2022), (0x2026, 0x2026), (0x2030, 0x2030),
    (0x2039, 0x203a), (0x2122, 0x2122), (0x2215, 0x2215), (0xf001, 0xf002),
];

pub fn slider_covers(c: char) -> bool {
    SLIDER_COVERAGE.iter().any(|&(lo, hi)| (lo..=hi).contains(&(c as u32)))
}

/// Family to use for a character the bundled Slider font can't draw, or None to keep the
/// caller's font. Cairo's toy font API picks ONE face per string and never falls back per
/// glyph, so anything Slider has no glyph for would show as an empty "tofu" box.
/// Arabic and CJK/Hangul get their Noto families (both installed here); EVERY other character Slider
/// lacks (symbols such as the pencil in a title, currency and letterlike signs, music notes, Cyrillic, Greek, ...)
/// gets DejaVu Sans, which covers them. This used to be a list of Unicode blocks and missed any block it did not
/// name (a title with a pencil, a drachma sign and a telephone sign rendered as boxes); asking "can Slider draw it?"
/// instead needs no list of what is missing. Same idea as tab-indicator's font_for_char (not changed here).
/// Emoji are still boxes: DejaVu has few of them and the toy API cannot draw colour fonts.
///
/// Not fixed: Arabic is right-to-left and contextually shaped, which needs Pango/HarfBuzz;
/// it gets the right glyph shapes but in logical (left-to-right) order, unjoined.
pub fn fallback_font_for(c: char) -> Option<&'static str> {
    match c as u32 {
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            Some("Noto Sans Arabic")
        }
        0x2E80..=0x2FDF | 0x3000..=0x303F | 0x3040..=0x30FF | 0x3100..=0x312F | 0x3200..=0x33FF
        | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
        // Fullwidth/halfwidth forms (e.g. fullwidth digits and brackets in Japanese titles).
        | 0xFF00..=0xFFEF => {
            Some("Noto Sans CJK JP")
        }
        // a newline or tab inside a title keeps the caller's font, as before
        _ if c.is_control() || slider_covers(c) => None,
        _ => Some("DejaVu Sans"),
    }
}

/// Splits `text` into maximal runs that each want one font, in order: `base` for
/// everything fallback_font_for has no opinion on. draw_text draws each run in its own
/// font and fit_label measures the same runs, so truncation matches what is drawn.
pub fn font_runs<'a>(text: &'a str, base: &'a str) -> Vec<(&'a str, &'a str)> {
    let mut runs: Vec<(&str, &str)> = Vec::new();
    let mut start = 0;
    let mut current: Option<&str> = None;
    for (i, c) in text.char_indices() {
        let font = fallback_font_for(c).unwrap_or(base);
        match current {
            Some(cf) if cf == font => {}
            Some(cf) => {
                runs.push((&text[start..i], cf));
                start = i;
                current = Some(font);
            }
            None => current = Some(font),
        }
    }
    if let Some(cf) = current {
        runs.push((&text[start..], cf));
    }
    runs
}

pub fn measure_text_width(cr: &Context, text: &str, base: &str, size: f64) -> f64 {
    font_runs(text, base)
        .into_iter()
        .map(|(run, font)| {
            cr.select_font_face(font, FontSlant::Normal, FontWeight::Normal);
            cr.set_font_size(size);
            cr.text_extents(run).map(|e| e.width()).unwrap_or(0.0)
        })
        .sum()
}

#[allow(clippy::too_many_arguments)]
pub fn draw_text(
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
    let runs = font_runs(text, font);
    if runs.len() > 1 {
        draw_mixed_text(cr, &runs, x, y_top, size, align, font, color, alpha);
        return;
    }
    // One run (the overwhelmingly common case): drawn in that run's font, exactly as
    // before the fallback existed.
    let font = runs.first().map_or(font, |(_, f)| f);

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

/// draw_text for a string that needs several fonts. All runs share ONE baseline, taken from
/// the first run in the caller's own font (or the first run if there is none): giving each
/// run its own top-aligned baseline would make a CJK run sit higher or lower than the
/// Latin text beside it. Runs are laid end to end by their advance widths.
#[allow(clippy::too_many_arguments)]
/// The run whose ink decides where the line's baseline is: the first run in the BASE font that has something visible in
/// it (a run of only spaces has no ink, so its offset is zero and the whole line would be drawn at the wrong height: a
/// space between two fallback-font runs is exactly such a run). With none, the first run, or "H" in the base font.
pub fn reference_run<'a>(runs: &[(&'a str, &'a str)], base: &'a str) -> (&'a str, &'a str) {
    runs.iter()
        .find(|(run, font)| *font == base && !run.trim().is_empty())
        .or(runs.first())
        .copied()
        .filter(|(run, _)| !run.trim().is_empty())
        .unwrap_or(("H", base))
}

pub fn draw_mixed_text(
    cr: &Context,
    runs: &[(&str, &str)],
    x: f64,
    y_top: f64,
    size: f64,
    align: Align,
    base: &str,
    color: Rgb,
    alpha: f64,
) {
    let _ = cr.save();
    cr.set_font_size(size);
    set_source(cr, color, alpha);

    let advance = |run: &str, font: &str| {
        cr.select_font_face(font, FontSlant::Normal, FontWeight::Normal);
        cr.text_extents(run).map(|e| e.x_advance()).unwrap_or(0.0)
    };
    let total: f64 = runs.iter().map(|(run, font)| advance(run, font)).sum();

    let (ref_run, ref_font) = reference_run(runs, base);
    cr.select_font_face(ref_font, FontSlant::Normal, FontWeight::Normal);
    let ref_bearing = cr.text_extents(ref_run).map(|e| e.y_bearing()).unwrap_or(0.0);
    let baseline = y_top - ref_bearing;

    let mut pen = match align {
        Align::Left => x,
        Align::Center => x - total / 2.0,
        Align::Right => x - total,
    };
    for (run, font) in runs {
        cr.select_font_face(font, FontSlant::Normal, FontWeight::Normal);
        cr.move_to(pen, baseline);
        let _ = cr.show_text(run);
        pen += advance(run, font);
    }
    let _ = cr.restore();
}

pub fn set_source(cr: &Context, rgb: Rgb, alpha: f64) {
    cr.set_source_rgba(
        rgb.0 as f64 / 255.0,
        rgb.1 as f64 / 255.0,
        rgb.2 as f64 / 255.0,
        alpha,
    );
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

pub fn load_bundled_font() {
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


pub fn install_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(
        r#"
        window.normandy {
            background: transparent;
        }
        drawingarea.normandy-area {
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

