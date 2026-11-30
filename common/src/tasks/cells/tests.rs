//! Tests for the task manager model, with fixtures copied from the owner's Plasma panels
//! (`plasma-org.kde.plasma.desktop-appletsrc`, read 2026-11-22; docs/plan-panels-tray.md "Plasma panels"):
//!
//! | panel | launchers | showOnlyCurrentScreen | showOnlyCurrentDesktop | groupingAppIdBlacklist | groupedTaskVisualization | wheelEnabled | wheelSkipMinimized | minimizeActiveTaskOnClick |
//! |---|---|---|---|---|---|---|---|---|
//! | 359 | none | true | (true) | (none) | (0 cycle) | (None) | (true) | false |
//! | 421 | 7 (below) | true | false | steam_app_431960 | 1 | AdjustVolume | false | false |
//! | 515 | 7 (below) | true | false | steam_app_431960 | 1 | AdjustVolume | false | false |
//! | 473 | 4 (below) | true | (true) | (none) | (0 cycle) | (None) | (true) | false |
//!
//! (values in brackets are main.xml defaults: the key is absent; the `wheelEnabled` default None was read from
//! plasma-desktop master's main.xml, not from the installed 6.8 build). `groupingLauncherUrlBlacklist=\\0` on the docks
//! is KConfig's way of writing a list holding one empty string, i.e. no URL: empty here. Group clicks follow D8 (the
//! textual window list) on all four. Screen names (`eDP-1`, `DP-2`) are only labels for two outputs: which output a
//! panel sits on is A3's business (when docked, 515 and 473 are on the laptop).

use super::*;
use crate::tasks::{SortMode, Task, ViewOptions};

// ---- fixtures: the four panels ----

const L421: [&str; 7] = [
    "preferred://filemanager",
    "preferred://browser",
    "applications:org.kde.konsole.desktop",
    "applications:zapfast.desktop",
    "applications:dev.vencord.Vesktop.desktop",
    "applications:ytm-rs.desktop",
    "applications:mpv.desktop",
];
const L515: [&str; 7] = [
    "applications:systemsettings.desktop",
    "preferred://filemanager",
    "preferred://browser",
    "applications:org.kde.konsole.desktop",
    "applications:brave-hnpfjngllnobngcgfapefoaidbinmjnm-Default.desktop",
    "applications:com.github.IsmaelMartinez.teams_for_linux.desktop",
    "applications:dev.vencord.Vesktop.desktop",
];
const L473: [&str; 4] = [
    "applications:brave-hnpfjngllnobngcgfapefoaidbinmjnm-Default.desktop",
    "applications:dev.vencord.Vesktop.desktop",
    "applications:brave-agimnkijcaahngcdmfeangaknmldooml-Default.desktop",
    "applications:com.github.IsmaelMartinez.teams_for_linux.desktop",
];
const STEAM_GAME: &str = "steam_app_431960";

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn view_359(screen: &str) -> ViewOptions {
    ViewOptions { screen: screen.into(), filter_by_screen: true, ..ViewOptions::default() }
}

fn view_dock(screen: &str, launchers: &[&str]) -> ViewOptions {
    ViewOptions {
        screen: screen.into(),
        filter_by_screen: true,
        filter_by_virtual_desktop: false,
        grouping_app_id_blacklist: vec![STEAM_GAME.into()],
        launchers: strings(launchers),
        ..ViewOptions::default()
    }
}

fn view_473(screen: &str) -> ViewOptions {
    ViewOptions { screen: screen.into(), filter_by_screen: true, launchers: strings(&L473), ..ViewOptions::default() }
}

fn behaviour_359() -> Behaviour {
    // groupedTaskVisualization is absent (0 = cycle in Plasma); D8 (owner, 2026-11-22): the main bar and the top bar
    // cycle through a group's windows as Plasma does there; only the docks show the textual window list.
    Behaviour { minimize_active_on_click: false, group_click: GroupClick::Cycle, ..Behaviour::default() }
}

fn behaviour_dock() -> Behaviour {
    // groupedTaskVisualization=1 (tooltip previews) becomes the textual list (D8); wheel = volume (D10)
    Behaviour { minimize_active_on_click: false, group_click: GroupClick::WindowList, wheel: Wheel::AdjustVolume, wheel_skip_minimized: false, ..Behaviour::default() }
}

