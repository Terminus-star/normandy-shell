//! Panel definitions (plan A4, docs/plan-panels-tray.md Part A): what a panel is, as plain data, and the code presets
//! for the four panels beside the main bar. Nothing here touches GTK; `config.rs` overrides the presets from
//! `panels.conf`, `strip.rs` turns a definition into a rectangle, `panel.rs` makes the windows.
//!
//! The presets copy Plasma's panels (the table in the plan, from plasmashellrc / appletsrc), each named by a config
//! group: `main` (359), `right-dock` (421 and 515 as one shared definition, owner D2), `top-bar` (473), `bottom-clock`
//! (424). Screens are Plasma screen numbers (`common::screens`), never connector names.

use crate::clockcfg::{ClockCfg, DatePos};
use crate::titlebar::TitleCfg;

/// Plasma's floating panels sit inside a window with this gap on both sides across the panel: 421 is 36 thick and its
/// window is 52 wide (measured in KWin, 2026-11-29: 1228,127 52x322).
pub const FLOAT_GAP: f64 = 8.0;

/// Which screen edge a panel sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelEdge {
    Top,
    Bottom,
    Left,
    Right,
}

impl PanelEdge {
    /// A top or bottom panel runs left to right.
    pub fn is_horizontal(self) -> bool {
        matches!(self, PanelEdge::Top | PanelEdge::Bottom)
    }
}

/// Where a panel that is shorter than its edge sits along it (left / top = Start).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

impl Align {
    pub fn parse(s: &str) -> Option<Align> {
        match s.trim().to_ascii_lowercase().as_str() {
            "start" => Some(Align::Start),
            "center" | "centre" => Some(Align::Center),
            "end" => Some(Align::End),
            _ => None,
        }
    }
}

/// How long a panel is along its edge: the whole edge, or as long as its content within a range (Plasma's "fit content"
/// is the range from 0 up; its "custom" has the owner's minimum and maximum).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Fill,
    Content { min: f64, max: f64 },
}

impl Length {
    /// Plasma's "fit content": no limits.
    pub fn fit() -> Length {
        Length::Content { min: 0.0, max: f64::INFINITY }
    }

    /// `fill`, `fit` or `<min>-<max>` (pixels).
    pub fn parse(s: &str) -> Option<Length> {
        let s = s.trim().to_ascii_lowercase();
        match s.as_str() {
            "fill" => Some(Length::Fill),
            "fit" => Some(Length::fit()),
            _ => {
                let (min, max) = s.split_once('-')?;
                let (min, max) = (min.trim().parse::<f64>().ok()?, max.trim().parse::<f64>().ok()?);
                (min >= 0.0 && max >= min).then_some(Length::Content { min, max })
            }
        }
    }
}

/// Plasma's panel visibility (plasmashellrc `panelVisibility`: 0 Normal, 1 AutoHide, 2 DodgeWindows, 3 WindowsGoBelow).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Normal,
    AutoHide,
    Dodge,
    Below,
}

impl Visibility {
    pub fn parse(s: &str) -> Option<Visibility> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" => Some(Visibility::Normal),
            "autohide" => Some(Visibility::AutoHide),
            "dodge" => Some(Visibility::Dodge),
            "below" => Some(Visibility::Below),
            _ => None,
        }
    }
}

/// Whether and how a panel exists (decision D3): `Off` makes no window; `Compare` is an overlay lying over its still
/// visible Plasma twin, always shown, so the two can be compared; `On` is the real panel (the twin is hidden by hand).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enabled {
    Off,
    Compare,
    On,
}

impl Enabled {
    pub fn parse(s: &str) -> Option<Enabled> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Enabled::Off),
            "compare" => Some(Enabled::Compare),
            "on" => Some(Enabled::On),
            _ => None,
        }
    }
}

/// The Plasma screens a panel appears on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screens {
    All,
    Only(Vec<usize>),
}

impl Screens {
    pub fn includes(&self, screen: usize) -> bool {
        match self {
            Screens::All => true,
            Screens::Only(list) => list.contains(&screen),
        }
    }

    /// `all`, or screen numbers separated by commas (`0` or `0,1`).
    pub fn parse(s: &str) -> Option<Screens> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("all") {
            return Some(Screens::All);
        }
        let list: Option<Vec<usize>> = s.split(',').map(|n| n.trim().parse().ok()).collect();
        list.filter(|l| !l.is_empty()).map(Screens::Only)
    }
}

