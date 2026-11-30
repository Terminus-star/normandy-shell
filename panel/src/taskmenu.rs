//! The right-click menu of a task (plan A8): Plasma 6.8's task menu, narrowed to what the task service can do. Entries, top to
//! bottom: the application's jump-list actions (`[Desktop Action]` of its .desktop file), "New Window", "Move to Desktop" (a
//! submenu: all desktops, then each), "Pin" / "Unpin", "More" (Move, Keep Above, Maximize, Minimize), "Close". Not built: the
//! activity and recent-document entries, "Resize" (the task service has no resize request), "Move to Activity".
//!
//! Pure: the entries from a cell, its row and the facts around it (`items`), the id a chosen entry sends back (`parse`), the
//! jump list from a .desktop file's text (`parse_jump_actions`). The menu is shown by `menu_client` (normandy-menu) and the
//! choice performed by `tasks_widget.rs`.

use normandy_common::kde_settings::parse_kconfig;
use normandy_common::menu_client::MenuItem;
use normandy_common::tasks::cells::{launcher_key, Cell, CellKind};
use normandy_common::tasks::Task;

/// A `[Desktop Action x]` entry of an application: what the menu lists and what runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpAction {
    pub id: String,
    pub name: String,
    pub exec: String,
}

/// What a chosen entry asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// The jump action with this id.
    Jump(String),
    NewWindow,
    /// A virtual desktop id; "" = all desktops.
    MoveToDesktop(String),
    Pin(bool),
    Move,
    KeepAbove,
    Maximize,
    Minimize,
    Close,
}

/// The entry id of an action (what `normandy-menu` sends back).
pub fn id_of(action: &MenuAction) -> String {
    match action {
        MenuAction::Jump(a) => format!("jump:{a}"),
        MenuAction::NewWindow => "new".into(),
        MenuAction::MoveToDesktop(d) => format!("desktop:{d}"),
        MenuAction::Pin(true) => "pin".into(),
        MenuAction::Pin(false) => "unpin".into(),
        MenuAction::Move => "move".into(),
        MenuAction::KeepAbove => "keep-above".into(),
        MenuAction::Maximize => "maximize".into(),
        MenuAction::Minimize => "minimize".into(),
        MenuAction::Close => "close".into(),
    }
}

/// The action an entry id stands for (None for an id this menu never made).
pub fn parse(id: &str) -> Option<MenuAction> {
    if let Some(a) = id.strip_prefix("jump:") {
        return Some(MenuAction::Jump(a.to_string()));
    }
    if let Some(d) = id.strip_prefix("desktop:") {
        return Some(MenuAction::MoveToDesktop(d.to_string()));
    }
    Some(match id {
        "new" => MenuAction::NewWindow,
        "pin" => MenuAction::Pin(true),
        "unpin" => MenuAction::Pin(false),
        "move" => MenuAction::Move,
        "keep-above" => MenuAction::KeepAbove,
        "maximize" => MenuAction::Maximize,
        "minimize" => MenuAction::Minimize,
        "close" => MenuAction::Close,
        _ => return None,
    })
}

/// The desktop file id a launcher URL names (`applications:org.kde.konsole.desktop` -> `org.kde.konsole`); None for URLs that
/// are not a desktop file (`preferred://browser` is only a pin until an app runs).
pub fn desktop_id(launcher_url: &str) -> Option<String> {
    let key = launcher_key(launcher_url);
    (!key.is_empty() && !key.contains("://")).then_some(key)
}

/// The jump list of a .desktop file: the actions named by `Actions=` in `[Desktop Entry]`, in that order, each with the `Name`
/// and `Exec` of its `[Desktop Action <id>]` group; an action missing either is left out.
pub fn parse_jump_actions(text: &str) -> Vec<JumpAction> {
    let groups = parse_kconfig(text);
    let Some(listed) = groups.get("Desktop Entry").and_then(|g| g.get("Actions")) else { return Vec::new() };
    listed
        .split(';')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .filter_map(|id| {
            let g = groups.get(&format!("Desktop Action {id}"))?;
            let (name, exec) = (g.get("Name")?, g.get("Exec")?);
            (!name.is_empty() && !exec.is_empty()).then(|| JumpAction { id: id.to_string(), name: name.clone(), exec: exec.clone() })
        })
        .collect()
}

