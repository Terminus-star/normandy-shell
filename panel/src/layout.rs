//! Where a panel's widgets go (plan A6a, docs/plan-a6-widgets.md): pure maths along ONE axis, so the same code places a top or bottom
//! panel's widgets left to right and a side dock's top to bottom. `strip.rs` decides where the panel's window is; this decides
//! what is where inside it. GTK only enters in `widgets.rs` (A6b), which measures the clock text into `Metrics` and draws the slots.

use crate::defs::{PanelDef, PanelEdge, WidgetDef, FLOAT_GAP};

/// How much of the strip a widget wants along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    Fixed(f64),
    /// takes a share of what the fixed widgets leave (a Spacer)
    Flex,
}

/// The sizes the widgets are laid out with, in logical px along the strip. The glue fills them (the clock from its measured text);
/// the numbers for 40 px panels are the main bar's measured ones (bar.rs), smaller panels scale them (tuned live in `compare` mode).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// space kept free at both ends of the strip
    pub edge_pad: f64,
    pub launcher: f64,
    pub separator: f64,
    pub bell: f64,
    pub pin: f64,
    /// the clock's text length plus its padding
    pub clock: f64,
    /// the task strip's length: its cells at full size (or as many as fit; the glue limits it to the room left)
    pub tasks: f64,
    /// the title label's length (up to its widget's maximum; the glue limits it to the room left)
    pub title: f64,
    /// one title bar button's cell
    pub title_button: f64,
}

impl Metrics {
    /// The main bar's measured sizes, scaled to a panel `thickness` px thick: launcher, bell and pin cells 28 on 40 px (thickness - 12),
    /// separator cell 22, no edge padding. `clock` is the glue's to measure; 0 until it does.
    pub fn for_thickness(thickness: f64) -> Metrics {
        let cell = (thickness - 12.0).max(12.0);
        Metrics { edge_pad: 0.0, launcher: cell, separator: 22.0, bell: cell, pin: cell, clock: 0.0, tasks: 0.0, title: 0.0, title_button: crate::titlebar::button_cell(thickness) }
    }
}

/// One widget's place along the strip: `index` into the panel's widget list, `start` and `len` in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub index: usize,
    pub start: f64,
    pub len: f64,
}

/// What `widget` wants along the strip. The tray is not built yet and takes no room.
pub fn natural(widget: &WidgetDef, m: &Metrics) -> Size {
    match widget {
        WidgetDef::Launcher => Size::Fixed(m.launcher),
        WidgetDef::Separator => Size::Fixed(m.separator),
        WidgetDef::Margin(px) => Size::Fixed(px.max(0.0)),
        WidgetDef::Spacer => Size::Flex,
        WidgetDef::Clock(_) => Size::Fixed(m.clock),
        WidgetDef::Bell => Size::Fixed(m.bell),
        WidgetDef::Pin => Size::Fixed(m.pin),
        WidgetDef::Tasks => Size::Fixed(m.tasks),
        WidgetDef::TitleBar(cfg) => Size::Fixed(if cfg.label { m.title } else { cfg.button_list().len() as f64 * m.title_button }),
        WidgetDef::Tray => Size::Fixed(0.0),
    }
}

/// How long the content is along the strip: every fixed widget plus the padding at both ends; spacers count nothing. This is
/// what a `Length::Content` panel fits to (`strip::layer`'s `content`).
pub fn content_len(widgets: &[WidgetDef], m: &Metrics) -> f64 {
    let fixed: f64 = widgets.iter().map(|w| match natural(w, m) {
        Size::Fixed(px) => px,
        Size::Flex => 0.0,
    }).sum();
    fixed + 2.0 * m.edge_pad
}

/// Each widget's slot on a strip `strip_len` px long, in list order from `edge_pad`. What the fixed widgets leave is shared equally
/// by the spacers; with no spacer the content is packed at the start. A strip shorter than its content gives the spacers nothing
/// and cuts the last slots at its end: nothing is ever negative and the order never changes.
pub fn place(widgets: &[WidgetDef], m: &Metrics, strip_len: f64) -> Vec<Slot> {
    let sizes: Vec<Size> = widgets.iter().map(|w| natural(w, m)).collect();
    let flex = sizes.iter().filter(|s| **s == Size::Flex).count();
    let leftover = (strip_len - content_len(widgets, m)).max(0.0);
    let share = if flex > 0 { leftover / flex as f64 } else { 0.0 };
    let end = (strip_len - m.edge_pad).max(0.0);
    let mut at = m.edge_pad.min(end);
    sizes
        .iter()
        .enumerate()
        .map(|(index, size)| {
            let want = match size {
                Size::Fixed(px) => *px,
                Size::Flex => share,
            };
            let start = at.min(end);
            let len = want.min(end - start).max(0.0);
            at = start + len;
            Slot { index, start, len }
        })
        .collect()
}

