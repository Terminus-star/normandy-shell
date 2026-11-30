//! One panel window's visibility, live (plan A5c): the pure machine (`visibility.rs`) driven by what GTK sees (pointer enter /
//! leave), the dodge task view's overlap, the Pin widget and the hide timer, and its `Actions` applied to the window (layer,
//! exclusive zone) and to KWin (`edge.rs`: activate / deactivate the auto-hide).
//!
//! Idle cost: a panel that never hides (Normal, Below, Compare) makes no protocol object, no task view and no timer. Only a
//! `Dodge` panel holds a task view (closed again when pinned away from Dodge or destroyed); the hide delay is one one-shot
//! glib timer, armed only while a hide is pending.
//!
//! Fed from outside: `pointer(true/false)` by the window's motion controller, `toggle_pin` by the Pin widget, `set_content` when
//! the content length (and so the dodge rectangle) changes. KWin sends no "un-hidden" event, so there is no edge event (a
//! panel that was revealed by the edge and never entered stays shown until the pointer has visited it; see the plan's A5c status).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use gtk::ApplicationWindow;
use gtk4_layer_shell::{Layer, LayerShell};
use normandy_common::tasks::view::{shared_source, TaskView};
use normandy_common::tasks::{GroupMode, Rect, RegionFilter, ViewOptions};

use crate::defs::{PanelDef, Visibility};
use crate::edge::EdgeHide;
use crate::state::PinState;
use crate::strip;
use crate::visibility::{effective_visibility, Actions, Event, PanelLayer, TimerAction, Timings, VisibilityMachine};

/// What a dodging panel asks the task service: the windows of its screen, on the current desktop and activity, that are not
/// minimised and overlap the panel's whole window rectangle (floating gap included, as Plasma), no pins, no grouping.
pub fn dodge_options(def: &PanelDef, connector: &str, screen: (f64, f64), content: f64) -> ViewOptions {
    let r = strip::window_rect(def, screen.0, screen.1, content);
    ViewOptions {
        screen: connector.to_string(),
        filter_by_screen: true,
        filter_minimized: true,
        group_mode: GroupMode::None,
        filter_by_region: RegionFilter::Intersect,
        region: Some(Rect { x: r.x.round() as i32, y: r.y.round() as i32, width: r.w.round() as i32, height: r.h.round() as i32 }),
        ..ViewOptions::default()
    }
}

/// Where the pins live (`panel-state.conf` next to `panels.conf`).
pub fn state_path() -> PathBuf {
    crate::config::config_path().with_file_name("panel-state.conf")
}

/// The live visibility of one panel window.
pub struct PanelVisibility {
    def: Rc<PanelDef>,
    screen: usize,
    connector: String,
    screen_size: (f64, f64),
    machine: RefCell<VisibilityMachine>,
    window: glib::WeakRef<ApplicationWindow>,
    edge: Option<EdgeHide>,
    timer: RefCell<Option<glib::SourceId>>,
    dodge: RefCell<Option<TaskView>>,
    content: Cell<f64>,
    pins: Rc<RefCell<PinState>>,
    /// Called with the new "hidden" state whenever it changes (the launcher's click-through list follows it).
    on_hidden: Box<dyn Fn(bool)>,
    /// The last values given to the window, so only a change is sent.
    applied: Cell<Option<(PanelLayer, i32)>>,
    hidden: Cell<bool>,
    me: Weak<PanelVisibility>,
}

