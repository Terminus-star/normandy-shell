//! The task-switcher side of the tab bar, as pure functions: which order Alt+Tab should follow on an output, and which
//! tab is highlighted while the switcher is open. The KWin switcher package (kwin-switcher/, QML) asks the running bar
//! for that order with `GetOrder(output)` (dbus/io.github.terminus_star.NormandyTabbar.xml) and keeps no rules of its own.
//!
//! The order on an output comes from one of two places (config key `switcher_order`, file
//! `~/.config/normandy-shell/tabbar.conf`, read at start):
//!   * the tab bar: its tabs on that output, left to right (what watch.js pushes: the current desktop, no minimized);
//!   * the panel: the task order of a Plasma panel's task manager on that output (docked, the laptop screen carries
//!     Plasma's top bar, panel 473; docs/plan-panels-tray.md C2). It is read from the task service
//!     (`io.github.terminus_star.NormandyTasks`, common/src/tasks), which runs Plasma's own libtaskmanager model with that panel's
//!     options (launchers, screen, desktop), so it is the order Plasma's icontasks shows, up to manual drags.
//!
//! `auto` (the default) = the panel's order on a built-in screen while two or more outputs are connected, else the tab
//! bar's.

use normandy_common::tasks::cells::{self, launcher_key, RowShape, StripSize};
use normandy_common::tasks::{Task, ViewOptions};

/// `switcher_order` in tabbar.conf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderMode {
    Auto,
    TabBar,
    Panel,
}

/// Which edge the panel to follow sits on (Plasma's containment `location`: 3 top, 4 bottom, 5 left, 6 right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelEdge {
    Top,
    Bottom,
    Left,
    Right,
}

impl PanelEdge {
    fn plasma_location(self) -> &'static str {
        match self {
            PanelEdge::Top => "3",
            PanelEdge::Bottom => "4",
            PanelEdge::Left => "5",
            PanelEdge::Right => "6",
        }
    }
}

/// The switcher part of tabbar.conf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitcherConfig {
    pub order: OrderMode,
    /// Plasma screen index of the panel to follow (`lastScreen` in the appletsrc). 1 = the laptop's role when docked
    /// (docs/plan-panels-tray.md C2).
    pub panel_screen: i32,
    pub panel_edge: PanelEdge,
    /// `active_on_alt`: the bar's active background also follows Alt being held (true by default).
    pub active_on_alt: bool,
    /// Safety timeout for the active background: a source that stays on with no call for this many milliseconds clears
    /// itself; 0 = no timeout. It guards against a switcher or Alt watcher that dies without its closing call.
    pub active_timeout_ms: u64,
}

impl Default for SwitcherConfig {
    fn default() -> Self {
        Self {
            order: OrderMode::Auto,
            panel_screen: 1,
            panel_edge: PanelEdge::Top,
            active_on_alt: true,
            active_timeout_ms: 30_000,
        }
    }
}

/// `key = value` lines; `#` starts a comment line; unknown keys and bad values are ignored (the default stays).
pub fn parse_config(text: &str) -> SwitcherConfig {
    let mut config = SwitcherConfig::default();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "switcher_order" => match value {
                "auto" => config.order = OrderMode::Auto,
                "tabbar" => config.order = OrderMode::TabBar,
                "panel" => config.order = OrderMode::Panel,
                _ => {}
            },
            "switcher_panel_screen" => {
                if let Ok(n) = value.parse::<i32>() {
                    config.panel_screen = n;
                }
            }
            "switcher_panel_edge" => match value {
                "top" => config.panel_edge = PanelEdge::Top,
                "bottom" => config.panel_edge = PanelEdge::Bottom,
                "left" => config.panel_edge = PanelEdge::Left,
                "right" => config.panel_edge = PanelEdge::Right,
                _ => {}
            },
            "active_on_alt" => match value {
                "true" => config.active_on_alt = true,
                "false" => config.active_on_alt = false,
                _ => {}
            },
            // `glow_timeout_ms` is the name this key had before the active background; both are accepted, the last one
            // in the file wins like every other repeated key.
            "active_timeout_ms" | "glow_timeout_ms" => {
                if let Ok(n) = value.parse::<u64>() {
                    config.active_timeout_ms = n;
                }
            }
            _ => {}
        }
    }
    config
}

