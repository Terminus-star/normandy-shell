//! Shaped text for the notification cards and the history panel (owner, 2026-11-24).
//!
//! The notification texts used to be drawn with Cairo's *toy* text API (`select_font_face`, `show_text`,
//! `text_extents`). That API selects one face for a whole string and lays characters out one by one: Arabic letters
//! never join, right-to-left text stays in logical (left-to-right) order, there is no per-glyph font fallback, and the
//! width of a run drops the spaces at its edges. A Pango layout does all of this properly: HarfBuzz shapes each run,
//! Pango's BiDi pass reorders it, fontconfig supplies fallback glyphs, and every line gets one baseline.
//!
//! This module is deliberately small and only for the notification surfaces (the owner's scope): the HUD, the panel
//! and the tab bar keep `draw.rs` and its toy-API helpers, pixel for pixel.
//!
//! Sizes: the callers pass a size in *logical pixels*, exactly as they always passed to Cairo's `set_font_size`. A
//! Pango font size is in points, so each layout's context resolution is pinned to 72 dpi: one point is then one
//! logical pixel, and the toy API's 13 px stays 13 px (see the `the_px_size_matches_the_toy_api` test).
//!
//! Direction: Pango's automatic direction (`set_auto_dir`) resolves the base direction of each paragraph from its
//! first strong character, and the alignment follows the layout's resolved direction (`natural_alignment`), so an
//! Arabic body is right-aligned and flows RTL while Latin text stays left-aligned.

use gtk::cairo::Context;
use gtk::pango::{self, prelude::*};
use pangocairo::functions;

use crate::draw::{set_source, Align, Rgb};

/// One point is one logical pixel in these layouts (see the module comment).
const RESOLUTION: f64 = 72.0;

/// A Pango font description's parts that the notification text uses: the family and the pixel size come separately.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// A link's box in a laid-out text, relative to the text's top-left, in logical pixels. `link` is the index the caller
/// gave in `Text::link_boxes`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkBox {
    pub link: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Escapes the three characters Pango markup treats specially. Every text that goes into `Text::new` as markup must
/// pass through here first (the body's own tags are added by `links::markup`, after escaping its text pieces).
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// One laid-out string: a Pango layout plus the measurements the notification code needs.
#[derive(Clone, Debug)]
pub struct Text {
    layout: pango::Layout,
    line_h: f64,
}

impl Text {
    /// `markup` laid out in `family` at `px` logical pixels, wrapped at words (and inside a too-long word) to `width`.
    /// The caller escapes its text and adds markup (`<b>`, `<i>`, `<u>`, link spans) around it.
    pub fn new(cr: &Context, markup: &str, family: &str, px: f64, style: TextStyle, width: f64) -> Text {
        let layout = functions::create_layout(cr);
        // Pango sizes are points: 72 dpi makes one point one logical pixel, so `px` means what Cairo's toy API meant.
        functions::context_set_resolution(&layout.context(), RESOLUTION);
        let mut desc = pango::FontDescription::new();
        desc.set_family(family);
        desc.set_absolute_size(px.max(1.0) * pango::SCALE as f64);
        desc.set_weight(if style.bold { pango::Weight::Bold } else { pango::Weight::Normal });
        desc.set_style(if style.italic { pango::Style::Italic } else { pango::Style::Normal });
        layout.set_font_description(Some(&desc));
        layout.set_width((width.max(1.0) * pango::SCALE as f64).round() as i32);
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_auto_dir(true);
        if style.underline {
            layout.set_markup(&format!("<u>{markup}</u>"));
        } else {
            layout.set_markup(markup);
        }
        Text { line_h: probe_line_height(&layout, family, px, style), layout }
    }

    /// The layout's line height in logical pixels (the first line's, or the font's when the text is empty).
    pub fn line_height(&self) -> f64 {
        self.line_h
    }

