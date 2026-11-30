//! The bar's drawing helpers, in the game's look: the glass floor, the selection bars and idle pager cells, the clock's
//! frame and text, the small outlined pill, icons at full output resolution, and the tooltip band. They only draw what
//! they are given; where things go is bar.rs's `layout`, and what is shown is bar.rs's state.
//!
//! Every colour comes from the shared palette (`normandy_common::theme::Palette`, overridable in theme.conf); the
//! defaults are the login screen's colours (/usr/share/sddm/themes/mass-effect-1, Main.qml `pal` for ME1,
//! GlassFloor.qml) and Mass Effect 1's own UI values (scratch/me-ui-extract/survey/survey.md). The opacities stay here.
//! Fonts: everything is drawn in the user's KDE font (kdeglobals `font`, Slider here), as Plasma's panel does (owner,
//! 2026-11-22: the game fonts Biomass_jpn / Myriad were dropped from the panel; no font is hardcoded). Text contrast
//! bumps (4.5:1 rule, measured on the rendered previews by scratch/panel-me1/contrast.py): the pager's text colours are
//! the game's lightened toward white only as far as needed.

use gtk::cairo::{Context, LinearGradient};
use gtk::gdk_pixbuf::Pixbuf;

use normandy_common::draw::{self, draw_text, Align, Rgb};
use normandy_common::theme::Palette;

use crate::bar::{Rect, HEIGHT};

/// A gradient stop's colour channels (0..1), the same division `draw::set_source` makes.
fn channels(c: Rgb) -> (f64, f64, f64) {
    (c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0)
}

/// The battery's percentage (and the bell's unread count) in a small outlined pill over the lower half of the icon in
/// `r`, like Plasma's.
pub(crate) fn draw_pill(cr: &Context, label: &str, r: &Rect, font: &str, pal: &Palette) {
    let w = draw::measure_text_width(cr, label, font, 8.5);
    let (x, y, h) = (r.cx() - w / 2.0, r.cy() + 1.0, 11.0);
    // The game's progress / stat bar, square (ME1 rounds nothing): track a0.60, outline a0.486
    // (1 px here: the game's 2 px would fill this 11-px pill).
    cr.rectangle(x, y, w, h);
    draw::set_source(cr, pal.pill_track, 0.60);
    let _ = cr.fill();
    cr.rectangle(x + 0.5, y + 0.5, w - 1.0, h - 1.0);
    draw::set_source(cr, pal.pill_rim, 0.486);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    draw_text(cr, label, r.cx(), y + 1.0, 8.5, Align::Center, font, pal.clock_text, 1.0);
}

/// The clock's text inside its frame `clock`: white time over the blue-grey date, like the login screen's clock.
pub(crate) fn draw_clock_text(cr: &Context, clock: Rect, time: &str, date: &str, font: &str, pal: &Palette) {
    // Plasma's clock text is centred 5 px right of its frame's centre (measured).
    let cx = clock.cx() + 5.0;
    // The time in the KDE font (as Plasma's clock): shrunk if needed to stay inside the 104-px clock frame.
    let time_px = 17.5_f64.min(17.5 * (clock.w - 10.0) / draw::measure_text_width(cr, time, font, 17.5).max(1.0));
    draw_text(cr, time, cx, 7.0 + 0.35 * (17.5 - time_px), time_px, Align::Center, font, pal.clock_text, 1.0);
    draw_text(cr, date, cx, 25.0, 14.0, Align::Center, font, pal.label, 1.0);
}

/// The login screen's glass floor (GlassFloor.qml) flattened to a strip: dark navy, a blue glow growing toward the
/// bottom, and the metallic rim along the top edge, brightest in the middle.
pub(crate) fn draw_glass_floor(cr: &Context, w: f64, h: f64, pal: &Palette) {
    cr.rectangle(0.0, 0.0, w, h);
    draw::set_source(cr, pal.glass_floor, 0.78);
    let _ = cr.fill();

    let glow = LinearGradient::new(0.0, 0.0, 0.0, h);
    let stop = |g: &LinearGradient, at: f64, c: Rgb, a: f64| {
        let (r, gr, b) = channels(c);
        g.add_color_stop_rgba(at, r, gr, b, a);
    };
    stop(&glow, 0.0, pal.glass_glow_top, 0.10);
    stop(&glow, 0.55, pal.glass_glow_middle, 0.26);
    stop(&glow, 1.0, pal.glass_glow_bottom, 0.42);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.set_source(&glow);
    let _ = cr.fill();

    let rim = LinearGradient::new(0.0, 0.0, w, 0.0);
    stop(&rim, 0.0, pal.glass_rim_edge, 0.20);
    stop(&rim, 0.5, pal.glass_rim_middle, 0.55);
    stop(&rim, 1.0, pal.glass_rim_edge, 0.25);
    cr.set_line_width(2.0);
    cr.move_to(0.0, 1.0);
    cr.line_to(w, 1.0);
    let _ = cr.set_source(&rim);
    let _ = cr.stroke();
}