/// What a panel can hold, laid out by `layout.rs`. Each is drawn by its own step (A6 the simple ones, A7 tasks, A9 title bar,
/// tray in Part C); one not built yet takes no room. The main bar's own layout is still `bar.rs`'s: its list names only the
/// live widgets it makes (A10).
#[allow(dead_code)] // the variants no preset uses yet are built by later steps
#[derive(Clone, Debug, PartialEq)]
pub enum WidgetDef {
    Launcher,
    Separator,
    Margin(f64),
    Spacer,
    Tasks,
    Pin,
    TitleBar(TitleCfg),
    Clock(ClockCfg),
    Bell,
    Tray,
}

/// One panel's definition (before any screen is chosen).
#[derive(Clone, Debug, PartialEq)]
pub struct PanelDef {
    /// The config group and the layer namespace suffix.
    pub id: &'static str,
    /// The Plasma containment this one copies (documentation only; appletsrc is never read at run time).
    pub plasma_id: u32,
    pub screens: Screens,
    pub edge: PanelEdge,
    /// The visible thickness; a floating panel's window is `2 * FLOAT_GAP` thicker (`window_thickness`).
    pub thickness: f64,
    pub length: Length,
    pub align: Align,
    /// Along the edge, from the start for `Start`, from the end for `End`, from the centre for `Center`.
    pub offset: f64,
    pub floating: bool,
    pub visibility: Visibility,
    /// What the Pin widget switches to (Plasma's Pin Panel: pinned = WindowsGoBelow); None: no pin.
    pub pinned_visibility: Option<Visibility>,
    pub enabled: Enabled,
    pub widgets: Vec<WidgetDef>,
}

impl PanelDef {
    /// The window's thickness across the panel: the panel plus the floating gap on both sides.
    pub fn window_thickness(&self) -> f64 {
        self.thickness + if self.floating { 2.0 * FLOAT_GAP } else { 0.0 }
    }
}

/// The config group of the main bar (Plasma's 359), the one `bar.rs` still draws.
pub const MAIN: &str = "main";

