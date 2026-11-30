//! The task manager widget's model, without drawing: which cells there are, in which order and where, and what a
//! click or a wheel turn on a cell asks for. All pure functions over plain data, so every rule is unit-tested.
//!
//! Behaviour reference (no code copied): Plasma's icon task manager (`plasma-desktop/applets/taskmanager`: `main.xml`,
//! `qml/code/TaskTools.js` `activateTask` / `activateNextPrevTask`, `qml/Task.qml`, `qml/MouseHandler.qml`) and
//! libtaskmanager's launcher handling (`launchInPlace`, `separateLaunchers`, `hideActivatedLaunchers`). UNVERIFIED:
//! those files were read (as summaries) from plasma-desktop's master branch on 2026-11-22, not from the installed 6.8
//! build: the defaults (wheel None, middle = new instance), Shift + click = new instance, the wheel direction (down =
//! next) and the 5 % volume step come from there. Check them against the real Plasma panels in Part B.
//!
//! Two input shapes ([`RowShape`]):
//!   * `Merged` (KDE): libtaskmanager has already put pinned launchers first in their order, let a running app take
//!     its launcher's place (`launchInPlace`, which also resolves `preferred://browser` to the real browser), grouped
//!     by application with the blacklists, and filtered by screen / desktop / activity. The rows are only turned into
//!     cells: re-sorting them here would be wrong, because a `preferred://` pin cannot be matched by string (the live
//!     probe shows the browser pin's cell is a window with `launcher_url = applications:brave-browser.desktop`).
//!   * `Flat` (planned wlroots backends): plain window rows. [`cells`] then does all of it itself, in the same order
//!     libtaskmanager uses, with a caller-supplied resolver for `preferred://` URLs.
//!
//! A test checks both shapes give the same cells for the same situation.

use super::{group, GroupMode, Task, TaskAction, ViewOptions};

/// How the rows given to [`cells`] were prepared by the backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowShape {
    /// Already merged, grouped and filtered (libtaskmanager).
    Merged,
    /// Plain windows (and possibly startups); merge, group and filter here.
    Flat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    /// A pinned launcher with no window.
    Launcher,
    /// One window.
    Window,
    /// Two or more windows of one application.
    Group,
    /// An application that is starting (no window yet).
    Startup,
}

/// One window inside a cell (one for a window cell, all children for a group): enough for the D8 window list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowRef {
    pub id: String,
    pub title: String,
    pub pid: i32,
    pub is_active: bool,
    pub is_minimized: bool,
    pub demands_attention: bool,
}

/// One icon of the task strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// Stable while the cell exists (for hover and animation state): `pin:<desktop id>` for a pinned cell (so the
    /// cell keeps its identity when the app starts or stops), else the row id. Unique within one `cells()` result.
    pub key: String,
    pub kind: CellKind,
    /// The row to act on (group parent, window or launcher id).
    pub task_id: String,
    pub launcher_url: String,
    pub app_id: String,
    pub app_name: String,
    pub generic_name: String,
    pub title: String,
    pub icon_name: String,
    pub icon_path: String,
    /// Pinned (a launcher of this view), running or not.
    pub pinned: bool,
    pub windows: Vec<WindowRef>,
    pub is_active: bool,
    pub demands_attention: bool,
    /// Every window of the cell is minimized (false without windows).
    pub all_minimized: bool,
    /// Offset of the cell along the strip, from its start, in logical pixels.
    pub offset: i32,
    /// Length of the cell along the strip (its other side is the strip's thickness).
    pub length: i32,
    /// Does not fit even at the minimum size; the widget leaves it out (or shows an overflow mark).
    pub clipped: bool,
}

/// The space the task strip may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StripSize {
    /// Length available along the panel (a horizontal panel: width).
    pub length: i32,
    /// The panel's thickness; a cell is square at full size.
    pub thickness: i32,
    /// Gap between cells.
    pub spacing: i32,
    /// Cells shrink to fit, but not below this.
    pub min_cell: i32,
}