    /// The number of wrapped lines (0 for empty text).
    pub fn lines(&self) -> usize {
        if self.layout.text().is_empty() {
            return 0;
        }
        self.layout.line_count().max(0) as usize
    }

    /// The text's advance width in logical pixels, trailing spaces included (unlike Cairo's `text_extents().width()`).
    pub fn width(&self) -> f64 {
        self.layout.pixel_extents().1.width() as f64
    }

    /// The layout's total height in logical pixels.
    pub fn height(&self) -> f64 {
        self.layout.pixel_extents().1.height() as f64
    }

    /// Caps the text at `max_lines`: Pango ellipsizes the last line (`EllipsizeMode::End`). Nothing to do when it
    /// already fits.
    pub fn capped(self, max_lines: usize) -> Text {
        if max_lines > 0 && self.lines() > max_lines {
            self.layout.set_ellipsize(pango::EllipsizeMode::End);
            self.layout.set_height((max_lines as f64 * self.line_h * pango::SCALE as f64).round() as i32);
        }
        self
    }

    /// Whether the line cap cut the text (the last line ends in "…").
    pub fn is_ellipsized(&self) -> bool {
        self.layout.is_ellipsized()
    }

    /// The same, capped at one line (headers, buttons, chips, the reply field).
    pub fn one_line(self) -> Text {
        self.capped(1)
    }

    /// The wrapped lines' texts (for callers that need the strings, e.g. the reason text under the DND switch).
    pub fn line_texts(&self) -> Vec<String> {
        let text = self.layout.text();
        let bytes = text.as_bytes();
        (0..self.lines())
            .filter_map(|i| {
                let line = self.layout.line(i as i32)?;
                let start = line.start_index().max(0) as usize;
                let end = (start + line.length().max(0) as usize).min(bytes.len());
                (start <= end && bytes.get(start..end).is_some()).then(|| String::from_utf8_lossy(&bytes[start..end]).into_owned())
            })
            .collect()
    }

    /// The resolved base direction of the first paragraph (`true` = right-to-left).
    pub fn is_rtl(&self) -> bool {
        self.layout.direction(0) == pango::Direction::Rtl
    }

    /// The alignment Pango's resolved direction asks for: right for RTL, left for LTR.
    pub fn natural_alignment(&self) -> Align {
        if self.is_rtl() {
            Align::Right
        } else {
            Align::Left
        }
    }

    /// Draws the text with its logical top at `y_top`. `x` is the anchor: the text area's left edge for
    /// `Some(Align::Left)`, its centre / right edge for `Center` / `Right`, or (with `None`) the left edge while the
    /// alignment follows the text's own direction.
    pub fn draw(&self, cr: &Context, x: f64, y_top: f64, align: Option<Align>, color: Rgb, alpha: f64) {
        // What the owner should SEE: the caller's alignment, or the text's natural side (right for right-to-left).
        let visual = align.unwrap_or_else(|| self.natural_alignment());
        // Pango's `auto_dir` (on, see `new`) already mirrors Left and Right inside a right-to-left paragraph, so
        // asking for the visual side directly would flip it back (an Arabic body ended up on the left). Ask for the
        // opposite there, and the mirrored result is the visual side.
        let rtl = self.is_rtl();
        self.layout.set_alignment(match (visual, rtl) {
            (Align::Left, false) | (Align::Right, true) => pango::Alignment::Left,
            (Align::Right, false) | (Align::Left, true) => pango::Alignment::Right,
            (Align::Center, _) => pango::Alignment::Center,
        });
        let width = self.layout.width() as f64 / pango::SCALE as f64;
        let origin_x = match align {
            // `Some(..)`: the caller's anchor is the alignment edge regardless of the resolved direction.
            Some(Align::Left) => x,
            Some(Align::Center) => x - width / 2.0,
            Some(Align::Right) => x - width,
            // Natural direction: x is the text area's left edge (Pango aligns inside the width).
            None => x,
        };
        let _ = cr.save();
        set_source(cr, color, alpha);
        cr.move_to(origin_x, y_top);
        functions::show_layout(cr, &self.layout);
        let _ = cr.restore();
    }

