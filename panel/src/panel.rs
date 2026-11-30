//! Panel instances and windows (plan A4, widgets A6b). `plan` decides, with no GTK, which definition gets a window on which
//! screen; `create_window` makes the layer-shell window of a panel that is not the main bar and draws its simple widgets
//! (widgets.rs) in the slots `layout.rs` gives them. The main bar (`defs::MAIN`) is still `bar.rs`'s window.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, glib, Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use normandy_common::clock::{ClockSubscription, ClockTick};

use crate::bar::{self, PanelBar};
use crate::defs::{Enabled, Length, PanelDef, WidgetDef, FLOAT_GAP};
use crate::hide::PanelVisibility;
use crate::layout::{self, Metrics, Slot};
use crate::paint::draw_glass_floor;
use crate::state::PinState;
use crate::strip;
use crate::tasks_widget::Tasks;
use crate::titlebar::TitleBar;
use crate::widgets;

/// One window to make: a panel definition on one screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub def: PanelDef,
    /// The Plasma screen number (`common::screens`), kept to name the window and for logs.
    pub screen: usize,
    pub connector: String,
}

/// Every enabled definition on every screen it names. `order` is the connectors in Plasma's order (`screens::plasma_order`),
/// so a panel on "screen 1" lands on the second one. A screen number the machine does not have gets no window.
pub fn plan(defs: &[PanelDef], order: &[String]) -> Vec<Instance> {
    let mut out = Vec::new();
    for def in defs.iter().filter(|d| d.enabled != Enabled::Off) {
        for (screen, connector) in order.iter().enumerate().filter(|(screen, _)| def.screens.includes(*screen)) {
            out.push(Instance { def: def.clone(), screen, connector: connector.clone() });
        }
    }
    out
}

/// A panel window's rectangle in global logical coordinates on a monitor at (`x`, `y`) of `w` x `h`: what the launcher cuts out
/// of its input region so the panel stays clickable while it is open (`SetOwnPanels`). Same geometry the window is made with
/// (`strip::window_rect` with the panel's `content` length, `widgets::metrics`; the main bar's Fill strip is its full-width
/// bottom 40 px, as `bar::create_window` anchors it).
pub fn global_rect(def: &PanelDef, monitor: (f64, f64, f64, f64), content: f64) -> strip::Rect {
    let (x, y, w, h) = monitor;
    let r = strip::window_rect(def, w, h, content);
    strip::Rect { x: x + r.x, y: y + r.y, w: r.w, h: r.h }
}

/// The launcher's `SetOwnPanels` payload: one `output, x, y, w, h` record per panel (rounded to whole logical px), fields split
/// by U+001F and records by U+001E, the same format KWin's script sends with `SetPanels`.
pub fn own_panels_payload(panels: &[(String, strip::Rect)]) -> String {
    panels
        .iter()
        .map(|(output, r)| [output.clone(), r.x.round().to_string(), r.y.round().to_string(), r.w.round().to_string(), r.h.round().to_string()].join("\u{1f}"))
        .collect::<Vec<_>>()
        .join("\u{1e}")
}

/// The length a panel's content takes along its strip now (its widgets with the clock's current text and a task strip of
/// `tasks` px): what a `Content` panel's window is sized to (`strip::layer`) and what the launcher is told (`global_rect`).
pub fn content_len(def: &PanelDef, bar: &PanelBar, tasks: f64) -> f64 {
    layout::content_len(&def.widgets, &Metrics { tasks, title: label_max(def), ..widgets::metrics(def, bar) })
}

/// The longest a title bar label of this panel gets (0 without one).
fn label_max(def: &PanelDef) -> f64 {
    def.widgets
        .iter()
        .find_map(|w| match w {
            WidgetDef::TitleBar(cfg) if cfg.label => Some(cfg.max_len),
            _ => None,
        })
        .unwrap_or(0.0)
}

/// What a panel window tells the program that made it.
pub struct Hooks {
    /// The panel slid out (`true`) or in (hide.rs).
    pub on_hidden: Box<dyn Fn(bool)>,
    /// The panel's content length changed (a task came or went, the clock's text got longer): its rectangle changed.
    pub on_content: Rc<dyn Fn(f64)>,
}