fn behaviour_473() -> Behaviour {
    behaviour_359()
}

/// `preferred://` as the owner's system resolves it (the live probe: filemanager = Dolphin, browser = Brave).
fn resolve(url: &str) -> String {
    match url {
        "preferred://filemanager" => "org.kde.dolphin".into(),
        "preferred://browser" => "brave-browser".into(),
        other => launcher_key(other),
    }
}

const SIZE: StripSize = StripSize { length: 1000, thickness: 36, spacing: 2, min_cell: 16 };

// ---- fixtures: the windows (laptop eDP-1 + external DP-2) ----

fn win(id: &str, app: &str, screen: &str) -> Task {
    Task {
        id: format!("w:{id}"),
        app_id: app.into(),
        app_name: app.into(),
        title: format!("{id} title"),
        launcher_url: if app.starts_with("steam_app_") { String::new() } else { format!("applications:{app}.desktop") },
        is_window: true,
        screen: screen.into(),
        pid: 100 + id.len() as i32 * 7 + id.bytes().map(i32::from).sum::<i32>(),
        ..Task::default()
    }
}

/// The world as a flat backend reports it, in window-creation order.
fn world() -> Vec<Task> {
    let mut konsole = win("konsole", "org.kde.konsole", "eDP-1");
    konsole.is_active = true;
    let mut mpv = win("mpv", "mpv", "DP-2");
    mpv.is_minimized = true;
    let mut zap = win("zap", "zapfast", "eDP-1");
    zap.demands_attention = true;
    vec![
        win("dolphin", "org.kde.dolphin", "DP-2"),
        win("brave1", "brave-browser", "eDP-1"),
        konsole,
        win("game1", STEAM_GAME, "eDP-1"),
        win("brave2", "brave-browser", "eDP-1"),
        win("game2", STEAM_GAME, "eDP-1"),
        mpv,
        zap,
    ]
}

/// What a cell is, for comparisons: (key, kind, pinned, window ids).
fn shape(cells: &[Cell]) -> Vec<(String, CellKind, bool, Vec<String>)> {
    cells.iter().map(|c| (c.key.clone(), c.kind, c.pinned, c.windows.iter().map(|w| w.id.clone()).collect())).collect()
}

fn keys(cells: &[Cell]) -> Vec<String> {
    cells.iter().map(|c| c.key.clone()).collect()
}

// ---- launcher keys ----

#[test]
fn launcher_urls_reduce_to_desktop_ids() {
    assert_eq!(launcher_key("applications:org.kde.konsole.desktop"), "org.kde.konsole");
    assert_eq!(launcher_key("file:///usr/share/applications/mpv.desktop"), "mpv");
    assert_eq!(launcher_key("/home/u/.local/share/applications/zapfast.desktop"), "zapfast");
    assert_eq!(launcher_key("preferred://browser"), "preferred://browser", "needs a resolver");
    assert_eq!(launcher_key("applications:.desktop"), "applications:.desktop", "no id: unchanged");
    assert_eq!(launcher_key(""), "");
}

// ---- cells: flat rows, per panel ----

#[test]
fn dock_421_on_the_laptop() {
    let cells = cells(&world(), RowShape::Flat, &view_dock("eDP-1", &L421), SIZE, &resolve);
    assert_eq!(
        keys(&cells),
        [
            "pin:org.kde.dolphin",    // the file manager runs on DP-2 only: its launcher stays
            "pin:brave-browser",      // the browser pin is taken by the Brave group
            "pin:org.kde.konsole",
            "pin:zapfast",
            "pin:dev.vencord.Vesktop", // not running: launcher
            "pin:ytm-rs",
            "pin:mpv",                // mpv's window is on DP-2: launcher
            "w:game1",                // unpinned, after the pins, never grouped (blacklist)
            "w:game2",
        ]
    );
    let by_key = |k: &str| cells.iter().find(|c| c.key == k).unwrap();
    assert_eq!(by_key("pin:org.kde.dolphin").kind, CellKind::Launcher);
    assert_eq!(by_key("pin:org.kde.dolphin").task_id, "l:preferred://filemanager", "made-up launcher row");
    let brave = by_key("pin:brave-browser");
    assert_eq!(brave.kind, CellKind::Group);
    assert_eq!(brave.windows.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["w:brave1", "w:brave2"]);
    assert!(brave.pinned && !brave.is_active);
    let konsole = by_key("pin:org.kde.konsole");
    assert!(konsole.kind == CellKind::Window && konsole.is_active && konsole.pinned);
    assert!(by_key("pin:zapfast").demands_attention);
    assert!(cells[7..].iter().all(|c| !c.pinned && c.kind == CellKind::Window));
}