impl PanelVisibility {
    /// For a window that was just `present()`ed. `screen_size` is the monitor's logical size, `content` the panel's content
    /// length now. Applies the initial state (an `On` + `AutoHide` panel starts hidden).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        window: &ApplicationWindow,
        def: &Rc<PanelDef>,
        screen: usize,
        connector: &str,
        screen_size: (f64, f64),
        content: f64,
        pins: Rc<RefCell<PinState>>,
        on_hidden: impl Fn(bool) + 'static,
    ) -> Rc<Self> {
        let mode = visibility_of(def, pins.borrow().is_pinned(def.id, screen));
        let machine = VisibilityMachine::new(def.enabled, mode, def.window_thickness(), Timings::default());
        // only a real panel hides: Compare and Off never make a protocol object
        let edge = (def.enabled == crate::defs::Enabled::On).then(|| EdgeHide::new(window, def.edge)).flatten();
        let this = Rc::new_cyclic(|me| Self {
            def: Rc::clone(def),
            screen,
            connector: connector.to_string(),
            screen_size,
            machine: RefCell::new(machine),
            window: window.downgrade(),
            edge,
            timer: RefCell::new(None),
            dodge: RefCell::new(None),
            content: Cell::new(content),
            pins,
            on_hidden: Box::new(on_hidden),
            applied: Cell::new(None),
            hidden: Cell::new(false),
            me: me.clone(),
        });
        let first = this.machine.borrow().actions();
        this.apply(first);
        this
    }

    pub fn is_pinned(&self) -> bool {
        self.pins.borrow().is_pinned(self.def.id, self.screen)
    }

    /// The pointer entered or left the panel window.
    pub fn pointer(&self, inside: bool) {
        self.send(if inside { Event::PointerEnter } else { Event::PointerLeave });
    }

    /// The Pin widget was clicked: switches between the panel's visibility and its pinned one, saved in `panel-state.conf`.
    /// A panel without a `pinned_visibility` has nothing to switch to.
    pub fn toggle_pin(&self) {
        if self.def.pinned_visibility.is_none() {
            eprintln!("normandy-panel: {}: no pinned_visibility is set in panels.conf; the pin does nothing", self.def.id);
            return;
        }
        let pinned = {
            let mut pins = self.pins.borrow_mut();
            let pinned = pins.toggle(self.def.id, self.screen);
            if let Err(e) = crate::state::save_pin(&state_path(), self.def.id, self.screen, pinned) {
                eprintln!("normandy-panel: cannot save {}: {e}", state_path().display());
            }
            pinned
        };
        let mode = visibility_of(&self.def, pinned);
        self.send(Event::ModeChanged { enabled: self.def.enabled, mode });
    }

    /// The content length changed (a task came or went): a dodging panel's rectangle follows.
    pub fn set_content(&self, content: f64) {
        if (self.content.replace(content) - content).abs() < 0.5 {
            return;
        }
        if let Some(view) = self.dodge.borrow().as_ref() {
            view.set_options(dodge_options(&self.def, &self.connector, self.screen_size, content));
        }
    }

    /// A menu this panel opened is up: the panel stays open (no hide delay) until the menu service says it is closed. The
    /// service sends no signal here (`menu_client::is_open` is its answer), so it is asked every 300 ms, only while a menu is up.
    pub fn hold_while_menu_open(&self) {
        self.hold_while(normandy_common::menu_client::is_open);
    }

    /// The same for an applet popup of normandy-menu's host (tray, C3): the panel stays open while it is up (the host's
    /// `AppletPopupOpened` / `AppletPopupClosed` signals feed `applets::is_open`; the answer is polled like the menu's).
    pub fn hold_while_applet_popup_open(&self) {
        self.hold_while(normandy_common::tray::applets::is_open);
    }

    /// The same for an app's tray menu (normandy-menu's dbusmenu popup).
    pub fn hold_while_item_menu_open(&self) {
        self.hold_while(normandy_common::tray::dbusmenu::is_open);
    }

    fn hold_while(&self, is_open: fn() -> bool) {
        self.send(Event::HoldChanged(true));
        let me = self.me.clone();
        glib::timeout_add_local(Duration::from_millis(300), move || {
            let Some(me) = me.upgrade() else { return glib::ControlFlow::Break };
            if is_open() {
                glib::ControlFlow::Continue
            } else {
                me.send(Event::HoldChanged(false));
                glib::ControlFlow::Break
            }
        });
    }

    fn send(&self, event: Event) {
        // a handler that re-enters (a task change while applying) is queued, not nested
        let actions = match self.machine.try_borrow_mut() {
            Ok(mut m) => m.handle(event),
            Err(_) => {
                let me = self.me.clone();
                glib::idle_add_local_once(move || {
                    if let Some(me) = me.upgrade() {
                        me.send(event);
                    }
                });
                return;
            }
        };
        self.apply(actions);
    }

    fn apply(&self, a: Actions) {
        match a.timer {
            TimerAction::Keep => {}
            TimerAction::Cancel => self.cancel_timer(),
            TimerAction::Arm { token, delay } => {
                self.cancel_timer();
                let me = self.me.clone();
                let id = glib::timeout_add_local_once(delay, move || {
                    let Some(me) = me.upgrade() else { return };
                    // this source is gone once it fired: forget it before anything tries to remove it
                    me.timer.borrow_mut().take();
                    me.send(Event::TimerFired(token));
                });
                *self.timer.borrow_mut() = Some(id);
            }
        }
        if let Some(window) = self.window.upgrade() {
            let want = (a.layer, a.exclusive_zone);
            if self.applied.get() != Some(want) {
                self.applied.set(Some(want));
                window.set_layer(match a.layer {
                    PanelLayer::Top => Layer::Top,
                    PanelLayer::Overlay => Layer::Overlay,
                });
                window.set_exclusive_zone(a.exclusive_zone);
            }
        }
        self.sync_dodge(a.watch_overlap);
        if let Some(edge) = &self.edge {
            edge.set_hidden(a.hide_surface);
        }
        if self.hidden.replace(a.hide_surface) != a.hide_surface {
            (self.on_hidden)(a.hide_surface);
        }
    }

    fn cancel_timer(&self) {
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
    }

    /// Opens the dodge view while the machine wants overlap reports, closes it when it does not.
    fn sync_dodge(&self, watch: bool) {
        let Ok(mut slot) = self.dodge.try_borrow_mut() else { return };
        match (watch, slot.is_some()) {
            (true, false) => {
                let Some(source) = shared_source() else {
                    eprintln!("normandy-panel: {}: no task service, so it cannot dodge windows; it stays shown", self.def.id);
                    return;
                };
                let me = self.me.clone();
                let options = dodge_options(&self.def, &self.connector, self.screen_size, self.content.get());
                *slot = Some(TaskView::open(source, &format!("dodge-{}", self.def.id), options, Rc::new(move || {
                    if let Some(me) = me.upgrade() {
                        me.overlap_changed();
                    }
                })));
            }
            (false, true) => *slot = None,
            _ => {}
        }
    }

    fn overlap_changed(&self) {
        let overlapping = self.dodge.try_borrow().ok().and_then(|d| d.as_ref().map(|v| !v.tasks().is_empty()));
        if let Some(overlapping) = overlapping {
            self.send(Event::OverlapChanged(overlapping));
        }
    }
}

