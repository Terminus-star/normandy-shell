//! Panel geometry (plan A4): where a `PanelDef` sits on a screen, as pure maths with no GTK, so each Plasma twin's
//! rectangle can be tested. The numbers in the tests were measured in KWin (2026-11-29, a 1280x800 screen):
//! 359 = 0,760 1280x40; 421 = 1228,127 52x322; 424 = 1121,760 106x40.

use crate::defs::{Align, Enabled, Length, PanelDef, PanelEdge, Visibility};

/// A rectangle in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The panel's length along its edge: all of it for `Fill`, else the content's length kept within the range (and the edge).
pub fn along_length(length: Length, edge_len: f64, content: f64) -> f64 {
    match length {
        Length::Fill => edge_len,
        Length::Content { min, max } => content.max(min).min(max).min(edge_len),
    }
}

/// Where the panel starts along its edge.
pub fn along_start(align: Align, offset: f64, edge_len: f64, len: f64) -> f64 {
    match align {
        Align::Start => offset,
        Align::End => edge_len - offset - len,
        Align::Center => (edge_len - len) / 2.0 + offset,
    }
}

/// The panel window's rectangle on a screen of `screen_w` x `screen_h`, for content `content` long (what a `Content`
/// length fits to; ignored by `Fill`). A floating panel's window is `FLOAT_GAP` thicker on each side.
pub fn window_rect(def: &PanelDef, screen_w: f64, screen_h: f64, content: f64) -> Rect {
    let thick = def.window_thickness();
    let edge_len = if def.edge.is_horizontal() { screen_w } else { screen_h };
    let len = along_length(def.length, edge_len, content);
    let start = along_start(def.align, def.offset, edge_len, len);
    match def.edge {
        PanelEdge::Bottom => Rect { x: start, y: screen_h - thick, w: len, h: thick },
        PanelEdge::Top => Rect { x: start, y: 0.0, w: len, h: thick },
        PanelEdge::Left => Rect { x: 0.0, y: start, w: thick, h: len },
        PanelEdge::Right => Rect { x: screen_w - thick, y: start, w: thick, h: len },
    }
}

/// What to tell the layer-shell for a window: the edges to anchor and the margins, so the compositor puts the window
/// exactly on `window_rect`. `Fill` anchors both ends of the edge (the compositor stretches it); anything shorter
/// anchors the start of the edge and a margin carries it to its place, so a screen size change needs a new plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Anchors {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub anchors: Anchors,
    /// Margins in pixels: top and left (the only two a start-anchored window needs).
    pub margin_top: f64,
    pub margin_left: f64,
    /// The size to ask for; 1 along a stretched axis (the anchors set the real size).
    pub width: f64,
    pub height: f64,
}

pub fn layer(def: &PanelDef, screen_w: f64, screen_h: f64, content: f64) -> Layer {
    let r = window_rect(def, screen_w, screen_h, content);
    let fill = def.length == Length::Fill;
    let mut a = Anchors::default();
    let (mut margin_top, mut margin_left) = (0.0, 0.0);
    let (mut width, mut height) = (r.w, r.h);
    match def.edge {
        PanelEdge::Bottom | PanelEdge::Top => {
            a.bottom = def.edge == PanelEdge::Bottom;
            a.top = def.edge == PanelEdge::Top;
            a.left = true;
            if fill {
                a.right = true;
                width = 1.0;
            } else {
                margin_left = r.x;
            }
        }
        PanelEdge::Left | PanelEdge::Right => {
            a.left = def.edge == PanelEdge::Left;
            a.right = def.edge == PanelEdge::Right;
            a.top = true;
            if fill {
                a.bottom = true;
                height = 1.0;
            } else {
                margin_top = r.y;
            }
        }
    }
    Layer { anchors: a, margin_top, margin_left, width, height }
}

/// The exclusive zone to ask for: `window_thickness` only for a real (`On`) panel whose effective visibility
/// (after Pin) is `Normal`; every other panel floats over windows (-1: "do not move for others, reserve nothing").
pub fn exclusive_zone_for(enabled: Enabled, effective: Visibility, window_thickness: f64) -> i32 {
    if enabled == Enabled::On && effective == Visibility::Normal {
        window_thickness.round() as i32
    } else {
        -1
    }
}

