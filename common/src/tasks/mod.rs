//! Task manager data for the panel: "which windows and pinned launchers are there, and what can be done with them".
//!
//! The panel talks to one [`TaskSource`]; which implementation backs it depends on the compositor
//! ([`select_backend`], a pure function over what the Wayland registry advertises and what is on the session bus):
//!
//!   * KDE (KWin, `org_kde_plasma_window_management`): [`kde::KdeSource`], a D-Bus client of `normandy-menu`, which
//!     runs Plasma's own `libtaskmanager` model (menu/README.md, `io.github.terminus_star.NormandyTasks`). IMPLEMENTED.
//!   * wlroots compositors (`zwlr_foreign_toplevel_manager_v1`): our own protocol client. PLANNED, NOT IMPLEMENTED.
//!   * `ext_foreign_toplevel_list_v1` only (a read-only list): PLANNED, NOT IMPLEMENTED.
//!
//! Pieces that every backend needs are shared and unit-tested here: the [`Task`] row, [`appmatch`] (window app_id ->
//! .desktop file), [`group`] (grouping rows by application) and [`registry`] (reading the advertised Wayland globals).
//! For the task manager WIDGET: [`view`] (one view per widget instance over one shared source) and [`cells`] (the pure
//! cell list and click/wheel decisions, Plasma's icon task manager behaviour; no drawing).

pub mod appmatch;
pub mod cells;
pub mod group;
pub mod kde;
pub mod registry;
pub mod view;

use std::collections::HashMap;
use std::rc::Rc;

use gtk::glib::{self, prelude::*};

/// One row of the task list: a window, a pinned launcher without a window, a starting application, or a group of
/// windows of one application (followed by its children, which point back with `parent`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    /// Stable for the life of the task, and the handle for the action methods. KDE: `w:<window uuid>` for a window,
    /// `g:<app id>` for a group, `l:<launcher url>` / `s:<launcher url>` for a launcher / a starting application.
    pub id: String,
    /// Position of the parent (group) row in the same list.
    pub parent: Option<usize>,
    pub app_id: String,
    pub app_name: String,
    /// The .desktop file's `GenericName` ("Web Browser"); the Title Bar widget shows it. Empty when there is none.
    pub generic_name: String,
    pub title: String,
    /// Icon theme name; empty when the icon has none (then see `icon_path`).
    pub icon_name: String,
    /// A PNG file with the icon for icons that have no theme name (a window's own pixmap); empty otherwise.
    pub icon_path: String,
    /// `applications:org.kde.dolphin.desktop`, a `file://` URL, ... (the pin identity).
    pub launcher_url: String,
    pub is_launcher: bool,
    pub is_startup: bool,
    pub is_window: bool,
    pub is_group: bool,
    /// A pinned launcher exists for this application.
    pub has_launcher: bool,
    pub child_count: u32,
    pub is_active: bool,
    pub is_minimized: bool,
    pub is_maximized: bool,
    pub is_fullscreen: bool,
    pub is_keep_above: bool,
    pub demands_attention: bool,
    pub is_on_all_desktops: bool,
    pub desktops: Vec<String>,
    pub activities: Vec<String>,
    /// Connector name of the output the window is on (`eDP-1`); empty without a window.
    pub screen: String,
    /// The .desktop file has `[Desktop Action]` entries.
    pub has_jump_actions: bool,
    /// Recent documents exist for the application. Always false for now (needs the activity statistics).
    pub has_recent: bool,
    pub pid: i32,
    pub closable: bool,
    pub movable: bool,
    pub minimizable: bool,
    pub maximizable: bool,
    pub fullscreenable: bool,
}

fn get_string(m: &HashMap<String, glib::Variant>, key: &str) -> String {
    m.get(key).and_then(|v| v.get::<String>()).unwrap_or_default()
}

fn get_bool(m: &HashMap<String, glib::Variant>, key: &str) -> bool {
    m.get(key).and_then(|v| v.get::<bool>()).unwrap_or(false)
}

fn get_strings(m: &HashMap<String, glib::Variant>, key: &str) -> Vec<String> {
    m.get(key).and_then(|v| v.get::<Vec<String>>()).unwrap_or_default()
}

