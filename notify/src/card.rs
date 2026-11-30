//! The notification's look, as pure drawing (docs/plan-notifications.md section 3, step S1b). Two shapes, because the
//! owner chooses between them from the previews (decision M18, open):
//!
//! * the **media card**: the HUD media widget's panel art, nine-sliced to KDE's popup width and the content's height,
//!   with its slots filled by the notification (app name in the header, summary and body rows, the image or app icon
//!   in the cover slot, the footer pill for a job or the reply field, the action buttons, the top line as the timeout
//!   draining toward the right, the left rim for critical), in the HUD's two styles (classic and me1);
//! * the **ME1 strip**: Mass Effect 1's own notification row (docs/research-me-notifications.md section 1.2-1.3): one
//!   32 stage px row (1280 x 720 stage, scaled to the output), a navy band fading toward and past the screen edge, a
//!   cyan icon, one line of cyan text and two hairlines. Our additions (ME1 has none): the top hairline doubles as the
//!   timeout, and on hover the strip grows upward to show the body, the buttons and the reply field. me1 style only.
//!
//! Nothing here opens a window, reads a file or looks up an icon: the caller hands in a `CardView` with its pictures
//! already loaded (the icon lookup lives in the caller, cards.rs in S3 and the preview tests now), and `CardArt`, the
//! media widget's images loaded once.
//!
//! Positions and colours are the HUD's own (src/lib.rs `MEDIA_*`, `COLOR_*`; src/style_me1.rs palette), repeated here
//! on purpose while M18 is open, so the HUD stays untouched; the shared pieces (the top line, the background choice)
//! come from `normandy_common::hud_art`.

use crate::links;
use crate::motion::Glint;
use crate::settings::CardWidth;
use crate::spec::{Notification, Urgency};
use gdk_pixbuf::Pixbuf;
use gtk::cairo::{Context, LinearGradient, Operator};
use normandy_common::draw::{draw_scaled_pixbuf, draw_scaled_pixbuf_alpha, set_source, Align, Rgb};
use normandy_common::draw::asset_dir;
use normandy_common::hud_art::{self, Anchor};
use normandy_common::text::{self, Text, TextStyle};
use std::sync::OnceLock;

/// The KDE default width (`gridUnit * 18` for a corner popup; `gridUnit` 17 for the owner's Slider 10, measured by
/// `grid_unit`), and the smallest height the nine-sliced art can draw: its 34 px top border (top line and X pocket)
/// and 40 px bottom border.
pub const CARD_W: f64 = 306.0;
pub const CARD_MIN_H: f64 = 74.0;
/// The strip on the art's left (`MEDIA_LEFT_STRIP`) where the critical rim sits. Everything is drawn in panel
/// coordinates (x 0 = the art's left edge), so the caller translates by `CARD_LEFT_STRIP`.
pub const CARD_LEFT_STRIP: f64 = 6.0;
pub const CARD_WINDOW_W: f64 = CARD_W + CARD_LEFT_STRIP;

// ---- KDE's measurements (plasma-workspace applets/notifications, Kirigami Units; logical px) ----
/// Kirigami's `smallSpacing` and `gridUnit` (the latter from the default font's line height, rounded up).
pub const SMALL_SPACING: f64 = 4.0;
pub const GRID_UNIT_DEFAULT: i32 = 17;
/// The Dialog's background margin (`PlasmaWindow::padding`): 4 px on every side in Breeze.
pub const CARD_PAD: f64 = 4.0;
/// `PlasmoidHeading` around `Components.NotificationHeader` (measured in Breeze: 23 px).
pub const HEADER_H: f64 = 23.0;
/// `Kirigami.Heading` level 4 (the summary), one line.
pub const SUMMARY_H: f64 = 18.0;
/// One body line: `textPreferredWidth` (`gridUnit * 18`) wide, `gridUnit` high, at most `maximumLineCount` lines.
pub const BODY_LINE_H: f64 = 17.0;
/// A `PlasmaComponents3.ToolButton` (an action): 26 px.
pub const BUTTON_H: f64 = 26.0;
/// A `PlasmaComponents3.TextField` (the reply): 30 px.
pub const REPLY_H: f64 = 30.0;
/// KDE's thumbnail strip (`iconSizes.enormous`); our card shows file chips in that room.
pub const FILES_H: f64 = 128.0;
/// KDE's job progress line (the SpeedChart's text height, one row).
pub const JOB_H: f64 = 26.0;
/// KDE's delegate icon (`iconSizes.large`), our cover.
pub const COVER_SIZE: f64 = 48.0;

// ---- the media widget's slots (src/lib.rs, the MEDIA_* constants) ----
const TEXT_PX: f64 = 13.0; // MEDIA_TEXT_PX
/// The body's left edge and its width for a card `w` wide (draw and link hit-testing share it).
const BODY_X: f64 = 5.0;
/// The art's lower-left corner (the 40 px nine-slice corner): its left border turns into a 45 degree diagonal this far
/// above the card's bottom, reaching x = DIAG_H - d at d px above the bottom (measured on the 3x preview render).
const DIAG_H: f64 = 37.0;
const BUTTON_TEXT_PX: f64 = 12.0; // MEDIA_BUTTON_TEXT_PX
const SMALL_TEXT_PX: f64 = 9.0; // MEDIA_SMALL_TEXT_PX
const BUTTON_LABEL_DY: f64 = 5.0; // MEDIA_BUTTON_LABEL_Y 110 within y 105 .. 123
/// KDE's header icon: `Kirigami.Units.iconSizes.small` (16 px) at the header's left edge, before the app name.
const HEADER_ICON_RECT: (f64, f64, f64, f64) = (CARD_PAD, CARD_PAD + (HEADER_H - 16.0) / 2.0, 16.0, 16.0);
const PILL_X0: f64 = 12.0; // MEDIA_PILL_X0
const BUTTONS_X0: f64 = 25.0;
const BUTTONS_GAP: f64 = 4.0;

use gtk::pango::prelude::*;

fn body_width(w: f64) -> f64 {
    (cover_rect(w).0 - BODY_X - SMALL_SPACING).max(40.0)
}

/// The text width beside the image (KDE's `Components.Icon` column), or the full width when there is no image (KDE's
/// summary/body then span both columns). `cover_rect` only takes part when `view.image` is drawn.
fn text_width(view: &CardView, w: f64) -> f64 {
    if view.image.is_some() {
        body_width(w)
    } else {
        (w - BODY_X - CARD_PAD).max(40.0)
    }
}

/// How far a text line whose bottom is `above_bottom` px above the card's bottom moves right of `BODY_X` to clear the
/// lower-left diagonal by the same gap the straight left edge gets.
fn diag_indent(above_bottom: f64) -> f64 {
    let d = DIAG_H - above_bottom;
    // under 4 px reads as a stray leading space; the line's logical bottom includes the font's descent, so its glyphs
    // still clear the border there
    if d < 4.0 {
        0.0
    } else {
        d
    }
}

/// The room under the body: the footer, the action row and the bottom padding (`card_height`'s rows after the body).
fn below_body(view: &CardView) -> f64 {
    let footer = footer_height(&view.footer);
    let footer = if footer > 0.0 { SMALL_SPACING + footer } else { 0.0 };
    let buttons = if button_labels(view).is_empty() { 0.0 } else { SMALL_SPACING + BUTTON_H };
    footer + buttons + CARD_PAD
}

/// Kirigami's rounding from a font's line height to `gridUnit`: `std::ceil` (Kirigami 6.0's
/// `src/platform/units.cpp`: `gridUnit(std::ceil(fontMetrics.height()))`, and the same `ceil` when the application
/// font changes). Current Kirigami's default is a fixed 18; Plasma's platform theme supplies the font-based value,
/// which is what KDE's popup uses on the owner's desktop.
pub fn grid_unit_from_line_height(height: f64) -> i32 {
    height.ceil().max(1.0) as i32
}

/// `gridUnit` from the KDE UI font: Pango's line height for `family pt` (logical px at 96 dpi), rounded up as
/// Kirigami does. `font` is `kdeglobals [General] font` ("Slider,10,-1,5,..." -> family "Slider", 10 pt).
///
/// Review 2026-11-24: this used `pango::Context::new()`, which has no font map: every measurement was 0 and the
/// result always fell back to `GRID_UNIT_DEFAULT` (with a `Pango-CRITICAL: context->font_map != NULL` each call).
/// A `pangocairo` font map's context (`FontMap::new().create_context()`) is the real thing; the tests print no
/// CRITICAL lines now.
pub fn grid_unit(font: &str) -> i32 {
    let Some((family, pt)) = normandy_common::kde_settings::parse_font(font) else { return GRID_UNIT_DEFAULT };
    let font_map = pangocairo::FontMap::new();
    let ctx = font_map.create_context();
    // 96 dpi: KDE's point size -> logical pixels (pt * 96 / 72), as the Qt font it comes from.
    pangocairo::functions::context_set_resolution(&ctx, 72.0);
    let mut desc = gtk::pango::FontDescription::new();
    desc.set_family(&family);
    desc.set_absolute_size(pt * 96.0 / 72.0 * gtk::pango::SCALE as f64);
    let layout = gtk::pango::Layout::new(&ctx);
    layout.set_font_description(Some(&desc));
    layout.set_text("Mg");
    let height = layout.pixel_extents().1.height() as f64;
    if height <= 0.0 {
        return GRID_UNIT_DEFAULT;
    }
    grid_unit_from_line_height(height)
}

/// KDE's popup width for `gridUnit`, also the minimum content width: `Kirigami.Units.gridUnit * 18` for a corner
/// popup (`NotificationPopup.qml`, `Globals.qml`). The maximum is the screen's width less `popupEdgeDistance * 2`
/// (= gridUnit * 2) and the window padding, or three times the popup width, whichever is smaller; a fixed `Width` is
/// clamped into that range.
pub fn card_width(setting: CardWidth, grid_unit: i32, screen_w: f64) -> f64 {
    let grid = grid_unit.max(1) as f64;
    let base = match setting {
        CardWidth::Kde => grid * 18.0,
        CardWidth::Px(px) => px.max(1) as f64,
    };
    if screen_w <= 0.0 {
        return base;
    }
    let available = screen_w - grid * 2.0 * 2.0 - 2.0 * CARD_PAD;
    let maximum = available.min(base * 3.0).max(1.0);
    base.min(maximum)
}

/// The X (owner, 2026-11-22): enlarged and moved to the top right, into the art's transparent pocket right under the
/// media widget's mute readout. media-background.png is fully transparent there at x 268..299, y 17..31 (alpha scan,
/// scratch/notify/alpha_scan.py). It keeps its natural size and sits flush with the right edge, also the click area.
fn close_rect(w: f64) -> (f64, f64, f64, f64) {
    (w - 30.0, 17.0, 30.0, 15.0)
}

/// `MEDIA_SLEEP_RECT`, kept left of the X.
fn configure_rect(w: f64) -> (f64, f64, f64, f64) {
    (w - 88.0, 4.3, 16.0, 20.0)
}

/// The `+N` readout, kept where MEDIA_VOLUME_TEXT_X/Y has the volume.
fn readout(w: f64) -> (f64, f64) {
    (w - 4.0, 6.25)
}

/// KDE's delegate icon (`iconSizes.large`) at the top of the summary/body rows, flush with the right padding.
fn cover_rect(w: f64) -> (f64, f64, f64, f64) {
    (w - CARD_PAD - COVER_SIZE, HEADER_H + CARD_PAD + SMALL_SPACING, COVER_SIZE, COVER_SIZE)
}

/// The pill row: left of the cover, `h` high at `y`.
fn pill_rect(w: f64, y: f64, h: f64) -> (f64, f64, f64, f64) {
    let x1 = (cover_rect(w).0 - SMALL_SPACING).max(PILL_X0 + 40.0);
    (PILL_X0, y, x1 - PILL_X0, h)
}

fn pill_x1(w: f64) -> f64 {
    let (x, _, width, _) = pill_rect(w, 0.0, 0.0);
    x + width
}

/// The action row sits `CARD_PAD` above the bottom, `BUTTON_H` high.
fn buttons_y(h: f64) -> f64 {
    h - CARD_PAD - BUTTON_H
}

/// The player-volume slider's place up the left edge (decision M9, KDE's critical bar): its natural 3 x 64 px, centred
/// vertically as the card grows.
fn rim_rect(h: f64) -> (f64, f64, f64, f64) {
    (-3.0, ((h - 64.0) / 2.0).max(0.0), 3.0, 64.0)
}

/// A row's height in KDE's delegate: the footer (job, reply or files) or 0.
fn footer_height(footer: &Footer) -> f64 {
    match footer {
        Footer::None => 0.0,
        Footer::Job { .. } => JOB_H,
        Footer::Reply { .. } => REPLY_H,
        Footer::Files { .. } => FILES_H,
    }
}

