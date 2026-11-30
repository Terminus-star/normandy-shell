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

/// The HUD's assets (the Slider font lives here): the repository's top-level assets/ folder, or its packaged copy.
pub fn asset_dir() -> std::path::PathBuf {
    crate::source_path("assets", concat!(env!("CARGO_MANIFEST_DIR"), "/../assets"))
}

#[derive(Clone, Copy)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub fn draw_scaled_pixbuf(cr: &Context, pixbuf: &Pixbuf, x: f64, y: f64, w: f64, h: f64) {
    draw_scaled_pixbuf_alpha(cr, pixbuf, x, y, w, h, 1.0);
}

/// A cached scaled surface and a weak reference to the pixbuf it was made from.
type ScaledEntry = (gtk::glib::WeakRef<Pixbuf>, gtk::cairo::ImageSurface);

thread_local! {
    /// Pixbuf (by identity) + target pixel size -> that pixbuf already scaled to that size
    /// and converted to a Cairo surface. See draw_scaled_pixbuf_alpha for why.
    ///
    /// The key is the pixbuf's address, which is only an identity while that pixbuf lives: once it is freed, a new pixbuf
    /// can be allocated at the same address. Each entry therefore keeps a weak reference to its pixbuf (it does not keep
    /// the pixbuf alive; GLib clears it when the pixbuf is freed) and is used only while that reference still leads to the
    /// very pixbuf asked about. Before this, the launcher's icon reload (new pixbufs, old ones freed) got other icons'
    /// surfaces back: the pinned apps' icons came out randomly swapped (owner, 2026-11-21).
    static SCALED_SURFACES: RefCell<HashMap<(usize, i32, i32), ScaledEntry>> = RefCell::new(HashMap::new());
}

/// The pixbuf scaled to exactly `pw` x `ph` device pixels, as a Cairo surface, built once
/// per (pixbuf, size) and reused on every later frame.
pub fn scaled_surface(pixbuf: &Pixbuf, pw: i32, ph: i32) -> Option<gtk::cairo::ImageSurface> {
    let key = (pixbuf.as_ptr() as usize, pw, ph);
    let hit = SCALED_SURFACES.with(|c| {
        c.borrow().get(&key).and_then(|(owner, surface)| (owner.upgrade().as_ref() == Some(pixbuf)).then(|| surface.clone()))
    });
    if let Some(hit) = hit {
        return Some(hit);
    }
    let scaled = pixbuf.scale_simple(pw, ph, gdk_pixbuf::InterpType::Bilinear)?;
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, pw, ph).ok()?;
    {
        let cr = Context::new(&surface).ok()?;
        cr.set_source_pixbuf(&scaled, 0.0, 0.0);
        let _ = cr.paint();
    }
    SCALED_SURFACES.with(|c| {
        let mut cache = c.borrow_mut();
        // the surfaces of pixbufs that are gone can never be asked for again: drop them (a miss is rare, the map small)
        cache.retain(|_, (owner, _)| owner.upgrade().is_some());
        cache.insert(key, (pixbuf.downgrade(), surface.clone()));
    });
    Some(surface)
}

/// How many scaled surfaces the cache holds (for the tests).
#[cfg(test)]
fn scaled_surfaces_cached() -> usize {
    SCALED_SURFACES.with(|c| c.borrow().len())
}

/// Drops the cached surfaces of pixbufs that are gone, now (the same pruning `scaled_surface` does on a miss), and
/// returns how many went. A program that has just freed its pixbufs (the launcher's `idle = trim`) calls it, so their
/// surfaces do not stay until the next miss. The live pixbufs' entries, and the weak-reference check, are unchanged.
pub fn drop_unused_scaled_surfaces() -> usize {
    SCALED_SURFACES.with(|c| {
        let mut cache = c.borrow_mut();
        let before = cache.len();
        cache.retain(|_, (owner, _)| owner.upgrade().is_some());
        before - cache.len()
    })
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
/// Arabic and other right-to-left text is right-to-left and contextually shaped, which the toy API cannot do:
/// `draw_text` and `measure_text_width` send any string with such a character to Pango (`text::needs_shaping`),
/// which joins the letters and orders them right to left. This font list still picks the glyph shapes for the rest.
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
    if crate::text::needs_shaping(text) {
        return crate::text::shaped_width(cr, text, base, size);
    }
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
    if crate::text::needs_shaping(text) {
        // Right-to-left text: joined letters in visual order need Pango. The baseline is the one the toy path
        // would use (see draw_mixed_text), so a shaped title sits level with the Latin label beside it.
        let (ref_run, ref_font) = reference_run(&runs, font);
        let _ = cr.save();
        cr.select_font_face(ref_font, FontSlant::Normal, FontWeight::Normal);
        cr.set_font_size(size);
        let bearing = cr.text_extents(ref_run).map(|e| e.y_bearing()).unwrap_or(0.0);
        let _ = cr.restore();
        crate::text::draw_shaped_line(cr, text, font, size, x, y_top - bearing, align, color, alpha);
        return;
    }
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
    let path = asset_dir().join("Slider.TTF");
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


// --- text wrapping and icon blits, moved out of launcher/src/view.rs (plan docs/plan-desktop-layer.md D4) -----------------

/// Splits `text` into at most `max_lines` lines no wider than `max_w` (measured by `width_of`). Words stay whole unless
/// one alone is too wide; what does not fit is cut off with an ellipsis.
pub fn wrap_lines(text: &str, max_lines: usize, width_of: &dyn Fn(&str) -> f64, max_w: f64) -> Vec<String> {
    // `s` shortened (never lengthened) until it, plus an ellipsis if anything was cut, fits.
    let fit = |s: &str| -> String {
        if width_of(s) <= max_w {
            return s.to_string();
        }
        let mut out = String::new();
        for ch in s.chars() {
            let candidate = format!("{out}{ch}");
            if width_of(&format!("{candidate}…")) > max_w {
                break;
            }
            out = candidate;
        }
        format!("{out}…")
    };
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current = word.to_string();
        } else if width_of(&format!("{current} {word}")) <= max_w {
            current = format!("{current} {word}");
        } else {
            lines.push(std::mem::replace(&mut current, word.to_string()));
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    let overflow = lines.len() > max_lines;
    lines.truncate(max_lines);
    let last = lines.len().saturating_sub(1);
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| if overflow && i == last { fit(&format!("{line}…")) } else { fit(&line) })
        .collect()
}