#[test]
fn dock_515_on_the_external_screen() {
    let cells = cells(&world(), RowShape::Flat, &view_dock("DP-2", &L515), SIZE, &resolve);
    assert_eq!(
        shape(&cells),
        [
            ("pin:systemsettings".into(), CellKind::Launcher, true, vec![]),
            ("pin:org.kde.dolphin".into(), CellKind::Window, true, vec!["w:dolphin".into()]),
            ("pin:brave-browser".into(), CellKind::Launcher, true, vec![]), // Brave runs on the laptop only
            ("pin:org.kde.konsole".into(), CellKind::Launcher, true, vec![]),
            ("pin:brave-hnpfjngllnobngcgfapefoaidbinmjnm-Default".into(), CellKind::Launcher, true, vec![]),
            ("pin:com.github.IsmaelMartinez.teams_for_linux".into(), CellKind::Launcher, true, vec![]),
            ("pin:dev.vencord.Vesktop".into(), CellKind::Launcher, true, vec![]),
            ("w:mpv".into(), CellKind::Window, false, vec!["w:mpv".into()]),
        ]
    );
    assert!(cells[7].all_minimized);
}

#[test]
fn main_bar_359_groups_everything_and_has_no_pins() {
    let cells = cells(&world(), RowShape::Flat, &view_359("eDP-1"), SIZE, &resolve);
    assert_eq!(
        shape(&cells),
        [
            ("g:applications:brave-browser.desktop".into(), CellKind::Group, false, vec!["w:brave1".into(), "w:brave2".into()]),
            ("w:konsole".into(), CellKind::Window, false, vec!["w:konsole".into()]),
            ("g:steam_app_431960".into(), CellKind::Group, false, vec!["w:game1".into(), "w:game2".into()]), // no blacklist on 359
            ("w:zap".into(), CellKind::Window, false, vec!["w:zap".into()]),
        ]
    );
}

#[test]
fn top_bar_473_on_the_external_screen() {
    let cells = cells(&world(), RowShape::Flat, &view_473("DP-2"), SIZE, &resolve);
    let k = keys(&cells);
    assert_eq!(k[..4], ["pin:brave-hnpfjngllnobngcgfapefoaidbinmjnm-Default", "pin:dev.vencord.Vesktop", "pin:brave-agimnkijcaahngcdmfeangaknmldooml-Default", "pin:com.github.IsmaelMartinez.teams_for_linux"]);
    assert!(cells[..4].iter().all(|c| c.kind == CellKind::Launcher && c.pinned));
    assert_eq!(k[4..], ["w:dolphin", "w:mpv"], "this screen's windows, unpinned, in their own order");
}

#[test]
fn without_the_screen_filter_every_window_is_there() {
    let mut v = view_dock("eDP-1", &L421);
    v.filter_by_screen = false;
    let cells = cells(&world(), RowShape::Flat, &v, SIZE, &resolve);
    let by_key = |k: &str| cells.iter().find(|c| c.key == k).unwrap();
    assert_eq!(by_key("pin:org.kde.dolphin").kind, CellKind::Window, "dolphin on DP-2 now takes its pin");
    assert_eq!(by_key("pin:mpv").kind, CellKind::Window);
}

#[test]
fn a_window_without_a_known_screen_is_kept() {
    let mut rows = world();
    rows[0].screen.clear(); // dolphin
    let cells = cells(&rows, RowShape::Flat, &view_dock("eDP-1", &L421), SIZE, &resolve);
    assert_eq!(cells[0].kind, CellKind::Window);
}