    /// `draw` with the natural alignment (`None`), each line moved right by `indent(line_bottom)`, where `line_bottom` is
    /// the line's logical bottom relative to `y_top`. For text beside a slanted frame edge (the notification card's
    /// lower-left diagonal): the caller wraps the text narrower by the largest indent so a moved line still fits.
    pub fn draw_indented(&self, cr: &Context, x: f64, y_top: f64, color: Rgb, alpha: f64, indent: impl Fn(f64) -> f64) {
        // natural side = Pango's Left in both directions (auto_dir mirrors it for right-to-left; see `draw`)
        self.layout.set_alignment(pango::Alignment::Left);
        let scale = pango::SCALE as f64;
        let _ = cr.save();
        set_source(cr, color, alpha);
        let mut iter = self.layout.iter();
        loop {
            let (_, logical) = iter.line_extents();
            if let Some(line) = iter.line_readonly() {
                let bottom = (logical.y() + logical.height()) as f64 / scale;
                cr.move_to(x + logical.x() as f64 / scale + indent(bottom), y_top + iter.baseline() as f64 / scale);
                functions::show_layout_line(cr, &line);
            }
            if !iter.next_line() {
                break;
            }
        }
        let _ = cr.restore();
    }

    /// The boxes of the byte ranges `ranges` (`(start, end, link index)`, byte offsets into the layout's text), one per
    /// line a range covers, from Pango's `index_to_pos`. These are the click targets of body links: the glyph run's own
    /// extent, not a sum of per-font `text_extents()` widths.
    pub fn link_boxes(&self, ranges: &[(usize, usize, usize)]) -> Vec<LinkBox> {
        let mut boxes = Vec::new();
        for i in 0..self.lines() {
            let Some(line) = self.layout.line(i as i32) else { continue };
            let line_start = line.start_index().max(0) as usize;
            let line_end = line_start + line.length().max(0) as usize;
            for &(start, end, link) in ranges {
                let (a, b) = (start.max(line_start), end.min(line_end));
                if a >= b {
                    continue;
                }
                let (p0, p1) = (self.layout.index_to_pos(a as i32), self.layout.index_to_pos(b as i32));
                let (x0, x1) = (p0.x().min(p1.x()) as f64, p0.x().max(p1.x()) as f64);
                let scale = pango::SCALE as f64;
                if x1 > x0 {
                    boxes.push(LinkBox {
                        link,
                        x: x0 / scale,
                        y: p0.y() as f64 / scale,
                        width: (x1 - x0) / scale,
                        height: p0.height() as f64 / scale,
                    });
                }
            }
        }
        boxes
    }
}

