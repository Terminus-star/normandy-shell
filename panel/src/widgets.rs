//! The simple widgets of the panels beside the main bar (plan A6b, docs/plan-a6-widgets.md): the launcher button, separators,
//! margins, spacers, the clock and the bell, drawn into the slots `layout.rs` gives them. The main bar (359) still draws its own
//! (bar.rs); its state (icons, palette, KDE settings, the notification service's counts) is shared through `PanelBar`.

use std::rc::Rc;

use gtk::cairo::{Context, Format, ImageSurface};
use normandy_common::clock::{ClockFace, Fields};
use normandy_common::draw::{self, draw_text, Align};

use crate::bar::{bell_badge, bell_icon, bell_ring, PanelBar, Rect};
use crate::clockcfg::{format_date, ClockCfg, DatePos};
use crate::defs::{PanelDef, WidgetDef};
use crate::layout::{self, Metrics, Slot};
use crate::tasks_widget::Tasks;
use crate::titlebar::TitleBar;
use crate::paint::{blit, draw_clock_text, draw_highlight, draw_pill, draw_tinted, Look};

/// The main bar's clock text sizes (paint::draw_clock_text): the time over the date.
const TIME_PX: f64 = 17.5;
const DATE_PX: f64 = 14.0;
/// One-line clock (473, 30 px): smaller, side by side with this gap. Assumption, tuned live in `compare` mode.
const INLINE_TIME_PX: f64 = 14.0;
const INLINE_DATE_PX: f64 = 12.0;
const INLINE_GAP: f64 = 8.0;
/// Padding a clock gets beyond its text, as the main bar's (its 104-px frame holds a text up to 94 wide).
const CLOCK_PAD: f64 = 10.0;

/// The clock's time and date texts now: hours and minutes in KDE's 12 or 24 hours (as the main bar), the date in the
/// widget's Qt-style format.
pub fn clock_texts(bar: &PanelBar, cfg: &ClockCfg) -> (String, String) {
    let Ok(now) = gtk::glib::DateTime::now_local() else { return (String::new(), String::new()) };
    let time_format = if bar.settings.borrow().use_24h { "%H:%M" } else { "%l:%M %p" };
    let time = now.format(time_format).map(|s| s.trim().to_string()).unwrap_or_default();
    (time, format_date(&Fields::of(&now), &cfg.date_format))
}

/// What the shared clock tick (`normandy_common::clock`) should redraw a clock widget for: minutes, and its date.
pub fn clock_face(bar: &PanelBar, cfg: &ClockCfg) -> ClockFace {
    ClockFace { shows_seconds: false, use_24h: bar.settings.borrow().use_24h, date_format: cfg.date_format.clone() }
}

/// The sizes a panel's widgets are laid out with (`layout::Metrics`): the main bar's, scaled to its thickness, with the
/// clock's length measured from its current text in KDE's font. The texts' widths need a cairo context, so a 1 x 1 one.
pub fn metrics(def: &PanelDef, bar: &PanelBar) -> Metrics {
    let mut m = Metrics::for_thickness(def.thickness);
    let clock = def.widgets.iter().find_map(|w| match w {
        WidgetDef::Clock(cfg) => Some(cfg),
        _ => None,
    });
    if let (Some(cfg), Ok(surface)) = (clock, ImageSurface::create(Format::ARgb32, 1, 1)) {
        if let Ok(cr) = Context::new(&surface) {
            let font = bar.font();
            let (time, date) = clock_texts(bar, cfg);
            m.clock = CLOCK_PAD
                + match cfg.date {
                    DatePos::Below => draw::measure_text_width(&cr, &time, &font, TIME_PX).max(draw::measure_text_width(&cr, &date, &font, DATE_PX)),
                    DatePos::Beside => {
                        draw::measure_text_width(&cr, &time, &font, INLINE_TIME_PX) + INLINE_GAP + draw::measure_text_width(&cr, &date, &font, INLINE_DATE_PX)
                    }
                };
        }
    }
    m
}

fn rect_of(def: &PanelDef, slot: &Slot) -> Rect {
    let (x, y, w, h) = layout::rect(def, slot);
    Rect { x, y, w, h }
}