/// The body's text with its markup, in the card's font, wrapped to the room left beside the image and capped at
/// `max_lines` by Pango. Both the height rule and the drawing use this, so the line count is the real wrapped one.
fn body_text(cr: &Context, view: &CardView, width: f64, max_lines: usize) -> Text {
    let spans = view_spans(view);
    let markup = links::markup(&spans, link_colour());
    // narrower by the last line's indent (the deepest), so every line still fits once moved off the diagonal
    let room = text_width(view, width) - diag_indent(below_body(view));
    Text::new(cr, &markup, palette(Style::Classic).font, TEXT_PX, TextStyle::default(), room).capped(max_lines)
}

/// The summary, wrapped to KDE's `maximumLineCount` of 3 and ellipsised; narrower when its last line reaches the
/// lower-left diagonal (a short or empty body under it).
fn summary_text(cr: &Context, view: &CardView, width: f64) -> Option<Text> {
    (!view.summary.is_empty()).then(|| {
        let markup = text::escape(&view.summary);
        let above_bottom = body_text(cr, view, width, view.lines()).height() + below_body(view);
        let room = text_width(view, width) - diag_indent(above_bottom);
        Text::new(cr, &markup, palette(Style::Classic).font, TEXT_PX, TextStyle::default(), room).capped(3)
    })
}

/// The body's spans (the markup's styles and links), else the plain `body` (previews build views without markup).
fn view_spans(view: &CardView) -> Vec<links::Span> {
    if view.body_spans.is_empty() {
        vec![links::Span { text: view.body.clone(), ..Default::default() }]
    } else {
        view.body_spans.clone()
    }
}

/// The body links' accent colour (the card's hover amber; the markup underlines them too).
fn link_colour() -> (u8, u8, u8) {
    (C_AMBER.0, C_AMBER.1, C_AMBER.2)
}

/// The number of body lines a card shows: the wrapped body up to `max_lines` (KDE's `maximumLineCount`).
pub fn body_line_count(cr: &Context, view: &CardView, width: f64, max_lines: usize) -> usize {
    body_text(cr, view, width, max_lines).lines()
}

/// The summary's first line's top: under the header, KDE's 4 px top margin when the body or icon follows.
fn summary_top() -> f64 {
    CARD_PAD + HEADER_H + SMALL_SPACING
}

/// The first body line's top: under the header, and under the summary when there is one.
fn body_top(cr: &Context, view: &CardView, width: f64) -> f64 {
    let summary_gap = if !view.summary.is_empty() || !view.body.is_empty() { SMALL_SPACING } else { 0.0 };
    let summary_h = summary_text(cr, view, width).map_or(0.0, |t| t.height());
    CARD_PAD + HEADER_H + summary_gap + summary_h
}

/// A card's height from its content, KDE's rows: top padding, header, the summary's real lines, the body's real
/// wrapped lines, the footer (job 26 / reply 30 / files 128), the action row (26), bottom padding. Never under the
/// art's 74 px.
pub fn card_height(cr: &Context, view: &CardView, width: f64, max_lines: usize) -> f64 {
    let body_h = body_text(cr, view, width, max_lines).height();
    let mut h = body_top(cr, view, width) + body_h;
    let footer = footer_height(&view.footer);
    if footer > 0.0 {
        h += SMALL_SPACING + footer;
    }
    if !button_labels(view).is_empty() {
        h += SMALL_SPACING + BUTTON_H;
    }
    (h + CARD_PAD).max(CARD_MIN_H)
}

/// Moves a `Footer::Files`' chips to their row now the card's height is known (they are measured before it is).
pub fn place_footer(view: &mut CardView) {
    let buttons_h = if button_labels(view).is_empty() { 0.0 } else { BUTTON_H };
    let y = view.size.height - CARD_PAD - buttons_h - if buttons_h > 0.0 { SMALL_SPACING } else { 0.0 } - FILES_H;
    if let Footer::Files { chips, .. } = &mut view.footer {
        for chip in chips {
            chip.rect.1 = y;
        }
    }
}

/// The labels drawn in the action row (the reply's submit button replaces the others while replying).
fn button_labels(view: &CardView) -> Vec<String> {
    match &view.footer {
        Footer::Reply { submit, .. } => vec![submit.clone()],
        _ => view.buttons.clone(),
    }
}

// ---- classic colours (src/lib.rs) ----
const C_FONT: Rgb = Rgb(204, 255, 255); // COLOR_FONT
const C_BAR: Rgb = Rgb(82, 226, 128); // COLOR_BAR
const C_AMBER: Rgb = Rgb(255, 168, 40); // MEDIA_ICON_AMBER
const C_COVER: Rgb = Rgb(10, 21, 36); // the cover's dark inside

// ---- me1 colours (src/style_me1.rs; research section 1.3) ----
const M_TEXT: Rgb = Rgb(0x8C, 0xDB, 0xDC); // HUD cyan: text, icon, timeout line (M17)
const M_TITLE: Rgb = Rgb(0xDA, 0xFC, 0xFC);
const M_LABEL: Rgb = Rgb(0x99, 0xCC, 0xCC);
const M_LINE: Rgb = Rgb(0x7D, 0xD3, 0xE8);
const M_HOVER: Rgb = Rgb(0xFF, 0x9C, 0x5B); // amber: hover and focus only (M17), and the critical rim
const M_MENU_TEXT: Rgb = Rgb(0x31, 0x99, 0xC6);
const M_TRACK: Rgb = Rgb(0x01, 0x23, 0x43);
const M_TRACK_RIM: Rgb = Rgb(0x81, 0x8B, 0xA4);
const M_NAVY: Rgb = Rgb(0x04, 0x0F, 0x43); // the strip's band
const M_HIGHLIGHT: Rgb = Rgb(0xC1, 0xEC, 0xEF); // the hairlines' bright middle and the glint

/// Which of the HUD's looks (`style = classic|me1` in popup.conf, `HudStyle` in the HUD).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Classic,
    Me1,
}

/// What the pointer is over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hover {
    #[default]
    None,
    /// Somewhere on the card that is not a control (the click runs the default action).
    Card,
    Close,
    Configure,
    /// The n-th action button.
    Button(usize),
    /// The n-th file chip (`x-kde-urls`) in the pill row.
    Chip(usize),
    /// The n-th body link (`CardView::body_links.hrefs`): its URL opens, the card's default action does not run.
    Link(usize),
    /// The inline-reply field in the pill row.
    Field,
}

/// The one footer a card can have (KDE shows one at a time, research 4.5).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Footer {
    #[default]
    None,
    /// A job's progress, 0..1, and its text ("40 %", "2 of 5 files").
    Job { fraction: f64, label: String },
    /// The inline-reply field, open and focused (or only inviting, `CardView::reply_inviting`). `text` is what was
    /// typed so far.
    Reply { placeholder: String, text: String, submit: String },
    /// The notification's files (`x-kde-urls`) as chips, laid out by `chip_rects`; `more` did not fit ("+N").
    Files { chips: Vec<Chip>, more: usize },
}

/// One file chip: an icon and a name, in the pill row (S4).
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub name: String,
    pub icon: Option<Pixbuf>,
    /// Where it is drawn and clicked, in panel coordinates (from `chip_rects`).
    pub rect: (f64, f64, f64, f64),
}

// ---- the file chips (S4) ----
const CHIP_ICON: f64 = 12.0;
const CHIP_PAD: f64 = 4.0;
const CHIP_GAP: f64 = 4.0;
/// The room kept at the end of the row for "+N" when not every chip fits.
const CHIP_MORE_W: f64 = 22.0;
/// The widest one chip may be, so one long name does not take the whole row.
const CHIP_MAX_W: f64 = 120.0;
/// The chip name's text size.
pub const CHIP_TEXT_PX: f64 = SMALL_TEXT_PX;

/// The chips' rectangles in the pill row (`x 12 .. pill_x1` of a `width`-wide card, `h` high at `y`), from each name's
/// text width: an icon, the name, padding; each at most `CHIP_MAX_W` wide (the name is then ellipsised). All of them
/// when they fit; else as many as fit before a "+N" kept at the end (at least the first, narrowed). Returns the
/// rectangles and how many did not fit.
pub fn chip_rects(text_widths: &[f64], width: f64, y: f64, h: f64) -> (Vec<(f64, f64, f64, f64)>, usize) {
    let width_of = |tw: f64| (CHIP_PAD + CHIP_ICON + 3.0 + tw + CHIP_PAD).min(CHIP_MAX_W);
    let widths: Vec<f64> = text_widths.iter().map(|&tw| width_of(tw)).collect();
    let total: f64 = widths.iter().sum::<f64>() + CHIP_GAP * widths.len().saturating_sub(1) as f64;
    let x1 = pill_x1(width);
    let end = if total <= x1 - PILL_X0 { x1 } else { x1 - CHIP_MORE_W - CHIP_GAP };
    let mut rects = Vec::new();
    let mut x = PILL_X0;
    for w in &widths {
        if x + w > end {
            break;
        }
        rects.push((x, y, *w, h.min(CHIP_ROW_MAX_H)));
        x += w + CHIP_GAP;
    }
    if rects.is_empty() && !widths.is_empty() {
        rects.push((PILL_X0, y, (end - PILL_X0).max(CHIP_ICON + 2.0 * CHIP_PAD), h.min(CHIP_ROW_MAX_H)));
    }
    let more = widths.len() - rects.len();
    (rects, more)
}

/// The chips stay one 26 px row at the top of KDE's 128 px thumbnail room (our card has no thumbnailer).
const CHIP_ROW_MAX_H: f64 = BUTTON_H;

/// The advance width of `s` in `font` at `px`, as Pango measures it (trailing spaces included).
fn text_w(cr: &Context, s: &str, font: &str, px: f64) -> f64 {
    Text::new(cr, &text::escape(s), font, px, TextStyle::default(), 4096.0).one_line().width()
}

/// `Footer::Files` for these names and icons, measured in `font` (the card's), laid out by `chip_rects`.
pub fn files_footer(cr: &Context, files: Vec<(String, Option<Pixbuf>)>, width: f64, y: f64, h: f64) -> Footer {
    let font = palette(Style::Classic).font;
    let widths: Vec<f64> = files.iter().map(|(name, _)| text_w(cr, name, font, CHIP_TEXT_PX)).collect();
    let (rects, more) = chip_rects(&widths, width, y, h);
    let chips = files.into_iter().zip(rects).map(|((name, icon), rect)| Chip { name, icon, rect }).collect();
    Footer::Files { chips, more }
}

/// S6: `label` ("40% · 1.2 GiB of 3.0 GiB · 12.0 MiB/s · 2 min remaining") with its " · " parts dropped from the end
/// until it fits `width` in `font` at `px`; the first part always stays (ellipsised if even it is too wide).
pub fn fit_parts(cr: &Context, label: &str, font: &str, px: f64, width: f64) -> String {
    let parts: Vec<&str> = label.split(crate::jobs::format::SEP).collect();
    for n in (1..=parts.len()).rev() {
        let candidate = parts[..n].join(crate::jobs::format::SEP);
        if text_w(cr, &candidate, font, px) <= width {
            return candidate;
        }
    }
    let first = parts.first().copied().unwrap_or("");
    let mut out = String::new();
    for ch in first.chars() {
        let candidate = format!("{out}{ch}\u{2026}");
        if text_w(cr, &candidate, font, px) > width {
            break;
        }
        out.push(ch);
    }
    format!("{out}\u{2026}")
}

/// A card's drawn size in logical px: KDE's popup width and the content's height (`card_height`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardSize {
    pub width: f64,
    pub height: f64,
}

/// One body link's click box in panel coordinates (from Pango's `index_to_pos`), and its index in
/// `CardView::body_links.hrefs`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TextLink {
    pub link: usize,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// What `layout_body` measured: the body's top and height, its wrapped line count, and the link boxes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BodyGeom {
    pub top: f64,
    pub height: f64,
    pub lines: usize,
    pub links: Vec<TextLink>,
}

impl Default for CardSize {
    fn default() -> Self {
        Self { width: CARD_W, height: CARD_MIN_H }
    }
}