/// The canonical key of a launcher URL: the desktop file id for `applications:x.desktop`, `file:///…/x.desktop` and
/// `/…/x.desktop`; anything else (e.g. `preferred://browser`) as it is.
pub fn launcher_key(url: &str) -> String {
    let rest = url.strip_prefix("applications:").or_else(|| url.strip_prefix("file://")).unwrap_or(url);
    let base = rest.rsplit('/').next().unwrap_or(rest);
    match base.strip_suffix(".desktop") {
        Some(id) if !id.is_empty() => id.to_string(),
        _ => url.to_string(),
    }
}

/// An entry before layout: a top-level row and its children (copies: the lists are a few dozen rows).
struct Entry {
    row: Task,
    children: Vec<Task>,
}

fn entries(rows: &[Task]) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut index_of_row: Vec<Option<usize>> = vec![None; rows.len()];
    for (i, t) in rows.iter().enumerate() {
        match t.parent {
            Some(p) if p < rows.len() => {
                if let Some(e) = index_of_row[p] {
                    out[e].children.push(t.clone());
                }
            }
            _ => {
                index_of_row[i] = Some(out.len());
                out.push(Entry { row: t.clone(), children: Vec::new() });
            }
        }
    }
    out
}

fn window_ref(t: &Task) -> WindowRef {
    WindowRef { id: t.id.clone(), title: t.title.clone(), pid: t.pid, is_active: t.is_active, is_minimized: t.is_minimized, demands_attention: t.demands_attention }
}

fn to_cell(e: &Entry, pinned: bool, pin_url: Option<&str>) -> Cell {
    let t = &e.row;
    let windows: Vec<WindowRef> = if t.is_group { e.children.iter().map(|c| window_ref(c)).collect() } else if t.is_window { vec![window_ref(t)] } else { Vec::new() };
    let kind = if t.is_group {
        CellKind::Group
    } else if t.is_window {
        CellKind::Window
    } else if t.is_startup {
        CellKind::Startup
    } else {
        CellKind::Launcher
    };
    Cell {
        key: pin_url.map(str::to_string).unwrap_or_else(|| t.id.clone()),
        kind,
        task_id: t.id.clone(),
        launcher_url: t.launcher_url.clone(),
        app_id: t.app_id.clone(),
        app_name: t.app_name.clone(),
        generic_name: t.generic_name.clone(),
        title: t.title.clone(),
        icon_name: t.icon_name.clone(),
        icon_path: t.icon_path.clone(),
        pinned,
        is_active: t.is_active || windows.iter().any(|w| w.is_active),
        demands_attention: t.demands_attention || windows.iter().any(|w| w.demands_attention),
        all_minimized: !windows.is_empty() && windows.iter().all(|w| w.is_minimized),
        windows,
        offset: 0,
        length: 0,
        clipped: false,
    }
}

/// Flat rows: drop windows on another output when the view filters by screen (a window without a known screen
/// stays: better shown twice than lost).
fn filter_screen(rows: &[Task], view: &ViewOptions) -> Vec<Task> {
    rows.iter().filter(|t| !(view.filter_by_screen && !view.screen.is_empty() && t.is_window && !t.screen.is_empty() && t.screen != view.screen)).cloned().collect()
}