/// Points to logical pixels (Qt's 96-dpi convention: 1 pt = 4/3 px).
fn pt_px(pt: f64) -> f64 {
    pt * 4.0 / 3.0
}

// Plasma's default tooltip (libplasma 6.8 DefaultToolTip.qml) at the user's font (kdeglobals: Slider 10 pt):
// largeSpacing 8 around, a 32-px (iconSizes.medium) icon, gridUnit (~18) between icon and text, text at most
// 20 gridUnits wide; the main line a level-3 heading (1.15 x 10 pt, normal weight), the lines below at 0.75 opacity.
const TIP_PAD: f64 = 8.0;
pub(crate) const TIP_ICON: f64 = 32.0;
const TIP_GAP: f64 = 18.0;
const TIP_TEXT_MAX: f64 = 360.0;
const TIP_HEADING_LINE: f64 = 21.0;
const TIP_BODY_LINE: f64 = 18.0;
/// Kirigami.Units.toolTipDelay, at normal animation speed.
pub(crate) const TIP_DELAY_MS: f64 = 700.0;

/// What a tooltip shows: icon name, main line, lines below (already wrapped), and its size.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tip {
    pub(crate) icon: String,
    font: String,
    heading_px: f64,
    body_px: f64,
    main: String,
    lines: Vec<String>,
    pub(crate) w: f64,
    pub(crate) h: f64,
}

/// Wraps `text` (paragraphs separated by newlines) into lines no wider than `max` at `size` px.
fn wrap_lines(cr: &Context, text: &str, font: &str, size: f64, max: f64) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && draw::measure_text_width(cr, &candidate, font, size) > max {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

/// `font` / `pt`: KDE's UI font; the heading is a level-3 Kirigami heading (1.15 x the font's size).
pub(crate) fn build_tip(icon: &str, main: &str, sub: &str, font: &str, pt: f64) -> Tip {
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1).expect("1x1 surface");
    let cr = Context::new(&surface).expect("context");
    let (heading_px, body_px) = (pt_px(pt * 1.15), pt_px(pt));
    let lines = wrap_lines(&cr, sub, font, body_px, TIP_TEXT_MAX);
    let text_w = lines
        .iter()
        .map(|l| draw::measure_text_width(&cr, l, font, body_px))
        .fold(draw::measure_text_width(&cr, main, font, heading_px), f64::max)
        .min(TIP_TEXT_MAX);
    let text_h = TIP_HEADING_LINE + lines.len() as f64 * TIP_BODY_LINE;
    Tip {
        icon: icon.to_string(),
        font: font.to_string(),
        heading_px,
        body_px,
        main: main.to_string(),
        lines,
        w: (TIP_PAD * 2.0 + TIP_ICON + TIP_GAP + text_w).ceil(),
        h: (TIP_PAD * 2.0 + text_h.max(TIP_ICON)).ceil(),
    }
}