impl Task {
    /// One `a{sv}` row of a GetTasks reply. Missing or mistyped keys fall back to empty / false, so a newer or older
    /// helper never breaks the panel; a row without an id is useless (no action can name it) and gives None.
    pub fn from_dict(m: &HashMap<String, glib::Variant>) -> Option<Task> {
        let id = get_string(m, "id");
        if id.is_empty() {
            return None;
        }
        let parent = m.get("parent").and_then(|v| v.get::<i32>()).filter(|p| *p >= 0).map(|p| p as usize);
        Some(Task {
            id,
            parent,
            app_id: get_string(m, "app_id"),
            app_name: get_string(m, "app_name"),
            generic_name: get_string(m, "generic_name"),
            title: get_string(m, "title"),
            icon_name: get_string(m, "icon_name"),
            icon_path: get_string(m, "icon_path"),
            launcher_url: get_string(m, "launcher_url"),
            is_launcher: get_bool(m, "is_launcher"),
            is_startup: get_bool(m, "is_startup"),
            is_window: get_bool(m, "is_window"),
            is_group: get_bool(m, "is_group"),
            has_launcher: get_bool(m, "has_launcher"),
            child_count: m.get("child_count").and_then(|v| v.get::<i32>()).unwrap_or(0).max(0) as u32,
            is_active: get_bool(m, "is_active"),
            is_minimized: get_bool(m, "is_minimized"),
            is_maximized: get_bool(m, "is_maximized"),
            is_fullscreen: get_bool(m, "is_fullscreen"),
            is_keep_above: get_bool(m, "is_keep_above"),
            demands_attention: get_bool(m, "demands_attention"),
            is_on_all_desktops: get_bool(m, "is_on_all_desktops"),
            desktops: get_strings(m, "desktops"),
            activities: get_strings(m, "activities"),
            screen: get_string(m, "screen"),
            has_jump_actions: get_bool(m, "has_jump_actions"),
            has_recent: get_bool(m, "has_recent"),
            pid: m.get("pid").and_then(|v| v.get::<i32>()).unwrap_or(0),
            closable: get_bool(m, "closable"),
            movable: get_bool(m, "movable"),
            minimizable: get_bool(m, "minimizable"),
            maximizable: get_bool(m, "maximizable"),
            fullscreenable: get_bool(m, "fullscreenable"),
        })
    }

    /// The whole `aa{sv}` GetTasks reply value (not the surrounding one-tuple).
    pub fn list_from_variant(v: &glib::Variant) -> Option<Vec<Task>> {
        let rows = v.get::<Vec<HashMap<String, glib::Variant>>>()?;
        Some(rows.iter().filter_map(Task::from_dict).collect())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupMode {
    None,
    Applications,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortMode {
    Disabled,
    Manual,
    Alpha,
    VirtualDesktop,
    Activity,
    LastActivated,
    WindowPosition,
}

/// libtaskmanager's `RegionFilterMode`: which windows a view keeps relative to [`ViewOptions::region`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionFilter {
    Disabled,
    /// The window lies inside the region.
    Inside,
    /// The window overlaps the region (a dodging panel's "is something under me?").
    Intersect,
    /// The window neither lies inside nor overlaps the region.
    Outside,
}

/// A rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// What one panel wants to see. Mirrors the `options` of OpenView; the defaults are Plasma 6.8's icon task manager.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewOptions {
    /// Output connector of the panel; used when `filter_by_screen` is set, and as the origin of `region`.
    pub screen: String,
    pub filter_by_screen: bool,
    pub filter_by_virtual_desktop: bool,
    pub filter_by_activity: bool,
    /// Hide minimized windows (a dodge view only cares about visible ones).
    pub filter_minimized: bool,
    pub group_mode: GroupMode,
    pub sort_mode: SortMode,
    /// App ids that are never grouped (Plasma's `groupingAppIdBlacklist`, e.g. `steam_app_431960`).
    pub grouping_app_id_blacklist: Vec<String>,
    /// Launcher URLs that are never grouped (`groupingLauncherUrlBlacklist`).
    pub grouping_launcher_url_blacklist: Vec<String>,
    pub filter_by_region: RegionFilter,
    /// In the coordinates of `screen` (its top-left corner is 0,0); global logical coordinates when `screen` is
    /// empty. None = no region (region filtering off).
    pub region: Option<Rect>,
    /// Pinned launcher URLs of this view, in order. Owned by OUR panel config, not by plasmashell.
    pub launchers: Vec<String>,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            screen: String::new(),
            filter_by_screen: false,
            filter_by_virtual_desktop: true,
            filter_by_activity: true,
            filter_minimized: false,
            group_mode: GroupMode::Applications,
            sort_mode: SortMode::Manual,
            grouping_app_id_blacklist: Vec::new(),
            grouping_launcher_url_blacklist: Vec::new(),
            filter_by_region: RegionFilter::Disabled,
            region: None,
            launchers: Vec::new(),
        }
    }
}

