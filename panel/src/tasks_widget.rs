//! The task manager widget of the new panels (plan A7, widget half; the model is `common/src/tasks`). One `Tasks` per panel
//! window that has a `WidgetDef::Tasks`: its own `TaskView` on the process's one task source, the cells (`cells::cells`) laid out
//! for the room the panel gives it, drawn in the ME1 style (hover orange, active cyan, a tick per running application, a blinking
//! highlight for a window that wants attention), and clicks / wheel turns turned into `cells::Action`s and performed.
//!
//! Plasma's behaviour is copied per panel kind, not per preset id: a side dock (421 / 515: grouped with Steam games left alone,
//! windows of every desktop, window list on a group click, the wheel sets the volume) and a bar (359 / 473: Plasma's defaults,
//! cycle through a group, no wheel). Nothing minimises on a click of the active window (appletsrc, all four panels).
//!
//! Pins: the launcher list of a panel id is shared by all its screens (owner D2), starts as the preset's list and is saved in
//! `panel-state.conf` `[Launchers]` whenever the task service reports a change (A8's Pin / Unpin).

use std::cell::{Cell as FlagCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::cairo::Context;
use gtk::gio::prelude::*;
use gtk::glib;
use gtk::prelude::{DisplayExt, EventControllerExt, GestureSingleExt, WidgetExt};
use gtk::DrawingArea;
use normandy_common::menu_client::{self, MenuItem};
use normandy_common::tasks::cells::{
    cells, click_action, launcher_key, wheel_action, Action, Behaviour, Button, Cell, CellKind, ClickState, GroupClick, Modifiers, RowShape,
    StripSize, Wheel,
};
use normandy_common::tasks::view::{shared_source, TaskView};
use normandy_common::tasks::{GroupMode, SortMode, TaskAction, ViewOptions};

use crate::bar::{self, PanelBar, Rect};
use crate::defs::PanelDef;
use crate::layout::{self, Slot};
use crate::paint::{blit, draw_highlight_cut, Look, PLASMA_TASK_CUT};
use crate::taskmenu::{self, MenuAction};

/// Gap between two cells, px.
const SPACING: i32 = 2;
/// Cells shrink to fit the strip, but not below this.
const MIN_CELL: i32 = 24;
/// Plasma's Steam game that the docks keep out of its group (`groupingAppIdBlacklist`).
const STEAM_GAME: &str = "steam_app_431960";

/// A side dock (left / right) behaves as Plasma's 421 / 515; a bar (top / bottom) as 359 / 473.
fn is_dock(def: &PanelDef) -> bool {
    !def.edge.is_horizontal()
}

/// The mouse behaviour of a panel's task manager (see the module docs).
pub fn behaviour_for(def: &PanelDef) -> Behaviour {
    let dock = is_dock(def);
    Behaviour {
        minimize_active_on_click: false,
        group_click: if dock { GroupClick::WindowList } else { GroupClick::Cycle },
        wheel: if dock { Wheel::AdjustVolume } else { Wheel::None },
        wheel_skip_minimized: !dock,
        ..Behaviour::default()
    }
}

/// What a panel's task view asks the task service for: this screen's windows, grouped by application, in the pinned order.
pub fn options_for(def: &PanelDef, connector: &str, launchers: Vec<String>) -> ViewOptions {
    let dock = is_dock(def);
    ViewOptions {
        screen: connector.to_string(),
        filter_by_screen: true,
        filter_by_virtual_desktop: !dock,
        group_mode: GroupMode::Applications,
        sort_mode: SortMode::Manual,
        grouping_app_id_blacklist: if dock { vec![STEAM_GAME.to_string()] } else { Vec::new() },
        launchers,
        ..ViewOptions::default()
    }
}

/// The pins a panel starts with, copied from the owner's Plasma panels (appletsrc, D2 / D5): the dock shares 421's list, the
/// top bar has 473's four, the main bar none.
pub fn default_launchers(panel_id: &str) -> Vec<String> {
    let list: &[&str] = match panel_id {
        "right-dock" => &[
            "preferred://filemanager",
            "preferred://browser",
            "applications:org.kde.konsole.desktop",
            "applications:zapfast.desktop",
            "applications:dev.vencord.Vesktop.desktop",
            "applications:ytm-rs.desktop",
            "applications:mpv.desktop",
        ],
        "top-bar" => &[
            "applications:zapfast.desktop",
            "applications:dev.vencord.Vesktop.desktop",
            "applications:ytm-rs.desktop",
            "applications:com.github.IsmaelMartinez.teams_for_linux.desktop",
        ],
        _ => &[],
    };
    list.iter().map(|s| s.to_string()).collect()
}

/// The length of `n` cells at full size (`thickness` each) with `SPACING` between them.
fn strip_len_of(n: usize, thickness: i32) -> f64 {
    if n == 0 {
        0.0
    } else {
        (n as i32 * (thickness + SPACING) - SPACING) as f64
    }
}

/// The cell under a point `along` the strip (measured from the strip's start); clipped cells never match.
pub fn cell_index(cells: &[Cell], along: f64) -> Option<usize> {
    cells.iter().position(|c| !c.clipped && along >= c.offset as f64 && along < (c.offset + c.length) as f64)
}

/// A cell as a slot along the panel, given the strip's own slot.
fn cell_slot(strip: &Slot, c: &Cell) -> Slot {
    Slot { index: strip.index, start: strip.start + c.offset as f64, len: c.length as f64 }
}

/// Which sink inputs (PulseAudio / PipeWire playback streams) belong to the given processes, from `pactl list sink-inputs`:
/// the stream's index for every `application.process.id` in `pids`.
pub fn sink_inputs_of(listing: &str, pids: &[i32]) -> Vec<u32> {
    let (mut found, mut current) = (Vec::new(), None);
    for line in listing.lines() {
        let line = line.trim();
        if let Some(n) = line.strip_prefix("Sink Input #") {
            current = n.trim().parse::<u32>().ok();
        } else if let Some(v) = line.strip_prefix("application.process.id = ") {
            let pid = v.trim().trim_matches('"').parse::<i32>().ok();
            if let (Some(index), Some(pid)) = (current, pid) {
                if pids.contains(&pid) {
                    found.push(index);
                }
            }
        }
    }
    found
}

/// D10: raises or lowers (`percent` < 0) the volume of the streams the processes play, with `pactl`. A process that plays through
/// a child (a browser) is not found: only streams whose own `application.process.id` is one of the window's pids.
fn adjust_volume(pids: Vec<i32>, percent: i32) {
    glib::spawn_future_local(async move {
        let Ok(list) = gtk::gio::Subprocess::newv(
            &["pactl".as_ref(), "list".as_ref(), "sink-inputs".as_ref()],
            gtk::gio::SubprocessFlags::STDOUT_PIPE | gtk::gio::SubprocessFlags::STDERR_SILENCE,
        ) else {
            return;
        };
        let Ok((Some(out), _)) = list.communicate_utf8_future(None).await else { return };
        let step = format!("{percent:+}%");
        for index in sink_inputs_of(out.as_str(), &pids) {
            let _ = gtk::gio::Subprocess::newv(
                &["pactl".as_ref(), "set-sink-input-volume".as_ref(), index.to_string().as_ref(), step.as_ref()],
                gtk::gio::SubprocessFlags::STDERR_SILENCE,
            );
        }
    });
}

/// Does what a chosen entry of the task menu asks: a jump-list action starts the application's command (with a startup
/// notification from GDK), everything else is a request to the task service for the row.
fn run_menu_choice(view: &TaskView, area: &DrawingArea, task_id: &str, jumps: &[taskmenu::JumpAction], action: MenuAction) {
    let request = match action {
        MenuAction::Jump(id) => {
            if let Some(j) = jumps.iter().find(|j| j.id == id) {
                match gtk::gio::AppInfo::create_from_commandline(&j.exec, Some(&j.name), gtk::gio::AppInfoCreateFlags::NONE) {
                    Ok(app) => {
                        if let Err(e) = app.launch(&[], Some(&area.display().app_launch_context())) {
                            eprintln!("normandy-panel: cannot start {:?}: {e}", j.name);
                        }
                    }
                    Err(e) => eprintln!("normandy-panel: cannot start {:?}: {e}", j.name),
                }
            }
            return;
        }
        MenuAction::NewWindow => TaskAction::NewInstance,
        MenuAction::MoveToDesktop(id) => TaskAction::MoveToDesktop(id),
        MenuAction::Pin(pin) => TaskAction::Pin(pin),
        MenuAction::Move => TaskAction::Move,
        MenuAction::KeepAbove => TaskAction::ToggleKeepAbove,
        MenuAction::Maximize => TaskAction::ToggleMaximized,
        MenuAction::Minimize => TaskAction::ToggleMinimized,
        MenuAction::Close => TaskAction::Close,
    };
    view.action(task_id, request);
}

thread_local! {
    /// Every live task manager of this thread, so a pin change on one dock reaches the same panel on the other screen.
    static LIVE: RefCell<Vec<Weak<Tasks>>> = const { RefCell::new(Vec::new()) };
}

/// One panel window's task manager.
pub struct Tasks {
    def: Rc<PanelDef>,
    view: Rc<TaskView>,
    behaviour: Behaviour,
    /// The cells as last laid out (by `lay_out`) and drawn; the pointer works on these.
    drawn: RefCell<Vec<Cell>>,
    state: RefCell<ClickState>,
    /// The attention highlight's phase, and the timer toggling it (only while some window wants attention).
    blink: FlagCell<bool>,
    blink_timer: RefCell<Option<glib::SourceId>>,
    /// Redraws / re-lays out the panel (called on a change of the task list and on each blink).
    on_change: Rc<dyn Fn()>,
}

impl Tasks {
    /// None when there is no task service (logged once by the source). `on_change` is called after the list changed.
    pub fn new(def: &Rc<PanelDef>, connector: &str, on_change: Rc<dyn Fn()>) -> Option<Rc<Tasks>> {
        let source = shared_source()?;
        let launchers = crate::state::load_launchers(&crate::hide::state_path(), def.id).unwrap_or_else(|| default_launchers(def.id));
        let weak_self: Rc<RefCell<Weak<Tasks>>> = Rc::default();
        let changed = {
            let (weak_self, on_change) = (Rc::clone(&weak_self), Rc::clone(&on_change));
            Rc::new(move || {
                if let Some(t) = weak_self.borrow().upgrade() {
                    t.sync_blink();
                }
                on_change();
            })
        };
        let view = Rc::new(TaskView::open(source, &format!("tasks-{}", def.id), options_for(def, connector, launchers), changed));
        let tasks = Rc::new(Tasks {
            def: Rc::clone(def),
            view,
            behaviour: behaviour_for(def),
            drawn: RefCell::new(Vec::new()),
            state: RefCell::new(ClickState::default()),
            blink: FlagCell::new(false),
            blink_timer: RefCell::new(None),
            on_change,
        });
        *weak_self.borrow_mut() = Rc::downgrade(&tasks);
        let weak = Rc::downgrade(&tasks);
        tasks.view.on_launchers_changed(Rc::new(move |list: &[String]| {
            if let Some(t) = weak.upgrade() {
                t.launchers_changed(list);
            }
        }));
        LIVE.with(|live| live.borrow_mut().push(Rc::downgrade(&tasks)));
        Some(tasks)
    }

    fn strip_size(&self, length: i32) -> StripSize {
        StripSize { length, thickness: self.def.thickness.round() as i32, spacing: SPACING, min_cell: MIN_CELL }
    }

    fn compute(&self, length: i32) -> Vec<Cell> {
        cells(&self.view.tasks(), RowShape::Merged, &self.view.options(), self.strip_size(length), &launcher_key)
    }

    /// The strip's length with every cell at full size: what the panel asks for.
    pub fn natural_len(&self) -> f64 {
        strip_len_of(self.compute(i32::MAX / 4).len(), self.def.thickness.round() as i32)
    }

    /// Lays the cells out for a strip `length` px long (the room the panel gave this widget).
    pub fn lay_out(&self, length: f64) {
        *self.drawn.borrow_mut() = self.compute(length.round() as i32);
    }

    /// The cell under a point `along` the strip.
    pub fn cell_at(&self, along: f64) -> Option<usize> {
        cell_index(&self.drawn.borrow(), along)
    }

    /// Starts or stops the blink timer to match whether any window wants attention. No timer, no wakeups, otherwise.
    fn sync_blink(self: &Rc<Self>) {
        let wants = self.view.tasks().iter().any(|t| t.demands_attention);
        let mut timer = self.blink_timer.borrow_mut();
        match (wants, timer.is_some()) {
            (true, false) => {
                let weak = Rc::downgrade(self);
                *timer = Some(glib::timeout_add_local(Duration::from_millis(600), move || match weak.upgrade() {
                    Some(t) => {
                        t.blink.set(!t.blink.get());
                        (t.on_change)();
                        glib::ControlFlow::Continue
                    }
                    None => glib::ControlFlow::Break,
                }));
            }
            (false, true) => {
                if let Some(id) = timer.take() {
                    id.remove();
                }
                self.blink.set(false);
            }
            _ => {}
        }
    }

    /// The task service reports a changed pin list (Pin / Unpin on a cell): saved, and the same panel on the other screens follows.
    fn launchers_changed(&self, list: &[String]) {
        if let Err(e) = crate::state::save_launchers(&crate::hide::state_path(), self.def.id, list) {
            eprintln!("normandy-panel: cannot save the pinned launchers: {e}");
        }
        let others: Vec<Rc<Tasks>> = LIVE.with(|live| {
            let mut live = live.borrow_mut();
            live.retain(|w| w.strong_count() > 0);
            live.iter().filter_map(Weak::upgrade).filter(|t| t.def.id == self.def.id && !std::ptr::eq(&**t, self)).collect()
        });
        for other in others {
            other.view.set_options(ViewOptions { launchers: list.to_vec(), ..other.view.options() });
            (other.on_change)();
        }
    }

    /// Draws the cells into the strip's `slot`. `hover` is the cell under the pointer.
    pub fn draw(&self, cr: &Context, slot: &Slot, bar: &PanelBar, hover: Option<usize>, scale: f64) {
        let (def, pal) = (&self.def, &bar.palette);
        let blink = self.blink.get();
        let icon_px = (def.thickness - 12.0).max(16.0);
        for (i, c) in self.drawn.borrow().iter().enumerate().filter(|(_, c)| !c.clipped) {
            let (x, y, w, h) = layout::rect(def, &cell_slot(slot, c));
            let r = Rect { x, y, w, h };
            if c.is_active {
                draw_highlight_cut(cr, r, Look::Selected, pal, PLASMA_TASK_CUT);
            } else if hover == Some(i) || (c.demands_attention && blink) {
                draw_highlight_cut(cr, r, Look::Hover, pal, PLASMA_TASK_CUT);
            }
            let size = icon_px.min(w.min(h) - 4.0).max(8.0);
            let px = (size * scale).round() as i32;
            let pixbuf = if !c.icon_name.is_empty() { bar.icons.get(&c.icon_name, px) } else { None }
                .or_else(|| if c.icon_path.is_empty() { None } else { bar.icons.get_file(&c.icon_path, px) })
                .or_else(|| bar.icons.get("application-x-executable", px));
            if let Some(pixbuf) = pixbuf {
                blit(cr, &pixbuf, Rect { x: r.cx() - size / 2.0, y: r.cy() - size / 2.0, w: size, h: size }, 1.0, scale);
            }
            // a tick for a running application on the panel's screen-facing edge: two short ones for a group
            let running = !c.windows.is_empty();
            if running {
                self.draw_ticks(cr, r, if c.kind == CellKind::Group { 2 } else { 1 }, c.is_active, bar);
            }
        }
    }

    fn draw_ticks(&self, cr: &Context, r: Rect, n: usize, active: bool, bar: &PanelBar) {
        let pal = &bar.palette;
        let (long, short, gap) = (14.0, 6.0, 3.0);
        let len = if n > 1 { short } else if active { long } else { 8.0 };
        let total = n as f64 * len + (n as f64 - 1.0) * gap;
        normandy_common::draw::set_source(cr, if active { pal.selected_text } else { pal.icon_ink }, 0.95);
        cr.set_line_width(2.0);
        let horizontal = self.def.edge.is_horizontal();
        // across: the edge side of the cell (the cell touches the panel's inner side too, so it is 1.5 px in)
        let (across_at, start) = match self.def.edge {
            crate::defs::PanelEdge::Bottom => (r.y + r.h - 1.5, r.cx() - total / 2.0),
            crate::defs::PanelEdge::Top => (r.y + 1.5, r.cx() - total / 2.0),
            crate::defs::PanelEdge::Right => (r.x + r.w - 1.5, r.cy() - total / 2.0),
            crate::defs::PanelEdge::Left => (r.x + 1.5, r.cy() - total / 2.0),
        };
        for k in 0..n {
            let a = start + k as f64 * (len + gap);
            if horizontal {
                cr.move_to(a, across_at);
                cr.line_to(a + len, across_at);
            } else {
                cr.move_to(across_at, a);
                cr.line_to(across_at, a + len);
            }
        }
        let _ = cr.stroke();
    }

    /// A button of `gesture` released on cell `index` at the point `at` of `area`: GTK's button and held modifiers become the model's
    /// (cells.rs). True when it opened a menu (the panel then stays out of its hide delay while the menu is up).
    pub fn click(&self, index: usize, gesture: &gtk::GestureClick, area: &DrawingArea, at: (f64, f64), desktops: &[String]) -> bool {
        let button = match gesture.current_button() {
            1 => Button::Left,
            2 => Button::Middle,
            3 => Button::Right,
            _ => return false,
        };
        let state = gesture.current_event_state();
        let mods = Modifiers {
            shift: state.contains(gtk::gdk::ModifierType::SHIFT_MASK),
            ctrl: state.contains(gtk::gdk::ModifierType::CONTROL_MASK),
            alt: state.contains(gtk::gdk::ModifierType::ALT_MASK),
            meta: state.contains(gtk::gdk::ModifierType::META_MASK),
        };
        self.press(index, button, mods, area, at, desktops)
    }

    fn press(&self, index: usize, button: Button, mods: Modifiers, area: &DrawingArea, at: (f64, f64), desktops: &[String]) -> bool {
        let (x, y) = at;
        let Some(cell) = self.drawn.borrow().get(index).cloned() else { return false };
        // a window list that was dismissed is not open any more
        if !menu_client::is_open() {
            self.state.borrow_mut().window_list_for = None;
        }
        let action = click_action(&cell, button, mods, &self.behaviour, &self.state.borrow());
        self.perform(action, area, x, y, desktops)
    }

    /// The wheel over cell `index` (`dy` GTK's vertical delta: positive = down).
    pub fn wheel(&self, index: usize, dy: f64) {
        let notches = -(dy.round() as i32);
        let action = wheel_action(&self.drawn.borrow(), index, notches, &self.behaviour);
        match action {
            Action::Task { task_id, action } => self.view.action(&task_id, action),
            Action::AdjustVolume { pids, percent, .. } => adjust_volume(pids, percent),
            _ => {}
        }
    }

    /// The right-click menu of the cell whose row is `task_id` (taskmenu.rs); true when it was asked for.
    fn open_menu(&self, task_id: &str, area: &DrawingArea, x: f64, y: f64, desktops: &[String]) -> bool {
        let Some(cell) = self.drawn.borrow().iter().find(|c| c.task_id == task_id).cloned() else { return false };
        let Some(surface) = bar::layer_surface(area) else { return false };
        let task = self.view.tasks().into_iter().find(|t| t.id == task_id);
        let jumps = taskmenu::desktop_id(&cell.launcher_url).map(|id| taskmenu::jump_actions_of(&id)).unwrap_or_default();
        let items = taskmenu::items(&cell, task.as_ref(), &jumps, desktops);
        let (view, area_for_launch, id) = (Rc::clone(&self.view), area.clone(), task_id.to_string());
        menu_client::popup(area, &surface, x, y, &items, move |chosen| {
            if let Some(action) = taskmenu::parse(chosen) {
                run_menu_choice(&view, &area_for_launch, &id, &jumps, action);
            }
        });
        true
    }

    fn perform(&self, action: Action, area: &DrawingArea, x: f64, y: f64, desktops: &[String]) -> bool {
        match action {
            Action::None => false,
            Action::Task { task_id, action } => {
                self.view.action(&task_id, action);
                false
            }
            Action::ShowWindowList { cell_key, windows } => {
                let items: Vec<MenuItem> = windows
                    .iter()
                    .map(|w| MenuItem::action(w.id.clone(), if w.title.is_empty() { "(untitled)".to_string() } else { w.title.clone() }))
                    .collect();
                let Some(surface) = bar::layer_surface(area) else { return false };
                let view = Rc::clone(&self.view);
                menu_client::popup(area, &surface, x, y, &items, move |id| view.action(id, TaskAction::Activate));
                self.state.borrow_mut().window_list_for = Some(cell_key);
                true
            }
            Action::CloseWindowList => {
                menu_client::close();
                self.state.borrow_mut().window_list_for = None;
                false
            }
            Action::ContextMenu { task_id } => self.open_menu(&task_id, area, x, y, desktops),
            Action::AdjustVolume { pids, percent, .. } => {
                adjust_volume(pids, percent);
                false
            }
        }
    }
}

/// Which task manager answers "activate task manager entry N", as plasma-desktop's `Backend::dispatchActivateTaskAtIndex` picks it
/// (applets/taskmanager/backend.cpp, master): among the task managers with an active window, one that shows every screen's
/// windows first, else the first of them; with no active window anywhere, the first that shows every screen, else the first.
/// Each item is (shows only its own screen, has an active window). Our presets all filter by screen, so in practice this is
/// the panel on the screen of the active window.
pub fn pick_target(items: &[(bool, bool)]) -> Option<usize> {
    let first = |active_only: bool, unfiltered_only: bool| {
        items.iter().position(|&(filtered, active)| (!active_only || active) && (!unfiltered_only || !filtered))
    };
    first(true, true).or(first(true, false)).or(first(false, true)).or(first(false, false))
}

/// A press of Meta+N (Plasma's "activate task manager entry N", `index` from 0): the Nth entry of the task manager `pick_target`
/// chooses gets the same action as a plain left click on it. Returns false when there is no such entry.
pub fn activate_entry(index: usize) -> bool {
    let live: Vec<Rc<Tasks>> = LIVE.with(|live| live.borrow().iter().filter_map(Weak::upgrade).collect());
    let items: Vec<(bool, bool)> =
        live.iter().map(|t| (t.view.options().filter_by_screen, t.view.tasks().iter().any(|task| task.is_window && task.is_active))).collect();
    pick_target(&items).and_then(|i| live.get(i)).is_some_and(|t| t.activate_entry(index))
}

impl Tasks {
    /// The entry `index` of this strip with every cell at full size, left-clicked (no modifiers, nothing open).
    fn activate_entry(&self, index: usize) -> bool {
        let cells = self.compute(i32::MAX / 4);
        let Some(cell) = cells.get(index) else { return false };
        match click_action(cell, Button::Left, Modifiers::default(), &self.behaviour, &ClickState::default()) {
            Action::Task { task_id, action } => self.view.action(&task_id, action),
            // ASSUMED (Plasma's own choice for a group on a dock is unread): a window list has no place under a key, so the
            // first window of the group is raised.
            Action::ShowWindowList { windows, .. } => match windows.first() {
                Some(w) => self.view.action(&w.id, TaskAction::Activate),
                None => return false,
            },
            _ => return false,
        }
        true
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        if let Some(id) = self.blink_timer.borrow_mut().take() {
            id.remove();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::presets;

    fn preset(id: &str) -> PanelDef {
        presets().into_iter().find(|d| d.id == id).unwrap()
    }

    fn cell(offset: i32, length: i32, clipped: bool) -> Cell {
        Cell {
            key: format!("c{offset}"),
            kind: CellKind::Window,
            task_id: String::new(),
            launcher_url: String::new(),
            app_id: String::new(),
            app_name: String::new(),
            generic_name: String::new(),
            title: String::new(),
            icon_name: String::new(),
            icon_path: String::new(),
            pinned: false,
            windows: vec![],
            is_active: false,
            demands_attention: false,
            all_minimized: false,
            offset,
            length,
            clipped,
        }
    }

    #[test]
    fn a_dock_groups_with_the_window_list_and_sets_the_volume_a_bar_cycles_and_ignores_the_wheel() {
        let (dock, bar) = (behaviour_for(&preset("right-dock")), behaviour_for(&preset("top-bar")));
        assert_eq!((dock.group_click, dock.wheel, dock.wheel_skip_minimized), (GroupClick::WindowList, Wheel::AdjustVolume, false));
        assert_eq!((bar.group_click, bar.wheel, bar.wheel_skip_minimized), (GroupClick::Cycle, Wheel::None, true));
        assert!(!dock.minimize_active_on_click && !bar.minimize_active_on_click, "appletsrc: false on all four panels");
    }

    #[test]
    fn the_dock_asks_for_every_desktop_and_leaves_the_steam_game_ungrouped_a_bar_for_the_current_desktop() {
        let o = options_for(&preset("right-dock"), "eDP-1", vec!["applications:mpv.desktop".into()]);
        assert_eq!((o.screen.as_str(), o.filter_by_screen, o.filter_by_virtual_desktop), ("eDP-1", true, false));
        assert_eq!(o.grouping_app_id_blacklist, ["steam_app_431960"]);
        assert_eq!(o.launchers, ["applications:mpv.desktop"]);
        let b = options_for(&preset("top-bar"), "DP-2", vec![]);
        assert!(b.filter_by_virtual_desktop && b.grouping_app_id_blacklist.is_empty());
    }

    #[test]
    fn the_presets_pins_are_the_owners_plasma_lists() {
        let dock = default_launchers("right-dock");
        assert_eq!(dock.len(), 7);
        assert_eq!(dock[0], "preferred://filemanager");
        assert_eq!(dock[6], "applications:mpv.desktop");
        assert_eq!(default_launchers("top-bar").len(), 4);
        assert!(default_launchers("main").is_empty());
    }

    #[test]
    fn the_task_key_goes_to_the_panel_with_the_active_window_and_falls_back_like_plasma() {
        // (shows only its own screen, has an active window)
        assert_eq!(pick_target(&[]), None);
        assert_eq!(pick_target(&[(true, false), (true, true)]), Some(1), "the screen of the active window");
        assert_eq!(pick_target(&[(true, true), (false, true)]), Some(1), "a manager of every screen with the active window wins");
        assert_eq!(pick_target(&[(true, false), (true, false)]), Some(0), "nothing active: the first");
        assert_eq!(pick_target(&[(true, false), (false, false)]), Some(1), "nothing active: one of every screen first");
        assert_eq!(pick_target(&[(true, true), (true, true)]), Some(0));
    }

    #[test]
    fn the_strip_is_as_long_as_its_cells_and_gaps() {
        assert_eq!(strip_len_of(0, 36), 0.0);
        assert_eq!(strip_len_of(1, 36), 36.0);
        assert_eq!(strip_len_of(3, 36), 3.0 * 36.0 + 2.0 * 2.0);
    }

    #[test]
    fn a_point_hits_the_cell_under_it_and_never_a_clipped_one_or_a_gap() {
        let cells = [cell(0, 36, false), cell(38, 36, false), cell(76, 36, true)];
        assert_eq!(cell_index(&cells, 0.0), Some(0));
        assert_eq!(cell_index(&cells, 35.9), Some(0));
        assert_eq!(cell_index(&cells, 36.5), None, "the gap");
        assert_eq!(cell_index(&cells, 38.0), Some(1));
        assert_eq!(cell_index(&cells, 80.0), None, "clipped");
    }

    #[test]
    fn a_cell_lies_in_the_panel_where_its_offset_says_inside_the_floating_gap() {
        let dock = preset("right-dock");
        let strip = Slot { index: 1, start: 24.0, len: 100.0 };
        let (x, y, w, h) = layout::rect(&dock, &cell_slot(&strip, &cell(38, 36, false)));
        assert_eq!((x, y, w, h), (8.0, 62.0, 36.0, 36.0), "8 px in from the window's edge, 24 + 38 down");
    }

    #[test]
    fn a_volume_change_finds_the_streams_of_the_given_processes() {
        let listing = "Sink Input #52\n\tDriver: PipeWire\n\tProperties:\n\t\tapplication.name = \"mpv\"\n\t\tapplication.process.id = \"4242\"\nSink Input #61\n\tProperties:\n\t\tapplication.process.id = \"777\"\nSink Input #70\n\tProperties:\n\t\tmedia.name = \"x\"\n";
        assert_eq!(sink_inputs_of(listing, &[4242]), [52]);
        assert_eq!(sink_inputs_of(listing, &[777, 4242]), [52, 61]);
        assert!(sink_inputs_of(listing, &[1]).is_empty());
        assert!(sink_inputs_of("", &[1]).is_empty());
    }
}