/// Whether a widget reacts to the pointer (and so is highlighted under it): the launcher, the pin, the clock and the bell.
pub fn hoverable(widget: &WidgetDef) -> bool {
    matches!(widget, WidgetDef::Launcher | WidgetDef::Pin | WidgetDef::Clock(_) | WidgetDef::Bell)
}

/// What the pointer and the panel's state change in the drawing.
pub struct Pointer<'a> {
    /// the widget slot under the pointer
    pub slot: Option<usize>,
    /// the part of the hovered widget under the pointer: a task cell, a title bar button
    pub sub: Option<usize>,
    /// the panel's pin is on
    pub pinned: bool,
    /// the panel's task manager, if it has one
    pub tasks: Option<&'a Tasks>,
    /// the panel's title bar widgets by their index in the widget list
    pub titles: &'a [(usize, Rc<TitleBar>)],
}

/// Draws `def`'s widgets into their `slots` (over the panel's glass, already drawn).
pub fn draw_widgets(cr: &Context, def: &PanelDef, slots: &[Slot], bar: &PanelBar, pointer: Pointer, scale: f64) {
    let (hover, pinned) = (pointer.slot, pointer.pinned);
    let pal = &bar.palette;
    let font = bar.font();
    let px = |logical: f64| (logical * scale).round() as i32;
    let icon = |name: &str, r: Rect, size: f64| {
        if let Some(pixbuf) = bar.icons.get(name, px(size)) {
            blit(cr, &pixbuf, Rect { x: r.cx() - size / 2.0, y: r.cy() - size / 2.0, w: size, h: size }, 1.0, scale);
        }
    };
    for slot in slots.iter().filter(|s| s.len > 0.0) {
        let r = rect_of(def, slot);
        let widget = &def.widgets[slot.index];
        if hover == Some(slot.index) && hoverable(widget) {
            draw_highlight(cr, r, Look::Hover, pal);
        }
        match widget {
            // the main bar's 32 px icon on 40 px, scaled with the panel
            WidgetDef::Launcher => icon("systems-alliance", r, (def.thickness * 0.8).min(32.0)),
            WidgetDef::Separator => draw_separator(cr, def, r, pal),
            WidgetDef::Clock(cfg) => draw_clock(cr, def, r, bar, cfg, &font),
            WidgetDef::Bell => draw_bell(cr, r, bar, &font, scale),
            WidgetDef::Tasks => {
                if let Some(tasks) = pointer.tasks {
                    tasks.draw(cr, slot, bar, pointer.sub, scale);
                }
            }
            // the main bar's pin: window-pin-symbolic in a 30 px box on 28 px cells, in the accent colour while pinned
            WidgetDef::Pin => {
                let size = 30.0 * r.w.min(r.h) / 28.0;
                if let Some(pixbuf) = bar.icons.get("window-pin-symbolic", (size * scale).round() as i32) {
                    draw_tinted(cr, &pixbuf, r, size, if pinned { pal.accent } else { pal.icon_ink }, scale);
                }
            }
            WidgetDef::TitleBar(_) => {
                if let Some((_, title)) = pointer.titles.iter().find(|(i, _)| *i == slot.index) {
                    title.draw(cr, slot, bar, pointer.sub.filter(|_| hover == Some(slot.index)), scale);
                }
            }
            WidgetDef::Margin(_) | WidgetDef::Spacer | WidgetDef::Tray => {}
        }
    }
}

/// The main bar's separator: a 3 px accent line across the panel through the cell's middle, inset ~25 % of the thickness at
/// both ends (the bar's 10 and 11 px on 40 px). Across a horizontal panel it is vertical, and the other way round.
fn draw_separator(cr: &Context, def: &PanelDef, r: Rect, pal: &normandy_common::theme::Palette) {
    let inset = 0.25 * def.thickness;
    draw::set_source(cr, pal.accent, 0.9);
    cr.set_line_width(3.0);
    if def.edge.is_horizontal() {
        cr.move_to(r.cx(), r.y + inset);
        cr.line_to(r.cx(), r.y + r.h - inset);
    } else {
        cr.move_to(r.x + inset, r.cy());
        cr.line_to(r.x + r.w - inset, r.cy());
    }
    let _ = cr.stroke();
}