/// Flat rows: the pinned order, as libtaskmanager's launchInPlace + separateLaunchers + hideActivatedLaunchers:
/// for each pin in order, the running entries of that app (in their own order) or, without any, the launcher; then
/// every other entry in its own order.
fn merge_flat(es: Vec<Entry>, pins: &[String], resolve: &dyn Fn(&str) -> String) -> Vec<(Entry, bool, Option<String>)> {
    let entry_key = |e: &Entry| {
        let t = &e.row;
        if !t.launcher_url.is_empty() {
            resolve(&t.launcher_url)
        } else {
            t.app_id.clone()
        }
    };
    let keys: Vec<String> = es.iter().map(entry_key).collect();
    let mut slots: Vec<Option<Entry>> = es.into_iter().map(Some).collect();
    let mut out = Vec::new();
    for pin in pins {
        let pk = resolve(pin);
        let mut found = false;
        for i in 0..slots.len() {
            if keys[i] == pk && slots[i].as_ref().is_some_and(|e| !e.row.is_launcher) {
                out.push((slots[i].take().unwrap(), true, Some(pin.clone())));
                found = true;
            }
        }
        // a launcher row for the pin (a backend may send one); it is shown only while nothing of the app runs
        let launcher_at = (0..slots.len()).find(|&i| keys[i] == pk && slots[i].as_ref().is_some_and(|e| e.row.is_launcher));
        match (found, launcher_at) {
            (false, Some(i)) => out.push((slots[i].take().unwrap(), true, Some(pin.clone()))),
            (true, Some(i)) => drop(slots[i].take()),
            // Flat backends send no launcher rows: one is made up. Its id `l:<url>` is the form the KDE helper uses,
            // so the backend's Activate on it launches the app.
            (false, None) => {
                let row = Task { id: format!("l:{pin}"), launcher_url: pin.clone(), is_launcher: true, has_launcher: true, ..Task::default() };
                out.push((Entry { row, children: Vec::new() }, true, Some(pin.clone())));
            }
            (true, None) => {}
        }
    }
    for e in slots.into_iter().flatten() {
        if !e.row.is_launcher {
            out.push((e, false, None)); // a launcher row of an app that is no longer pinned is not shown
        }
    }
    out
}

/// Places the cells along the strip: square cells of `thickness`, shrunk evenly (not below `min_cell`) when they
/// do not fit; cells that still do not fit are `clipped`.
fn layout(cells: &mut [Cell], size: StripSize) {
    let n = cells.len() as i32;
    if n == 0 {
        return;
    }
    let full = size.thickness.max(1);
    let fit = (size.length - (n - 1) * size.spacing).max(0) / n;
    let len = full.min(fit).max(size.min_cell.max(1));
    for (i, c) in cells.iter_mut().enumerate() {
        c.offset = i as i32 * (len + size.spacing);
        c.length = len;
        c.clipped = c.offset + len > size.length;
    }
}

/// The cells of one task-manager view, in order and laid out. `view` is the view's options (screen, launchers,
/// grouping); `resolve` maps a launcher URL to a canonical key for `Flat` rows (use [`launcher_key`], or a wrapper
/// that also resolves `preferred://browser` to the default browser's desktop id); it is not used for `Merged` rows.
pub fn cells(rows: &[Task], shape: RowShape, view: &ViewOptions, size: StripSize, resolve: &dyn Fn(&str) -> String) -> Vec<Cell> {
    let mut out: Vec<Cell> = match shape {
        RowShape::Merged => entries(rows)
            .iter()
            .map(|e| {
                let pinned = e.row.is_launcher || e.row.has_launcher;
                // the pinned cell keeps a key that does not change when the app starts or stops
                let key = pinned.then(|| format!("pin:{}", launcher_key(&e.row.launcher_url)));
                to_cell(e, pinned, key.as_deref())
            })
            .collect(),
        RowShape::Flat => {
            let filtered = filter_screen(rows, view);
            let grouped = match view.group_mode {
                GroupMode::Applications => group::group_by_app_except(filtered, &view.grouping_app_id_blacklist, &view.grouping_launcher_url_blacklist),
                GroupMode::None => filtered,
            };
            let es = entries(&grouped);
            merge_flat(es, &view.launchers, resolve)
                .iter()
                .map(|(e, pinned, pin)| {
                    let key = pin.as_ref().map(|p| format!("pin:{}", resolve(p)));
                    to_cell(e, *pinned, key.as_deref())
                })
                .collect()
        }
    };
    // Several windows of one pinned app (grouping off or blacklisted) share the pin's key: only the first keeps it.
    let mut seen = std::collections::HashSet::new();
    for c in &mut out {
        if !seen.insert(c.key.clone()) {
            c.key = c.task_id.clone();
        }
    }
    layout(&mut out, size);
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Clicks and the wheel
// ---------------------------------------------------------------------------------------------------------------

/// Plasma's `groupedTaskVisualization`, narrowed to what we build: 0 = cycle through the group's windows; 1 (tooltip
/// previews), 2 (Present Windows) and 3 (textual list) all become the textual window list (D8: no thumbnails).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupClick {
    Cycle,
    WindowList,
}