/// Reads `~/.config/normandy-shell/tabbar.conf` (or under `$XDG_CONFIG_HOME`); no file = the defaults.
pub fn load_config() -> SwitcherConfig {
    let path = gtk::glib::user_config_dir().join("normandy-shell").join("tabbar.conf");
    parse_config(&std::fs::read_to_string(path).unwrap_or_default())
}

/// Where an output's switcher order comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderSource {
    TabBar,
    Panel,
}

/// A laptop's own screen, by the kernel's connector type: eDP, LVDS and DSI are the built-in panel connectors.
pub fn is_builtin(connector: &str) -> bool {
    ["eDP-", "LVDS-", "DSI-"].iter().any(|p| connector.starts_with(p))
}

/// The rule: which order `output` follows, given every connected output.
pub fn order_source(mode: OrderMode, output: &str, outputs: &[String]) -> OrderSource {
    match mode {
        OrderMode::TabBar => OrderSource::TabBar,
        OrderMode::Panel => OrderSource::Panel,
        OrderMode::Auto if outputs.len() >= 2 && is_builtin(output) => OrderSource::Panel,
        OrderMode::Auto => OrderSource::TabBar,
    }
}

/// The task manager settings of one Plasma panel, as stored in plasma-org.kde.plasma.desktop-appletsrc (missing keys
/// take the icontasks main.xml defaults).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelTasks {
    pub containment: u32,
    pub applet: u32,
    pub launchers: Vec<String>,
    pub show_only_current_screen: bool,
    pub show_only_current_desktop: bool,
    pub show_only_current_activity: bool,
    pub grouping_app_id_blacklist: Vec<String>,
}

const TASK_MANAGERS: [&str; 3] = ["org.kde.plasma.taskmanager", "org.kde.plasma.icontasks", "org.kde.plasma.expandingiconstaskmanager"];

/// A KConfig list value: comma-separated, `\,` is a comma inside an item.
fn kconfig_list(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&',') => {
                current.push(',');
                chars.next();
            }
            ',' => items.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    items.push(current);
    items.into_iter().filter(|s| !s.is_empty()).collect()
}

/// The task manager of the panel (`org.kde.panel`) on Plasma screen `screen` at `edge`, from the appletsrc text.
/// Several such panels: the lowest containment id; several task managers in it: the lowest applet id.
pub fn panel_tasks(appletsrc: &str, screen: i32, edge: PanelEdge) -> Option<PanelTasks> {
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct Containment {
        keys: BTreeMap<String, String>,
        applet_plugins: BTreeMap<u32, String>,
        applet_general: BTreeMap<u32, BTreeMap<String, String>>,
    }
    let mut containments: BTreeMap<u32, Containment> = BTreeMap::new();
    // (containment, None = its own group / Some((applet, in [Configuration][General])))
    let mut current: Option<(u32, Option<(u32, bool)>)> = None;
    for line in appletsrc.lines() {
        let line = line.trim_end();
        if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let parts: Vec<&str> = header.split("][").collect();
            current = match parts.as_slice() {
                ["Containments", c] => c.parse().ok().map(|c| (c, None)),
                ["Containments", c, "Applets", a] => c.parse().ok().zip(a.parse().ok()).map(|(c, a)| (c, Some((a, false)))),
                ["Containments", c, "Applets", a, "Configuration", "General"] => c.parse().ok().zip(a.parse().ok()).map(|(c, a)| (c, Some((a, true)))),
                _ => None,
            };
            continue;
        }
        let (Some((c, part)), Some((key, value))) = (current, line.split_once('=')) else { continue };
        let entry = containments.entry(c).or_default();
        match part {
            None => {
                entry.keys.insert(key.to_string(), value.to_string());
            }
            Some((a, false)) if key == "plugin" => {
                entry.applet_plugins.insert(a, value.to_string());
            }
            Some((a, true)) => {
                entry.applet_general.entry(a).or_default().insert(key.to_string(), value.to_string());
            }
            _ => {}
        }
    }
    let screen = screen.to_string();
    let (id, panel) = containments.iter().find(|(_, c)| {
        c.keys.get("plugin").map(String::as_str) == Some("org.kde.panel")
            && c.keys.get("lastScreen") == Some(&screen)
            && c.keys.get("location").map(String::as_str) == Some(edge.plasma_location())
            && c.applet_plugins.values().any(|p| TASK_MANAGERS.contains(&p.as_str()))
    })?;
    let (applet, _) = panel.applet_plugins.iter().find(|(_, p)| TASK_MANAGERS.contains(&p.as_str()))?;
    let empty = BTreeMap::new();
    let general = panel.applet_general.get(applet).unwrap_or(&empty);
    let flag = |key: &str, default: bool| general.get(key).map_or(default, |v| v == "true");
    Some(PanelTasks {
        containment: *id,
        applet: *applet,
        launchers: general.get("launchers").map(|v| kconfig_list(v)).unwrap_or_default(),
        show_only_current_screen: flag("showOnlyCurrentScreen", false),
        show_only_current_desktop: flag("showOnlyCurrentDesktop", true),
        show_only_current_activity: flag("showOnlyCurrentActivity", true),
        grouping_app_id_blacklist: general.get("groupingAppIdBlacklist").map(|v| kconfig_list(v)).unwrap_or_default(),
    })
}