/// Reads the jump list of an installed application from `$XDG_DATA_HOME` / `$XDG_DATA_DIRS` `applications/<id>.desktop`
/// (a subdirectory's file has `-` for `/` in its id). Empty when the file is not found.
pub fn jump_actions_of(desktop_id: &str) -> Vec<JumpAction> {
    let home = std::env::var("XDG_DATA_HOME").ok().filter(|s| !s.is_empty()).or_else(|| std::env::var("HOME").ok().map(|h| format!("{h}/.local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for base in home.into_iter().chain(dirs.split(':').map(str::to_string)) {
        for rel in [format!("{desktop_id}.desktop"), format!("{}.desktop", desktop_id.replace('-', "/"))] {
            if let Ok(text) = std::fs::read_to_string(std::path::Path::new(&base).join("applications").join(rel)) {
                return parse_jump_actions(&text);
            }
        }
    }
    Vec::new()
}

/// The menu of `cell` (`task` is its row, for the window's state; `desktops` the virtual desktop ids in KWin's order).
pub fn items(cell: &Cell, task: Option<&Task>, jumps: &[JumpAction], desktops: &[String]) -> Vec<MenuItem> {
    let running = !cell.windows.is_empty();
    let group = cell.kind == CellKind::Group;
    // a group's row says nothing about its windows' abilities: everything stays enabled there
    let can = |f: fn(&Task) -> bool| group || task.is_none_or(f);
    let mut out = Vec::new();
    for j in jumps {
        out.push(MenuItem::action(id_of(&MenuAction::Jump(j.id.clone())), j.name.clone()));
    }
    if !jumps.is_empty() {
        out.push(MenuItem::separator());
    }
    if cell.kind != CellKind::Startup {
        out.push(MenuItem::action(id_of(&MenuAction::NewWindow), "Open New Window").icon("window-new"));
    }
    if running && desktops.len() > 1 {
        let on_all = task.is_some_and(|t| t.is_on_all_desktops);
        let mut sub = vec![MenuItem::action(id_of(&MenuAction::MoveToDesktop(String::new())), "All Desktops").checked(on_all), MenuItem::separator()];
        for (n, id) in desktops.iter().enumerate() {
            let here = !on_all && task.is_some_and(|t| t.desktops.contains(id));
            sub.push(MenuItem::action(id_of(&MenuAction::MoveToDesktop(id.clone())), format!("Desktop {}", n + 1)).checked(here));
        }
        out.push(MenuItem::submenu("Move to Desktop", sub).icon("virtual-desktops"));
    }
    if !cell.launcher_url.is_empty() {
        out.push(if cell.pinned {
            MenuItem::action(id_of(&MenuAction::Pin(false)), "Unpin from Task Manager").icon("window-unpin")
        } else {
            MenuItem::action(id_of(&MenuAction::Pin(true)), "Pin to Task Manager").icon("window-pin")
        });
    }
    if running {
        let flag = |f: fn(&Task) -> bool| task.is_some_and(f);
        let more = vec![
            MenuItem::action(id_of(&MenuAction::Move), "Move").icon("transform-move").enabled(can(|t| t.movable)),
            MenuItem::action(id_of(&MenuAction::KeepAbove), "Keep Above Others").icon("window-keep-above").checked(flag(|t| t.is_keep_above)),
            MenuItem::action(id_of(&MenuAction::Maximize), "Maximize").icon("window-maximize").checked(flag(|t| t.is_maximized)).enabled(can(|t| t.maximizable)),
            MenuItem::action(id_of(&MenuAction::Minimize), "Minimize").icon("window-minimize").checked(cell.all_minimized).enabled(can(|t| t.minimizable)),
        ];
        out.push(MenuItem::submenu("More", more).icon("overflow-menu"));
        out.push(MenuItem::separator());
        out.push(MenuItem::action(id_of(&MenuAction::Close), if group { "Close All" } else { "Close" }).icon("window-close").enabled(can(|t| t.closable)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use normandy_common::menu_client::MenuKind;

    fn cell(kind: CellKind, pinned: bool, running: bool) -> Cell {
        Cell {
            key: "k".into(),
            kind,
            task_id: "w:1".into(),
            launcher_url: "applications:mpv.desktop".into(),
            app_id: "mpv".into(),
            app_name: "mpv".into(),
            generic_name: String::new(),
            title: String::new(),
            icon_name: String::new(),
            icon_path: String::new(),
            pinned,
            windows: if running { vec![Default::default()] } else { vec![] },
            is_active: false,
            demands_attention: false,
            all_minimized: false,
            offset: 0,
            length: 36,
            clipped: false,
        }
    }

    fn ids(items: &[MenuItem]) -> Vec<String> {
        items.iter().map(|i| if i.kind == MenuKind::Separator { "-".to_string() } else { i.id.clone() }).collect()
    }

    #[test]
    fn every_entry_id_round_trips() {
        for a in [
            MenuAction::Jump("new-private".into()),
            MenuAction::NewWindow,
            MenuAction::MoveToDesktop(String::new()),
            MenuAction::MoveToDesktop("abc-123".into()),
            MenuAction::Pin(true),
            MenuAction::Pin(false),
            MenuAction::Move,
            MenuAction::KeepAbove,
            MenuAction::Maximize,
            MenuAction::Minimize,
            MenuAction::Close,
        ] {
            assert_eq!(parse(&id_of(&a)), Some(a));
        }
        assert_eq!(parse("nonsense"), None);
    }

    #[test]
    fn a_running_window_gets_the_whole_menu_in_plasmas_order() {
        let task = Task { closable: true, movable: true, maximizable: true, minimizable: true, ..Task::default() };
        let jumps = [JumpAction { id: "p".into(), name: "Private".into(), exec: "x".into() }];
        let m = items(&cell(CellKind::Window, false, true), Some(&task), &jumps, &["d1".into(), "d2".into()]);
        // the two submenus ("Move to Desktop", "More") have no id of their own
        assert_eq!(ids(&m), ["jump:p", "-", "new", "", "pin", "", "-", "close"]);
        assert_eq!(m[3].children.len(), 4, "all desktops, a separator, two desktops");
        assert_eq!(m[5].children.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["move", "keep-above", "maximize", "minimize"]);
    }

    #[test]
    fn a_pinned_launcher_with_nothing_running_can_only_start_and_unpin() {
        let m = items(&cell(CellKind::Launcher, true, false), None, &[], &["d1".into(), "d2".into()]);
        assert_eq!(ids(&m), ["new", "unpin"]);
        assert_eq!(m[1].label, "Unpin from Task Manager");
    }

    #[test]
    fn the_window_state_is_shown_as_checks_and_what_it_cannot_do_is_greyed() {
        let task = Task { is_maximized: true, is_keep_above: true, is_on_all_desktops: false, desktops: vec!["d2".into()], closable: false, ..Task::default() };
        let m = items(&cell(CellKind::Window, true, true), Some(&task), &[], &["d1".into(), "d2".into()]);
        let desk = &m.iter().find(|i| i.kind == MenuKind::Submenu && i.label == "Move to Desktop").unwrap().children;
        assert_eq!(desk.iter().map(|c| c.checked).collect::<Vec<_>>(), [Some(false), None, Some(false), Some(true)]);
        let more = &m.iter().find(|i| i.label == "More").unwrap().children;
        assert_eq!(more[1].checked, Some(true), "keep above");
        assert_eq!(more[2].checked, Some(true), "maximized");
        assert!(!more[0].enabled && !more[3].enabled, "this row cannot move or minimise");
        assert!(!m.last().unwrap().enabled, "not closable");
    }

    #[test]
    fn a_group_closes_all_and_a_single_desktop_has_no_move_entry() {
        let m = items(&cell(CellKind::Group, false, true), None, &[], &["d1".into()]);
        assert!(m.iter().all(|i| i.label != "Move to Desktop"));
        let close = m.last().unwrap();
        assert_eq!((close.label.as_str(), close.enabled), ("Close All", true));
    }

    #[test]
    fn an_application_without_a_desktop_file_url_cannot_be_pinned() {
        let mut c = cell(CellKind::Window, false, true);
        c.launcher_url.clear();
        assert!(!items(&c, None, &[], &[]).iter().any(|i| i.id == "pin"));
    }

    #[test]
    fn the_jump_list_comes_from_the_desktop_files_actions_in_order() {
        let text = "[Desktop Entry]\nName=Browser\nActions=new-window;new-private;missing;\n\n[Desktop Action new-private]\nName=New Private Window\nExec=brave --incognito\n\n[Desktop Action new-window]\nName=New Window\nName[de]=Neues Fenster\nExec=brave\n";
        let j = parse_jump_actions(text);
        assert_eq!(j.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["new-window", "new-private"]);
        assert_eq!(j[0].name, "New Window", "the plain Name, not a translation");
        assert_eq!(j[1].exec, "brave --incognito");
        assert!(parse_jump_actions("[Desktop Entry]\nName=x\n").is_empty());
    }

    #[test]
    fn only_desktop_file_urls_name_a_file() {
        assert_eq!(desktop_id("applications:org.kde.konsole.desktop").as_deref(), Some("org.kde.konsole"));
        assert_eq!(desktop_id("file:///usr/share/applications/mpv.desktop").as_deref(), Some("mpv"));
        assert_eq!(desktop_id("preferred://browser"), None);
    }
}