/// The clock: time over date (`Below`, the main bar's drawing, for 40 px panels) or on one line (`Beside`). A vertical
/// panel has no room for either and draws nothing (it logged so when laid out).
fn draw_clock(cr: &Context, def: &PanelDef, r: Rect, bar: &PanelBar, cfg: &ClockCfg, font: &str) {
    if !def.edge.is_horizontal() {
        return;
    }
    let (time, date) = clock_texts(bar, cfg);
    let pal = &bar.palette;
    match cfg.date {
        // as the main bar's clock, Plasma's 5 px right of centre included: 424 lies over 359's clock frame
        DatePos::Below => draw_clock_text(cr, r, &time, &date, font, pal),
        DatePos::Beside => {
            let time_w = draw::measure_text_width(cr, &time, font, INLINE_TIME_PX);
            let x = r.x + CLOCK_PAD / 2.0;
            draw_text(cr, &time, x, r.y + (r.h - INLINE_TIME_PX) / 2.0, INLINE_TIME_PX, Align::Left, font, pal.clock_text, 1.0);
            let date_x = x + time_w + INLINE_GAP;
            draw_text(cr, &date, date_x, r.y + (r.h - INLINE_DATE_PX) / 2.0, INLINE_DATE_PX, Align::Left, font, pal.label, 1.0);
        }
    }
}

/// The bell: its icon (plain, do-not-disturb), the jobs' ring and the unread count, copied from the main bar's drawing
/// (bar.rs `draw`) so the bar is not touched; the two become one at A10.
fn draw_bell(cr: &Context, r: Rect, bar: &PanelBar, font: &str, scale: f64) {
    let pal = &bar.palette;
    let state = bar.notify_state();
    // the bar draws a 36 px box for Plasma's 22 px glyph on 40 px (the icons carry wide padding): scaled with the cell
    let size = 36.0 * r.w.min(r.h) / 28.0;
    if let Some(pixbuf) = bar.icons.get(bell_icon(state), (size * scale).round() as i32) {
        blit(cr, &pixbuf, Rect { x: r.cx() - size / 2.0, y: r.cy() - size / 2.0, w: size, h: size }, 1.0, scale);
    }
    if let Some(done) = bell_ring(state) {
        let (cx, cy, radius) = (r.cx(), r.cy(), r.w.min(r.h) / 2.0 - 1.0);
        let _ = cr.save();
        cr.set_line_width(2.0);
        cr.new_sub_path();
        cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
        draw::set_source(cr, pal.pill_track, 0.6);
        let _ = cr.stroke();
        if done > 0.0 {
            let top = -std::f64::consts::FRAC_PI_2;
            cr.new_sub_path();
            cr.arc(cx, cy, radius, top, top + done * std::f64::consts::TAU);
            draw::set_source(cr, pal.clock_text, 1.0);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    }
    if let Some(badge) = bell_badge(state) {
        draw_pill(cr, &badge, &r, font, pal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::presets;

    #[test]
    fn only_the_launcher_clock_and_bell_answer_the_pointer() {
        assert!(hoverable(&WidgetDef::Launcher));
        assert!(hoverable(&WidgetDef::Bell));
        assert!(hoverable(&WidgetDef::Pin));
        assert!(hoverable(&WidgetDef::Clock(ClockCfg::new("d/M/yy", DatePos::Below))));
        for w in [WidgetDef::Separator, WidgetDef::Spacer, WidgetDef::Margin(8.0), WidgetDef::Tasks] {
            assert!(!hoverable(&w), "{w:?}");
        }
    }

    #[test]
    fn a_slots_rectangle_lies_inside_its_panel_window() {
        for def in presets() {
            let m = Metrics { clock: 100.0, ..Metrics::for_thickness(def.thickness) };
            let len = crate::strip::along_length(def.length, 1280.0, layout::content_len(&def.widgets, &m));
            for slot in layout::place(&def.widgets, &m, len) {
                let r = rect_of(&def, &slot);
                let (w, h) = if def.edge.is_horizontal() { (len, def.window_thickness()) } else { (def.window_thickness(), len) };
                assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= w + 1e-9 && r.y + r.h <= h + 1e-9, "{}: {r:?} in {w} x {h}", def.id);
            }
        }
    }
}