impl Drop for PanelVisibility {
    fn drop(&mut self) {
        self.cancel_timer();
    }
}

/// The visibility a panel has with its pin off or on.
pub fn visibility_of(def: &PanelDef, pinned: bool) -> Visibility {
    effective_visibility(def.visibility, def.pinned_visibility, pinned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::presets;

    #[test]
    fn a_dodge_view_asks_for_this_screens_unminimised_windows_under_the_whole_window() {
        let dock = presets().into_iter().find(|d| d.id == "right-dock").unwrap();
        // the right dock is floating: its window is 52 wide (36 + 2 x 8), content 226 long, centred on 1280 x 800
        let o = dodge_options(&dock, "eDP-1", (1280.0, 800.0), 226.0);
        assert_eq!(o.screen, "eDP-1");
        assert!(o.filter_by_screen && o.filter_minimized && o.launchers.is_empty());
        assert_eq!(o.filter_by_region, RegionFilter::Intersect);
        assert_eq!(o.group_mode, GroupMode::None);
        assert_eq!(o.region, Some(Rect { x: 1228, y: 287, width: 52, height: 226 }));
    }

    #[test]
    fn pins_choose_between_the_two_visibilities() {
        let dock = presets().into_iter().find(|d| d.id == "right-dock").unwrap();
        assert_eq!(visibility_of(&dock, false), Visibility::Dodge);
        assert_eq!(visibility_of(&dock, true), Visibility::Below);
        let top = presets().into_iter().find(|d| d.id == "top-bar").unwrap();
        assert_eq!(visibility_of(&top, true), Visibility::Normal, "no pinned_visibility: a pin changes nothing");
    }
}