impl ViewOptions {
    /// Every option as an (OpenView key, value) pair, in a fixed order.
    fn entries(&self) -> Vec<(&'static str, glib::Variant)> {
        let group_mode = match self.group_mode {
            GroupMode::None => "none",
            GroupMode::Applications => "applications",
        };
        let sort_mode = match self.sort_mode {
            SortMode::Disabled => "disabled",
            SortMode::Manual => "manual",
            SortMode::Alpha => "alpha",
            SortMode::VirtualDesktop => "virtual-desktop",
            SortMode::Activity => "activity",
            SortMode::LastActivated => "last-activated",
            SortMode::WindowPosition => "window-position",
        };
        let region_mode = match self.filter_by_region {
            RegionFilter::Disabled => "disabled",
            RegionFilter::Inside => "inside",
            RegionFilter::Intersect => "intersect",
            RegionFilter::Outside => "outside",
        };
        // "ai": an empty array means "no region"
        let region: Vec<i32> = self.region.map(|r| vec![r.x, r.y, r.width, r.height]).unwrap_or_default();
        vec![
            ("screen", self.screen.to_variant()),
            ("filterByScreen", self.filter_by_screen.to_variant()),
            ("filterByVirtualDesktop", self.filter_by_virtual_desktop.to_variant()),
            ("filterByActivity", self.filter_by_activity.to_variant()),
            ("filterMinimized", self.filter_minimized.to_variant()),
            ("groupMode", group_mode.to_variant()),
            ("sortMode", sort_mode.to_variant()),
            ("groupingAppIdBlacklist", self.grouping_app_id_blacklist.to_variant()),
            ("groupingLauncherUrlBlacklist", self.grouping_launcher_url_blacklist.to_variant()),
            ("filterByRegion", region_mode.to_variant()),
            ("region", region.to_variant()),
            ("launchers", self.launchers.to_variant()),
        ]
    }

    /// The `a{sv}` argument of OpenView (every key).
    pub fn to_variant(&self) -> glib::Variant {
        let m: HashMap<String, glib::Variant> = self.entries().into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        m.to_variant()
    }

    /// The `a{sv}` argument of UpdateView: only the keys whose value differs from `old`. None when nothing changed.
    pub fn changes_since(&self, old: &ViewOptions) -> Option<glib::Variant> {
        let before = old.entries();
        let m: HashMap<String, glib::Variant> =
            self.entries().into_iter().zip(before).filter(|((_, new), (_, was))| new != was).map(|((k, v), _)| (k.to_string(), v)).collect();
        (!m.is_empty()).then(|| m.to_variant())
    }
}

/// What a panel can ask for on one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskAction {
    Activate,
    NewInstance,
    Close,
    ToggleMinimized,
    ToggleMaximized,
    ToggleKeepAbove,
    /// Start KWin's interactive move (the window follows the pointer until a click); not a move to coordinates.
    Move,
    /// A desktop id from `Task::desktops`; empty = all desktops.
    MoveToDesktop(String),
    Pin(bool),
}

/// A source of task lists. All calls come from the GLib main thread (the objects are not `Send`).
pub trait TaskSource {
    fn backend(&self) -> Backend;
    /// Opens (or re-opens) a view and calls `on_change` after every change of its task list, coalesced: many model
    /// changes in a short time give one call. Read the new list with [`TaskSource::tasks`].
    fn subscribe(&self, view: &str, options: &ViewOptions, on_change: Rc<dyn Fn()>);
    /// Changes the options of an open view in place (no new model; cheap enough for a region that follows a
    /// sliding panel). Only what differs from the current options is sent. Unknown view: ignored.
    fn update_view(&self, view: &str, options: &ViewOptions);
    /// The pinned launcher list changed on the source's side (a pin request); the panel stores it.
    fn on_launchers_changed(&self, view: &str, callback: Rc<dyn Fn(&[String])>);
    fn close_view(&self, view: &str);
    /// The last list received for the view (empty before the first one).
    fn tasks(&self, view: &str) -> Vec<Task>;
    fn action(&self, view: &str, task_id: &str, action: TaskAction);
    /// Mouse wheel on the task list: activate the next (`+1`) or previous (`-1`) window.
    fn activate_relative(&self, view: &str, step: i32);
}