/// Whether `text` has a character of a right-to-left script (Hebrew, Arabic, Syriac, Thaana, N'Ko and their
/// presentation forms). Only such text needs shaping to look right; the HUD and the tab bar send just these strings to
/// Pango and keep their toy-API drawing, pixel for pixel, for everything else.
pub fn needs_shaping(text: &str) -> bool {
    text.chars().any(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

impl Text {
    /// The distance from the layout's top to the first line's baseline, in logical pixels.
    pub fn baseline(&self) -> f64 {
        self.layout.baseline() as f64 / pango::SCALE as f64
    }
}

/// One line of `text` as a laid-out `Text` just wide enough for it, so its alignment inside never matters.
fn single_line(cr: &Context, text: &str, family: &str, px: f64) -> Text {
    let wide = Text::new(cr, &escape(text), family, px, TextStyle::default(), 100_000.0);
    Text::new(cr, &escape(text), family, px, TextStyle::default(), wide.width().ceil() + 2.0)
}

/// The shaped advance width of one line, in logical pixels (what `draw_shaped_line` will occupy).
pub fn shaped_width(cr: &Context, text: &str, family: &str, px: f64) -> f64 {
    single_line(cr, text, family, px).width()
}

/// Draws one shaped line with its baseline at `baseline`. `x` is the anchor for `align`: the line's left edge, centre or
/// right edge, as for the toy-API `draw_text`.
#[allow(clippy::too_many_arguments)]
pub fn draw_shaped_line(cr: &Context, text: &str, family: &str, px: f64, x: f64, baseline: f64, align: Align, color: Rgb, alpha: f64) {
    let line = single_line(cr, text, family, px);
    let left = match align {
        Align::Left => x,
        Align::Center => x - line.width() / 2.0,
        Align::Right => x - line.width(),
    };
    line.draw(cr, left, baseline - line.baseline(), Some(Align::Left), color, alpha);
}

/// The height of one line of `family` at `px`: the layout's own first line, else a probe ("Mg") for empty text.
fn probe_line_height(layout: &pango::Layout, family: &str, px: f64, style: TextStyle) -> f64 {
    if layout.line_count() > 0 {
        if let Some(line) = layout.line(0) {
            let h = line.pixel_extents().1.height() as f64;
            if h > 0.0 {
                return h;
            }
        }
    }
    let probe = Text::new_raw("Mg", family, px, style, 4096.0);
    let h = probe.pixel_extents().1.height() as f64;
    h.max(px * 1.2)
}

impl Text {
    /// `new` without the probe (used by the probe itself).
    fn new_raw(markup: &str, family: &str, px: f64, style: TextStyle, width: f64) -> pango::Layout {
        let map = pangocairo::FontMap::new();
        let ctx = map.create_context();
        functions::context_set_resolution(&ctx, RESOLUTION);
        let layout = pango::Layout::new(&ctx);
        let mut desc = pango::FontDescription::new();
        desc.set_family(family);
        desc.set_absolute_size(px.max(1.0) * pango::SCALE as f64);
        desc.set_weight(if style.bold { pango::Weight::Bold } else { pango::Weight::Normal });
        desc.set_style(if style.italic { pango::Style::Italic } else { pango::Style::Normal });
        layout.set_font_description(Some(&desc));
        layout.set_width((width.max(1.0) * pango::SCALE as f64).round() as i32);
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_auto_dir(true);
        layout.set_markup(markup);
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::cairo::{Format, ImageSurface};

    fn cr() -> Context {
        Context::new(&ImageSurface::create(Format::ARgb32, 4, 4).unwrap()).unwrap()
    }

    fn text(s: &str, width: f64) -> Text {
        Text::new(&cr(), &escape(s), "Slider", 13.0, TextStyle::default(), width)
    }

    #[test]
    fn arabic_is_rtl_shaped_and_right_aligned() {
        let t = text("مرحبا بالعالم", 200.0);
        assert!(t.is_rtl(), "Pango resolves the paragraph's direction");
        assert!(matches!(t.natural_alignment(), Align::Right));
        assert_eq!(t.lines(), 1);
        // shaping: the lam-alef pair in "بالعالم" becomes one ligature glyph, so the shaped width is narrower than the
        // naive sum of the characters drawn separately. The toy API would draw one unjoined glyph per char.
        let mut naive = 0.0;
        for c in "مرحبا بالعالم".chars() {
            naive += text(&c.to_string(), 200.0).width();
        }
        assert!(naive > t.width() + 1.0, "shaped width {} vs naive {}", t.width(), naive);
    }

    /// The leftmost and rightmost pixel columns with ink after drawing `t` at anchor `x` in a 200 x 40 box.
    fn ink_columns(t: &Text, x: f64, align: Option<Align>) -> (usize, usize) {
        let mut surface = ImageSurface::create(Format::ARgb32, 200, 40).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            t.draw(&cr, x, 4.0, align, Rgb(255, 255, 255), 1.0);
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        let (mut min, mut max) = (usize::MAX, 0);
        for y in 0..40 {
            for px in 0..200 {
                if data[y * stride + px * 4 + 3] > 0 {
                    min = min.min(px);
                    max = max.max(px);
                }
            }
        }
        (min, max)
    }

    #[test]
    fn an_arabic_line_is_drawn_against_the_right_edge() {
        // The visible result, not just `natural_alignment()`: Pango mirrors Left/Right in an RTL paragraph, so the
        // helper must not ask for the visual side directly (found 2026-11-25: Arabic cards were left-aligned).
        let (min, max) = ink_columns(&text("مرحبا", 200.0), 0.0, None);
        assert!(min > 100, "ink starts at {min}, so the line is not flush left");
        assert!(max > 180, "ink ends at {max}, near the right edge");
    }

    #[test]
    fn a_latin_line_is_drawn_against_the_left_edge() {
        let (min, max) = ink_columns(&text("needs input", 200.0), 0.0, None);
        assert!(min < 6, "ink starts at {min}");
        assert!(max < 120, "ink ends at {max}");
    }

    #[test]
    fn an_explicit_alignment_is_absolute_even_for_the_other_direction() {
        // Left anchored at 0 and Right anchored at 200 mean the visual sides for both directions.
        let (min, _) = ink_columns(&text("مرحبا", 200.0), 0.0, Some(Align::Left));
        assert!(min < 6, "Arabic with Align::Left starts at {min}");
        let (min, max) = ink_columns(&text("needs", 200.0), 200.0, Some(Align::Right));
        assert!(min > 100 && max > 190, "Latin with Align::Right spans {min}..{max}");
    }

    #[test]
    fn latin_stays_left_to_right_and_left_aligned() {
        let t = text("needs your input", 200.0);
        assert!(!t.is_rtl());
        assert!(matches!(t.natural_alignment(), Align::Left));
        assert_eq!(t.lines(), 1);
    }

    #[test]
    fn mixed_text_has_one_line_and_its_own_direction() {
        let latin_first = text("Hello مرحبا", 300.0);
        assert!(!latin_first.is_rtl(), "the first strong character is Latin");
        assert_eq!(latin_first.lines(), 1);
        let arabic_first = text("مرحبا Hello", 300.0);
        assert!(arabic_first.is_rtl());
        assert_eq!(arabic_first.lines(), 1);
        // both runs sit on the one line Pango laid out: one baseline for the whole line, whatever fonts it fell back to
        let line = arabic_first.layout.line(0).unwrap();
        assert_eq!(line.start_index(), 0);
        assert_eq!(line.length() as usize, "مرحبا Hello".len());
        let latin = arabic_first.layout.index_to_pos(12); // inside "Hello", on the same line
        let arabic = arabic_first.layout.index_to_pos(1); // inside the Arabic run
        assert!((latin.y() - arabic.y()).abs() <= pango::SCALE, "the Latin and Arabic runs share the line's baseline");
    }

    #[test]
    fn spaces_at_run_edges_are_kept() {
        let with = text("needs your input", 300.0).width();
        let without = text("needsyourinput", 300.0).width();
        assert!(with > without + 1.0, "{with} vs {without}");
        // and a trailing space is part of the advance (Cairo's ink width dropped it)
        assert!(text("short ", 300.0).width() > text("short", 300.0).width());
    }

    #[test]
    fn only_right_to_left_scripts_need_shaping() {
        assert!(needs_shaping("مرحبا"));
        assert!(needs_shaping("Title: שלום"));
        assert!(!needs_shaping("Plain Latin, 日本語, Привет"));
        assert!(!needs_shaping(""));
    }

    #[test]
    fn the_hud_and_tab_bar_helpers_shape_arabic_and_leave_latin_alone() {
        let cr = cr();
        let arabic = "مرحبا بالعالم";
        // Joined letters: narrower than the toy API's one-glyph-per-character width.
        let toy = {
            cr.select_font_face("Noto Sans Arabic", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
            cr.set_font_size(13.0);
            cr.text_extents(arabic).unwrap().x_advance()
        };
        let shaped = crate::draw::measure_text_width(&cr, arabic, "Slider", 13.0);
        assert!(shaped > 10.0 && shaped < toy - 1.0, "shaped {shaped} vs unjoined {toy}");
        // Latin goes the old way: the same number as the toy API's per-run sum.
        let latin = crate::draw::measure_text_width(&cr, "Now playing", "Slider", 13.0);
        cr.select_font_face("Slider", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
        assert_eq!(latin, cr.text_extents("Now playing").unwrap().width());
    }

    #[test]
    fn a_shaped_line_sits_on_the_baseline_it_was_given() {
        use gtk::cairo::{Format, ImageSurface};
        let mut surface = ImageSurface::create(Format::ARgb32, 200, 40).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            draw_shaped_line(&cr, "مرحبا", "Slider", 13.0, 100.0, 25.0, Align::Center, Rgb(255, 255, 255), 1.0);
        }
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        let (mut min_x, mut max_x, mut max_y) = (usize::MAX, 0, 0);
        for y in 0..40 {
            for x in 0..200 {
                if data[y * stride + x * 4 + 3] > 40 {
                    (min_x, max_x, max_y) = (min_x.min(x), max_x.max(x), max_y.max(y));
                }
            }
        }
        assert!(max_x > min_x, "something was drawn");
        let centre = (min_x + max_x) as f64 / 2.0;
        assert!((centre - 100.0).abs() < 4.0, "centred on x=100, got {centre}");
        assert!(max_y <= 30 && max_y >= 22, "ink ends near the baseline at y=25, got {max_y}");
    }

    #[test]
    fn the_px_size_matches_the_toy_api() {
        // the old helpers measured 13 px as Cairo's font size; a Pango layout at 13 px here must agree closely
        let cr = cr();
        cr.select_font_face("Slider", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Normal);
        cr.set_font_size(13.0);
        let toy = cr.text_extents("needs your input").unwrap().x_advance();
        let pango = text("needs your input", 300.0).width();
        assert!((toy - pango).abs() <= (toy * 0.03).max(2.0), "toy {toy}, pango {pango}");
    }

    #[test]
    fn the_line_cap_uses_real_wrapped_lines() {
        let long = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen \
                    fifteen sixteen seventeen eighteen nineteen twenty";
        let t = text(long, 80.0);
        assert!(t.lines() > 8);
        let capped = text(long, 80.0).capped(8);
        assert_eq!(capped.lines(), 8);
        assert!(capped.layout.is_ellipsized());
        assert!(capped.height() <= 8.0 * capped.line_height() + 0.01);
        // single-line callers get one line and an ellipsis
        let one = text(long, 90.0).one_line();
        assert_eq!(one.lines(), 1);
        assert!(one.width() <= 90.01);
    }

    #[test]
    fn link_boxes_come_from_index_to_pos() {
        let markup = format!("see <span foreground=\"#ff9c5b\" underline=\"single\">{}</span>", escape("here"));
        let t = Text::new(&cr(), &markup, "Slider", 13.0, TextStyle::default(), 300.0);
        let boxes = t.link_boxes(&[(4, 8, 0)]);
        assert_eq!(boxes.len(), 1);
        let b = boxes[0];
        assert_eq!(b.link, 0);
        assert!(b.width > 0.0 && b.height > 0.0);
        assert!(b.x > 0.0, "the link starts after 'see '");
        // the box is on the first line
        assert!(b.y >= 0.0 && b.y < t.line_height());
    }

    #[test]
    fn empty_text_has_no_lines() {
        let t = text("", 100.0);
        assert_eq!(t.lines(), 0);
    }
}