/// Exclusive zone for `def` under its `effective` visibility (after Pin).
pub fn exclusive_zone(def: &PanelDef, effective: Visibility) -> i32 {
    exclusive_zone_for(def.enabled, effective, def.window_thickness())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::{presets, FLOAT_GAP};

    const W: f64 = 1280.0;
    const H: f64 = 800.0;

    fn preset(id: &str) -> PanelDef {
        presets().into_iter().find(|d| d.id == id).unwrap()
    }
    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn the_main_bar_is_359s_rectangle() {
        assert_eq!(window_rect(&preset("main"), W, H, 0.0), rect(0.0, 760.0, 1280.0, 40.0));
    }

    #[test]
    fn the_bottom_clock_is_424s_rectangle() {
        // 424: custom 89-106 long, aligned to the end with offset 53; the clock's content is wider than the maximum
        assert_eq!(window_rect(&preset("bottom-clock"), W, H, 120.0), rect(1121.0, 760.0, 106.0, 40.0));
        // a narrower clock (content 95) is 95 wide and still ends 53 from the screen's right edge
        assert_eq!(window_rect(&preset("bottom-clock"), W, H, 95.0), rect(1132.0, 760.0, 95.0, 40.0));
    }

    #[test]
    fn the_right_dock_with_421s_place_is_421s_rectangle() {
        // 421: top-aligned at offset 127, 226-339 long (the measured window is 322 long); floating: 36 + 2 * 8 = 52 wide
        let mut dock = preset("right-dock");
        dock.length = Length::Content { min: 226.0, max: 339.0 };
        dock.align = Align::Start;
        dock.offset = 127.0;
        assert_eq!(window_rect(&dock, W, H, 322.0), rect(1228.0, 127.0, 52.0, 322.0));
    }

    #[test]
    fn the_right_dock_fits_its_content_and_is_centred() {
        let r = window_rect(&preset("right-dock"), W, H, 300.0); // 515: fit content, centre
        assert_eq!(r, rect(1228.0, 250.0, 52.0, 300.0));
        // content longer than the screen is cut to the edge
        assert_eq!(window_rect(&preset("right-dock"), W, H, 2000.0).h, H);
    }

    #[test]
    fn the_top_bar_is_473s_rectangle() {
        assert_eq!(window_rect(&preset("top-bar"), W, H, 0.0), rect(0.0, 0.0, 1280.0, 30.0));
    }

    #[test]
    fn a_left_panel_mirrors_a_right_one() {
        let mut d = preset("right-dock");
        d.edge = PanelEdge::Left;
        assert_eq!(window_rect(&d, W, H, 300.0), rect(0.0, 250.0, 52.0, 300.0));
        assert_eq!(FLOAT_GAP, 8.0);
    }

    #[test]
    fn a_stretched_panel_anchors_both_ends_and_a_short_one_one_end_plus_a_margin() {
        let main = layer(&preset("main"), W, H, 0.0);
        assert_eq!(main.anchors, Anchors { top: false, bottom: true, left: true, right: true });
        assert_eq!((main.margin_left, main.margin_top, main.height), (0.0, 0.0, 40.0));
        let clock = layer(&preset("bottom-clock"), W, H, 120.0);
        assert_eq!(clock.anchors, Anchors { top: false, bottom: true, left: true, right: false });
        assert_eq!((clock.margin_left, clock.width), (1121.0, 106.0));
        let dock = layer(&preset("right-dock"), W, H, 300.0);
        assert_eq!(dock.anchors, Anchors { top: true, bottom: false, left: false, right: true });
        assert_eq!((dock.margin_top, dock.width, dock.height), (250.0, 52.0, 300.0));
        let top = layer(&preset("top-bar"), W, H, 0.0);
        assert_eq!(top.anchors, Anchors { top: true, bottom: false, left: true, right: true });
    }

    /// The zone rule table: only an `On` panel with effective `Normal` visibility reserves space.
    #[test]
    fn only_a_real_always_shown_panel_reserves_space() {
        let mut d = preset("top-bar"); // Normal, 30 thick
        for (enabled, effective, zone) in [
            (Enabled::On, Visibility::Normal, 30),
            (Enabled::Compare, Visibility::Normal, -1),
            (Enabled::Off, Visibility::Normal, -1),
            (Enabled::On, Visibility::Dodge, -1),
            (Enabled::On, Visibility::AutoHide, -1),
            (Enabled::On, Visibility::Below, -1),
        ] {
            d.enabled = enabled;
            assert_eq!(exclusive_zone(&d, effective), zone, "{enabled:?} {effective:?}");
        }
    }

    /// Pin toggling changes the effective visibility independently of `def.visibility`.
    #[test]
    fn exclusive_zone_uses_effective_visibility_and_window_thickness() {
        let mut dock = preset("right-dock"); // Dodge, floating -> window_thickness = 52
        dock.enabled = Enabled::On;
        assert_eq!(exclusive_zone(&dock, Visibility::Dodge), -1);
        assert_eq!(exclusive_zone(&dock, Visibility::Below), -1);
        assert_eq!(exclusive_zone(&dock, Visibility::Normal), 52, "pinned to Normal reserves window thickness");
    }
}