/// The tooltip's frame: the game's tutorial / hint band (GUI_SF_Tutorial, survey.md 3.2): square corners, the band
/// a0.85, 1-px lines a0.85 along the top and bottom edges, a glow a0.10. Text in $Myriad's colour (the lines below the
/// heading keep Plasma's 0.75 opacity). Colours: `tip_band`, `tip_line`, `tip_glow`, `tip_text`.
pub(crate) fn draw_tip(cr: &Context, tip: &Tip, icon: Option<&Pixbuf>, scale: f64, pal: &Palette) {
    let (w, h) = (tip.w, tip.h);
    // The band is drawn in a group and then masked with a horizontal fade at both ends, as the game's band fades out.
    cr.push_group();
    cr.rectangle(0.0, 0.0, w, h);
    draw::set_source(cr, pal.tip_band, 0.85);
    let _ = cr.fill();
    // glow beside each line, a0.10 over ~7 px (inward: the tooltip's window ends at the lines)
    let (gr, gg, gb) = channels(pal.tip_glow);
    for (y_line, y_far) in [(0.0, 7.0), (h, h - 7.0)] {
        let glow = LinearGradient::new(0.0, y_line, 0.0, y_far);
        glow.add_color_stop_rgba(0.0, gr, gg, gb, 0.10);
        glow.add_color_stop_rgba(1.0, gr, gg, gb, 0.0);
        cr.rectangle(0.0, y_line.min(y_far), w, 7.0);
        let _ = cr.set_source(&glow);
        let _ = cr.fill();
    }
    // the 1-px lines along the top and bottom edges
    draw::set_source(cr, pal.tip_line, 0.85);
    cr.rectangle(0.0, 0.0, w, 1.0);
    cr.rectangle(0.0, h - 1.0, w, 1.0);
    let _ = cr.fill();
    let fade = LinearGradient::new(0.0, 0.0, w, 0.0);
    fade.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 0.0);
    // The game fades over 10 % of the width; a tooltip's text runs to its padding, so the fade stops there (TIP_PAD) and
    // the text always sits on the full band.
    fade.add_color_stop_rgba(TIP_PAD / w, 0.0, 0.0, 0.0, 1.0);
    fade.add_color_stop_rgba(1.0 - TIP_PAD / w, 0.0, 0.0, 0.0, 1.0);
    fade.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0);
    if cr.pop_group_to_source().is_ok() {
        let _ = cr.mask(&fade);
    }

    let text_h = TIP_HEADING_LINE + tip.lines.len() as f64 * TIP_BODY_LINE;
    let content_h = text_h.max(TIP_ICON);
    if let Some(pixbuf) = icon {
        let r = Rect { x: TIP_PAD, y: TIP_PAD + (content_h - TIP_ICON) / 2.0, w: TIP_ICON, h: TIP_ICON };
        blit(cr, pixbuf, r, 1.0, scale);
    }
    let x = TIP_PAD + TIP_ICON + TIP_GAP;
    let mut y = TIP_PAD + (content_h - text_h) / 2.0;
    draw_text(cr, &tip.main, x, y + 2.0, tip.heading_px, Align::Left, &tip.font, pal.tip_text, 1.0);
    y += TIP_HEADING_LINE;
    for line in &tip.lines {
        draw_text(cr, line, x, y + 2.0, tip.body_px, Align::Left, &tip.font, pal.tip_text, 0.75);
        y += TIP_BODY_LINE;
    }
}

/// The clock's frame: measured on Plasma's panel (x width-158.5 to width-53.5, top corners cut by 5), a 2-px line in
/// the Inventory plate's rim (1 px `clock_frame_rim` a0.60, as the game's plates have) over its fill (`clock_frame_fill`
/// a0.50), open along the bottom screen edge. The shape and position are Plasma's, unchanged.
pub(crate) fn draw_clock_frame(cr: &Context, r: Rect, pal: &Palette) {
    let (x0, x1, top, bottom, cut) = (r.x - 2.25, r.x + r.w + 0.75, 1.5, HEIGHT as f64 + 1.0, 5.0);
    cr.new_path();
    cr.move_to(x0, bottom);
    cr.line_to(x0, top + cut);
    cr.line_to(x0 + cut, top);
    cr.line_to(x1 - cut, top);
    cr.line_to(x1, top + cut);
    cr.line_to(x1, bottom);
    draw::set_source(cr, pal.clock_frame_fill, 0.50);
    let _ = cr.fill_preserve();
    draw::set_source(cr, pal.clock_frame_rim, 0.60);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

/// Draws `pixbuf` into `r` at full output resolution: resampled to `r` x `scale` device pixels (cached) and marked
/// with that scale, so when GTK replays this frame at the output's scale the image keeps all its pixels. (The HUD's
/// `draw_scaled_pixbuf` asks cairo for the scale, which is 1 inside a GTK4 draw function, so its images come out at
/// half resolution on a scale-2 screen.)
pub(crate) fn blit(cr: &Context, pixbuf: &Pixbuf, r: Rect, alpha: f64, scale: f64) {
    let (pw, ph) = ((r.w * scale).round().max(1.0) as i32, (r.h * scale).round().max(1.0) as i32);
    let Some(surface) = draw::scaled_surface(pixbuf, pw, ph) else { return };
    surface.set_device_scale(scale, scale);
    let _ = cr.save();
    let _ = cr.set_source_surface(&surface, r.x, r.y);
    let _ = cr.paint_with_alpha(alpha);
    let _ = cr.restore();
}

/// Draws `pixbuf`'s shape (its alpha) centred in `r`, filled with `color`: how symbolic icons get recoloured.
pub(crate) fn draw_tinted(cr: &Context, pixbuf: &Pixbuf, r: Rect, size: f64, color: Rgb, scale: f64) {
    let px = (size * scale).round() as i32;
    let Some(surface) = draw::scaled_surface(pixbuf, px, px) else {
        return;
    };
    surface.set_device_scale(scale, scale);
    draw::set_source(cr, color, 1.0);
    let _ = cr.mask_surface(&surface, r.cx() - size / 2.0, r.cy() - size / 2.0);
}

/// Which of the game's two selection looks a bar is drawn in: orange for hover / focus, pale cyan for the selected item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Look {
    Hover,
    Selected,
}