#[test]
fn grouping_off_puts_every_window_at_the_pin_with_unique_keys() {
    let mut v = view_dock("eDP-1", &L421);
    v.group_mode = GroupMode::None;
    let cells = cells(&world(), RowShape::Flat, &v, SIZE, &resolve);
    let k = keys(&cells);
    assert_eq!(k[1..3], ["pin:brave-browser", "w:brave2"], "both windows at the browser pin; the second keeps its own key");
    assert!(cells[1].pinned && cells[2].pinned);
    let mut unique = k.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), k.len());
}

#[test]
fn a_launcher_row_from_the_backend_is_used_and_hidden_while_the_app_runs() {
    let launcher = |url: &str| Task { id: format!("l:{url}"), launcher_url: url.into(), is_launcher: true, has_launcher: true, ..Task::default() };
    let mut rows = vec![launcher("applications:org.kde.konsole.desktop"), launcher("applications:mpv.desktop"), launcher("applications:gone.desktop")];
    rows.extend(world());
    let v = view_dock("eDP-1", &["applications:org.kde.konsole.desktop", "applications:mpv.desktop"]);
    let cells = cells(&rows, RowShape::Flat, &v, SIZE, &resolve);
    assert_eq!(cells[0].task_id, "w:konsole", "running: the window, not the launcher");
    assert_eq!((cells[1].task_id.as_str(), cells[1].kind), ("l:applications:mpv.desktop", CellKind::Launcher), "the backend's own launcher row");
    assert!(cells.iter().all(|c| c.task_id != "l:applications:gone.desktop"), "a launcher no longer pinned is dropped");
}

// ---- cells: KDE-shaped (merged) rows give the same cells ----

/// What libtaskmanager would send for the 421 dock on eDP-1. From the live probe of 2026-11-22: launcher rows carry
/// the RESOLVED url, windows of a pin have has_launcher. NOT seen live (the probe had no group): that a group parent
/// `g:<app id>` of a pinned app has has_launcher and the app's launcher_url (the C++ id scheme and libtaskmanager's
/// docs suggest it; check with print_tasks when two windows of one pinned app are open).
fn kde_421_laptop() -> Vec<Task> {
    let launcher = |url: &str| Task { id: format!("l:{url}"), launcher_url: url.into(), is_launcher: true, has_launcher: true, ..Task::default() };
    let pinned = |mut t: Task| {
        t.has_launcher = true;
        t
    };
    let w = world();
    let (brave1, konsole, game1, brave2, game2, zap) = (w[1].clone(), w[2].clone(), w[3].clone(), w[4].clone(), w[5].clone(), w[7].clone());
    let group = Task { id: "g:brave-browser".into(), app_id: "brave-browser".into(), launcher_url: "applications:brave-browser.desktop".into(), is_group: true, has_launcher: true, child_count: 2, ..Task::default() };
    vec![
        launcher("applications:org.kde.dolphin.desktop"),
        group,
        Task { parent: Some(1), ..pinned(brave1) },
        Task { parent: Some(1), ..pinned(brave2) },
        pinned(konsole),
        pinned(zap),
        launcher("applications:dev.vencord.Vesktop.desktop"),
        launcher("applications:ytm-rs.desktop"),
        launcher("applications:mpv.desktop"),
        game1,
        game2,
    ]
}

#[test]
fn merged_rows_are_taken_in_the_backends_order() {
    let merged = cells(&kde_421_laptop(), RowShape::Merged, &view_dock("eDP-1", &L421), SIZE, &|_| panic!("Merged rows are never resolved"));
    let flat = cells(&world(), RowShape::Flat, &view_dock("eDP-1", &L421), SIZE, &resolve);
    assert_eq!(shape(&merged), shape(&flat), "same situation, same cells, from either backend shape");
    assert_eq!(merged[1].task_id, "g:brave-browser", "actions name the backend's own rows");
    assert_eq!(merged.iter().map(|c| (c.offset, c.length)).collect::<Vec<_>>(), flat.iter().map(|c| (c.offset, c.length)).collect::<Vec<_>>());
}