/// Draws `pixbuf` into the rectangle `x, y, w, h` at full output resolution: resampled to `w` x `h` times `scale` device
/// pixels (cached) and marked with that scale, because GTK4 hands a draw function a scale-1 context and replays it at the
/// output's scale (the same trick as `blit` in panel/src/bar.rs).
pub fn blit(cr: &Context, pixbuf: &Pixbuf, x: f64, y: f64, w: f64, h: f64, scale: f64) {
    let (pw, ph) = ((w * scale).round().max(1.0) as i32, (h * scale).round().max(1.0) as i32);
    let Some(surface) = scaled_surface(pixbuf, pw, ph) else { return };
    surface.set_device_scale(scale, scale);
    let _ = cr.save();
    let _ = cr.set_source_surface(&surface, x, y);
    let _ = cr.paint();
    let _ = cr.restore();
}

/// Where a file name may break between lines besides at spaces (byte offsets `i`: the line may end before `text[i..]`):
/// after `.`, `_`, `-` and `/`, and before a capital that follows a lower-case letter (a camel-case hump). Written from
/// the behaviour Plasma's icon labels show (KStringHandler::preProcessWrap puts break hints at those places), not ported.
pub fn break_points(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        if let Some(p) = prev {
            let after_mark = matches!(p, '.' | '_' | '-' | '/') && !c.is_whitespace();
            let hump = p.is_lowercase() && c.is_uppercase();
            if after_mark || hump {
                out.push(i);
            }
        }
        prev = Some(c);
    }
    out
}