/// Puts the window of a `Content`-length panel where `strip::layer` says for `content` px of content (anchors stay, the margin
/// that carries it along its edge and the size change). A `Fill` panel never changes.
fn resize_for_content(window: &ApplicationWindow, area: &DrawingArea, def: &PanelDef, screen: (f64, f64), content: f64) {
    if def.length == Length::Fill {
        return;
    }
    let l = strip::layer(def, screen.0, screen.1, content);
    window.set_margin(Edge::Top, l.margin_top.round() as i32);
    window.set_margin(Edge::Left, l.margin_left.round() as i32);
    area.set_content_width(l.width.round() as i32);
    area.set_content_height(l.height.round() as i32);
    window.set_default_size(l.width.round() as i32, l.height.round() as i32);
}

/// The window of a panel that is not the main bar, on `monitor`, placed by `strip::layer` and sized to its content. It draws
/// its widgets over the glass (widgets.rs), highlights the one under the pointer, answers clicks (launcher: toggle; bell: the
/// history on a left click, do-not-disturb on a middle click; pin: toggles; tasks: tasks_widget.rs), and redraws on the shared
/// clock tick when it has a clock. The caller keeps the window and destroys it when the plan changes; the clock subscription,
/// the task view and the visibility (hide.rs: auto-hide, dodge, Pin) go with it.
pub fn create_window(app: &Application, monitor: &gdk::Monitor, inst: &Instance, bar: Rc<PanelBar>, pins: Rc<RefCell<PinState>>, hooks: Hooks) -> ApplicationWindow {
    let geo = monitor.geometry();
    let screen = (geo.width() as f64, geo.height() as f64);
    let def = &inst.def;
    let content0 = content_len(def, &bar, 0.0);
    let l = strip::layer(def, screen.0, screen.1, content0);
    for w in &def.widgets {
        let unbuilt = matches!(w, WidgetDef::Tray);
        let vertical_clock = matches!(w, WidgetDef::Clock(_)) && !def.edge.is_horizontal();
        if unbuilt || vertical_clock {
            eprintln!("normandy-panel: {}: {w:?} is not built yet (or not on a vertical panel); it takes no room", def.id);
        }
    }

    let window = ApplicationWindow::builder()
        .application(app)
        .title(format!("Normandy Panel {}", def.id))
        .decorated(false)
        .resizable(true)
        .default_width(l.width.round() as i32)
        .default_height(l.height.round() as i32)
        .build();
    window.add_css_class("normandy");
    window.init_layer_shell();
    window.set_monitor(Some(monitor));
    window.set_namespace(Some(&format!("normandy-panel-{}", def.id)));
    // Over Plasma's own panels while both exist (as the main bar), so the two can be compared.
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Top, l.anchors.top);
    window.set_anchor(Edge::Bottom, l.anchors.bottom);
    window.set_anchor(Edge::Left, l.anchors.left);
    window.set_anchor(Edge::Right, l.anchors.right);
    window.set_margin(Edge::Top, l.margin_top.round() as i32);
    window.set_margin(Edge::Left, l.margin_left.round() as i32);
    window.set_exclusive_zone(strip::exclusive_zone(def, def.visibility));

    let def = Rc::new(def.clone());
    let horizontal = def.edge.is_horizontal();
    // the slots as last drawn (the draw lays them out for the window's real length), for the pointer
    let slots: Rc<RefCell<Vec<Slot>>> = Rc::default();
    let hover: Rc<Cell<Option<usize>>> = Rc::default();
    // the part of the hovered widget under the pointer: a task cell, a title bar button (the task strip is not highlighted whole)
    let task_hover: Rc<Cell<Option<usize>>> = Rc::default();
    // the live visibility (hide.rs), made after the window is presented; the handlers below find it here
    let vis: Rc<OnceCell<Rc<PanelVisibility>>> = Rc::default();
    // the task manager (tasks_widget.rs), if the panel has one; its change callback reaches it only weakly (no cycle)
    let tasks: Rc<OnceCell<Rc<Tasks>>> = Rc::default();
    let tasks_weak: Rc<RefCell<Weak<Tasks>>> = Rc::default();
    let area = DrawingArea::new();
    area.add_css_class("normandy-area");
    area.set_content_width(l.width.round() as i32);
    area.set_content_height(l.height.round() as i32);

    // A change of what the panel holds (a task came, the clock's text changed): re-measures the content, moves and resizes a
    // `Content` panel's window, tells the visibility and the program, and redraws.
    let last_content = Rc::new(Cell::new(content0));
    let refresh: Rc<dyn Fn()> = {
        let (weak_area, weak_window) = (area.downgrade(), window.downgrade());
        let (def, bar, vis, tasks_weak, last_content, on_content) =
            (Rc::clone(&def), Rc::clone(&bar), Rc::clone(&vis), Rc::clone(&tasks_weak), Rc::clone(&last_content), Rc::clone(&hooks.on_content));
        Rc::new(move || {
            let (Some(area), Some(window)) = (weak_area.upgrade(), weak_window.upgrade()) else { return };
            let natural = tasks_weak.borrow().upgrade().map_or(0.0, |t| t.natural_len());
            let content = content_len(&def, &bar, natural);
            if (content - last_content.get()).abs() >= 0.5 {
                last_content.set(content);
                resize_for_content(&window, &area, &def, screen, content);
                on_content(content);
                if let Some(v) = vis.get() {
                    v.set_content(content);
                }
            }
            area.queue_draw();
        })
    };
    if def.widgets.contains(&WidgetDef::Tasks) {
        if let Some(t) = Tasks::new(&def, &inst.connector, Rc::clone(&refresh)) {
            *tasks_weak.borrow_mut() = Rc::downgrade(&t);
            let _ = tasks.set(t);
        } else {
            eprintln!("normandy-panel: {}: no task service, so the task strip stays empty", def.id);
        }
    }

    // the title bar widgets (A9), by their index in the widget list
    let mut title_widgets = Vec::new();
    for (i, w) in def.widgets.iter().enumerate() {
        if let WidgetDef::TitleBar(cfg) = w {
            match TitleBar::new(&def, i, cfg, &inst.connector, Rc::clone(&refresh)) {
                Some(t) => title_widgets.push((i, Rc::new(t))),
                None => eprintln!("normandy-panel: {}: no task service, so the title bar stays empty", def.id),
            }
        }
    }
    let titles: Rc<Vec<(usize, Rc<TitleBar>)>> = Rc::new(title_widgets);

    {
        let (def, bar, slots, hover, task_hover, vis, tasks, titles) = (
            Rc::clone(&def),
            Rc::clone(&bar),
            Rc::clone(&slots),
            Rc::clone(&hover),
            Rc::clone(&task_hover),
            Rc::clone(&vis),
            Rc::clone(&tasks),
            Rc::clone(&titles),
        );
        area.set_draw_func(move |area, cr, width, height| {
            let (w, h) = (width.max(1) as f64, height.max(1) as f64);
            // a floating panel is drawn inside its window, FLOAT_GAP away from the edges across it
            let gap = if def.floating { FLOAT_GAP } else { 0.0 };
            let (dx, dy) = if horizontal { (0.0, gap) } else { (gap, 0.0) };
            let _ = cr.save();
            cr.translate(dx, dy);
            draw_glass_floor(cr, w - 2.0 * dx, h - 2.0 * dy, &bar.palette);
            let _ = cr.restore();
            // the task strip gets what the other widgets leave, at most its natural length; the title label what is left after it
            let base = widgets::metrics(&def, &bar);
            let strip_len = if horizontal { w } else { h };
            let natural = tasks.get().map_or(0.0, |t| t.natural_len());
            let room = (strip_len - layout::content_len(&def.widgets, &base)).max(0.0);
            let tasks_len = natural.min(room);
            let metrics = Metrics { tasks: tasks_len, title: label_max(&def).min(room - tasks_len), ..base };
            let laid = layout::place(&def.widgets, &metrics, strip_len);
            if let (Some(t), Some(slot)) = (tasks.get(), laid.iter().find(|s| def.widgets[s.index] == WidgetDef::Tasks)) {
                t.lay_out(slot.len);
            }
            let scale = area.scale_factor().max(1) as f64;
            let pinned = vis.get().is_some_and(|v| {
                v.set_content(layout::content_len(&def.widgets, &Metrics { tasks: natural, title: label_max(&def), ..base }));
                v.is_pinned()
            });
            widgets::draw_widgets(cr, &def, &laid, &bar, widgets::Pointer { slot: hover.get(), sub: task_hover.get(), pinned, tasks: tasks.get().map(|t| &**t), titles: &titles }, scale);
            *slots.borrow_mut() = laid;
        });
    }

    let along = move |x: f64, y: f64| if horizontal { x } else { y };
    // the part of a widget under a point: a task cell, or a title bar button
    let task_cell_at = {
        let (def, slots, tasks, titles) = (Rc::clone(&def), Rc::clone(&slots), Rc::clone(&tasks), Rc::clone(&titles));
        move |x: f64, y: f64| -> Option<usize> {
            let a = along(x, y);
            let slots = slots.borrow();
            let slot = layout::hit(&slots, a).and_then(|i| slots.iter().find(|s| s.index == i))?;
            match &def.widgets[slot.index] {
                WidgetDef::Tasks => tasks.get()?.cell_at(a - slot.start),
                WidgetDef::TitleBar(_) => titles.iter().find(|(i, _)| *i == slot.index)?.1.button_at(slot.len, a - slot.start),
                _ => None,
            }
        }
    };
    let task_cell_at = Rc::new(task_cell_at);
    let motion = gtk::EventControllerMotion::new();
    {
        let (slots, hover, task_hover, task_cell_at) = (Rc::clone(&slots), Rc::clone(&hover), Rc::clone(&task_hover), Rc::clone(&task_cell_at));
        motion.connect_motion(move |ctl, x, y| {
            let now = layout::hit(&slots.borrow(), along(x, y));
            let cell = task_cell_at(x, y);
            let changed = hover.replace(now) != now;
            if task_hover.replace(cell) != cell || changed {
                if let Some(widget) = ctl.widget() {
                    widget.queue_draw();
                }
            }
        });
    }
    {
        let vis = Rc::clone(&vis);
        motion.connect_enter(move |_, _, _| {
            if let Some(v) = vis.get() {
                v.pointer(true);
            }
        });
    }
    {
        let (hover, task_hover, vis) = (Rc::clone(&hover), Rc::clone(&task_hover), Rc::clone(&vis));
        motion.connect_leave(move |ctl| {
            if let Some(v) = vis.get() {
                v.pointer(false);
            }
            let (a, b) = (hover.replace(None).is_some(), task_hover.replace(None).is_some());
            if a || b {
                if let Some(widget) = ctl.widget() {
                    widget.queue_draw();
                }
            }
        });
    }
    area.add_controller(motion);

    // the wheel over a task cell: the volume of its application on a dock, a step through windows where set (cells.rs); over a
    // title label: maximise (up) / minimise (down)
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    {
        let (def, hover, task_hover, tasks, titles) = (Rc::clone(&def), Rc::clone(&hover), Rc::clone(&task_hover), Rc::clone(&tasks), Rc::clone(&titles));
        scroll.connect_scroll(move |_, _dx, dy| {
            let Some(slot) = hover.get() else { return glib::Propagation::Proceed };
            match (&def.widgets[slot], tasks.get(), task_hover.get()) {
                (WidgetDef::Tasks, Some(t), Some(cell)) => t.wheel(cell, dy),
                (WidgetDef::TitleBar(_), _, _) => match titles.iter().find(|(i, _)| *i == slot) {
                    Some((_, title)) => title.wheel(dy),
                    None => return glib::Propagation::Proceed,
                },
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
    }
    area.add_controller(scroll);

    // the bell's activation token is asked on the press, while KWin still sees the button down (as on the main bar)
    let click = gtk::GestureClick::new();
    click.set_button(0);
    let bell_token: Rc<RefCell<Option<String>>> = Rc::default();
    {
        let (def, bar, slots, bell_token) = (Rc::clone(&def), Rc::clone(&bar), Rc::clone(&slots), Rc::clone(&bell_token));
        click.connect_pressed(move |gesture, _n, x, y| {
            let Some(area) = gesture.widget().and_then(|w| w.downcast::<DrawingArea>().ok()) else { return };
            let on_bell = layout::hit(&slots.borrow(), along(x, y)).is_some_and(|i| def.widgets[i] == WidgetDef::Bell);
            *bell_token.borrow_mut() = (gesture.current_button() == 1 && on_bell && bar.notify_state().is_some()).then(|| bar::click_token(&area));
        });
    }
    {
        let (def, bar, slots, vis, tasks, titles, task_cell_at) =
            (Rc::clone(&def), Rc::clone(&bar), Rc::clone(&slots), Rc::clone(&vis), Rc::clone(&tasks), Rc::clone(&titles), Rc::clone(&task_cell_at));
        click.connect_released(move |gesture, n_press, x, y| {
            let Some(area) = gesture.widget().and_then(|w| w.downcast::<DrawingArea>().ok()) else { return };
            let token = bell_token.borrow_mut().take().unwrap_or_default();
            // a task cell: Plasma's click rules (cells.rs), the button and the held modifiers as GTK reports them
            if let (Some(t), Some(cell)) = (tasks.get(), task_cell_at(x, y)) {
                if t.click(cell, gesture, &area, (x, y), &bar.desktop_ids()) {
                    if let Some(v) = vis.get() {
                        v.hold_while_menu_open();
                    }
                }
                return;
            }
            let slots = slots.borrow();
            let Some(index) = layout::hit(&slots, along(x, y)) else { return };
            let Some(slot) = slots.iter().find(|s| s.index == index) else { return };
            match (gesture.current_button(), &def.widgets[index]) {
                (button, WidgetDef::TitleBar(_)) => {
                    if let Some((_, title)) = titles.iter().find(|(i, _)| *i == index) {
                        title.press(button, n_press, title.button_at(slot.len, along(x, y) - slot.start));
                    }
                }
                (1, WidgetDef::Launcher) => bar::toggle_launcher_from(&area, layout::launcher_anchor(&def, slot)),
                // only while the notification service runs, as on the main bar
                (1, WidgetDef::Bell) => {
                    let output = bar::layer_surface(&area).map(|s| s.output_name).unwrap_or_default();
                    bar.toggle_notification_history(&output, &token);
                }
                (1, WidgetDef::Pin) => {
                    if let Some(v) = vis.get() {
                        v.toggle_pin();
                        area.queue_draw();
                    }
                }
                (2, WidgetDef::Bell) => {
                    if let Some(s) = bar.notify_state() {
                        bar.set_dnd(!s.dnd);
                    }
                }
                _ => {}
            }
        });
    }
    area.add_controller(click);

    // A clock redraws on the process's one clock tick (its text may change the panel's length); the subscription lives as long
    // as the window (dropped on destroy).
    if let Some(cfg) = def.widgets.iter().find_map(|w| match w {
        WidgetDef::Clock(cfg) => Some(cfg.clone()),
        _ => None,
    }) {
        let refresh = Rc::clone(&refresh);
        let sub = ClockTick::shared().subscribe(widgets::clock_face(&bar, &cfg), move || refresh());
        let sub: Rc<RefCell<Option<ClockSubscription>>> = Rc::new(RefCell::new(Some(sub)));
        window.connect_destroy(move |_| {
            sub.borrow_mut().take();
        });
    }

    window.set_child(Some(&area));
    window.present();
    // after present(): the surface and its layer role exist (edge.rs asks KWin about them)
    let _ = vis.set(PanelVisibility::new(&window, &def, inst.screen, &inst.connector, screen, content0, pins, hooks.on_hidden));
    window
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::{presets, Screens};

    fn order(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }
    fn on(mut defs: Vec<PanelDef>, ids: &[&str]) -> Vec<PanelDef> {
        for d in defs.iter_mut() {
            d.enabled = if ids.contains(&d.id) { Enabled::On } else { Enabled::Off };
        }
        defs
    }
    fn names(plan: &[Instance]) -> Vec<(&'static str, usize, &str)> {
        plan.iter().map(|i| (i.def.id, i.screen, i.connector.as_str())).collect()
    }

    #[test]
    fn the_launcher_gets_each_panel_in_global_coordinates_in_kwins_format() {
        let defs = presets();
        let main = defs.iter().find(|d| d.id == "main").unwrap();
        let top = defs.iter().find(|d| d.id == "top-bar").unwrap();
        // the main bar on a laptop at the origin; the top bar on a second monitor to its right
        let a = global_rect(main, (0.0, 0.0, 1280.0, 800.0), 0.0);
        assert_eq!((a.x, a.y, a.w, a.h), (0.0, 760.0, 1280.0, 40.0), "359's measured rectangle");
        let b = global_rect(top, (1280.0, 0.0, 1920.0, 1080.0), 0.0);
        // a Content panel takes its content's length: the bottom clock with a 100 px clock
        let clock = defs.iter().find(|d| d.id == "bottom-clock").unwrap();
        let c = global_rect(clock, (0.0, 0.0, 1280.0, 800.0), 100.0);
        assert_eq!((c.x, c.y, c.w, c.h), (1127.0, 760.0, 100.0, 40.0), "53 px from the right end, 100 long");
        assert_eq!((b.x, b.y, b.w, b.h), (1280.0, 0.0, 1920.0, 30.0), "moved by its monitor's origin");
        let payload = own_panels_payload(&[("eDP-1".into(), a), ("DP-2".into(), b)]);
        assert_eq!(payload, "eDP-1\u{1f}0\u{1f}760\u{1f}1280\u{1f}40\u{1e}DP-2\u{1f}1280\u{1f}0\u{1f}1920\u{1f}30");
        assert_eq!(own_panels_payload(&[]), "", "no panel: an empty list clears the launcher's");
    }

    #[test]
    fn by_default_only_the_main_bar_exists_and_only_on_screen_0() {
        let p = plan(&presets(), &order(&["DP-2", "eDP-1"]));
        assert_eq!(names(&p), [("main", 0, "DP-2")]);
    }

    #[test]
    fn panels_land_on_plasmas_screen_numbers_not_on_connector_names() {
        // docked: external = screen 0, laptop = screen 1 (plan C2)
        let defs = on(presets(), &["main", "right-dock", "top-bar", "bottom-clock"]);
        let docked = plan(&defs, &order(&["DP-2", "eDP-1"]));
        assert_eq!(
            names(&docked),
            [
                ("main", 0, "DP-2"),
                ("right-dock", 0, "DP-2"),
                ("right-dock", 1, "eDP-1"),
                ("top-bar", 1, "eDP-1"),
                ("bottom-clock", 0, "DP-2"),
            ]
        );
        // laptop alone: screen 0 = eDP-1; the top bar (screen 1) has no screen to be on
        let alone = plan(&defs, &order(&["eDP-1"]));
        assert_eq!(names(&alone), [("main", 0, "eDP-1"), ("right-dock", 0, "eDP-1"), ("bottom-clock", 0, "eDP-1")]);
    }

    #[test]
    fn a_panel_set_to_all_screens_is_on_every_one_and_off_means_none() {
        let mut defs = on(presets(), &["main"]);
        defs[0].screens = Screens::All;
        assert_eq!(plan(&defs, &order(&["a", "b", "c"])).len(), 3);
        defs[0].enabled = Enabled::Off;
        assert!(plan(&defs, &order(&["a", "b"])).is_empty());
        assert!(plan(&presets(), &[]).is_empty(), "no screens, no windows");
    }
}