#[test]
fn merged_rows_are_not_regrouped_or_refiltered() {
    // libtaskmanager decided: two Brave windows ungrouped, one of them on another screen. Kept as sent.
    let mut a = win("a", "brave-browser", "DP-2");
    a.has_launcher = true;
    let b = win("b", "brave-browser", "eDP-1");
    let cells = cells(&[a, b], RowShape::Merged, &view_359("eDP-1"), SIZE, &resolve);
    assert_eq!(keys(&cells), ["pin:brave-browser", "w:b"]);
    assert_eq!(cells[0].kind, CellKind::Window);
}

#[test]
fn orphan_children_are_ignored() {
    let child = Task { id: "w:x".into(), parent: Some(7), is_window: true, ..Task::default() };
    let cells = cells(&[child], RowShape::Merged, &ViewOptions::default(), SIZE, &resolve);
    assert!(cells.is_empty() || cells[0].task_id == "w:x", "a parent index out of range makes it top level");
}

// ---- layout ----

#[test]
fn cells_are_square_until_the_strip_is_full() {
    let cells = cells(&world(), RowShape::Flat, &view_dock("eDP-1", &L421), SIZE, &resolve);
    assert!(cells.iter().all(|c| c.length == 36 && !c.clipped));
    assert_eq!(cells.iter().map(|c| c.offset).collect::<Vec<_>>(), (0..9).map(|i| i * 38).collect::<Vec<_>>());
}

#[test]
fn cells_shrink_evenly_then_clip() {
    let tight = StripSize { length: 200, ..SIZE }; // 9 cells, 8 gaps of 2: (200 - 16) / 9 = 20
    let cells = cells(&world(), RowShape::Flat, &view_dock("eDP-1", &L421), tight, &resolve);
    assert!(cells.iter().all(|c| c.length == 20 && !c.clipped));
    assert_eq!(cells[8].offset + cells[8].length, 196);
    let tiny = StripSize { length: 100, ..SIZE }; // would be 9 px: held at min 16, the last ones clip
    let cells2 = cells_for(tiny);
    assert!(cells2.iter().all(|c| c.length == 16));
    assert_eq!(cells2.iter().filter(|c| !c.clipped).count(), 5, "0,18,36,54,72 fit in 100; 90+16 does not");
    assert!(super::cells(&[], RowShape::Flat, &ViewOptions::default(), SIZE, &resolve).is_empty());
}

fn cells_for(size: StripSize) -> Vec<Cell> {
    cells(&world(), RowShape::Flat, &view_dock("eDP-1", &L421), size, &resolve)
}

#[test]
fn sort_mode_does_not_change_the_flat_merge() {
    // sorting is the backend's business; the model keeps the order it is given (after the pins)
    let mut v = view_dock("eDP-1", &L421);
    v.sort_mode = SortMode::Alpha;
    assert_eq!(keys(&cells(&world(), RowShape::Flat, &v, SIZE, &resolve)), keys(&cells_for(SIZE)));
}

// ---- clicks ----

fn dock_cells() -> Vec<Cell> {
    cells_for(SIZE)
}

fn cell<'a>(cells: &'a [Cell], key: &str) -> &'a Cell {
    cells.iter().find(|c| c.key == key).unwrap()
}

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, meta: false };
const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, meta: false };

fn act(id: &str, action: TaskAction) -> Action {
    Action::Task { task_id: id.into(), action }
}

#[test]
fn left_click_on_the_active_window_keeps_it_on_every_owner_panel() {
    let cells = dock_cells();
    let konsole = cell(&cells, "pin:org.kde.konsole");
    for b in [behaviour_359(), behaviour_dock(), behaviour_473()] {
        assert_eq!(click_action(konsole, Button::Left, NONE, &b, &ClickState::default()), act("w:konsole", TaskAction::Activate));
    }
    // Plasma's default would minimize it
    assert_eq!(click_action(konsole, Button::Left, NONE, &Behaviour::default(), &ClickState::default()), act("w:konsole", TaskAction::ToggleMinimized));
}