/// Like `wrap_lines`, for file names: a word that is too wide for a line is broken at its `break_points` first (long
/// names such as `IMG_2024-05-01_holiday.jpg` wrap the way Plasma's labels do), and only a piece still too wide is cut
/// with an ellipsis. `max_lines` lines at most; what does not fit ends in an ellipsis.
pub fn wrap_name(text: &str, max_lines: usize, width_of: &dyn Fn(&str) -> f64, max_w: f64) -> Vec<String> {
    let fit = |s: &str| -> String {
        if width_of(s) <= max_w {
            return s.to_string();
        }
        let mut out = String::new();
        for ch in s.chars() {
            let candidate = format!("{out}{ch}");
            if width_of(&format!("{candidate}…")) > max_w {
                break;
            }
            out = candidate;
        }
        format!("{out}…")
    };
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let with_space = if current.is_empty() { word.to_string() } else { format!("{current} {word}") };
        if width_of(&with_space) <= max_w {
            current = with_space;
            continue;
        }
        if !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        if width_of(word) <= max_w {
            current = word.to_string();
            continue;
        }
        // too wide even alone: fill lines piece by piece
        let mut cuts = break_points(word);
        cuts.insert(0, 0);
        cuts.push(word.len());
        for pair in cuts.windows(2) {
            let piece = &word[pair[0]..pair[1]];
            let joined = format!("{current}{piece}");
            if current.is_empty() || width_of(&joined) <= max_w {
                current = joined;
            } else {
                lines.push(std::mem::replace(&mut current, piece.to_string()));
            }
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    let overflow = lines.len() > max_lines;
    lines.truncate(max_lines);
    let last = lines.len().saturating_sub(1);
    lines.into_iter().enumerate().map(|(i, line)| if overflow && i == last { fit(&format!("{line}…")) } else { fit(&line) }).collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    /// A `size` x `size` pixbuf filled with one opaque colour (0xRRGGBBAA).
    fn solid(size: i32, rgba: u32) -> Pixbuf {
        let p = Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, true, 8, size, size).unwrap();
        p.fill(rgba);
        p
    }

    /// The (r, g, b) of `surface`'s top-left pixel, read through a fresh 1 x 1 surface (the cached one is shared).
    fn first_pixel(surface: &gtk::cairo::ImageSurface) -> (u8, u8, u8) {
        let mut probe = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1).unwrap();
        {
            let cr = Context::new(&probe).unwrap();
            cr.set_source_surface(surface, 0.0, 0.0).unwrap();
            cr.paint().unwrap();
        }
        probe.flush();
        let data = probe.data().unwrap();
        // ARGB32 is native-endian: B, G, R, A on little-endian machines
        (data[2], data[1], data[0])
    }

    #[test]
    fn a_new_pixbuf_at_a_freed_pixbufs_address_gets_its_own_surface() {
        // freeing a pixbuf and making one of the same size usually reuses the address (the launcher's icon reload);
        // whatever the allocator does, every surface must show its own pixbuf
        for round in 0..200 {
            let red = solid(8, 0xff0000ff);
            assert_eq!(first_pixel(&scaled_surface(&red, 4, 4).unwrap()), (255, 0, 0), "round {round}: red");
            drop(red);
            let blue = solid(8, 0x0000ffff);
            assert_eq!(first_pixel(&scaled_surface(&blue, 4, 4).unwrap()), (0, 0, 255), "round {round}: blue");
        }
    }

    #[test]
    fn surfaces_of_freed_pixbufs_are_dropped() {
        let kept = solid(8, 0x00ff00ff);
        scaled_surface(&kept, 4, 4).unwrap();
        for _ in 0..50 {
            let gone = solid(8, 0xff00ffff);
            scaled_surface(&gone, 5, 5).unwrap();
        }
        // one more miss prunes: only the live pixbufs' surfaces stay (this thread's cache; tests run on their own threads)
        let last = solid(8, 0x123456ff);
        scaled_surface(&last, 6, 6).unwrap();
        assert_eq!(scaled_surfaces_cached(), 2, "kept + last");
        // and the kept one is still served from the cache, unchanged
        assert_eq!(first_pixel(&scaled_surface(&kept, 4, 4).unwrap()), (0, 255, 0));
    }

    #[test]
    fn dropping_unused_surfaces_keeps_the_live_ones() {
        let kept = solid(8, 0x00ff00ff);
        scaled_surface(&kept, 4, 4).unwrap();
        for _ in 0..10 {
            let gone = solid(8, 0xff00ffff);
            scaled_surface(&gone, 5, 5).unwrap();
        }
        // the last freed pixbuf's surface is still cached (nothing pruned since it went): now it goes, without a miss
        assert!(drop_unused_scaled_surfaces() >= 1);
        assert_eq!(scaled_surfaces_cached(), 1, "only the live pixbuf's surface");
        assert_eq!(drop_unused_scaled_surfaces(), 0, "nothing more to drop");
        assert_eq!(first_pixel(&scaled_surface(&kept, 4, 4).unwrap()), (0, 255, 0), "served from the cache, unchanged");
        // and a new pixbuf, perhaps at a freed one's address, still gets its own surface afterwards
        let blue = solid(8, 0x0000ffff);
        assert_eq!(first_pixel(&scaled_surface(&blue, 5, 5).unwrap()), (0, 0, 255));
    }

    #[test]
    fn break_points_table() {
        let cases: [(&str, &[usize]); 6] = [
            ("holiday.jpg", &[8]),
            ("IMG_2024-05-01.jpg", &[4, 9, 12, 15]),
            ("camelCaseName", &[5, 9]),
            ("a/b", &[2]),
            ("trailing-", &[]),
            ("plain", &[]),
        ];
        for (text, want) in cases {
            assert_eq!(break_points(text), want, "{text}");
        }
    }

    #[test]
    fn wrap_name_breaks_long_names_at_hints() {
        let w = |s: &str| s.chars().count() as f64;
        // fits whole
        assert_eq!(wrap_name("notes.txt", 2, &w, 12.0), ["notes.txt"]);
        // words wrap at spaces as wrap_lines does
        assert_eq!(wrap_name("my holiday photos", 2, &w, 10.0), ["my holiday", "photos"]);
        // one long word breaks after `_` / `-`, not in the middle of a piece
        assert_eq!(wrap_name("IMG_2024-05-01_holiday.jpg", 3, &w, 12.0), ["IMG_2024-05-", "01_holiday.", "jpg"]);
        // too many lines: the last ends in an ellipsis
        let lines = wrap_name("IMG_2024-05-01_holiday.jpg", 2, &w, 12.0);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'), "{lines:?}");
        // a piece wider than the line is cut with an ellipsis
        assert_eq!(wrap_name("abcdefghijklmnop", 1, &w, 8.0), ["abcdefg…"]);
    }

    #[test]
    fn wrap_lines_is_unchanged() {
        let w = |s: &str| s.chars().count() as f64;
        assert_eq!(wrap_lines("one two three", 2, &w, 7.0), ["one two", "three"]);
        let lines = wrap_lines("one two three four", 2, &w, 7.0);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'), "{lines:?}");
    }
}