// ---------------------------------------------------------------------------------------------------------------
// Backend selection
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Kde,
    Wlroots,
    ExtList,
    None,
}

/// What is known about the helper on the session bus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BusState {
    pub tasks_service_owned: bool,
    pub tasks_service_activatable: bool,
}

/// Pure choice of backend. `globals` are the interface names the Wayland registry advertises.
///   KDE:     org_kde_plasma_window_management AND the helper is on the bus (or can be started by D-Bus activation);
///            KWin without the helper falls through (a wlroots protocol is never on KWin, so this ends at None).
///   wlroots: zwlr_foreign_toplevel_manager_v1
///   ext:     ext_foreign_toplevel_list_v1 (read-only)
pub fn select_backend(globals: &[String], bus: &BusState) -> Backend {
    let has = |name: &str| globals.iter().any(|g| g == name);
    if has("org_kde_plasma_window_management") && (bus.tasks_service_owned || bus.tasks_service_activatable) {
        Backend::Kde
    } else if has("zwlr_foreign_toplevel_manager_v1") {
        Backend::Wlroots
    } else if has("ext_foreign_toplevel_list_v1") {
        Backend::ExtList
    } else {
        Backend::None
    }
}

fn log_once(message: &str) {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| eprintln!("tasks: {message}"));
}