/// Everything one card shows, already decided: no lookups left.
#[derive(Clone, Debug)]
pub struct CardView {
    /// The header: app name (and " · origin").
    pub app_name: String,
    /// The app's icon: in the cover slot when there is no image, else small in the header.
    pub app_icon: Option<Pixbuf>,
    /// The notification's own picture (`image-data` / `image-path`), in the cover slot.
    pub image: Option<Pixbuf>,
    pub summary: String,
    /// Plain text (see `plain_text`); '\n' breaks a line.
    pub body: String,
    /// The body markup's spans (`links::parse`): what makes `<a href>` clickable. Empty views fall back to `body`.
    pub body_spans: Vec<links::Span>,
    /// The body wrapped into lines with its link pieces (`layout_body`); empty = draw `body` plainly (previews).
    pub body_links: links::Body,
    /// What `layout_body` measured with Pango (the body's top, height, line count and link boxes).
    pub body_geom: BodyGeom,
    /// Button labels in order, Reply first when there is one (KDE's order).
    pub buttons: Vec<String>,
    /// Draw the Configure control (the notification has a `settings` action, M8).
    pub configurable: bool,
    /// Urgency critical: no timeout line, the amber rim instead.
    pub critical: bool,
    /// The timeout left, 1 .. 0; None = no line (critical, timeout 0, ShowPopupTimeout off, animations off).
    pub level: Option<f64>,
    pub hover: Hover,
    pub footer: Footer,
    /// How many notifications wait unseen beyond the shown cards ("+N", M11); drawn when > 0.
    pub waiting: u32,
    /// The reply field is only inviting (drawn, not active: no caret, the submit button not drawn). S4.
    pub reply_inviting: bool,
    /// `x-kde-reply-submit-button-icon-name`, drawn in the submit button. S4.
    pub submit_icon: Option<Pixbuf>,
    /// The width and height this card is drawn and hit-tested at (KDE's popup width and the content's height).
    pub size: CardSize,
    /// KDE's `maximumLineCount` for the body; 0 in a plain `Default` view means 8.
    pub max_body_lines: usize,
    /// `[Cards] Opacity` (0..1): multiplies every background fill, never the text. 1 by default (opaque).
    pub opacity: f64,
}

impl Default for CardView {
    fn default() -> Self {
        Self {
            app_name: String::new(),
            app_icon: None,
            image: None,
            summary: String::new(),
            body: String::new(),
            body_spans: Vec::new(),
            body_links: links::Body::default(),
            body_geom: BodyGeom::default(),
            buttons: Vec::new(),
            configurable: false,
            critical: false,
            level: None,
            hover: Hover::None,
            footer: Footer::None,
            waiting: 0,
            reply_inviting: false,
            submit_icon: None,
            size: CardSize::default(),
            max_body_lines: 0,
            opacity: 1.0,
        }
    }
}

impl CardView {
    /// `max_body_lines`, with a default view (0) meaning KDE's 8.
    pub fn lines(&self) -> usize {
        if self.max_body_lines == 0 {
            crate::settings::DEFAULT_MAX_BODY_LINES
        } else {
            self.max_body_lines
        }
    }
}

impl CardView {
    /// The card of a notification as it first shows (timeout line full, nothing hovered). The pictures come from the
    /// caller (it owns the icon theme and decodes `n.image`).
    pub fn from_notification(n: &Notification, app_icon: Option<Pixbuf>, image: Option<Pixbuf>) -> CardView {
        let app_name = if n.origin_name.is_empty() { n.app_name.clone() } else { format!("{} \u{b7} {}", n.app_name, n.origin_name) };
        let mut buttons: Vec<String> = n.actions.reply.iter().cloned().collect();
        buttons.extend(n.actions.buttons.iter().map(|(_, label)| label.clone()));
        let critical = n.urgency == Urgency::Critical;
        CardView {
            app_name,
            app_icon,
            image,
            summary: n.summary.clone(),
            body: plain_text(&n.body),
            body_spans: links::parse(&n.body),
            buttons,
            configurable: n.actions.settings.is_some(),
            critical,
            level: (!critical && n.expire_timeout != 0).then_some(1.0),
            ..Default::default()
        }
    }

    /// Lays the summary and body out with Pango for the card's width, up to KDE's line cap, records the real body
    /// geometry and link boxes, and sets the card height. The card is the classic style (M18), so the font is Slider.
    pub fn layout_body(&mut self, cr: &Context, max_lines: usize) {
        self.max_body_lines = max_lines;
        let width = self.size.width;
        let body = body_text(cr, self, width, max_lines);
        let top = body_top(cr, self, width);
        let spans = view_spans(self);
        let (hrefs, ranges) = links::link_targets(&spans);
        self.size.height = card_height(cr, self, width, max_lines);
        // the drawn height (draw_card's), so the boxes move with their lines along the lower-left diagonal
        let h = self.size.height.max(CARD_MIN_H);
        let links = body
            .link_boxes(&ranges)
            .into_iter()
            .map(|b| TextLink { link: b.link, x: BODY_X + b.x + diag_indent(h - top - b.y - b.height), y: top + b.y, w: b.width, h: b.height })
            .collect();
        self.body_geom = BodyGeom { top, height: body.height(), lines: body.lines(), links };
        // Kept for the caller's link URLs (`cards.rs`): the hrefs, with Pango doing the wrapping.
        self.body_links = links::Body { lines: Vec::new(), hrefs };
    }
}

/// Effects of the motion on one frame (motion.rs): the text's own fade and the glint. `Fx::NONE` at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fx {
    pub text_alpha: f64,
    pub glint: Option<Glint>,
}

impl Fx {
    pub const NONE: Fx = Fx { text_alpha: 1.0, glint: None };
}

/// The media widget's images, loaded once: both backgrounds (`hud_art::background_path`: me1 takes the private
/// hi-res render when installed), the Prev / Play / Next sprite sheets (3 frames each: normal, hover, pressed) and
/// the progress-bar image cut into rim, dark cap, track, dark cap, rim (as src/lib.rs `load_frames` /
/// `load_bar_slices`).
pub struct CardArt {
    pub bg_classic: Pixbuf,
    pub bg_me1: Pixbuf,
    prev: [Pixbuf; 3],
    play: [Pixbuf; 3],
    next: [Pixbuf; 3],
    bar: [Pixbuf; 5],
}

impl CardArt {
    pub fn load() -> Result<CardArt, glib::Error> {
        let dir = asset_dir();
        let dir = dir.as_path();
        let frames = |name: &str| -> Result<[Pixbuf; 3], glib::Error> {
            let sheet = Pixbuf::from_file(dir.join(name))?;
            let (w, h) = (sheet.width() / 3, sheet.height());
            Ok(std::array::from_fn(|i| sheet.new_subpixbuf(i as i32 * w, 0, w, h)))
        };
        let bar = Pixbuf::from_file(dir.join("media-volume-bar.png"))?;
        let h = bar.height();
        Ok(CardArt {
            bg_classic: opaque_background(Pixbuf::from_file(hud_art::background_path(dir, "media-background.png", false))?),
            bg_me1: opaque_background(Pixbuf::from_file(hud_art::background_path(dir, "media-background.png", true))?),
            prev: frames("media-prev.png")?,
            play: frames("media-play.png")?,
            next: frames("media-next.png")?,
            bar: [
                bar.new_subpixbuf(0, 0, 9, h),
                bar.new_subpixbuf(9, 0, 14, h),
                bar.new_subpixbuf(23, 0, 143, h),
                bar.new_subpixbuf(166, 0, 14, h),
                bar.new_subpixbuf(180, 0, 9, h),
            ],
        })
    }
}

/// The media art as an opaque background (owner, 2026-11-24): its interior is alpha 191/255, which let the desktop
/// show through every card. Every pixel with any alpha becomes fully opaque; the pixels with alpha 0 stay transparent,
/// so the art's SHAPE is unchanged (the transparent outside, the rounded corners and the transparent X pocket under
/// the mute readout). `[Cards] Opacity` still fades the whole thing at draw time.
fn opaque_background(pixbuf: Pixbuf) -> Pixbuf {
    let (w, h, channels, rowstride) = (pixbuf.width(), pixbuf.height(), pixbuf.n_channels() as usize, pixbuf.rowstride() as usize);
    if channels != 4 {
        return pixbuf;
    }
    // SAFETY: the pixbuf is ours (just loaded) and is not shared; `pixels()` is the crate's own mutable data view.
    let data = unsafe { pixbuf.pixels() };
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = y * rowstride + x * channels;
            if data[i + 3] > 0 {
                data[i + 3] = 255;
            }
        }
    }
    pixbuf
}

// ---- text ----

/// The sanitised body (research 2.5: only b, i, u, a, img, br, table, tr, td survive, entities escaped) as plain
/// text: `<br/>` becomes a line break, every other tag is dropped, and the entities are turned back into characters.
/// Implemented on `links::parse`, so the plain text and the clickable spans always agree.
pub fn plain_text(markup: &str) -> String {
    links::plain(&links::parse(markup))
}

/// `text` broken into lines no wider than `width` (Pango's word/character wrapping), at most `max_lines`; when it
/// does not fit, the last line ends in "…".
pub fn wrap(cr: &Context, text: &str, font: &str, size: f64, width: f64, max_lines: usize) -> Vec<String> {
    let t = Text::new(cr, &text::escape(text), font, size, TextStyle::default(), width).capped(max_lines);
    let mut lines = t.line_texts();
    if t.is_ellipsized() {
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && text_w(cr, &format!("{last}\u{2026}"), font, size) > width {
                last.pop();
            }
            last.push('\u{2026}');
        }
    }
    lines
}

fn font_installed(family: &str) -> bool {
    // as src/style_me1.rs: a family really installed measures differently from one that cannot exist
    let Ok(surface) = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1) else { return false };
    let Ok(cr) = Context::new(&surface) else { return false };
    let probe = "Mmmmmm iiiii 0123456 WWWW";
    text_w(&cr, probe, family, 20.0) != text_w(&cr, probe, "NoSuchFamily-normandy", 20.0)
}

/// me1's body font: Tigensu_jpn (ME1's `$AeroLight`, research 1.3), else Slider (src/style_me1.rs `body`).
fn me1_body() -> &'static str {
    static F: OnceLock<&'static str> = OnceLock::new();
    F.get_or_init(|| if font_installed("Tigensu_jpn") { "Tigensu_jpn" } else { "Slider" })
}

/// me1's title font: Biomass_jpn, else Slider (src/style_me1.rs `title_font`).
fn me1_title() -> &'static str {
    static F: OnceLock<&'static str> = OnceLock::new();
    F.get_or_init(|| if font_installed("Biomass_jpn") { "Biomass_jpn" } else { "Slider" })
}

/// The colours and fonts of one style for the card.
struct Palette {
    header: Rgb,
    summary: Rgb,
    body: Rgb,
    line: (Rgb, f64),
    readout: Rgb,
    control: (Rgb, f64),
    hover: Rgb,
    rim: Rgb,
    font: &'static str,
}

fn palette(style: Style) -> Palette {
    match style {
        // the HUD's classic media widget: everything in COLOR_FONT, controls COLOR_BAR, hover and the readout amber
        Style::Classic => Palette {
            header: C_FONT,
            summary: C_FONT,
            body: C_FONT,
            line: (C_FONT, 150.0 / 255.0),
            readout: C_AMBER,
            control: (C_BAR, 0.6),
            hover: C_AMBER,
            rim: C_AMBER,
            font: "Slider",
        },
        // M17: cyan text, icon and line; amber only for hover / focus (and the critical rim, as briefed)
        Style::Me1 => Palette {
            header: M_LABEL,
            summary: M_TITLE,
            body: M_TEXT,
            line: (M_TEXT, 0.9),
            readout: M_TEXT,
            control: (M_MENU_TEXT, 1.0),
            hover: M_HOVER,
            rim: M_HOVER,
            font: me1_body(),
        },
    }
}

// ---- small pieces ----