/// The task service view that reproduces `panel` on `output`. Always filtered by screen: the switcher cycles the
/// windows of the screen in use, whatever the panel itself does (a panel showing every screen would mix them).
pub fn panel_view_options(panel: &PanelTasks, output: &str) -> ViewOptions {
    ViewOptions {
        screen: output.to_string(),
        filter_by_screen: true,
        filter_by_virtual_desktop: panel.show_only_current_desktop,
        filter_by_activity: panel.show_only_current_activity,
        grouping_app_id_blacklist: panel.grouping_app_id_blacklist.clone(),
        launchers: panel.launchers.clone(),
        ..ViewOptions::default()
    }
}

/// KWin's window uuid in one form, braced and lower case, from either side's spelling (`{ABC-...}`, `abc-...`, the
/// task service's `w:{...}`). Anything else is returned trimmed and lower-cased.
pub fn normalize_id(id: &str) -> String {
    let id = id.trim();
    let id = id.strip_prefix("w:").unwrap_or(id).to_ascii_lowercase();
    if id.len() == 36 && !id.starts_with('{') {
        format!("{{{id}}}")
    } else {
        id
    }
}

/// The windows of a panel's task strip, left to right (a group's windows in the group's order), as window ids.
/// Launchers without a window and starting applications have no id and are left out.
pub fn panel_order(rows: &[Task], view: &ViewOptions) -> Vec<String> {
    // The strip size only places the cells; any size keeps their order.
    let size = StripSize { length: 1 << 20, thickness: 1, spacing: 0, min_cell: 1 };
    cells::cells(rows, RowShape::Merged, view, size, &launcher_key)
        .iter()
        .flat_map(|c| c.windows.iter())
        .filter(|w| w.id.starts_with("w:"))
        .map(|w| normalize_id(&w.id))
        .filter(|id| id.len() > 2)
        .collect()
}

/// The tab bar's tabs on `output`, left to right: `windows` are (id, output) in the order the bar draws them.
pub fn bar_order(windows: &[(&str, &str)], output: &str) -> Vec<String> {
    windows.iter().filter(|(_, o)| *o == output).map(|(id, _)| normalize_id(id)).collect()
}