/// Plasma's `middleClickAction` (default NewInstance). ToggleGrouping and BringToCurrentDesktop are not built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiddleClick {
    None,
    Close,
    NewInstance,
    ToggleMinimized,
}

/// Plasma's `wheelEnabled` (main.xml default 0 = None).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wheel {
    None,
    /// Step through all windows of the strip.
    AllTasks,
    /// Step through the windows of the cell under the pointer.
    TaskOnly,
    /// D10: the volume of the app under the pointer (pactl, by pid).
    AdjustVolume,
}

/// One task-manager instance's mouse behaviour (Plasma's per-applet config keys).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Behaviour {
    /// `minimizeActiveTaskOnClick` (default true; false on all four of the owner's panels).
    pub minimize_active_on_click: bool,
    pub group_click: GroupClick,
    pub middle_click: MiddleClick,
    pub wheel: Wheel,
    /// `wheelSkipMinimized` (default true).
    pub wheel_skip_minimized: bool,
    /// Volume change per wheel notch, in percent (Plasma's PulseAudio `volumeStep`, default 5).
    pub volume_step_percent: i32,
}

impl Default for Behaviour {
    /// Plasma 6.8's defaults (main.xml).
    fn default() -> Self {
        Self { minimize_active_on_click: true, group_click: GroupClick::Cycle, middle_click: MiddleClick::NewInstance, wheel: Wheel::None, wheel_skip_minimized: true, volume_step_percent: 5 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

/// What the widget has open right now (decisions depend on it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClickState {
    /// The cell key whose window list (D8) is open.
    pub window_list_for: Option<String>,
}

/// What the widget should do. Data only: the widget performs it (task actions through its `TaskView`, the window
/// list and the context menu through normandy-menu, the volume through pactl).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Task { task_id: String, action: TaskAction },
    /// D8: a textual list of the group's windows (choosing one activates it).
    ShowWindowList { cell_key: String, windows: Vec<WindowRef> },
    CloseWindowList,
    /// A8: the task's right-click menu.
    ContextMenu { task_id: String },
    /// D10: change the volume of these processes' streams by `percent` (positive = louder).
    AdjustVolume { pids: Vec<i32>, app_id: String, percent: i32 },
}

fn task(id: &str, action: TaskAction) -> Action {
    Action::Task { task_id: id.to_string(), action }
}

/// Plasma's group cycling: the window after the active one (wrapping); with no active one, the first window that is
/// not minimized, else the first. (Plasma picks the most recently activated window there; the rows do not carry
/// that time yet, so this is an approximation.)
fn cycle_target(windows: &[WindowRef]) -> Option<&WindowRef> {
    match windows.iter().position(|w| w.is_active) {
        Some(i) => windows.get((i + 1) % windows.len()),
        None => windows.iter().find(|w| !w.is_minimized).or(windows.first()),
    }
}

/// A button press (released) on a cell.
pub fn click_action(cell: &Cell, button: Button, modifiers: Modifiers, behaviour: &Behaviour, state: &ClickState) -> Action {
    match button {
        Button::Right => Action::ContextMenu { task_id: cell.task_id.clone() },
        Button::Middle => match (behaviour.middle_click, cell.kind) {
            (MiddleClick::None, _) => Action::None,
            (MiddleClick::NewInstance, _) => task(&cell.task_id, TaskAction::NewInstance),
            (MiddleClick::Close | MiddleClick::ToggleMinimized, CellKind::Launcher | CellKind::Startup) => Action::None,
            (MiddleClick::Close, _) => task(&cell.task_id, TaskAction::Close),
            (MiddleClick::ToggleMinimized, _) => task(&cell.task_id, TaskAction::ToggleMinimized),
        },
        Button::Left => {
            // Plasma: Shift + click always starts a new instance, whatever the cell is.
            if modifiers.shift {
                return task(&cell.task_id, TaskAction::NewInstance);
            }
            match cell.kind {
                // Activate on a launcher row launches the application.
                CellKind::Launcher | CellKind::Startup => task(&cell.task_id, TaskAction::Activate),
                CellKind::Group => match behaviour.group_click {
                    GroupClick::WindowList if state.window_list_for.as_deref() == Some(cell.key.as_str()) => Action::CloseWindowList,
                    GroupClick::WindowList => Action::ShowWindowList { cell_key: cell.key.clone(), windows: cell.windows.clone() },
                    GroupClick::Cycle => cycle_target(&cell.windows).map(|w| task(&w.id, TaskAction::Activate)).unwrap_or(Action::None),
                },
                CellKind::Window => {
                    let w = cell.windows.first();
                    let active = w.is_some_and(|w| w.is_active) || cell.is_active;
                    let minimized = w.is_some_and(|w| w.is_minimized);
                    // A minimized window is brought back: Plasma sends ToggleMinimized then Activate; we send only
                    // Activate, ASSUMING KWin un-minimizes a window it activates (not exercised yet: check live in
                    // A7's widget step). The active one is minimized only when the config says so (the owner's panels
                    // say no: a click just keeps it raised).
                    if !minimized && active && behaviour.minimize_active_on_click {
                        task(&cell.task_id, TaskAction::ToggleMinimized)
                    } else {
                        task(&cell.task_id, TaskAction::Activate)
                    }
                }
            }
        }
    }
}

/// A wheel turn of `notches` (positive = up / away from the user) over `cells[index]`.
pub fn wheel_action(cells: &[Cell], index: usize, notches: i32, behaviour: &Behaviour) -> Action {
    let Some(anchor) = cells.get(index) else { return Action::None };
    if notches == 0 {
        return Action::None;
    }
    let step = |windows: Vec<&WindowRef>| -> Action {
        if windows.is_empty() {
            return Action::None;
        }
        let n = windows.len() as i32;
        // Plasma (as read from master, unverified): scrolling down goes to the next window, up to the previous one.
        let dir = if notches < 0 { 1 } else { -1 };
        let next = match windows.iter().position(|w| w.is_active) {
            Some(i) => (i as i32 + dir * notches.abs()).rem_euclid(n),
            None => 0,
        };
        task(&windows[next as usize].id, TaskAction::Activate)
    };
    let keep = |w: &&WindowRef| !behaviour.wheel_skip_minimized || !w.is_minimized || w.is_active;
    match behaviour.wheel {
        Wheel::None => Action::None,
        Wheel::AdjustVolume => {
            let mut pids: Vec<i32> = anchor.windows.iter().map(|w| w.pid).filter(|p| *p > 0).collect();
            pids.dedup();
            if pids.is_empty() {
                Action::None
            } else {
                Action::AdjustVolume { pids, app_id: anchor.app_id.clone(), percent: notches * behaviour.volume_step_percent }
            }
        }
        Wheel::AllTasks => step(cells.iter().flat_map(|c| c.windows.iter()).filter(keep).collect()),
        Wheel::TaskOnly => step(anchor.windows.iter().filter(keep).collect()),
    }
}

#[cfg(test)]
mod tests;