fn fill_rect(cr: &Context, (x, y, w, h): (f64, f64, f64, f64), color: Rgb, alpha: f64) {
    let _ = cr.save();
    set_source(cr, color, alpha);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// A background fill multiplied by the card's `[Cards] Opacity` (text is never multiplied).
fn fill_rect_op(cr: &Context, rect: (f64, f64, f64, f64), color: Rgb, alpha: f64, opacity: f64) {
    fill_rect(cr, rect, color, alpha * opacity.clamp(0.0, 1.0));
}

fn stroke_rect(cr: &Context, (x, y, w, h): (f64, f64, f64, f64), color: Rgb, alpha: f64) {
    let _ = cr.save();
    set_source(cr, color, alpha);
    cr.set_line_width(1.0);
    cr.rectangle(x + 0.5, y + 0.5, w - 1.0, h - 1.0);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// `pixbuf` drawn as large as fits in `rect`, centred, keeping its aspect ratio.
fn draw_fitted(cr: &Context, pixbuf: &Pixbuf, (x, y, w, h): (f64, f64, f64, f64)) {
    let (pw, ph) = (pixbuf.width().max(1) as f64, pixbuf.height().max(1) as f64);
    let k = (w / pw).min(h / ph);
    let (dw, dh) = (pw * k, ph * k);
    draw_scaled_pixbuf(cr, pixbuf, x + (w - dw) / 2.0, y + (h - dh) / 2.0, dw, dh);
}

/// `pixbuf` in shades of one colour, as large as fits in `rect`: ME1's icons are flat cyan, but a coloured app icon
/// drawn as a flat silhouette loses its glyph (a terminal icon becomes a plain square). So the icon is made grey
/// (HSL saturation 0), multiplied by `color` (white parts become `color`, dark parts stay dark) and cut back to its
/// own alpha.
fn draw_icon_tinted(cr: &Context, pixbuf: &Pixbuf, rect: (f64, f64, f64, f64), color: Rgb, alpha: f64) {
    let _ = cr.save();
    cr.push_group();
    draw_fitted(cr, pixbuf, rect);
    let Ok(icon) = cr.pop_group() else {
        let _ = cr.restore();
        return;
    };
    cr.push_group();
    let _ = cr.set_source(&icon);
    let _ = cr.paint();
    cr.set_operator(Operator::HslSaturation);
    cr.set_source_rgb(0.5, 0.5, 0.5);
    let _ = cr.paint();
    cr.set_operator(Operator::Multiply);
    set_source(cr, color, 1.0);
    let _ = cr.paint();
    cr.set_operator(Operator::DestIn);
    let _ = cr.set_source(&icon);
    let _ = cr.paint();
    if let Ok(tinted) = cr.pop_group() {
        cr.set_operator(Operator::Over);
        let _ = cr.set_source(&tinted);
        let _ = cr.paint_with_alpha(alpha);
    }
    let _ = cr.restore();
}

/// The X and the cog in the header (as the HUD's tab buttons: dim until hovered, then amber).
fn draw_header_control(cr: &Context, rect: (f64, f64, f64, f64), close: bool, hovered: bool, p: &Palette) {
    let (cx, cy) = (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0);
    let _ = cr.save();
    if hovered {
        set_source(cr, p.hover, 1.0);
    } else {
        set_source(cr, p.control.0, p.control.1);
    }
    cr.set_line_width(if close { 1.8 } else { 1.2 });
    cr.new_path();
    if close {
        // the X fills its rectangle less a 2 px margin (11 px across in CLOSE_RECT; was a fixed 8)
        let h = (rect.2.min(rect.3) / 2.0 - 2.0).max(4.0);
        cr.move_to(cx - h, cy - h);
        cr.line_to(cx + h, cy + h);
        cr.move_to(cx + h, cy - h);
        cr.line_to(cx - h, cy + h);
    } else {
        // a cog: a ring and eight teeth
        cr.arc(cx, cy, 3.0, 0.0, std::f64::consts::TAU);
        for k in 0..8 {
            let a = k as f64 * std::f64::consts::TAU / 8.0;
            cr.move_to(cx + 4.0 * a.cos(), cy + 4.0 * a.sin());
            cr.line_to(cx + 6.0 * a.cos(), cy + 6.0 * a.sin());
        }
    }
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// A horizontal bright spot sliding along a line (the ME1 glint), `centre` in user units, over `rect`.
fn draw_glint(cr: &Context, rect: (f64, f64, f64, f64), centre: f64, half_width: f64, alpha: f64) {
    if alpha <= 0.0 {
        return;
    }
    let _ = cr.save();
    let g = LinearGradient::new(centre - half_width, 0.0, centre + half_width, 0.0);
    let Rgb(r, gr, b) = M_HIGHLIGHT;
    let (r, gr, b) = (r as f64 / 255.0, gr as f64 / 255.0, b as f64 / 255.0);
    g.add_color_stop_rgba(0.0, r, gr, b, 0.0);
    g.add_color_stop_rgba(0.5, r, gr, b, alpha);
    g.add_color_stop_rgba(1.0, r, gr, b, 0.0);
    let _ = cr.set_source(&g);
    cr.rectangle(rect.0, rect.1, rect.2, rect.3);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// Where the n buttons of a row go: `n` equal widths sharing `x0 .. x1` with `gap` between (M12: all of them, narrower
/// when there are more, as KDE).
fn button_rects(n: usize, x0: f64, x1: f64, y: f64, h: f64, gap: f64) -> Vec<(f64, f64, f64, f64)> {
    if n == 0 {
        return Vec::new();
    }
    let w = (x1 - x0 - gap * (n as f64 - 1.0)) / n as f64;
    (0..n).map(|i| (x0 + i as f64 * (w + gap), y, w, h)).collect()
}

/// Which end of a button is cut at 45 degrees (the HUD's Prev / Next shapes): the first of several has its left end
/// cut, the last its right end, the rest (and a single one) are straight.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    Left,
    Straight,
    Right,
}

fn ends_of(i: usize, n: usize) -> Ends {
    match (i, n) {
        (_, 1) => Ends::Straight,
        (0, _) => Ends::Left,
        (i, n) if i + 1 == n => Ends::Right,
        _ => Ends::Straight,
    }
}

/// me1's push button, after src/style_me1.rs `loot_button` (the loot screen's button: a centre dark in the middle,
/// a hairline frame, 6 px end caps, cut ends at 45 degrees; hover orange), in a compact form.
fn me1_button(cr: &Context, (x, y, w, h): (f64, f64, f64, f64), label: &str, hovered: bool, ends: Ends, label_px: f64, text_alpha: f64) {
    let cap = 6.0_f64.min(w / 4.0);
    let cut = h.min(w / 3.0);
    let (cut_l, cut_r) = (if ends == Ends::Left { cut } else { 0.0 }, if ends == Ends::Right { cut } else { 0.0 });
    let outline = |inset: f64| {
        cr.new_path();
        cr.move_to(x + inset, y + inset);
        cr.line_to(x + w - inset, y + inset);
        cr.line_to(x + w - cut_r - if cut_r > 0.0 { 0.0 } else { inset }, y + h - inset);
        cr.line_to(x + cut_l + if cut_l > 0.0 { 0.0 } else { inset }, y + h - inset);
        cr.close_path();
    };
    let gradient = |stops: &[(f64, Rgb, f64)]| {
        let g = LinearGradient::new(0.0, y, 0.0, y + h);
        for &(o, Rgb(r, gr, b), a) in stops {
            g.add_color_stop_rgba(o, r as f64 / 255.0, gr as f64 / 255.0, b as f64 / 255.0, a);
        }
        g
    };
    let (centre_in, centre_out, alphas, cap_a, cap_b, frame, label_color) = if hovered {
        (Rgb(0xBA, 0x4A, 0x01), Rgb(0xFE, 0x94, 0x4E), (0.353, 0.714), Rgb(0xBA, 0x4A, 0x01), Rgb(0xFE, 0x94, 0x4E), M_HOVER, Rgb(0xFF, 0xFF, 0xFF))
    } else {
        (Rgb(0x18, 0x48, 0x67), Rgb(0x2E, 0x95, 0xC0), (0.612, 0.573), Rgb(0x24, 0x69, 0x97), Rgb(0x84, 0xC6, 0xE1), Rgb(0x00, 0xCC, 0xFF), Rgb(0xCC, 0xCC, 0xCC))
    };
    let _ = cr.save();
    outline(0.0);
    cr.clip();
    let _ = cr.set_source(&gradient(&[(0.0, centre_out, alphas.1), (0.5, centre_in, alphas.0), (1.0, centre_out, alphas.1)]));
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
    let _ = cr.set_source(&gradient(&[(0.0, cap_b, 1.0), (0.5, cap_a, 1.0), (1.0, cap_b, 1.0)]));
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
    cr.reset_clip();
    set_source(cr, frame, 1.0);
    cr.set_line_width(1.0);
    outline(0.5);
    let _ = cr.stroke();
    let _ = cr.restore();
    // the label: Biomass capitals, centred by its ink, nudged away from a cut end
    let shift = match ends {
        Ends::Left => cut / 4.0,
        Ends::Right => -cut / 4.0,
        Ends::Straight => 0.0,
    };
    // Biomass capitals are wide: a narrow button first shrinks its label (down to 70 %), then ellipsises it
    let room = (w - 2.0 * cap - cut / 4.0).max(4.0);
    let upper = label.to_uppercase();
    let mut px = label_px;
    let width_at = |px: f64| Text::new(cr, &text::escape(&upper), me1_title(), px, TextStyle::default(), 4096.0).width();
    while px > label_px * 0.7 && width_at(px) > room {
        px -= 0.25;
    }
    let t = Text::new(cr, &text::escape(&upper), me1_title(), px, TextStyle::default(), room).one_line();
    t.draw(cr, x + w / 2.0 + shift, y + (h - t.height()) / 2.0, Some(Align::Center), label_color, text_alpha);
}

/// me1's thin bar on its dark track (src/style_me1.rs `bar`): the fill darkens toward its start and ends in a 2.5 px
/// bright edge. `value` runs left to right. `opacity` multiplies the background fills.
fn me1_bar(cr: &Context, (x, y, w, h): (f64, f64, f64, f64), value: f64, color: Rgb, opacity: f64) {
    fill_rect_op(cr, (x, y, w, h), M_TRACK_RIM, 0.486, opacity);
    fill_rect_op(cr, (x + 1.0, y + 1.0, w - 2.0, h - 2.0), M_TRACK, 0.85, opacity);
    let (fx, fy, fh) = (x + 1.0, y + 1.0, h - 2.0);
    let fw = (w - 2.0) * value.clamp(0.0, 1.0);
    if fw < 0.5 || fh <= 0.0 {
        return;
    }
    let mix = |a: Rgb, b: Rgb, t: f64| {
        let m = |p: u8, q: u8| (p as f64 + (q as f64 - p as f64) * t).round() as u8;
        Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
    };
    let _ = cr.save();
    let g = LinearGradient::new(fx, 0.0, fx + fw, 0.0);
    let op = opacity.clamp(0.0, 1.0);
    for (o, Rgb(r, gr, b)) in [(0.0, mix(color, M_TRACK, 0.55)), (1.0, color)] {
        g.add_color_stop_rgba(o, r as f64 / 255.0, gr as f64 / 255.0, b as f64 / 255.0, op);
    }
    let _ = cr.set_source(&g);
    cr.rectangle(fx, fy, fw, fh);
    let _ = cr.fill();
    let _ = cr.restore();
    let edge = 2.5_f64.min(fw);
    fill_rect_op(cr, (fx + fw - edge, fy, edge, fh), mix(color, Rgb(255, 255, 255), 0.6), 1.0, opacity);
}

// ---- the media card ----

/// Draws the media card in panel coordinates (x 0 = the art's left edge; the window's 6 px strip is at x -6 .. 0).
pub fn draw_card(cr: &Context, art: &CardArt, view: &CardView, style: Style, fx: Fx) {
    let p = palette(style);
    let ta = fx.text_alpha;
    let op = view.opacity.clamp(0.0, 1.0);
    let (w, h) = (view.size.width, view.size.height.max(CARD_MIN_H));
    let bg = match style {
        Style::Classic => &art.bg_classic,
        Style::Me1 => &art.bg_me1,
    };
    // 40 px left: the art's lower-left diagonal corner; 52 px right: the readout, steps and X pocket; 34 px top:
    // the top line and the pocket above it; 40 px bottom: the diagonal and the buttons' dark band.
    draw_nine_slice(cr, bg, 0.0, 0.0, w, h, 40.0, 52.0, 34.0, 40.0, op);

    // Header (KDE's NotificationHeader): the small app icon, the app name elided up to the Configure slot, then
    // Configure and the X. The app icon is here even when the cover shows the notification's own image.
    let (ix, iy, iw, ih) = HEADER_ICON_RECT;
    if let Some(icon) = &view.app_icon {
        draw_fitted(cr, icon, (ix, iy, iw, ih));
    }
    let name_x = ix + iw + SMALL_SPACING;
    let (cx, cy, cw, ch) = configure_rect(w);
    let room = (cx - 4.0 - name_x).max(20.0);
    let name = Text::new(cr, &text::escape(&view.app_name), p.font, BUTTON_TEXT_PX, TextStyle::default(), room).one_line();
    name.draw(cr, name_x, 10.0, Some(Align::Left), p.header, ta);
    if view.configurable {
        draw_header_control(cr, (cx, cy, cw, ch), false, view.hover == Hover::Configure, &p);
    }
    draw_header_control(cr, close_rect(w), true, view.hover == Hover::Close, &p);

    // The top line: the timeout, draining toward the right (M5); frozen while hovered (the caller stops the clock).
    // None for critical: the rim below instead. It stretches with the width; the steps stay under the X pocket.
    if let Some(level) = view.level.filter(|_| !view.critical) {
        let _ = cr.save();
        set_source(cr, p.line.0, p.line.1);
        hud_art::draw_top_line_width(cr, level, Anchor::Right, w);
        let _ = cr.restore();
    }
    if let Some(g) = fx.glint {
        draw_glint(cr, (-1.0, 3.0, w + 1.0, 4.0), -1.0 + (w + 1.0) * g.top, 40.0, g.alpha);
    }
    if view.waiting > 0 {
        let (rx, ry) = readout(w);
        let more = Text::new(cr, &text::escape(&format!("+{}", view.waiting)), p.font, SMALL_TEXT_PX, TextStyle::default(), 60.0).one_line();
        more.draw(cr, rx, ry, Some(Align::Right), p.readout, ta);
    }

    // Summary on the title row and the body under it: both beside the image when there is one, full width otherwise
    // (KDE's summary/body `columnSpan`), wrapped and capped by Pango.
    // Lines near the bottom move right along the art's lower-left diagonal (diag_indent).
    if let Some(summary) = summary_text(cr, view, w) {
        let top = summary_top();
        summary.draw_indented(cr, BODY_X, top, p.summary, ta, |bottom| diag_indent(h - top - bottom));
    }
    let body = body_text(cr, view, w, view.lines());
    let top = body_geom_top(cr, view, w);
    body.draw_indented(cr, BODY_X, top, p.body, ta, |bottom| diag_indent(h - top - bottom));

    // KDE's `Components.Icon`: the notification's own image, `iconSizes.large` (48 px), top-aligned at the right and
    // beside the summary/body. No image: KDE shows no icon column at all (only the small header icon), so the text
    // takes the full width and nothing is drawn here.
    if let Some(image) = &view.image {
        let (x, y, cw, ch) = cover_rect(w);
        draw_fitted(cr, image, (x + 2.0, y + 2.0, cw - 4.0, ch - 4.0));
    }

    // The footer in the pill row, above the action row: a job's progress, the reply field (focused: amber, the focus
    // colour), or the file chips in KDE's thumbnail room.
    let footer_h = footer_height(&view.footer);
    let buttons = button_labels(view);
    let buttons_h = if buttons.is_empty() { 0.0 } else { BUTTON_H };
    let footer_y = h - CARD_PAD - buttons_h - if buttons_h > 0.0 { SMALL_SPACING } else { 0.0 } - footer_h;
    match &view.footer {
        Footer::None => {}
        Footer::Job { fraction, label } => {
            let (x0, y, pw, ph) = pill_rect(w, footer_y, JOB_H);
            let x1 = x0 + pw;
            let rim = 9.0;
            let bar_y = y + (ph - 18.0) / 2.0;
            // S6: the label's " · " parts that do not fit are left out from the end (the percentage always stays)
            let label = &fit_parts(cr, label, p.font, SMALL_TEXT_PX, x1 - x0 - 2.0 * rim - 8.0);
            match style {
                Style::Classic => {
                    // rim, dark cap, the blue track stretched across, dark cap, rim; the fill over the track
                    draw_scaled_pixbuf(cr, &art.bar[0], x0, bar_y, rim, 18.0);
                    draw_scaled_pixbuf(cr, &art.bar[1], x0 + rim, bar_y, 4.0, 18.0);
                    draw_scaled_pixbuf(cr, &art.bar[2], x0 + rim + 4.0, bar_y, x1 - x0 - 2.0 * rim - 8.0, 18.0);
                    draw_scaled_pixbuf(cr, &art.bar[3], x1 - rim - 4.0, bar_y, 4.0, 18.0);
                    draw_scaled_pixbuf(cr, &art.bar[4], x1 - rim, bar_y, rim, 18.0);
                    let (tx, tw) = (x0 + rim + 4.0, x1 - x0 - 2.0 * rim - 8.0);
                    fill_rect_op(cr, (tx, bar_y + 4.0, tw * fraction.clamp(0.0, 1.0), 10.0), C_FONT, 150.0 / 255.0, op);
                    let t = Text::new(cr, &text::escape(label), p.font, SMALL_TEXT_PX, TextStyle::default(), x1 - x0).one_line();
                    t.draw(cr, (x0 + x1) / 2.0, bar_y + 4.0, Some(Align::Center), C_FONT, ta);
                }
                Style::Me1 => {
                    me1_bar(cr, (x0 + 2.0, bar_y + 4.0, x1 - x0 - 4.0, 10.0), *fraction, M_LINE, op);
                    let t = Text::new(cr, &text::escape(label), p.font, SMALL_TEXT_PX, TextStyle::default(), x1 - x0).one_line();
                    t.draw(cr, (x0 + x1) / 2.0, bar_y + 5.0, Some(Align::Center), M_TITLE, ta);
                }
            }
        }
        Footer::Reply { placeholder, text: typed, .. } => {
            let field = pill_rect(w, footer_y, REPLY_H);
            match style {
                Style::Classic => fill_rect_op(cr, field, C_COVER, 0.96, op),
                Style::Me1 => fill_rect_op(cr, field, M_NAVY, 0.92, op),
            }
            stroke_rect(cr, field, p.hover, 0.9);
            let (shown, color, alpha) = if typed.is_empty() { (placeholder.as_str(), p.body, 0.55) } else { (typed.as_str(), p.body, 1.0) };
            let t = Text::new(cr, &text::escape(shown), p.font, BUTTON_TEXT_PX, TextStyle::default(), field.2 - 14.0).one_line();
            let ty = field.1 + (field.3 - BUTTON_TEXT_PX) / 2.0;
            t.draw(cr, field.0 + 5.0, ty, Some(Align::Left), color, alpha * ta);
            // the caret, after the typed text (at the start before anything is typed); none while only inviting
            if !view.reply_inviting {
                let caret_x = field.0 + 5.0 + if typed.is_empty() { 0.0 } else { t.width() + 1.5 };
                fill_rect(cr, (caret_x, field.1 + 4.0, 1.0, field.3 - 8.0), p.hover, 1.0);
            }
        }
        Footer::Files { chips, more } => {
            for (i, chip) in chips.iter().enumerate() {
                let (x, y, cw, chh) = chip.rect;
                let hovered = view.hover == Hover::Chip(i);
                fill_rect_op(cr, chip.rect, C_COVER, 0.85, op);
                if let Some(icon) = &chip.icon {
                    draw_fitted(cr, icon, (x + CHIP_PAD, y + (chh - CHIP_ICON) / 2.0, CHIP_ICON, CHIP_ICON));
                }
                let tx = x + CHIP_PAD + CHIP_ICON + 3.0;
                let room = (x + cw - CHIP_PAD - tx).max(0.0);
                let t = Text::new(cr, &text::escape(&chip.name), p.font, CHIP_TEXT_PX, TextStyle::default(), room).one_line();
                t.draw(cr, tx, y + (chh - CHIP_TEXT_PX) / 2.0 + 0.5, Some(Align::Left), if hovered { p.hover } else { p.body }, ta);
            }
            if *more > 0 {
                let x1 = pill_x1(w);
                let t = Text::new(cr, &text::escape(&format!("+{more}")), p.font, CHIP_TEXT_PX, TextStyle::default(), 60.0).one_line();
                t.draw(cr, x1 - 2.0, footer_y + (CHIP_ROW_MAX_H - CHIP_TEXT_PX) / 2.0 + 0.5, Some(Align::Right), p.readout, ta);
            }
        }
    }

    // The buttons: with the reply field open only its submit button (KDE hides the others while replying), else
    // every action in one row, narrower when there are more (M12). No actions: the row stays empty (M10).
    if !buttons.is_empty() {
        let y = buttons_y(h);
        let n = buttons.len();
        for (i, (rect, label)) in button_rects(n, BUTTONS_X0, pill_x1(w), y, BUTTON_H, BUTTONS_GAP).into_iter().zip(&buttons).enumerate() {
            let hovered = view.hover == Hover::Button(i);
            let ends = ends_of(i, n);
            match style {
                Style::Classic => {
                    let frames = match ends {
                        Ends::Left => &art.prev,
                        Ends::Straight => &art.play,
                        Ends::Right => &art.next,
                    };
                    draw_scaled_pixbuf(cr, &frames[if hovered { 1 } else { 0 }], rect.0, rect.1, rect.2, rect.3);
                    let mut shift = match ends {
                        Ends::Left => 4.0,
                        Ends::Right => -4.0,
                        Ends::Straight => 0.0,
                    };
                    let mut room = rect.2 - 12.0;
                    // the reply's submit button: its icon (x-kde-reply-submit-button-icon-name) before the label
                    if let (Footer::Reply { .. }, Some(icon)) = (&view.footer, &view.submit_icon) {
                        let label_t = Text::new(cr, &text::escape(label), p.font, BUTTON_TEXT_PX, TextStyle::default(), room).one_line();
                        let text_w = label_t.width().min(room - 14.0);
                        let x = rect.0 + rect.2 / 2.0 + shift - (text_w + 14.0) / 2.0;
                        draw_fitted(cr, icon, (x, rect.1 + 6.0, 12.0, 12.0));
                        shift += 7.0;
                        room -= 14.0;
                    }
                    let t = Text::new(cr, &text::escape(label), p.font, BUTTON_TEXT_PX, TextStyle::default(), room).one_line();
                    t.draw(cr, rect.0 + rect.2 / 2.0 + shift, rect.1 + BUTTON_LABEL_DY, Some(Align::Center), C_FONT, ta);
                }
                Style::Me1 => me1_button(cr, rect, label, hovered, ends, 9.0, ta),
            }
        }
    }

    // Critical: the rim up the left edge, in the slider's place (M9).
    if view.critical {
        fill_rect_op(cr, rim_rect(h), p.rim, 1.0, op);
    }
}

/// The body's top from the already measured geometry when `layout_body` ran (the draw path uses it), else measured
/// now (a view drawn without `layout_body`, e.g. an early preview test).
fn body_geom_top(cr: &Context, view: &CardView, w: f64) -> f64 {
    if view.body_geom.lines > 0 || view.body_geom.height > 0.0 {
        view.body_geom.top
    } else {
        body_top(cr, view, w)
    }
}

/// The nine destination rectangles of a nine-slice of `w` x `h` with natural borders `l`/`r`/`t`/`b`, in the order
/// corners, top/bottom/left/right edges, middle. The middle bands stretch; nothing is negative at the minimum size
/// (`w <= l + r` or `h <= t + b` gives a zero middle).
pub fn nine_slice_rects(w: f64, h: f64, l: f64, r: f64, t: f64, b: f64) -> [(f64, f64, f64, f64); 9] {
    let (mw, mh) = ((w - l - r).max(0.0), (h - t - b).max(0.0));
    [
        (0.0, 0.0, l, t),
        (w - r, 0.0, r, t),
        (0.0, h - b, l, b),
        (w - r, h - b, r, b),
        (l, 0.0, mw, t),
        (l, h - b, mw, b),
        (0.0, t, l, mh),
        (w - r, t, r, mh),
        (l, t, mw, mh),
    ]
}

/// Draws `pixbuf` as a nine-slice: `l`/`r`/`t`/`b` are the natural (unstretched) borders, the middle bands stretch to
/// `w` x `h`. Used for the media art: the corners, the left rim, the top line, the stepped readout and the X pocket
/// keep their size; only the interior stretches. A size under the borders draws no middle (clamped, never negative).
fn draw_nine_slice(cr: &Context, pixbuf: &Pixbuf, x: f64, y: f64, w: f64, h: f64, l: f64, r: f64, t: f64, b: f64, alpha: f64) {
    let (pw, ph) = (pixbuf.width() as f64, pixbuf.height() as f64);
    let l = l.min(pw);
    let r = r.min(pw - l);
    let t = t.min(ph);
    let b = b.min(ph - t);
    let (mw, mh) = ((w - l - r).max(0.0), (h - t - b).max(0.0));
    let (pw_m, ph_m) = ((pw - l - r).max(0.0), (ph - t - b).max(0.0));
    let piece = |sx: f64, sy: f64, sw: f64, sh: f64, dx: f64, dy: f64, dw: f64, dh: f64| {
        if sw > 0.0 && sh > 0.0 && dw > 0.0 && dh > 0.0 {
            let sub = pixbuf.new_subpixbuf(sx as i32, sy as i32, sw as i32, sh as i32);
            draw_scaled_pixbuf_alpha(cr, &sub, dx, dy, dw, dh, alpha);
        }
    };
    // corners
    piece(0.0, 0.0, l, t, x, y, l, t);
    piece(pw - r, 0.0, r, t, x + w - r, y, r, t);
    piece(0.0, ph - b, l, b, x, y + h - b, l, b);
    piece(pw - r, ph - b, r, b, x + w - r, y + h - b, r, b);
    // edges
    piece(l, 0.0, pw_m, t, x + l, y, mw, t);
    piece(l, ph - b, pw_m, b, x + l, y + h - b, mw, b);
    piece(0.0, t, l, ph_m, x, y + t, l, mh);
    piece(pw - r, t, r, ph_m, x + w - r, y + t, r, mh);
    // middle
    piece(l, t, pw_m, ph_m, x + l, y + t, mw, mh);
}

/// What is under the pointer at (x, y) in panel coordinates (the window's x minus `CARD_LEFT_STRIP`), from the same
/// rectangles `draw_card` draws with, so the two cannot drift apart: the X in its pocket (`CLOSE_RECT`, also its
/// click area), Configure when drawn, the n-th action button (the row as drawn: with the reply field open only its
/// submit button), anywhere else on the art = the card itself, outside it (the strip, or past the edges) = nothing.
pub fn hit_at(view: &CardView, x: f64, y: f64) -> Hover {
    let (w, h) = (view.size.width, view.size.height.max(CARD_MIN_H));
    let inside = |(rx, ry, rw, rh): (f64, f64, f64, f64)| x >= rx && x < rx + rw && y >= ry && y < ry + rh;
    if !inside((0.0, 0.0, w, h)) {
        return Hover::None;
    }
    if inside(close_rect(w)) {
        return Hover::Close;
    }
    if view.configurable && inside(configure_rect(w)) {
        return Hover::Configure;
    }
    let footer_h = footer_height(&view.footer);
    let buttons = button_labels(view);
    let buttons_h = if buttons.is_empty() { 0.0 } else { BUTTON_H };
    let footer_y = h - CARD_PAD - buttons_h - if buttons_h > 0.0 { SMALL_SPACING } else { 0.0 } - footer_h;
    match &view.footer {
        Footer::Reply { .. } if inside(pill_rect(w, footer_y, REPLY_H)) => return Hover::Field,
        Footer::Files { chips, .. } => {
            if let Some(i) = chips.iter().position(|c| inside(c.rect)) {
                return Hover::Chip(i);
            }
        }
        _ => {}
    }
    let n = buttons.len();
    if let Some(i) = button_rects(n, BUTTONS_X0, pill_x1(w), buttons_y(h), BUTTON_H, BUTTONS_GAP).into_iter().position(inside) {
        return Hover::Button(i);
    }
    if let Some(link) = link_at(view, x, y) {
        return Hover::Link(link);
    }
    Hover::Card
}

/// The body link at (x, y) in panel coordinates, from the boxes `layout_body` measured with Pango's `index_to_pos`:
/// the link text only (not its surrounding space). None = plain body text (the click stays the card's default action).
fn link_at(view: &CardView, x: f64, y: f64) -> Option<usize> {
    view.body_geom
        .links
        .iter()
        .find(|b| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h)
        .map(|b| b.link)
}

// ---- the ME1 strip ----

/// The strip's row height and its visible width at rest, in stage px (1280 x 720; research 1.2). The band itself is
/// 419.5 long and fades from alpha 0.80 to 0.30 over 294.6; the part past the visible width is past the screen edge.
pub const STRIP_ROW: f64 = 32.0;
pub const STRIP_VISIBLE: f64 = crate::motion::STRIP_VISIBLE_STAGE;
const STRIP_BAND_LEN: f64 = 419.5;
const STRIP_FADE_LEN: f64 = 294.6;
const STRIP_ICON: (f64, f64) = (5.1, 22.0); // x, size (ME1's icon is 21.7 x 25.5 at x 1079.6 - 1074.5)
const STRIP_TEXT_X: f64 = 51.1; // 1125.6 - 1074.5
const STRIP_TEXT_PX: f64 = 12.0;
/// The hover details above the row (our addition): left margin, app-name and body sizes, the body's line pitch, the
/// reply field and button rows, the picture's size.
const DETAIL_X: f64 = 12.0;
const DETAIL_LABEL_PX: f64 = 9.0;
const DETAIL_BODY_PX: f64 = 11.0;
const DETAIL_PITCH: f64 = 14.0;
const DETAIL_ROW_H: f64 = 16.0;
const DETAIL_THUMB: f64 = 40.0;
const DETAIL_MAX_LINES: usize = 4;

/// The stage-to-output scale for an output `height` logical px tall (1.5 at 1080p).
pub fn strip_scale(height: f64) -> f64 {
    height / 720.0
}

/// The strip's layout in stage px: (block height, the details' height above the row, body lines).
fn strip_layout(cr: &Context, view: &CardView, expanded: bool) -> (f64, f64, Vec<String>) {
    if !expanded {
        return (STRIP_ROW, 0.0, Vec::new());
    }
    let thumb = if view.image.is_some() { DETAIL_THUMB + 6.0 } else { 0.0 };
    let width = STRIP_VISIBLE - DETAIL_X - 8.0 - thumb;
    let lines = wrap(cr, &view.body, me1_body(), DETAIL_BODY_PX, width, DETAIL_MAX_LINES);
    let mut h = 6.0 + 12.0 + lines.len() as f64 * DETAIL_PITCH;
    if view.image.is_some() {
        h = h.max(6.0 + DETAIL_THUMB + 4.0);
    }
    if matches!(view.footer, Footer::Reply { .. }) {
        h += DETAIL_ROW_H + 4.0;
    }
    if !view.buttons.is_empty() || matches!(view.footer, Footer::Reply { .. }) {
        h += DETAIL_ROW_H + 4.0;
    }
    h += 2.0;
    (h + STRIP_ROW, h, lines)
}

/// The strip window's size in logical px at `scale` (`strip_scale`): the visible width, and the row's height plus
/// the hover details when `expanded`.
pub fn strip_size(cr: &Context, view: &CardView, scale: f64, expanded: bool) -> (f64, f64) {
    let (h, _, _) = strip_layout(cr, view, expanded);
    (STRIP_VISIBLE * scale, h * scale)
}

/// The ME1 hairline along `y` (1 stage px): #8CDBDC alpha 0 / 1, #C1ECEF alpha 1, then 1 / 0 along the band's whole
/// length (research 1.3; the stop positions are not measured, evenly spaced is our guess), at sprite alpha 0.5.
fn hairline(cr: &Context, y: f64) {
    let _ = cr.save();
    let g = LinearGradient::new(0.0, 0.0, STRIP_BAND_LEN, 0.0);
    for (o, Rgb(r, gr, b), a) in [(0.0, M_TEXT, 0.0), (0.25, M_TEXT, 1.0), (0.5, M_HIGHLIGHT, 1.0), (0.75, M_TEXT, 1.0), (1.0, M_TEXT, 0.0)] {
        g.add_color_stop_rgba(o, r as f64 / 255.0, gr as f64 / 255.0, b as f64 / 255.0, a * 0.5);
    }
    let _ = cr.set_source(&g);
    cr.rectangle(0.0, y, STRIP_BAND_LEN, 1.0);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// Draws the strip in its window's logical px at `scale` (stage px x scale): the window's right edge is the screen's
/// right edge, the row at the bottom, the hover details (`expanded`) above it.
pub fn draw_strip(cr: &Context, view: &CardView, scale: f64, expanded: bool, fx: Fx) {
    let ta = fx.text_alpha;
    let op = view.opacity.clamp(0.0, 1.0);
    let font = me1_body();
    let (h, detail_h, lines) = strip_layout(cr, view, expanded);
    let w = STRIP_VISIBLE;
    let row_y = detail_h;
    let _ = cr.save();
    cr.scale(scale, scale);

    // The band: navy. ME1 multiplies a 0.80 -> 0.30 fading band into the scene; a window can only be drawn over what
    // is behind it, and the owner asked for opaque cards (2026-11-24), so the band is fully opaque and `Opacity`
    // multiplies it like every other background fill.
    let _ = cr.save();
    let g = LinearGradient::new(0.0, 0.0, STRIP_FADE_LEN, 0.0);
    let Rgb(r, gr, b) = M_NAVY;
    g.add_color_stop_rgba(0.0, r as f64 / 255.0, gr as f64 / 255.0, b as f64 / 255.0, op);
    g.add_color_stop_rgba(1.0, r as f64 / 255.0, gr as f64 / 255.0, b as f64 / 255.0, op);
    let _ = cr.set_source(&g);
    cr.rectangle(0.0, 0.0, STRIP_BAND_LEN, h);
    let _ = cr.fill();
    let _ = cr.restore();

    // The two hairlines (top of the block, bottom of the row). The top one doubles as the timeout (our proposal):
    // solid cyan over the visible width, draining toward the left; frozen while hovered; none for critical.
    hairline(cr, 0.0);
    hairline(cr, h - 1.0);
    if let Some(level) = view.level.filter(|_| !view.critical) {
        fill_rect(cr, (0.0, 0.0, w * level.clamp(0.0, 1.0), 1.0), M_TEXT, 0.9);
    }
    if let Some(g) = fx.glint {
        draw_glint(cr, (0.0, 0.0, STRIP_BAND_LEN, 1.0), STRIP_BAND_LEN * g.top, 45.0, g.alpha);
        draw_glint(cr, (0.0, h - 1.0, STRIP_BAND_LEN, 1.0), STRIP_BAND_LEN * g.bottom, 45.0, g.alpha);
    }

    // The row: the app icon in flat cyan, one line of cyan text (the summary, else the app name), and at the right
    // the "+N", a job's percentage and, while hovered, the X.
    let (ix, is) = STRIP_ICON;
    if let Some(icon) = &view.app_icon {
        draw_icon_tinted(cr, icon, (ix, row_y + (STRIP_ROW - is) / 2.0, is, is), M_TEXT, 1.0);
    }
    let mut right = w - 6.0;
    if expanded {
        let close = (w - 18.0, row_y + (STRIP_ROW - 14.0) / 2.0, 14.0, 14.0);
        draw_header_control(cr, (close.0, close.1 - 3.0, close.2, close.3 + 6.0), true, view.hover == Hover::Close, &palette(Style::Me1));
        right = close.0 - 4.0;
    }
    let mut tag = |s: &str| {
        let t = Text::new(cr, &text::escape(s), font, 9.0, TextStyle::default(), 80.0).one_line();
        t.draw(cr, right, row_y + 12.5, Some(Align::Right), M_TITLE, ta);
        right -= t.width() + 5.0;
    };
    if let Footer::Job { fraction, .. } = &view.footer {
        tag(&format!("{}%", (fraction * 100.0).round() as i32));
    }
    if view.waiting > 0 {
        tag(&format!("+{}", view.waiting));
    }
    let line = if view.summary.is_empty() { &view.app_name } else { &view.summary };
    let line = Text::new(cr, &text::escape(line), font, STRIP_TEXT_PX, TextStyle::default(), (right - STRIP_TEXT_X).max(10.0)).one_line();
    let text_y = row_y + (STRIP_ROW - line.height()) / 2.0 - if matches!(view.footer, Footer::Job { .. }) { 2.0 } else { 0.0 };
    line.draw(cr, STRIP_TEXT_X, text_y, Some(Align::Left), M_TEXT, ta);
    if let Footer::Job { fraction, .. } = &view.footer {
        me1_bar(cr, (STRIP_TEXT_X, row_y + 23.0, w - STRIP_TEXT_X - 8.0, 4.0), *fraction, M_LINE, op);
    }

    // The hover details, top to bottom: the app name, the body (and the picture at its right), the reply field, the
    // buttons.
    if expanded {
        let mut y = 6.0;
        let name = Text::new(cr, &text::escape(&view.app_name), font, DETAIL_LABEL_PX, TextStyle::default(), w - DETAIL_X - 8.0).one_line();
        name.draw(cr, DETAIL_X, y, Some(Align::Left), M_LABEL, ta);
        if let Some(image) = &view.image {
            let rect = (w - 8.0 - DETAIL_THUMB, y, DETAIL_THUMB, DETAIL_THUMB);
            fill_rect_op(cr, rect, M_TRACK, 0.85, op);
            draw_fitted(cr, image, (rect.0 + 1.0, rect.1 + 1.0, rect.2 - 2.0, rect.3 - 2.0));
        }
        y += 12.0;
        for line in &lines {
            let t = Text::new(cr, &text::escape(line), font, DETAIL_BODY_PX, TextStyle::default(), w - DETAIL_X - 8.0).one_line();
            t.draw(cr, DETAIL_X, y + 1.0, Some(Align::Left), M_TEXT, ta);
            y += DETAIL_PITCH;
        }
        if view.image.is_some() {
            y = y.max(6.0 + DETAIL_THUMB + 4.0);
        }
        let row_w = w - DETAIL_X - 8.0;
        if let Footer::Reply { placeholder, text: typed, .. } = &view.footer {
            y += 2.0;
            let field = (DETAIL_X, y, row_w, DETAIL_ROW_H);
            fill_rect_op(cr, field, M_NAVY, 0.92, op);
            stroke_rect(cr, field, M_HOVER, 0.9);
            let (shown, alpha) = if typed.is_empty() { (placeholder.as_str(), 0.55) } else { (typed.as_str(), 1.0) };
            let t = Text::new(cr, &text::escape(shown), font, DETAIL_BODY_PX, TextStyle::default(), row_w - 10.0).one_line();
            t.draw(cr, field.0 + 4.0, y + 3.5, Some(Align::Left), M_TEXT, alpha * ta);
            let caret_x = field.0 + 4.0 + if typed.is_empty() { 0.0 } else { t.width() + 1.5 };
            fill_rect(cr, (caret_x, y + 3.0, 1.0, DETAIL_ROW_H - 6.0), M_HOVER, 1.0);
            y += DETAIL_ROW_H + 2.0;
        }
        let labels: Vec<String> = match &view.footer {
            Footer::Reply { submit, .. } => vec![submit.clone()],
            _ => view.buttons.clone(),
        };
        let n = labels.len();
        if n > 0 {
            y += 2.0;
            for (i, (rect, label)) in button_rects(n, DETAIL_X, DETAIL_X + row_w, y, DETAIL_ROW_H, 3.0).into_iter().zip(&labels).enumerate() {
                me1_button(cr, rect, label, view.hover == Hover::Button(i), ends_of(i, n), 8.0, ta);
            }
        }
    }

    // Critical: an amber rim along the left end (as the card's).
    if view.critical {
        fill_rect_op(cr, (0.0, 0.0, 2.0, h), M_HOVER, 1.0, op);
    }
    let _ = cr.restore();
}

// ---- the motion's fade and tint ----

/// Runs `draw` into a group and paints it at `alpha`, tinted `tint` (0..1) of the way to ME1's blue colour transform
/// (red x 0, green x 0.30, blue x 1, research 1.4). The tint multiplies the drawing's own colours and is cut back to
/// the drawing's own alpha, so the transparent parts of the window stay transparent.
pub fn paint_faded(cr: &Context, alpha: f64, tint: f64, draw: impl FnOnce(&Context)) {
    if alpha <= 0.0 {
        return;
    }
    let _ = cr.save();
    cr.push_group();
    draw(cr);
    let Ok(content) = cr.pop_group() else {
        let _ = cr.restore();
        return;
    };
    cr.push_group();
    let _ = cr.set_source(&content);
    let _ = cr.paint();
    if tint > 0.0 {
        let t = tint.min(1.0);
        let towards = |k: f64| 1.0 + (k - 1.0) * t;
        cr.set_operator(Operator::Multiply);
        cr.set_source_rgb(towards(0.0), towards(0.30), towards(1.0));
        let _ = cr.paint();
        // Multiply over a transparent pixel paints the source colour there: keep only the drawing's own coverage
        cr.set_operator(Operator::DestIn);
        let _ = cr.set_source(&content);
        let _ = cr.paint();
    }
    let Ok(tinted) = cr.pop_group() else {
        let _ = cr.restore();
        return;
    };
    cr.set_operator(Operator::Over);
    let _ = cr.set_source(&tinted);
    let _ = cr.paint_with_alpha(alpha.min(1.0));
    let _ = cr.restore();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::cairo::{Format, ImageSurface};
    use normandy_common::draw::measure_text_width;

    #[test]
    fn lines_follow_the_lower_left_diagonal() {
        assert_eq!(diag_indent(DIAG_H), 0.0, "above the diagonal: the straight left edge");
        assert_eq!(diag_indent(60.0), 0.0);
        assert_eq!(diag_indent(DIAG_H - 3.0), 0.0, "a 1-3 px nudge would look like a leading space");
        assert_eq!(diag_indent(CARD_PAD), DIAG_H - CARD_PAD, "a plain card's last line: 33 px in");
        // a plain card's body (no footer, no buttons) wraps narrower by exactly its last line's indent
        assert_eq!(below_body(&CardView::default()), CARD_PAD);
    }

    fn pixel(surface: &mut ImageSurface, x: usize, y: usize) -> [u8; 4] {
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        let i = y * stride + x * 4;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    }

    #[test]
    fn plain_text_turns_breaks_into_lines_and_drops_tags() {
        assert_eq!(plain_text("<b>Hi</b> &amp; bye<br/>next &lt;3"), "Hi & bye\nnext <3");
        assert_eq!(plain_text("a<br>b<BR />c"), "a\nb\nc");
        assert_eq!(plain_text("<a href=\"x\">link</a>"), "link");
    }

    #[test]
    fn wrap_breaks_at_words_and_ends_in_an_ellipsis() {
        let surface = ImageSurface::create(Format::ARgb32, 10, 10).unwrap();
        let cr = Context::new(&surface).unwrap();
        let text = "one two three four five six seven eight nine ten eleven twelve";
        let lines = wrap(&cr, text, "Slider", 13.0, 80.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('\u{2026}'));
        for line in &lines {
            assert!(measure_text_width(&cr, line, "Slider", 13.0) <= 80.0 + 0.01, "{line}");
        }
        // short text: one line, untouched
        assert_eq!(wrap(&cr, "short", "Slider", 13.0, 80.0, 2), vec!["short".to_string()]);
        // a word longer than the line is broken
        assert!(wrap(&cr, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "Slider", 13.0, 60.0, 9).len() > 1);
    }

    fn measure_cr() -> Context {
        Context::new(&ImageSurface::create(Format::ARgb32, 4, 4).unwrap()).unwrap()
    }

    /// A card at KDE's width with its content laid out (`layout_body` sets the height).
    fn ready(mut view: CardView) -> CardView {
        view.size.width = CARD_W;
        view.layout_body(&measure_cr(), 8);
        view
    }

    // S6: the job's bar label loses its " · " parts from the end until it fits the pill row; the percentage stays
    #[test]
    fn a_jobs_label_drops_parts_that_do_not_fit() {
        let surface = ImageSurface::create(Format::ARgb32, 10, 10).unwrap();
        let cr = Context::new(&surface).unwrap();
        let label = "40% \u{b7} 1.2 GiB of 3.0 GiB \u{b7} 16.0 MiB/s \u{b7} 2 min remaining";
        let w = |s: &str| measure_text_width(&cr, s, "Slider", SMALL_TEXT_PX);
        assert_eq!(fit_parts(&cr, label, "Slider", SMALL_TEXT_PX, w(label) + 1.0), label, "it fits: all of it");
        let two = "40% \u{b7} 1.2 GiB of 3.0 GiB";
        assert_eq!(fit_parts(&cr, label, "Slider", SMALL_TEXT_PX, w(two) + 1.0), two);
        assert_eq!(fit_parts(&cr, label, "Slider", SMALL_TEXT_PX, w("40%") + 1.0), "40%");
        // and a job card's view: the bar in the pill row, its buttons, no timeout line while it runs
        let view = ready(CardView {
            buttons: vec!["Pause".into(), "Cancel".into()],
            footer: Footer::Job { fraction: 0.4, label: label.into() },
            level: None,
            ..Default::default()
        });
        let y = buttons_y(view.size.height) + 5.0;
        let rects = button_rects(2, BUTTONS_X0, pill_x1(CARD_W), buttons_y(view.size.height), BUTTON_H, BUTTONS_GAP);
        assert_eq!(hit_at(&view, rects[0].0 + 2.0, y), Hover::Button(0));
        assert_eq!(hit_at(&view, rects[1].0 + 2.0, y), Hover::Button(1));
        assert_eq!(hit_at(&view, 100.0, buttons_y(view.size.height) - 8.0), Hover::Card, "the bar is not a control");
    }

    #[test]
    fn buttons_share_the_row() {
        let x1 = pill_x1(CARD_W);
        let rects = button_rects(4, BUTTONS_X0, x1, 105.0, BUTTON_H, 4.0);
        assert_eq!(rects.len(), 4);
        assert!((rects[3].0 + rects[3].2 - x1).abs() < 1e-9);
        assert!((rects[1].0 - (rects[0].0 + rects[0].2 + 4.0)).abs() < 1e-9);
        let three = button_rects(3, BUTTONS_X0, x1, 105.0, BUTTON_H, 4.0);
        assert!((three.iter().map(|r| r.2).sum::<f64>() + 8.0 - (x1 - BUTTONS_X0)).abs() < 0.01);
        assert!(ends_of(0, 1) == Ends::Straight && ends_of(0, 3) == Ends::Left && ends_of(2, 3) == Ends::Right && ends_of(1, 3) == Ends::Straight);
    }

    #[test]
    fn the_tint_stays_inside_the_drawing() {
        let mut surface = ImageSurface::create(Format::ARgb32, 20, 20).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            paint_faded(&cr, 1.0, 1.0, |cr| {
                cr.set_source_rgb(1.0, 1.0, 1.0);
                cr.rectangle(5.0, 5.0, 10.0, 10.0);
                let _ = cr.fill();
            });
        }
        // the corner was transparent and stays so; the white square turns ME1's blue (B, G, R, A in memory)
        assert_eq!(pixel(&mut surface, 0, 0), [0, 0, 0, 0]);
        let [b, g, r, a] = pixel(&mut surface, 10, 10);
        assert_eq!((r, a), (0, 255));
        assert!((g as i32 - 77).abs() <= 1 && b == 255, "{r} {g} {b}");
    }

    // Owner, 2026-11-24: every background fill is opaque at the default `[Cards] Opacity` 1.0; the key multiplies the
    // fills, so 0.5 really leaves half transparency behind the card's backgrounds.
    #[test]
    fn opacity_multiplies_the_background_fills() {
        for (op, want) in [(1.0, 255u8), (0.5, 128u8)] {
            let mut surface = ImageSurface::create(Format::ARgb32, 4, 4).unwrap();
            {
                let cr = Context::new(&surface).unwrap();
                fill_rect_op(&cr, (0.0, 0.0, 4.0, 4.0), C_FONT, 1.0, op);
            }
            let [_, _, _, a] = pixel(&mut surface, 2, 2);
            assert!((a as i32 - want as i32).abs() <= 1, "opacity {op}: alpha {a}, want {want}");
        }
    }

    // The owner's Arabic report, at the card level: Pango resolves the body's direction and shapes it, and the summary
    // takes the same path. The mixed-font baseline test lives in common::text.
    #[test]
    fn an_arabic_body_is_rtl_and_shaped_in_the_card() {
        let cr = measure_cr();
        let view = CardView { body: "مرحبا بالعالم".into(), ..Default::default() };
        let body = body_text(&cr, &view, CARD_W, 8);
        assert!(body.is_rtl());
        assert!(matches!(body.natural_alignment(), Align::Right));
        assert_eq!(body.lines(), 1);
    }

    // KDE's maximumLineCount: the real wrapped lines are capped at 8 and the card stops growing.
    #[test]
    fn the_body_caps_at_eight_real_wrapped_lines() {
        let long = (0..20).map(|i| format!("line {i} with several words")).collect::<Vec<_>>().join(" ");
        let mut view = CardView { summary: "S".into(), body: long, ..Default::default() };
        view.size.width = CARD_W;
        view.layout_body(&measure_cr(), 8);
        assert_eq!(view.body_geom.lines, 8);
        let lh = body_text(&measure_cr(), &view, CARD_W, 8).line_height();
        assert!(view.body_geom.height <= 8.0 * lh + 0.01);
    }

    #[test]
    fn a_critical_notification_has_no_line() {
        let n = crate::spec::Notification {
            sender: String::new(),
            app_name: "App".into(),
            raw_app_name: String::new(),
            desktop_entry: String::new(),
            notifyrc_name: String::new(),
            origin_name: "host".into(),
            event_id: String::new(),
            summary: "S".into(),
            body: "a<br/>b".into(),
            raw_body: String::new(),
            app_icon: String::new(),
            image: crate::spec::Image::None,
            actions: crate::spec::split_actions(&["inline-reply".into(), "Reply".into(), "ok".into(), "OK".into(), "settings".into(), "Configure".into()]),
            expire_timeout: 0,
            urgency: Urgency::Critical,
            resident: false,
            transient: false,
            user_action_feedback: false,
            urls: Vec::new(),
            category: String::new(),
            reply_placeholder: String::new(),
            reply_submit_text: String::new(),
            reply_submit_icon: String::new(),
            sound_file: String::new(),
            sound_name: String::new(),
            suppress_sound: false,
        };
        let view = CardView::from_notification(&n, None, None);
        assert!(view.critical && view.level.is_none());
        assert_eq!(view.app_name, "App \u{b7} host");
        assert_eq!(view.buttons, vec!["Reply".to_string(), "OK".to_string()]);
        assert!(view.configurable);
        assert_eq!(view.body, "a\nb");
    }

    // S4: file chips share the pill row (x 12 .. pill_x1); what does not fit is counted as "+N".
    #[test]
    fn chips_fit_the_pill_row_and_count_the_rest() {
        let x1 = pill_x1(CARD_W);
        let (two, more) = chip_rects(&[30.0, 40.0], CARD_W, 0.0, FILES_H);
        assert_eq!((two.len(), more), (2, 0));
        assert_eq!(two[0], (12.0, 0.0, 4.0 + 12.0 + 3.0 + 30.0 + 4.0, BUTTON_H), "icon + name + padding");
        assert!((two[1].0 - (two[0].0 + two[0].2 + 4.0)).abs() < 1e-9, "4 px apart");
        // a long name is capped at 120 px (ellipsised when drawn)
        let (long, _) = chip_rects(&[500.0], CARD_W, 0.0, FILES_H);
        assert_eq!(long[0].2, 120.0);
        // many chips: as many as fit before the "+N" room at the end of the row
        let (some, more) = chip_rects(&[60.0; 5], CARD_W, 0.0, FILES_H);
        assert!(some.len() < 5 && some.len() + more == 5 && more > 0);
        let last = some.last().unwrap();
        assert!(last.0 + last.2 <= x1 - 22.0 - 4.0 + 1e-9, "room left for +N");
        // two that just fit use the whole row without the +N room
        let (exact, more) = chip_rects(&[76.0, 76.0], CARD_W, 0.0, FILES_H);
        assert_eq!((exact.len(), more), (2, 0));
        assert!(exact[1].0 + exact[1].2 <= x1 + 1e-9);
        assert_eq!(chip_rects(&[], CARD_W, 0.0, FILES_H), (vec![], 0));
    }

    #[test]
    fn hit_testing_finds_the_chips_and_the_reply_field() {
        let (rects, more) = chip_rects(&[30.0, 40.0], CARD_W, 0.0, FILES_H);
        let chips = rects.iter().enumerate().map(|(i, r)| Chip { name: i.to_string(), icon: None, rect: *r }).collect();
        let mut view = ready(CardView { buttons: vec!["Open".into()], footer: Footer::Files { chips, more }, ..Default::default() });
        place_footer(&mut view);
        let chips = match &view.footer {
            Footer::Files { chips, .. } => chips.clone(),
            _ => unreachable!(),
        };
        assert_eq!(hit_at(&view, chips[0].rect.0 + 2.0, chips[0].rect.1 + 2.0), Hover::Chip(0));
        assert_eq!(hit_at(&view, chips[1].rect.0 + 1.0, chips[1].rect.1 + 9.0), Hover::Chip(1));
        assert_eq!(hit_at(&view, pill_x1(CARD_W) - 2.0, chips[0].rect.1 + 2.0), Hover::Card, "the empty end of the row is the card");
        let by = buttons_y(view.size.height) + 5.0;
        assert_eq!(hit_at(&view, BUTTONS_X0 + 2.0, by), Hover::Button(0), "the buttons still work under the chips");
        view.footer = Footer::Reply { placeholder: String::new(), text: String::new(), submit: "Send".into() };
        let mut view = ready(view);
        place_footer(&mut view);
        let field = pill_rect(CARD_W, view.size.height - CARD_PAD - BUTTON_H - SMALL_SPACING - REPLY_H, REPLY_H);
        assert_eq!(hit_at(&view, field.0 + 10.0, field.1 + 10.0), Hover::Field);
        assert_eq!(hit_at(&view, BUTTONS_X0 + 2.0, buttons_y(view.size.height) + 5.0), Hover::Button(0), "the submit button");
    }

    // S4 gate: a body link's text is its own click target; the spaces around it and the rest of the card are not.
    // The boxes come from Pango's index_to_pos (common::text), not from per-run toy text_extents() widths.
    #[test]
    fn hit_testing_finds_body_links() {
        let mut view = CardView {
            body: "see here".into(),
            body_spans: vec![
                links::Span { text: "see ".into(), ..Default::default() },
                links::Span { text: "here".into(), href: Some("https://example.org".into()), ..Default::default() },
            ],
            ..Default::default()
        };
        view.size.width = CARD_W;
        view.layout_body(&measure_cr(), 8);
        let b = view.body_geom.links[0];
        assert_eq!(b.link, 0);
        assert!(b.w > 0.0 && b.h > 0.0);
        let y = b.y + b.h / 2.0;
        assert_eq!(hit_at(&view, b.x + 1.0, y), Hover::Link(0));
        assert_eq!(hit_at(&view, b.x + b.w - 1.0, y), Hover::Link(0), "the last pixel of the link");
        assert_eq!(hit_at(&view, b.x - 2.0, y), Hover::Card, "the plain word before it");
        assert_eq!(hit_at(&view, b.x + b.w + 2.0, y), Hover::Card, "just past it");
        assert_eq!(hit_at(&view, b.x + 1.0, b.y + b.h + 4.0), Hover::Card, "the next row");
    }

    // S3: the click areas are the drawn rectangles.
    #[test]
    fn hit_testing_finds_the_x_pocket_the_buttons_and_the_body() {
        let mut view = ready(CardView { buttons: vec!["A".into(), "B".into(), "C".into()], ..Default::default() });
        let h = view.size.height;
        let (cx, cy, cw, ch) = close_rect(CARD_W);
        // the X: its pocket under the mute readout, edges included / excluded
        assert_eq!(hit_at(&view, cx + cw / 2.0, cy + ch / 2.0), Hover::Close);
        assert_eq!(hit_at(&view, cx, cy), Hover::Close);
        assert_eq!(hit_at(&view, cx - 0.1, cy + ch / 2.0), Hover::Card);
        assert_eq!(hit_at(&view, cx + cw / 2.0, cy + ch), Hover::Card, "just below the pocket");
        // the three buttons in the action row
        let rects = button_rects(3, BUTTONS_X0, pill_x1(CARD_W), buttons_y(h), BUTTON_H, BUTTONS_GAP);
        for (i, r) in rects.iter().enumerate() {
            assert_eq!(hit_at(&view, r.0 + r.2 / 2.0, r.1 + r.3 / 2.0), Hover::Button(i));
        }
        assert_eq!(hit_at(&view, rects[0].0 + rects[0].2 + 2.0, buttons_y(h) + 5.0), Hover::Card, "the gap between buttons is the body");
        // the body, the cover, the header: the card itself (a click there is the default action)
        assert_eq!(hit_at(&view, 50.0, 20.0), Hover::Card);
        assert_eq!(hit_at(&view, 280.0, 40.0), Hover::Card);
        // Configure only when drawn
        let (kx, ky, _, _) = configure_rect(CARD_W);
        assert_eq!(hit_at(&view, kx + 2.0, ky + 3.0), Hover::Card);
        view.configurable = true;
        assert_eq!(hit_at(&view, kx + 2.0, ky + 3.0), Hover::Configure);
        // outside the art: the left strip (negative x) and past the edges
        assert_eq!(hit_at(&view, -3.0, 50.0), Hover::None);
        assert_eq!(hit_at(&view, CARD_W, 50.0), Hover::None);
        assert_eq!(hit_at(&view, 50.0, h), Hover::None);
        // five buttons narrow to share the row (M12): the last one still ends at pill_x1
        view.buttons = (0..5).map(|i| i.to_string()).collect();
        let five = button_rects(5, BUTTONS_X0, pill_x1(CARD_W), buttons_y(h), BUTTON_H, BUTTONS_GAP);
        let last = five.last().unwrap();
        assert_eq!(hit_at(&view, last.0 + last.2 / 2.0, last.1 + last.3 / 2.0), Hover::Button(4));
        // no actions: the row is empty, so it is the body
        view.buttons.clear();
        assert_eq!(hit_at(&view, 120.0, buttons_y(h) + 5.0), Hover::Card);
        // the reply field open: only its submit button
        view.buttons = vec!["Reply".into(), "OK".into()];
        view.footer = Footer::Reply { placeholder: String::new(), text: String::new(), submit: "Send".into() };
        let view = ready(view);
        assert_eq!(hit_at(&view, BUTTONS_X0 + 2.0, buttons_y(view.size.height) + 5.0), Hover::Button(0));
    }

    /// A view whose body is `lines` short lines (one word per line, so no wrapping): the card measures it through
    /// Pango like any real body, for the height rule.
    fn lines_view(lines: usize, footer: Footer, buttons: &[&str]) -> CardView {
        let mut view = CardView {
            summary: "S".into(),
            body: vec!["x"; lines].join("\n"),
            footer,
            buttons: buttons.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        view.size.width = CARD_W;
        view.size.height = card_height(&measure_cr(), &view, CARD_W, 8);
        view
    }

    #[test]
    fn grid_unit_is_the_font_line_height_rounded_up() {
        // Kirigami rounds up (`std::ceil`), never to nearest and never down
        assert_eq!(grid_unit_from_line_height(16.0), 16);
        assert_eq!(grid_unit_from_line_height(16.01), 17);
        assert_eq!(grid_unit_from_line_height(16.875), 17);
        assert_eq!(grid_unit_from_line_height(0.0), 1);
        // and it is measured from the KDE font: Slider 10 gives Pango's 17 px line height on the owner's system
        let gu = grid_unit("Slider,10,-1,5");
        println!("Slider 10: gridUnit {gu}, KDE popup width {}", card_width(CardWidth::Kde, gu, 1920.0));
        assert_eq!(gu, 17);
        assert!(grid_unit("no such font at all,10") > 0, "a missing family still measures Pango's fallback");
    }

    #[test]
    fn the_width_follows_kdes_popup_width_and_the_screen_cap() {
        // corner popup: gridUnit * 18; 17 -> the owner's 306
        assert_eq!(card_width(CardWidth::Kde, 17, 1920.0), 306.0);
        assert_eq!(card_width(CardWidth::Kde, 18, 1920.0), 324.0);
        // a fixed width wins, up to three times the popup width
        assert_eq!(card_width(CardWidth::Px(400), 17, 1920.0), 400.0);
        // the screen's own cap: width - 2 * popupEdgeDistance (gridUnit * 2) - the window's padding
        assert_eq!(card_width(CardWidth::Kde, 17, 300.0), 300.0 - 68.0 - 8.0);
        // at least the popup width unless the screen cannot hold it
        assert_eq!(card_width(CardWidth::Kde, 17, 500.0), 306.0);
    }

    #[test]
    fn the_height_is_kdes_rows() {
        let cr = measure_cr();
        let summary = CardView { summary: "S".into(), ..Default::default() };
        assert_eq!(ready(summary).size.height, CARD_MIN_H, "the art cannot be shorter than its borders");
        // The fixed rows are KDE's (padding, header, gaps, buttons, footers); the text rows are what Pango really laid
        // out, so no text can run past the card. Three body lines are comfortably above the art's minimum.
        let base = lines_view(3, Footer::None, &[]);
        let text_h = summary_text(&cr, &base, CARD_W).unwrap().height() + body_text(&cr, &base, CARD_W, 8).height();
        assert_eq!(base.size.height, CARD_PAD + HEADER_H + SMALL_SPACING + text_h + CARD_PAD, "4 pad + 23 header + 4 gap + text + 4 pad");
        // more lines make it taller, up to KDE's maximumLineCount of 8, then the text is cut and it stops growing
        assert!(lines_view(4, Footer::None, &[]).size.height > base.size.height);
        assert!(lines_view(8, Footer::None, &[]).size.height > lines_view(7, Footer::None, &[]).size.height);
        assert_eq!(lines_view(10, Footer::None, &[]).size.height, lines_view(8, Footer::None, &[]).size.height, "capped at 8 lines");
        // KDE's rows on top of the same text:
        let h = base.size.height;
        // action buttons: + 4 + 26
        assert_eq!(lines_view(3, Footer::None, &["Update"]).size.height, h + SMALL_SPACING + BUTTON_H);
        // a reply field: + 4 + 30 (the field) + 4 + 26 (its submit button)
        let reply = Footer::Reply { placeholder: String::new(), text: String::new(), submit: "Send".into() };
        assert_eq!(lines_view(3, reply, &[]).size.height, h + SMALL_SPACING + REPLY_H + SMALL_SPACING + BUTTON_H);
        // a job progress row: + 4 + 26 (the bar) + 4 + 26 (Pause / Cancel)
        let job = Footer::Job { fraction: 0.4, label: "40%".into() };
        assert_eq!(lines_view(3, job, &["Pause", "Cancel"]).size.height, h + SMALL_SPACING + JOB_H + SMALL_SPACING + BUTTON_H);
        // file chips take KDE's thumbnail room: + 4 + 128
        assert_eq!(lines_view(3, Footer::Files { chips: vec![], more: 0 }, &[]).size.height, h + SMALL_SPACING + FILES_H);
    }

    #[test]
    fn the_nine_slice_keeps_the_corners_and_stretches_only_the_middle() {
        let r = nine_slice_rects(400.0, 200.0, 8.0, 52.0, 34.0, 40.0);
        assert_eq!(r[0], (0.0, 0.0, 8.0, 34.0), "top-left corner natural");
        assert_eq!(r[1], (348.0, 0.0, 52.0, 34.0), "top-right natural, flush with the edge");
        assert_eq!(r[2], (0.0, 160.0, 8.0, 40.0), "bottom-left natural");
        assert_eq!(r[8], (8.0, 34.0, 340.0, 126.0), "only the middle stretches");
        // at the minimum size the middle bands are empty, never negative
        let r = nine_slice_rects(60.0, 74.0, 8.0, 52.0, 34.0, 40.0);
        assert_eq!(r[4], (8.0, 0.0, 0.0, 34.0));
        assert_eq!(r[8], (8.0, 34.0, 0.0, 0.0));
        assert!(r.iter().all(|(_, _, w, h)| *w >= 0.0 && *h >= 0.0));
    }

    #[test]
    fn hit_testing_works_at_two_widths() {
        for w in [CARD_W, 500.0] {
            let mut view = CardView { buttons: vec!["A".into()], ..Default::default() };
            view.size.width = w;
            view.size.height = card_height(&measure_cr(), &view, w, 8);
            let (cx, cy, cw, ch) = close_rect(w);
            assert_eq!(hit_at(&view, cx + cw / 2.0, cy + ch / 2.0), Hover::Close);
            let (kx, ky, _, _) = configure_rect(w);
            view.configurable = true;
            assert_eq!(hit_at(&view, kx + 2.0, ky + 3.0), Hover::Configure);
            let rects = button_rects(1, BUTTONS_X0, pill_x1(w), buttons_y(view.size.height), BUTTON_H, BUTTONS_GAP);
            assert_eq!(hit_at(&view, rects[0].0 + rects[0].2 / 2.0, rects[0].1 + rects[0].3 / 2.0), Hover::Button(0));
            assert_eq!(hit_at(&view, w, 50.0), Hover::None, "past the right edge");
        }
    }
}