/// The game's selection bar (MainMenu shape 41, the same art as PCOptions shape 129): a rectangle with two opposite
/// corners (top left, bottom right) cut at 45 degrees, no rounded corners anywhere. The game's bar is 29.95 high with
/// 15 cuts, so the cut is half the bar's height (the smaller side, for the narrow pager cells and tray slots).
/// Fill: a radial gradient (the game's ellipse, scaled with the bar: 0.336 of its width across, far taller than it)
/// from the inner colour (flat up to 0.584) to the outer one, both translucent; a 1-px outline.
///   hover:    hover_inner a0.502 -> hover_outer a0.573, outline hover_outline          (MainMenu 41 / PCOptions 129)
///   selected: selected_inner a0.502 -> selected_outer a0.573, outline selected_outline (the loot / codex "selected" card)
pub(crate) fn draw_highlight(cr: &Context, r: Rect, look: Look, pal: &Palette) {
    draw_highlight_cut(cr, r, look, pal, 0.5 * r.w.min(r.h));
}

/// The cut of our Plasma style's taskbar buttons (theme/gen_plasma_style.py: a 6-unit corner piece with a 2-unit line, so
/// the visible cut is 6 - (sqrt 2 - 1) * 2), for the task strip, which follows Plasma's taskbar rather than the game's bar.
pub(crate) const PLASMA_TASK_CUT: f64 = 6.0 - (std::f64::consts::SQRT_2 - 1.0) * 2.0;

/// `draw_highlight` with the corner cut given in pixels.
pub(crate) fn draw_highlight_cut(cr: &Context, r: Rect, look: Look, pal: &Palette, cut: f64) {
    let (x0, y0, x1, y1) = (r.x + 0.5, r.y + 0.5, r.x + r.w - 0.5, r.y + r.h - 0.5);
    let cut = cut.min(0.5 * r.w.min(r.h));
    cr.new_path();
    cr.move_to(x0 + cut, y0);
    cr.line_to(x1, y0);
    cr.line_to(x1, y1 - cut);
    cr.line_to(x1 - cut, y1);
    cr.line_to(x0, y1);
    cr.line_to(x0, y0 + cut);
    cr.close_path();
    let ((inner, outer), outline) = match look {
        Look::Hover => ((pal.hover_inner, pal.hover_outer), pal.hover_outline),
        Look::Selected => ((pal.selected_inner, pal.selected_outer), pal.selected_outline),
    };
    let (u, v) = (0.336 * r.w, 4.67 * r.h);
    let fill = gtk::cairo::RadialGradient::new(0.0, 0.0, 0.0, 0.0, 0.0, 1.0);
    // pattern space = user space moved to the bar's centre and divided by the ellipse's half-axes
    fill.set_matrix(gtk::cairo::Matrix::new(1.0 / u, 0.0, 0.0, 1.0 / v, -r.cx() / u, -r.cy() / v));
    fill.set_extend(gtk::cairo::Extend::Pad);
    let c = |rgb: Rgb, a: f64| (rgb.0 as f64 / 255.0, rgb.1 as f64 / 255.0, rgb.2 as f64 / 255.0, a);
    let (ir, ig, ib, ia) = c(inner, 0.502);
    let (or, og, ob, oa) = c(outer, 0.573);
    fill.add_color_stop_rgba(0.5843, ir, ig, ib, ia);
    fill.add_color_stop_rgba(1.0, or, og, ob, oa);
    let _ = cr.set_source(&fill);
    let _ = cr.fill_preserve();
    draw::set_source(cr, outline, 1.0);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

/// The pager's idle cell: the game's category tab (PCInventory), square, solid `idle_cell` with a 1-px
/// `idle_cell_outline`.
pub(crate) fn draw_idle_cell(cr: &Context, r: Rect, pal: &Palette) {
    cr.rectangle(r.x, r.y, r.w, r.h);
    draw::set_source(cr, pal.idle_cell, 1.0);
    let _ = cr.fill();
    cr.rectangle(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0);
    draw::set_source(cr, pal.idle_cell_outline, 1.0);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}