/// Which tab is drawn highlighted: the pending one while a switcher has set one that is on this bar, else the active
/// one.
pub fn highlight_index(ids: &[&str], active: Option<usize>, pending: &str) -> Option<usize> {
    if pending.is_empty() {
        return active;
    }
    let pending = normalize_id(pending);
    ids.iter().position(|id| normalize_id(id) == pending).or(active)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outputs(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_config_file_sets_the_mode_and_bad_lines_are_ignored() {
        assert_eq!(parse_config(""), SwitcherConfig::default());
        let c = parse_config("# comment\nswitcher_order = panel\nswitcher_panel_screen=0\nswitcher_panel_edge = bottom\nnoise\n");
        assert_eq!(c, SwitcherConfig { order: OrderMode::Panel, panel_screen: 0, panel_edge: PanelEdge::Bottom, ..SwitcherConfig::default() });
        let c = parse_config("switcher_order = sideways\nswitcher_panel_screen = x\nswitcher_order=tabbar");
        assert_eq!(c.order, OrderMode::TabBar, "a bad value is skipped, a later good one wins");
        assert_eq!(c.panel_screen, 1);
    }

    #[test]
    fn the_active_background_keys_are_read_and_old_names_still_work() {
        let c = parse_config("active_on_alt = false\nglow_timeout_ms = 1500\n");
        assert_eq!((c.active_on_alt, c.active_timeout_ms), (false, 1500), "the old timeout key is accepted");
        assert_eq!(parse_config("").active_on_alt, true, "Alt follows by default");
        let c = parse_config("active_timeout_ms = 2000\nglow_timeout_ms = 3000\n");
        assert_eq!(c.active_timeout_ms, 3000, "repeated keys: the last one wins, either spelling");
        let c = parse_config("active_on_alt = sideways\nactive_timeout_ms = -1\n");
        assert_eq!(
            (c.active_on_alt, c.active_timeout_ms),
            (true, 30_000),
            "bad values keep the defaults"
        );
        let c = parse_config("active_timeout_ms = 0\nglow_width = 9\nglow_intensity = 90\n");
        assert_eq!(c.active_timeout_ms, 0, "zero is a real value: no timeout");
        assert_eq!((c.active_on_alt, c.active_timeout_ms), (true, 0), "the removed glow keys are ignored");
    }

    #[test]
    fn auto_follows_the_panel_only_on_the_built_in_screen_while_docked() {
        let docked = outputs(&["DP-2", "eDP-1"]);
        assert_eq!(order_source(OrderMode::Auto, "eDP-1", &docked), OrderSource::Panel);
        assert_eq!(order_source(OrderMode::Auto, "DP-2", &docked), OrderSource::TabBar, "the external screen keeps the tab bar");
        assert_eq!(order_source(OrderMode::Auto, "eDP-1", &outputs(&["eDP-1"])), OrderSource::TabBar, "laptop alone");
        assert_eq!(order_source(OrderMode::Auto, "HDMI-A-1", &outputs(&["HDMI-A-1", "DP-1"])), OrderSource::TabBar, "two external screens");
        assert_eq!(order_source(OrderMode::Auto, "LVDS-1", &outputs(&["LVDS-1", "VGA-1"])), OrderSource::Panel);
    }

    #[test]
    fn tabbar_and_panel_modes_ignore_the_outputs() {
        let docked = outputs(&["DP-2", "eDP-1"]);
        assert_eq!(order_source(OrderMode::TabBar, "eDP-1", &docked), OrderSource::TabBar);
        assert_eq!(order_source(OrderMode::Panel, "DP-2", &outputs(&["DP-2"])), OrderSource::Panel);
    }

    /// A cut-down copy of the owner's appletsrc (2026-11-22): panel 473 (top, screen 1) with icontasks 482, and dock 515
    /// (right, screen 1) with another icontasks.
    const APPLETSRC: &str = "\
[Containments][473]
formfactor=2
lastScreen=1
location=3
plugin=org.kde.panel

[Containments][473][Applets][480]
plugin=com.github.antroids.application-title-bar

[Containments][473][Applets][482]
immutability=1
plugin=org.kde.plasma.icontasks

[Containments][473][Applets][482][Configuration][General]
launchers=applications:brave-hnpfjngllnobngcgfapefoaidbinmjnm-Default.desktop,applications:dev.vencord.Vesktop.desktop
showOnlyCurrentScreen=true

[Containments][515]
lastScreen=1
location=6
plugin=org.kde.panel

[Containments][515][Applets][517]
plugin=org.kde.plasma.icontasks

[Containments][515][Applets][517][Configuration][General]
launchers=applications:systemsettings.desktop
showOnlyCurrentDesktop=false
";

    #[test]
    fn the_top_panel_on_screen_1_is_found_with_its_launchers() {
        let p = panel_tasks(APPLETSRC, 1, PanelEdge::Top).expect("473");
        assert_eq!((p.containment, p.applet), (473, 482));
        assert_eq!(p.launchers, ["applications:brave-hnpfjngllnobngcgfapefoaidbinmjnm-Default.desktop", "applications:dev.vencord.Vesktop.desktop"]);
        assert!(p.show_only_current_screen);
        assert!(p.show_only_current_desktop && p.show_only_current_activity, "absent keys take main.xml's defaults");
        let dock = panel_tasks(APPLETSRC, 1, PanelEdge::Right).expect("515");
        assert_eq!(dock.containment, 515);
        assert!(!dock.show_only_current_desktop);
        assert!(panel_tasks(APPLETSRC, 0, PanelEdge::Top).is_none(), "no top panel on screen 0");
    }

    #[test]
    fn kconfig_lists_keep_escaped_commas() {
        assert_eq!(kconfig_list("a,b\\,c,,d"), ["a", "b,c", "d"]);
        assert!(kconfig_list("").is_empty());
    }

    #[test]
    fn the_panel_view_is_always_filtered_to_the_output() {
        let p = PanelTasks { show_only_current_desktop: true, show_only_current_activity: true, launchers: vec!["applications:a.desktop".into()], ..PanelTasks::default() };
        let v = panel_view_options(&p, "eDP-1");
        assert_eq!(v.screen, "eDP-1");
        assert!(v.filter_by_screen && v.filter_by_virtual_desktop && v.filter_by_activity);
        assert_eq!(v.launchers, ["applications:a.desktop"]);
    }

    #[test]
    fn ids_from_every_side_meet_in_one_form() {
        let kwin = "{0b6f1c1e-2a3b-4c5d-8e9f-0123456789ab}";
        assert_eq!(normalize_id(kwin), kwin);
        assert_eq!(normalize_id("w:{0B6F1C1E-2A3B-4C5D-8E9F-0123456789AB}"), kwin, "the task service's row id");
        assert_eq!(normalize_id("0b6f1c1e-2a3b-4c5d-8e9f-0123456789ab"), kwin, "QUuid::WithoutBraces");
    }

    fn window(id: &str, parent: Option<usize>) -> Task {
        Task { id: id.into(), parent, is_window: true, ..Task::default() }
    }

    #[test]
    fn the_panel_order_lists_group_windows_in_place_and_skips_launchers() {
        let a = "{aaaaaaaa-0000-0000-0000-000000000000}";
        let b = "{bbbbbbbb-0000-0000-0000-000000000000}";
        let c = "{cccccccc-0000-0000-0000-000000000000}";
        let rows = vec![
            Task { id: "l:applications:x.desktop".into(), is_launcher: true, launcher_url: "applications:x.desktop".into(), ..Task::default() },
            Task { id: "g:brave".into(), is_group: true, child_count: 2, ..Task::default() },
            window(&format!("w:{b}"), Some(1)),
            window(&format!("w:{a}"), Some(1)),
            window(&format!("w:{c}"), None),
        ];
        assert_eq!(panel_order(&rows, &ViewOptions::default()), [b, a, c]);
        assert!(panel_order(&[], &ViewOptions::default()).is_empty());
    }

    #[test]
    fn the_bar_order_is_its_own_outputs_tabs_left_to_right() {
        let w = [("{1}", "eDP-1"), ("{2}", "DP-2"), ("{3}", "eDP-1")];
        assert_eq!(bar_order(&w, "eDP-1"), ["{1}", "{3}"]);
        assert!(bar_order(&w, "HDMI-A-1").is_empty());
    }

    #[test]
    fn the_pending_tab_takes_the_highlight_while_it_is_on_the_bar() {
        let ids = ["{1}", "{2}", "{3}"];
        assert_eq!(highlight_index(&ids, Some(0), ""), Some(0), "no switcher: the active tab");
        assert_eq!(highlight_index(&ids, Some(0), "{3}"), Some(2));
        assert_eq!(highlight_index(&ids, Some(0), "{9}"), Some(0), "pending on another bar: this bar keeps its active tab");
        assert_eq!(highlight_index(&ids, None, ""), None);
    }
}