/// The four panels beside nothing else yet: the main bar, the right docks, the top bar and the bottom clock. The main bar
/// defaults to `Compare` (the overlay it always was); the others to `Off`, so nothing new appears until switched on.
pub fn presets() -> Vec<PanelDef> {
    vec![
        PanelDef {
            id: MAIN,
            plasma_id: 359,
            // owner D7: the main bar on screen 0 only, as Plasma (it used to be on every monitor)
            screens: Screens::Only(vec![0]),
            edge: PanelEdge::Bottom,
            thickness: 40.0,
            length: Length::Fill,
            align: Align::Center,
            offset: 0.0,
            floating: false,
            visibility: Visibility::Dodge,
            // A10: the pin switches the main bar between dodging and always visible (reserving its 40 px)
            pinned_visibility: Some(Visibility::Normal),
            enabled: Enabled::Compare,
            // the widgets bar.rs draws itself and makes live (A10): the pin, the maximise button, the task strip. The rest of the
            // bar (launcher, pager, tray, clock, bell) keeps its measured layout there.
            widgets: vec![WidgetDef::Pin, WidgetDef::TitleBar(TitleCfg::buttons(false, true, false)), WidgetDef::Tasks],
        },
        PanelDef {
            id: "right-dock",
            // 421 on screen 0 and 515 on screen 1 as one shared definition (owner D2): launcher, tasks, pin, fit and centred;
            // 421's own place (top, offset 127, 226-339 long) is a panels.conf override; strip.rs's tests check its rectangle
            plasma_id: 421,
            screens: Screens::All,
            edge: PanelEdge::Right,
            thickness: 36.0,
            length: Length::fit(),
            align: Align::Center,
            offset: 0.0,
            floating: true,
            visibility: Visibility::Dodge,
            pinned_visibility: Some(Visibility::Below),
            enabled: Enabled::Off,
            widgets: vec![WidgetDef::Launcher, WidgetDef::Tasks, WidgetDef::Pin],
        },
        PanelDef {
            id: "top-bar",
            plasma_id: 473,
            screens: Screens::Only(vec![1]),
            edge: PanelEdge::Top,
            thickness: 30.0,
            length: Length::Fill,
            align: Align::Center,
            offset: 0.0,
            floating: false,
            visibility: Visibility::Normal,
            pinned_visibility: None,
            enabled: Enabled::Off,
            // 473 in Plasma's order, without the tray (not built yet): launcher, the title (icon + name, up to 440 px) between
            // two separators, the task strip centred between two spacers, the clock with its date beside the time, the bell,
            // the window buttons
            widgets: vec![
                WidgetDef::Launcher,
                WidgetDef::Separator,
                WidgetDef::TitleBar(TitleCfg::label(440.0)),
                WidgetDef::Separator,
                WidgetDef::Spacer,
                WidgetDef::Tasks,
                WidgetDef::Spacer,
                WidgetDef::Margin(8.0),
                WidgetDef::Clock(ClockCfg::new("dd/M/yy", DatePos::Beside)),
                WidgetDef::Bell,
                WidgetDef::TitleBar(TitleCfg::buttons(true, true, true)),
                WidgetDef::Margin(8.0),
            ],
        },
        PanelDef {
            id: "bottom-clock",
            plasma_id: 424,
            screens: Screens::Only(vec![0]),
            edge: PanelEdge::Bottom,
            thickness: 40.0,
            length: Length::Content { min: 89.0, max: 106.0 },
            align: Align::End,
            offset: 53.0,
            floating: false,
            visibility: Visibility::Below,
            pinned_visibility: None,
            enabled: Enabled::Off,
            widgets: vec![WidgetDef::Clock(ClockCfg::new("d/M/yy", DatePos::Below))],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presets_are_the_four_panels_with_unique_ids_and_only_the_main_bar_on() {
        let p = presets();
        let ids: Vec<&str> = p.iter().map(|d| d.id).collect();
        assert_eq!(ids, ["main", "right-dock", "top-bar", "bottom-clock"]);
        let on: Vec<&str> = p.iter().filter(|d| d.enabled != Enabled::Off).map(|d| d.id).collect();
        assert_eq!(on, ["main"], "nothing new appears until it is switched on");
        assert_eq!(p[0].enabled, Enabled::Compare, "the main bar keeps being the overlay it was");
        assert_eq!(p[0].screens, Screens::Only(vec![0]), "owner D7");
    }

    #[test]
    fn the_clocks_carry_plasmas_date_formats() {
        let p = presets();
        let clocks: Vec<(&str, ClockCfg)> = p
            .iter()
            .flat_map(|d| d.widgets.iter().filter_map(move |w| match w {
                WidgetDef::Clock(cfg) => Some((d.id, cfg.clone())),
                _ => None,
            }))
            .collect();
        assert_eq!(
            clocks,
            [("top-bar", ClockCfg::new("dd/M/yy", DatePos::Beside)), ("bottom-clock", ClockCfg::new("d/M/yy", DatePos::Below))]
        );
    }

    #[test]
    fn a_floating_panels_window_is_wider_than_the_panel() {
        let p = presets();
        assert_eq!(p[1].window_thickness(), 52.0, "421's measured window");
        assert_eq!(p[0].window_thickness(), 40.0);
    }

    #[test]
    fn the_value_parsers_accept_their_words_and_refuse_the_rest() {
        assert_eq!(Length::parse("226-339"), Some(Length::Content { min: 226.0, max: 339.0 }));
        assert_eq!(Length::parse(" Fill "), Some(Length::Fill));
        assert_eq!(Length::parse("fit"), Some(Length::fit()));
        for no in ["", "339-226", "-5-9", "wide", "1-"] {
            assert_eq!(Length::parse(no), None, "{no:?}");
        }
        assert_eq!(Screens::parse("0, 1"), Some(Screens::Only(vec![0, 1])));
        assert_eq!(Screens::parse("ALL"), Some(Screens::All));
        assert_eq!(Screens::parse(""), None);
        assert_eq!(Screens::parse("0,x"), None);
        assert_eq!(Visibility::parse("Dodge"), Some(Visibility::Dodge));
        assert_eq!(Visibility::parse("hidden"), None);
        assert_eq!(Enabled::parse("compare"), Some(Enabled::Compare));
        assert_eq!(Align::parse("centre"), Some(Align::Center));
        assert_eq!(Align::parse("middle"), None);
    }

    #[test]
    fn a_screen_list_includes_only_its_numbers() {
        assert!(Screens::All.includes(7));
        assert!(Screens::Only(vec![1]).includes(1));
        assert!(!Screens::Only(vec![1]).includes(0));
    }
}