/// The widget under a point `along` the strip: half-open slots, so a point on a border belongs to the later slot; empty slots
/// never match.
pub fn hit(slots: &[Slot], along: f64) -> Option<usize> {
    slots.iter().find(|s| s.len > 0.0 && along >= s.start && along < s.start + s.len).map(|s| s.index)
}

/// Where the visible panel lies across its window: (offset, thickness). A floating panel sits FLOAT_GAP in from its window's edge.
pub fn cross(def: &PanelDef) -> (f64, f64) {
    (if def.floating { FLOAT_GAP } else { 0.0 }, def.thickness)
}

/// A slot as a rectangle in the panel window's own coordinates: (x, y, w, h). Horizontal panels run along x, side docks along y.
pub fn rect(def: &PanelDef, slot: &Slot) -> (f64, f64, f64, f64) {
    let (offset, thickness) = cross(def);
    if def.edge.is_horizontal() {
        (slot.start, offset, slot.len, thickness)
    } else {
        (offset, slot.start, thickness, slot.len)
    }
}

/// The point on the panel's screen-facing side under a slot's middle, in window coordinates: where the launcher would unfold from.
/// (The launcher uses only the output today, `ToggleFrom`'s x / y are kept for compatibility, so this is for its log and for later.)
pub fn launcher_anchor(def: &PanelDef, slot: &Slot) -> (f64, f64) {
    let (offset, thickness) = cross(def);
    let middle = slot.start + slot.len / 2.0;
    match def.edge {
        PanelEdge::Bottom => (middle, offset),
        PanelEdge::Top => (middle, offset + thickness),
        PanelEdge::Right => (offset, middle),
        PanelEdge::Left => (offset + thickness, middle),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clockcfg::{ClockCfg, DatePos};
    use crate::defs::{presets, Length};
    use crate::strip::{along_length, window_rect};

    fn preset(id: &str) -> PanelDef {
        presets().into_iter().find(|d| d.id == id).unwrap()
    }

    #[test]
    fn the_clock_panels_length_follows_its_text_within_424s_range() {
        let def = preset("bottom-clock");
        let m = |clock| Metrics { clock, ..Metrics::for_thickness(40.0) };
        let len = |clock| along_length(def.length, 1280.0, content_len(&def.widgets, &m(clock)));
        assert_eq!(len(94.0), 94.0, "inside 89-106: as long as the clock");
        assert_eq!(len(60.0), 89.0, "a short text: the minimum");
        assert_eq!(len(140.0), 106.0, "a long text: the maximum");
        assert_eq!(window_rect(&def, 1280.0, 800.0, content_len(&def.widgets, &m(140.0))).x, 1121.0, "424's measured place");
    }

    #[test]
    fn a_side_dock_lays_out_top_to_bottom_inside_its_floating_gap() {
        let def = preset("right-dock"); // [Launcher, Tasks, Pin], 36 thick, floating
        let m = Metrics::for_thickness(36.0);
        assert_eq!(m.pin, 24.0);
        assert_eq!(content_len(&def.widgets, &m), 48.0, "launcher (24) + pin (24); an empty task strip takes no room");
        let slots = place(&def.widgets, &m, 300.0);
        assert_eq!(rect(&def, &slots[0]), (8.0, 0.0, 36.0, 24.0), "8 px in from the window's edge across, along y");
        assert_eq!(slots[1].len, 0.0, "tasks still empty");
        assert_eq!(rect(&def, &slots[2]), (8.0, 24.0, 36.0, 24.0), "pin sits directly after launcher");
        assert_eq!(hit(&slots, 23.9), Some(0));
        assert_eq!(hit(&slots, 24.0), Some(2), "empty tasks slot is skipped and pin is hit");
        assert_eq!(hit(&slots, 47.9), Some(2));
        assert_eq!(hit(&slots, 48.0), None);
        let mut left = def.clone();
        left.edge = PanelEdge::Left;
        assert_eq!(place(&left.widgets, &m, 300.0), slots, "the same slots on the other side");
        assert_eq!(launcher_anchor(&def, &slots[0]), (8.0, 12.0), "a right dock opens the launcher from its inner side");
    }

    #[test]
    fn pin_metric_scales_with_thickness_and_clamps_to_minimum() {
        assert_eq!(Metrics::for_thickness(40.0).pin, 28.0);
        assert_eq!(Metrics::for_thickness(36.0).pin, 24.0);
        assert_eq!(Metrics::for_thickness(18.0).pin, 12.0);
        assert_eq!(natural(&WidgetDef::Pin, &Metrics::for_thickness(30.0)), Size::Fixed(18.0));
    }

    #[test]
    fn spacers_share_the_leftover_and_the_slots_fill_the_strip() {
        let w = vec![
            WidgetDef::Launcher,
            WidgetDef::Separator,
            WidgetDef::Spacer,
            WidgetDef::Separator,
            WidgetDef::Margin(8.0),
            WidgetDef::Clock(ClockCfg::new("dd/M/yy", DatePos::Beside)),
            WidgetDef::Spacer,
            WidgetDef::Bell,
            WidgetDef::Margin(8.0),
        ];
        let m = Metrics { edge_pad: 4.0, clock: 120.0, ..Metrics::for_thickness(30.0) };
        let slots = place(&w, &m, 1280.0);
        let spacers: Vec<f64> = slots.iter().filter(|s| w[s.index] == WidgetDef::Spacer).map(|s| s.len).collect();
        assert_eq!(spacers.len(), 2);
        assert_eq!(spacers[0], spacers[1], "equal shares");
        let total: f64 = slots.iter().map(|s| s.len).sum::<f64>() + 2.0 * m.edge_pad;
        assert!((total - 1280.0).abs() < 1e-9, "exactly the strip: {total}");
        assert_eq!(slots[4].len, 8.0, "a margin is its own size");
        assert_eq!(slots[1].len, 22.0, "a separator cell is the bar's 22 px");
        assert!(slots.windows(2).all(|p| p[1].start >= p[0].start + p[0].len - 1e-9), "in order, no overlap");
    }

    #[test]
    fn a_strip_too_short_cuts_the_end_and_never_goes_negative() {
        let w = vec![WidgetDef::Launcher, WidgetDef::Spacer, WidgetDef::Bell, WidgetDef::Margin(50.0)];
        let m = Metrics::for_thickness(40.0);
        let slots = place(&w, &m, 40.0);
        assert_eq!(slots[0].len, 28.0);
        assert_eq!(slots[1].len, 0.0, "no room for the spacer");
        assert_eq!((slots[2].start, slots[2].len), (28.0, 12.0), "the bell is cut at the end");
        assert_eq!((slots[3].start, slots[3].len), (40.0, 0.0));
        assert!(slots.iter().all(|s| s.len >= 0.0 && s.start >= 0.0));
    }

    #[test]
    fn a_point_hits_the_widget_under_it_and_nothing_in_empty_slots() {
        let w = vec![WidgetDef::Launcher, WidgetDef::Margin(10.0), WidgetDef::Tasks, WidgetDef::Bell];
        let m = Metrics::for_thickness(40.0);
        let slots = place(&w, &m, 200.0);
        assert_eq!(hit(&slots, 0.0), Some(0));
        assert_eq!(hit(&slots, 27.9), Some(0));
        assert_eq!(hit(&slots, 28.0), Some(1), "the margin's own slot (the glue gives margins no action)");
        assert_eq!(hit(&slots, 38.0), Some(3), "the empty tasks slot is skipped, the bell starts at 38");
        assert_eq!(hit(&slots, 66.0), None, "past the last slot");
    }

    #[test]
    fn every_edge_puts_the_launcher_point_on_the_screen_facing_side() {
        let slot = Slot { index: 0, start: 10.0, len: 20.0 };
        let mut def = preset("top-bar");
        assert_eq!(launcher_anchor(&def, &slot), (20.0, 30.0), "top: the bar's lower edge");
        def.edge = PanelEdge::Bottom;
        assert_eq!(launcher_anchor(&def, &slot), (20.0, 0.0), "bottom: its upper edge");
        def.edge = PanelEdge::Left;
        assert_eq!(launcher_anchor(&def, &slot), (30.0, 20.0));
        assert!(matches!(preset("main").length, Length::Fill));
    }
}