/// Looks at the compositor and the bus and opens the matching source; None (with one log line) when there is none.
pub fn open_default() -> Option<Box<dyn TaskSource>> {
    let globals = match registry::list_globals() {
        Ok(globals) => globals.into_iter().map(|g| g.interface).collect::<Vec<_>>(),
        Err(e) => {
            log_once(&format!("cannot read the Wayland registry ({e}); no task manager"));
            return None;
        }
    };
    let backend = select_backend(&globals, &kde::bus_state());
    match backend {
        Backend::Kde => match kde::KdeSource::new() {
            Some(source) => Some(Box::new(source)),
            None => {
                log_once("no session bus; no task manager");
                None
            }
        },
        // TODO(wlroots backend, planned): not implemented yet. Design:
        //   * Protocol: zwlr_foreign_toplevel_manager_v1 (wayland-protocols-wlr, the crate the launcher already uses,
        //     plus wayland-client; adding them to common/Cargo.toml needs the owner's OK). Events per toplevel handle:
        //     title, app_id, output_enter/leave, state (maximized/minimized/activated/fullscreen), done (= apply the
        //     pending changes and report one change). Requests: activate(seat), close, set/unset_minimized,
        //     set/unset_maximized, set/unset_fullscreen.
        //   * Connection: a separate wayland-client connection in a background thread (own event queue), delivering
        //     snapshots to the GLib main thread through a glib channel; GDK's connection is not shared because
        //     `common` has no gdk4-wayland dependency. activate() needs a wl_seat, bound on that same connection.
        //   * Model: handles -> Task; app_id -> .desktop with `appmatch::match_app_id`; grouping with
        //     `group::group_by_app`; pinned launchers come from ViewOptions::launchers; no virtual desktops/activities.
        Backend::Wlroots => {
            log_once("zwlr_foreign_toplevel_manager_v1 is advertised, but the wlroots task backend is not implemented yet");
            None
        }
        // TODO(wlroots backend, planned): ext_foreign_toplevel_list_v1 is a read-only list (identifier, title, app_id):
        // same thread/connection design as above, rows only, every action a no-op.
        Backend::ExtList => {
            log_once("ext_foreign_toplevel_list_v1 is advertised, but the read-only task backend is not implemented yet");
            None
        }
        Backend::None => {
            log_once("no supported window-management protocol (or the KDE helper is not available); no task manager");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn globals(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn bus(owned: bool, activatable: bool) -> BusState {
        BusState { tasks_service_owned: owned, tasks_service_activatable: activatable }
    }

    #[test]
    fn kde_needs_the_protocol_and_the_helper() {
        let kde = globals(&["wl_compositor", "org_kde_plasma_window_management"]);
        assert_eq!(select_backend(&kde, &bus(true, false)), Backend::Kde);
        assert_eq!(select_backend(&kde, &bus(false, true)), Backend::Kde, "D-Bus activatable is enough");
        assert_eq!(select_backend(&kde, &bus(false, false)), Backend::None, "KWin without the helper");
        assert_eq!(select_backend(&globals(&["wl_compositor"]), &bus(true, true)), Backend::None, "helper but no KWin protocol");
    }

    #[test]
    fn wlroots_then_ext_then_none() {
        let wlr = globals(&["zwlr_foreign_toplevel_manager_v1", "ext_foreign_toplevel_list_v1"]);
        assert_eq!(select_backend(&wlr, &bus(false, false)), Backend::Wlroots, "wlroots wins over the read-only list");
        assert_eq!(select_backend(&globals(&["ext_foreign_toplevel_list_v1"]), &bus(true, true)), Backend::ExtList);
        assert_eq!(select_backend(&[], &bus(false, false)), Backend::None);
    }

    #[test]
    fn kde_wins_when_both_are_there() {
        let both = globals(&["org_kde_plasma_window_management", "zwlr_foreign_toplevel_manager_v1"]);
        assert_eq!(select_backend(&both, &bus(true, false)), Backend::Kde);
        assert_eq!(select_backend(&both, &bus(false, false)), Backend::Wlroots);
    }

    fn row(pairs: Vec<(&str, glib::Variant)>) -> glib::Variant {
        let m: HashMap<String, glib::Variant> = pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        m.to_variant()
    }

    #[test]
    fn a_reply_parses_into_tasks() {
        let reply = vec![
            HashMap::<String, glib::Variant>::from([
                ("id".to_string(), "l:applications:org.kde.dolphin.desktop".to_variant()),
                ("parent".to_string(), (-1i32).to_variant()),
                ("app_id".to_string(), "org.kde.dolphin".to_variant()),
                ("is_launcher".to_string(), true.to_variant()),
                ("desktops".to_string(), Vec::<String>::new().to_variant()),
            ]),
            HashMap::<String, glib::Variant>::from([
                ("id".to_string(), "w:{abc}".to_variant()),
                ("parent".to_string(), 0i32.to_variant()),
                ("title".to_string(), "Docs \u{2014} Dolphin".to_variant()),
                ("child_count".to_string(), 3i32.to_variant()),
                ("desktops".to_string(), vec!["d1".to_string()].to_variant()),
                ("pid".to_string(), 42i32.to_variant()),
                ("closable".to_string(), true.to_variant()),
            ]),
        ]
        .to_variant();
        assert_eq!(reply.type_().as_str(), "aa{sv}");
        let tasks = Task::list_from_variant(&reply).expect("parses");
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].id, "l:applications:org.kde.dolphin.desktop");
        assert_eq!(tasks[0].parent, None, "-1 means top level");
        assert!(tasks[0].is_launcher && !tasks[0].is_window);
        assert_eq!(tasks[1].parent, Some(0));
        assert_eq!(tasks[1].title, "Docs \u{2014} Dolphin");
        assert_eq!((tasks[1].child_count, tasks[1].pid, tasks[1].desktops.clone()), (3, 42, vec!["d1".to_string()]));
        assert!(tasks[1].closable && !tasks[1].movable, "absent keys are false");
    }

    #[test]
    fn rows_without_an_id_and_mistyped_keys_are_tolerated() {
        let no_id = row(vec![("title", "x".to_variant())]);
        let reply = glib::Variant::array_from_iter_with_type(
            glib::VariantTy::new("a{sv}").unwrap(),
            [no_id, row(vec![("id", "w:1".to_variant()), ("pid", "not a number".to_variant()), ("is_active", 7u32.to_variant())])],
        );
        let tasks = Task::list_from_variant(&reply).expect("parses");
        assert_eq!(tasks.len(), 1, "the row without id is dropped");
        assert_eq!(tasks[0].pid, 0);
        assert!(!tasks[0].is_active);
        assert!(Task::list_from_variant(&"nope".to_variant()).is_none(), "wrong top-level type");
    }

    #[test]
    fn view_options_make_the_openview_argument() {
        let o = ViewOptions { screen: "eDP-1".into(), launchers: vec!["applications:a.desktop".into()], ..ViewOptions::default() };
        let v = o.to_variant();
        assert_eq!(v.type_().as_str(), "a{sv}");
        let m = v.get::<HashMap<String, glib::Variant>>().unwrap();
        assert_eq!(m["screen"].get::<String>().unwrap(), "eDP-1");
        assert!(m["filterByVirtualDesktop"].get::<bool>().unwrap());
        assert!(!m["filterByScreen"].get::<bool>().unwrap());
        assert_eq!(m["groupMode"].get::<String>().unwrap(), "applications");
        assert_eq!(m["sortMode"].get::<String>().unwrap(), "manual");
        assert_eq!(m["launchers"].get::<Vec<String>>().unwrap(), vec!["applications:a.desktop".to_string()]);
        // the A2 keys, at their Plasma defaults
        assert!(!m["filterMinimized"].get::<bool>().unwrap());
        assert_eq!(m["filterByRegion"].get::<String>().unwrap(), "disabled");
        assert_eq!(m["region"].type_().as_str(), "ai");
        assert!(m["region"].get::<Vec<i32>>().unwrap().is_empty(), "no region = empty array");
        assert!(m["groupingAppIdBlacklist"].get::<Vec<String>>().unwrap().is_empty());
        assert!(m["groupingLauncherUrlBlacklist"].get::<Vec<String>>().unwrap().is_empty());
        assert_eq!(m.len(), 12, "every option is sent on OpenView");
    }

    #[test]
    fn dock_options_carry_blacklists_and_a_region() {
        let o = ViewOptions {
            filter_minimized: true,
            filter_by_region: RegionFilter::Intersect,
            region: Some(Rect { x: 1884, y: 127, width: 36, height: 339 }),
            grouping_app_id_blacklist: vec!["steam_app_431960".into()],
            sort_mode: SortMode::WindowPosition,
            group_mode: GroupMode::None,
            ..ViewOptions::default()
        };
        let m = o.to_variant().get::<HashMap<String, glib::Variant>>().unwrap();
        assert!(m["filterMinimized"].get::<bool>().unwrap());
        assert_eq!(m["filterByRegion"].get::<String>().unwrap(), "intersect");
        assert_eq!(m["region"].get::<Vec<i32>>().unwrap(), vec![1884, 127, 36, 339]);
        assert_eq!(m["groupingAppIdBlacklist"].get::<Vec<String>>().unwrap(), vec!["steam_app_431960".to_string()]);
        assert_eq!(m["sortMode"].get::<String>().unwrap(), "window-position");
        assert_eq!(m["groupMode"].get::<String>().unwrap(), "none");
        for (mode, text) in [(RegionFilter::Inside, "inside"), (RegionFilter::Outside, "outside")] {
            let m = ViewOptions { filter_by_region: mode, ..ViewOptions::default() }.to_variant().get::<HashMap<String, glib::Variant>>().unwrap();
            assert_eq!(m["filterByRegion"].get::<String>().unwrap(), text);
        }
    }

    #[test]
    fn update_view_sends_only_what_changed() {
        let old = ViewOptions { screen: "eDP-1".into(), filter_by_region: RegionFilter::Intersect, ..ViewOptions::default() };
        assert!(old.changes_since(&old).is_none(), "nothing changed: no call");
        let moved = ViewOptions { region: Some(Rect { x: 0, y: 100, width: 36, height: 300 }), ..old.clone() };
        let v = moved.changes_since(&old).expect("the region changed");
        assert_eq!(v.type_().as_str(), "a{sv}");
        let m = v.get::<HashMap<String, glib::Variant>>().unwrap();
        assert_eq!(m.keys().collect::<Vec<_>>(), vec!["region"]);
        let pinned = ViewOptions { launchers: vec!["applications:mpv.desktop".into()], filter_minimized: true, ..moved.clone() };
        let m = pinned.changes_since(&moved).unwrap().get::<HashMap<String, glib::Variant>>().unwrap();
        let mut keys: Vec<_> = m.keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["filterMinimized", "launchers"]);
    }

    #[test]
    fn the_a2_row_keys_parse() {
        let reply = vec![HashMap::<String, glib::Variant>::from([
            ("id".to_string(), "w:{1}".to_variant()),
            ("generic_name".to_string(), "Web Browser".to_variant()),
            ("is_maximized".to_string(), true.to_variant()),
            ("is_fullscreen".to_string(), true.to_variant()),
            ("is_keep_above".to_string(), true.to_variant()),
        ])]
        .to_variant();
        let t = &Task::list_from_variant(&reply).unwrap()[0];
        assert_eq!(t.generic_name, "Web Browser");
        assert!(t.is_maximized && t.is_fullscreen && t.is_keep_above);
        // an older helper without the keys: all false / empty
        let old = vec![HashMap::<String, glib::Variant>::from([("id".to_string(), "w:{2}".to_variant())])].to_variant();
        let t = &Task::list_from_variant(&old).unwrap()[0];
        assert!(t.generic_name.is_empty() && !t.is_maximized && !t.is_fullscreen && !t.is_keep_above);
    }
}