#[test]
fn left_click_on_other_windows_and_launchers() {
    let cells = dock_cells();
    let b = behaviour_dock();
    let s = ClickState::default();
    assert_eq!(click_action(cell(&cells, "pin:zapfast"), Button::Left, NONE, &b, &s), act("w:zap", TaskAction::Activate), "inactive window: raise");
    assert_eq!(click_action(cell(&cells, "pin:ytm-rs"), Button::Left, NONE, &b, &s), act("l:applications:ytm-rs.desktop", TaskAction::Activate), "launcher: launch");
    let all = super::cells(&world(), RowShape::Flat, &view_dock("DP-2", &L515), SIZE, &resolve);
    let mpv = cell(&all, "w:mpv");
    assert_eq!(click_action(mpv, Button::Left, NONE, &Behaviour::default(), &s), act("w:mpv", TaskAction::Activate), "minimized: brought back, even with minimize-on-click");
}

#[test]
fn shift_click_is_always_a_new_instance() {
    let cells = dock_cells();
    for key in ["pin:org.kde.konsole", "pin:brave-browser", "pin:ytm-rs"] {
        let c = cell(&cells, key);
        assert_eq!(click_action(c, Button::Left, SHIFT, &behaviour_dock(), &ClickState::default()), act(&c.task_id, TaskAction::NewInstance));
    }
}

#[test]
fn group_click_on_a_dock_opens_and_closes_the_window_list() {
    let cells = dock_cells();
    let brave = cell(&cells, "pin:brave-browser");
    let b = behaviour_dock();
    let opened = click_action(brave, Button::Left, NONE, &b, &ClickState::default());
    match &opened {
        Action::ShowWindowList { cell_key, windows } => {
            assert_eq!(cell_key, "pin:brave-browser");
            assert_eq!(windows.iter().map(|w| w.title.as_str()).collect::<Vec<_>>(), ["brave1 title", "brave2 title"]);
        }
        other => panic!("expected the window list, got {other:?}"),
    }
    let open = ClickState { window_list_for: Some("pin:brave-browser".into()) };
    assert_eq!(click_action(brave, Button::Left, NONE, &b, &open), Action::CloseWindowList, "second click closes it");
    let other = ClickState { window_list_for: Some("pin:mpv".into()) };
    assert!(matches!(click_action(brave, Button::Left, NONE, &b, &other), Action::ShowWindowList { .. }), "another cell's list open: show this one");
}

#[test]
fn group_click_on_359_and_473_cycles() {
    let cells = cells(&world(), RowShape::Flat, &view_359("eDP-1"), SIZE, &resolve);
    for b in [behaviour_359(), behaviour_473()] {
        assert_eq!(click_action(&cells[0], Button::Left, NONE, &b, &ClickState::default()), act("w:brave1", TaskAction::Activate), "D8: cycle, not the list");
    }
}

#[test]
fn group_click_in_cycle_mode() {
    // Plasma's default (groupedTaskVisualization 0); the main bar 359 and the top bar 473 use it (D8)
    let mut cells = cells(&world(), RowShape::Flat, &view_359("eDP-1"), SIZE, &resolve);
    let b = Behaviour { group_click: GroupClick::Cycle, ..behaviour_359() };
    let s = ClickState::default();
    assert_eq!(click_action(&cells[0], Button::Left, NONE, &b, &s), act("w:brave1", TaskAction::Activate), "none active: the first visible one");
    cells[0].windows[0].is_active = true;
    assert_eq!(click_action(&cells[0], Button::Left, NONE, &b, &s), act("w:brave2", TaskAction::Activate), "the next one");
    cells[0].windows[0].is_active = false;
    cells[0].windows[1].is_active = true;
    assert_eq!(click_action(&cells[0], Button::Left, NONE, &b, &s), act("w:brave1", TaskAction::Activate), "wraps around");
    cells[0].windows[1].is_active = false;
    cells[0].windows[0].is_minimized = true;
    assert_eq!(click_action(&cells[0], Button::Left, NONE, &b, &s), act("w:brave2", TaskAction::Activate), "skips a minimized one when none is active");
}

#[test]
fn middle_click() {
    let cells = dock_cells();
    let s = ClickState::default();
    let konsole = cell(&cells, "pin:org.kde.konsole");
    let launcher = cell(&cells, "pin:ytm-rs");
    let group = cell(&cells, "pin:brave-browser");
    // default (all four panels): new instance, on any kind of cell
    for c in [konsole, launcher, group] {
        assert_eq!(click_action(c, Button::Middle, NONE, &behaviour_dock(), &s), act(&c.task_id, TaskAction::NewInstance));
    }
    let with = |m: MiddleClick| Behaviour { middle_click: m, ..behaviour_dock() };
    assert_eq!(click_action(konsole, Button::Middle, NONE, &with(MiddleClick::Close), &s), act("w:konsole", TaskAction::Close));
    assert_eq!(click_action(group, Button::Middle, NONE, &with(MiddleClick::Close), &s), act(&group.task_id, TaskAction::Close), "closes the group's windows");
    assert_eq!(click_action(launcher, Button::Middle, NONE, &with(MiddleClick::Close), &s), Action::None, "nothing to close");
    assert_eq!(click_action(konsole, Button::Middle, NONE, &with(MiddleClick::ToggleMinimized), &s), act("w:konsole", TaskAction::ToggleMinimized));
    assert_eq!(click_action(launcher, Button::Middle, NONE, &with(MiddleClick::ToggleMinimized), &s), Action::None);
    assert_eq!(click_action(konsole, Button::Middle, NONE, &with(MiddleClick::None), &s), Action::None);
}

#[test]
fn right_click_asks_for_the_context_menu() {
    let cells = dock_cells();
    for c in &cells {
        assert_eq!(click_action(c, Button::Right, NONE, &behaviour_dock(), &ClickState::default()), Action::ContextMenu { task_id: c.task_id.clone() });
    }
}

// ---- the wheel ----

#[test]
fn wheel_on_a_dock_changes_the_apps_volume() {
    let cells = dock_cells();
    let b = behaviour_dock();
    let i = cells.iter().position(|c| c.key == "pin:brave-browser").unwrap();
    let pids: Vec<i32> = cells[i].windows.iter().map(|w| w.pid).collect();
    assert_eq!(wheel_action(&cells, i, 1, &b), Action::AdjustVolume { pids: pids.clone(), app_id: "brave-browser".into(), percent: 5 }, "up: louder by Plasma's 5 % step");
    assert_eq!(wheel_action(&cells, i, -2, &b), Action::AdjustVolume { pids, app_id: "brave-browser".into(), percent: -10 });
    let launcher = cells.iter().position(|c| c.key == "pin:ytm-rs").unwrap();
    assert_eq!(wheel_action(&cells, launcher, 1, &b), Action::None, "no process, no streams");
    assert_eq!(wheel_action(&cells, i, 0, &b), Action::None);
    assert_eq!(wheel_action(&cells, 99, 1, &b), Action::None, "not over a cell");
}

#[test]
fn wheel_on_359_and_473_does_nothing_by_default() {
    let cells = cells(&world(), RowShape::Flat, &view_359("eDP-1"), SIZE, &resolve);
    assert_eq!(wheel_action(&cells, 0, 1, &behaviour_359()), Action::None);
    assert_eq!(wheel_action(&cells, 0, -1, &behaviour_473()), Action::None);
}

#[test]
fn wheel_switching_modes() {
    let mut rows = world();
    rows[6].screen = "eDP-1".into(); // the minimized mpv onto the laptop
    let cells = cells(&rows, RowShape::Flat, &view_359("eDP-1"), SIZE, &resolve);
    // windows in strip order: brave1 brave2 | konsole* | game1 game2 | mpv(min) | zap
    let all = Behaviour { wheel: Wheel::AllTasks, ..behaviour_359() };
    assert_eq!(wheel_action(&cells, 0, -1, &all), act("w:game1", TaskAction::Activate), "down = next after the active konsole");
    assert_eq!(wheel_action(&cells, 0, 1, &all), act("w:brave2", TaskAction::Activate), "up = previous");
    assert_eq!(wheel_action(&cells, 0, -4, &all), act("w:brave1", TaskAction::Activate), "four notches, mpv skipped, wraps");
    let keep_min = Behaviour { wheel_skip_minimized: false, ..all };
    assert_eq!(wheel_action(&cells, 0, -3, &keep_min), act("w:mpv", TaskAction::Activate), "minimized windows count when not skipped");
    let only = Behaviour { wheel: Wheel::TaskOnly, ..behaviour_359() };
    assert_eq!(wheel_action(&cells, 0, -1, &only), act("w:brave1", TaskAction::Activate), "within the group, nothing active: the first");
}
