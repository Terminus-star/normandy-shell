//! The Normandy panel as a start/stop module. It runs either inside the HUD (switched on with
//! `gapplication action io.github.terminus_star.NormandyHud module "'shell on'"`) or as its own program (`normandy-panel`,
//! src/main.rs), the fallback when the HUD is not running it. The drawing helpers, KDE settings, audio and the KWin
//! window report come from the shared library (common/).
//!
//! Never twice: the module first asks for the D-Bus name `io.github.terminus_star.NormandyPanelService` and only builds its bars
//! once it owns it; a second copy (the HUD's or the standalone program's) finds the name taken and stays off. The shared
//! KWin script pushes its window report to that name, so whichever copy runs receives it.

mod applet_actions;
mod bar;
mod clockcfg;
mod config;
mod defs;
mod edge;
mod hide;
mod icons;
mod layout;
mod menus;
mod overflow;
mod paint;
mod panel;
mod shortcuts;
mod state;
mod strip;
mod taskmenu;
mod tasks_widget;
mod titlebar;
mod tray_widget;
mod visibility;
mod widgets;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, gio, glib, Application, ApplicationWindow, DrawingArea};
use normandy_common::clock::{ClockSubscription, ClockTick};
use normandy_common::{audio, kwin_report, screens};

pub use config::set_shell_mode;
pub use shortcuts::Shortcuts;

/// The module's guard name, and where the shared KWin script (tab-indicator/kwin-script/watch.js) sends its report.
pub const SERVICE: &str = "io.github.terminus_star.NormandyPanelService";
const WINDOWS_PATH: &str = "/io/github/terminus_star/NormandyPanel/Windows";
const WINDOWS_IFACE: &str = "io.github.terminus_star.NormandyPanel.Windows";
/// TEST ONLY. With this environment variable set (any value) the module also serves `OpenMenu(s applet) -> s` on
/// `/io/github/terminus_star/NormandyPanel/Test`: it opens that applet's right-click menu on the first bar through the same
/// function a real right click calls, and returns the menu service's request id so a script can screenshot the menu
/// and then close it with the service's `Close` (never choosing an entry).
pub const TEST_ENV: &str = "NORMANDY_PANEL_TEST_MENUS";
const TEST_PATH: &str = "/io/github/terminus_star/NormandyPanel/Test";
const TEST_IFACE: &str = "io.github.terminus_star.NormandyPanel.Test";
/// The launcher's D-Bus name: it takes our panels' rectangles (`SetOwnPanels`) to let clicks through to them while it is open.
const LAUNCHER_NAME: &str = "io.github.terminus_star.NormandyLauncher";

/// What runs while the module holds its name.
struct Running {
    bar: Rc<bar::PanelBar>,
    audio: Rc<audio::Audio>,
    /// The main bar on each monitor the plan (`panel::plan`) gives it, rebuilt when monitors come and go.
    bars: RefCell<Vec<(gdk::Monitor, DrawingArea)>>,
    /// The other panels (`defs`, switched on in panels.conf): panel id, monitor, window. Empty by default.
    extra: RefCell<Vec<(&'static str, gdk::Monitor, ApplicationWindow)>>,
    /// The bar's place on the shared clock tick; dropped (unsubscribed) by `teardown`.
    clock: RefCell<Option<ClockSubscription>>,
    monitors_handler: RefCell<Option<glib::SignalHandlerId>>,
    report_object: RefCell<Option<gio::RegistrationId>>,
    /// The test trigger's object, only registered when NORMANDY_PANEL_TEST_MENUS is set.
    test_object: RefCell<Option<gio::RegistrationId>>,
    connection: gio::DBusConnection,
    /// The `SetOwnPanels` payload last built (`refresh_own_panels`), sent again when the launcher's name appears.
    own_panels: RefCell<String>,
    /// Every panel's rectangle (panel id, connector, global rect) as `sync_monitors` laid them out; hidden ones are left out of
    /// the payload (a panel that slid away must not swallow clicks where it was).
    own_list: RefCell<Vec<(&'static str, String, strip::Rect)>>,
    /// (panel id, connector) of the panels slid out now (`hide.rs` reports each change).
    hidden: RefCell<HashSet<(&'static str, String)>>,
    /// The Pin widgets' state (`panel-state.conf`), read at start and shared by every panel window.
    pins: Rc<RefCell<state::PinState>>,
    /// Stops the launcher-name watch (`watch_launcher`). A closure, because gio's name-watch id type cannot be named: its
    /// `gio::WatcherId` re-export is shadowed by the signal-watcher type of the same name.
    launcher_watch: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Running {
    fn redraw(&self) {
        if let Ok(bars) = self.bars.try_borrow() {
            for (_, area) in bars.iter() {
                area.queue_draw();
            }
        }
        // the other panels show the same bell and settings (A6b)
        if let Ok(extra) = self.extra.try_borrow() {
            for (_, _, window) in extra.iter() {
                if let Some(child) = window.child() {
                    child.queue_draw();
                }
            }
        }
    }

    /// Tells the clock tick what the bar shows now (12/24 h follows KDE's locale, re-read when its file changes).
    fn sync_clock_face(&self) {
        if let Ok(clock) = self.clock.try_borrow() {
            if let Some(sub) = clock.as_ref() {
                sub.set_face(self.bar.clock_face());
            }
        }
    }
}

/// The panel module. `start` it once; `stop` (or dropping the last handle after `stop`) removes everything.
pub struct PanelModule {
    app: Application,
    owner: RefCell<Option<gio::OwnerId>>,
    running: RefCell<Option<Rc<Running>>>,
    /// Called once the guard name was refused (another copy runs the bar), so a standalone program can quit.
    on_refused: RefCell<Option<Box<dyn Fn()>>>,
    stopped: Cell<bool>,
}

impl PanelModule {
    /// Asks for the guard name; the bar appears once it is granted (usually within milliseconds).
    pub fn start(app: &Application) -> Rc<Self> {
        let module = Rc::new(Self {
            app: app.clone(),
            owner: RefCell::new(None),
            running: RefCell::new(None),
            on_refused: RefCell::new(None),
            stopped: Cell::new(false),
        });
        let (acquired, lost) = (Rc::downgrade(&module), Rc::downgrade(&module));
        let owner = gio::bus_own_name(
            gio::BusType::Session,
            SERVICE,
            gio::BusNameOwnerFlags::DO_NOT_QUEUE,
            |_connection, _name| {},
            move |connection, _name| {
                if let Some(m) = acquired.upgrade() {
                    m.run(connection);
                }
            },
            move |_connection, name| {
                let Some(m) = lost.upgrade() else { return };
                let was_running = m.running.borrow().is_some();
                m.teardown();
                if was_running {
                    eprintln!("normandy-panel: lost the name {name}; the bar stopped");
                } else if !m.stopped.get() {
                    eprintln!("normandy-panel: {name} is taken, another copy runs the bar; staying off");
                    if let Some(f) = m.on_refused.borrow().as_ref() {
                        f();
                    }
                }
            },
        );
        *module.owner.borrow_mut() = Some(owner);
        module
    }

    /// What to do if another copy already runs the bar (the standalone program quits).
    pub fn on_refused(&self, f: impl Fn() + 'static) {
        *self.on_refused.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    /// Removes the bars and gives the name back (so a fallback copy can take over).
    pub fn stop(&self) {
        self.stopped.set(true);
        self.teardown();
        if let Some(owner) = self.owner.borrow_mut().take() {
            gio::bus_unown_name(owner);
        }
    }

    /// Shows or hides the bars without stopping the module (`panel-toggle`).
    pub fn toggle_visible(&self) {
        let Some(r) = self.running.borrow().clone() else { return };
        let shown = !r.bar.visible.get();
        r.bar.visible.set(shown);
        for (_, area) in r.bars.borrow().iter() {
            if let Some(window) = area.root().and_then(|w| w.downcast::<gtk::Window>().ok()) {
                window.set_visible(shown);
            }
        }
        for (_, _, window) in r.extra.borrow().iter() {
            window.set_visible(shown);
        }
    }

    fn run(self: &Rc<Self>, connection: gio::DBusConnection) {
        if self.running.borrow().is_some() || self.stopped.get() {
            return;
        }
        let running = Rc::new_cyclic(|weak: &Weak<Running>| {
            let audio_weak = weak.clone();
            let audio = audio::Audio::start(move || {
                if let Some(r) = audio_weak.upgrade() {
                    r.redraw();
                }
            });
            let bar_weak = weak.clone();
            let bar = bar::PanelBar::new(move || {
                if let Some(r) = bar_weak.upgrade() {
                    r.sync_clock_face();
                    r.redraw();
                }
            });
            bar.visible.set(true);
            Running {
                bar,
                audio,
                bars: RefCell::new(Vec::new()),
                extra: RefCell::new(Vec::new()),
                own_panels: RefCell::new(String::new()),
                own_list: RefCell::new(Vec::new()),
                hidden: RefCell::new(HashSet::new()),
                pins: Rc::new(RefCell::new(state::PinState::load(&hide::state_path()).unwrap_or_default())),
                launcher_watch: RefCell::new(None),
                clock: RefCell::new(None),
                monitors_handler: RefCell::new(None),
                report_object: RefCell::new(None),
                test_object: RefCell::new(None),
                connection,
            }
        });
        register_report_object(&running);
        if std::env::var_os(TEST_ENV).is_some() {
            register_test_object(&running);
        }
        sync_monitors(&self.app, &running);
        watch_launcher(&running);
        if let Some(display) = gdk::Display::default() {
            let (app, r) = (self.app.clone(), Rc::downgrade(&running));
            let id = display.monitors().connect_items_changed(move |_model, _pos, _removed, _added| {
                if let Some(r) = r.upgrade() {
                    sync_monitors(&app, &r);
                }
            });
            *running.monitors_handler.borrow_mut() = Some(id);
        }
        // The clock: the process's shared tick (normandy_common::clock) calls back only when the shown hours:minutes
        // or date change, once a minute, instead of a 1 s timer repainting the bar 60 times a minute. In normandy-host
        // the HUD's clock is on the same tick (one timer). Each bar is one DrawingArea and GTK 4 has no partial
        // invalidation, so the whole bar is repainted, but once a minute.
        let r = Rc::downgrade(&running);
        let clock = ClockTick::shared().subscribe(running.bar.clock_face(), move || {
            if let Some(r) = r.upgrade() {
                if r.bar.visible.get() {
                    r.redraw();
                }
            }
        });
        *running.clock.borrow_mut() = Some(clock);
        *self.running.borrow_mut() = Some(running);
    }

    fn teardown(&self) {
        let Some(r) = self.running.borrow_mut().take() else { return };
        // dropping the subscription unsubscribes (the last one stops the shared timer)
        r.clock.borrow_mut().take();
        if let (Some(id), Some(display)) = (r.monitors_handler.borrow_mut().take(), gdk::Display::default()) {
            display.monitors().disconnect(id);
        }
        if let Some(id) = r.report_object.borrow_mut().take() {
            let _ = r.connection.unregister_object(id);
        }
        if let Some(id) = r.test_object.borrow_mut().take() {
            let _ = r.connection.unregister_object(id);
        }
        for (_, area) in r.bars.borrow_mut().drain(..) {
            if let Some(window) = area.root().and_then(|w| w.downcast::<gtk::Window>().ok()) {
                window.destroy();
            }
        }
        for (_, _, window) in r.extra.borrow_mut().drain(..) {
            window.destroy();
        }
        // our panels are gone: the launcher must stop letting clicks through where they were
        if let Some(unwatch) = r.launcher_watch.borrow_mut().take() {
            unwatch();
        }
        r.own_list.borrow_mut().clear();
        r.hidden.borrow_mut().clear();
        refresh_own_panels(&r);
        r.audio.shutdown();
    }
}

/// Makes the windows match the plan (`panel::plan`: panels.conf over the presets, on Plasma's screen numbers): builds what is
/// new and destroys what is no longer wanted (a monitor went away, or a panel's screens / enabled changed).
fn sync_monitors(app: &Application, r: &Rc<Running>) {
    let (Ok(mut bars), Ok(mut extra)) = (r.bars.try_borrow_mut(), r.extra.try_borrow_mut()) else {
        let (app, r) = (app.clone(), Rc::downgrade(r));
        glib::idle_add_local_once(move || {
            if let Some(r) = r.upgrade() {
                sync_monitors(&app, &r);
            }
        });
        return;
    };
    let Some(display) = gdk::Display::default() else { return };
    let model = display.monitors();
    let monitors: Vec<gdk::Monitor> =
        (0..model.n_items()).filter_map(|i| model.item(i).and_then(|o| o.downcast::<gdk::Monitor>().ok())).collect();
    let order = screens::plasma_order(&screens::gdk_connectors());
    let wanted = panel::plan(&config::load(), &order);
    r.bar.set_clock_covered(bar::clock_covered_outputs(&wanted));
    let monitor_of = |connector: &str| monitors.iter().find(|m| m.connector().as_deref() == Some(connector)).cloned();
    let wants = |id: &str, monitor: &gdk::Monitor| {
        wanted.iter().any(|i| i.def.id == id && monitor_of(&i.connector).as_ref() == Some(monitor))
    };

    let (kept, gone): (Vec<_>, Vec<_>) = bars.drain(..).partition(|(m, _)| wants(defs::MAIN, m));
    for (monitor, area) in gone {
        r.hidden.borrow_mut().remove(&(defs::MAIN, monitor.connector().map(|c| c.to_string()).unwrap_or_default()));
        if let Some(window) = area.root().and_then(|w| w.downcast::<gtk::Window>().ok()) {
            window.destroy();
        }
    }
    *bars = kept;
    let (kept, gone): (Vec<_>, Vec<_>) = extra.drain(..).partition(|(id, m, _)| wants(id, m));
    for (id, monitor, window) in gone {
        r.hidden.borrow_mut().remove(&(id, monitor.connector().map(|c| c.to_string()).unwrap_or_default()));
        window.destroy();
    }
    *extra = kept;

    for inst in &wanted {
        let Some(monitor) = monitor_of(&inst.connector) else { continue };
        if inst.def.id == defs::MAIN {
            if !bars.iter().any(|(m, _)| *m == monitor) {
                let (weak, connector) = (Rc::downgrade(r), inst.connector.clone());
                let live = bar::Live {
                    def: Rc::new(inst.def.clone()),
                    screen: inst.screen,
                    pins: Rc::clone(&r.pins),
                    on_hidden: Box::new(move |hidden| {
                        if let Some(r) = weak.upgrade() {
                            set_hidden(&r, defs::MAIN, &connector, hidden);
                        }
                    }),
                };
                let area = bar::create_window(app, Some(&monitor), Rc::clone(&r.bar), Rc::clone(&r.audio), live);
                bars.push((monitor, area));
            }
        } else if !extra.iter().any(|(id, m, _)| *id == inst.def.id && *m == monitor) {
            let (weak, id, connector) = (Rc::downgrade(r), inst.def.id, inst.connector.clone());
            let (weak2, def, connector2) = (Rc::downgrade(r), inst.def.clone(), inst.connector.clone());
            let g = monitor.geometry();
            let geometry = (g.x() as f64, g.y() as f64, g.width() as f64, g.height() as f64);
            let hooks = panel::Hooks {
                on_hidden: Box::new(move |hidden| {
                    if let Some(r) = weak.upgrade() {
                        set_hidden(&r, id, &connector, hidden);
                    }
                }),
                // the panel's length changed: the launcher's list of panel rectangles follows
                on_content: Rc::new(move |content| {
                    if let Some(r) = weak2.upgrade() {
                        set_content(&r, &def, &connector2, geometry, content);
                    }
                }),
            };
            let window = panel::create_window(app, &monitor, inst, Rc::clone(&r.bar), Rc::clone(&r.pins), hooks);
            extra.push((inst.def.id, monitor, window));
        }
    }

    // The launcher lets clicks through to these panels while it is open (it cannot learn our layer-shell panels from KWin)
    let own: Vec<(&'static str, String, strip::Rect)> = wanted
        .iter()
        .filter_map(|inst| {
            let g = monitor_of(&inst.connector)?.geometry();
            let monitor = (g.x() as f64, g.y() as f64, g.width() as f64, g.height() as f64);
            Some((inst.def.id, inst.connector.clone(), panel::global_rect(&inst.def, monitor, panel::content_len(&inst.def, &r.bar, 0.0))))
        })
        .collect();
    *r.own_list.borrow_mut() = own;
    refresh_own_panels(r);
}

/// A panel's content length changed (a task came or went): its rectangle in the launcher's list follows.
fn set_content(r: &Rc<Running>, def: &defs::PanelDef, connector: &str, monitor: (f64, f64, f64, f64), content: f64) {
    let Ok(mut list) = r.own_list.try_borrow_mut() else { return };
    if let Some(entry) = list.iter_mut().find(|(id, c, _)| *id == def.id && c == connector) {
        entry.2 = panel::global_rect(def, monitor, content);
    }
    drop(list);
    refresh_own_panels(r);
}

/// A panel slid out or in (`hide.rs`): the launcher's list follows.
fn set_hidden(r: &Rc<Running>, id: &'static str, connector: &str, hidden: bool) {
    let key = (id, connector.to_string());
    let changed = if hidden { r.hidden.borrow_mut().insert(key) } else { r.hidden.borrow_mut().remove(&key) };
    if changed {
        refresh_own_panels(r);
    }
}

/// Builds the `SetOwnPanels` payload from the panels that are not slid out, and sends it.
fn refresh_own_panels(r: &Running) {
    let hidden = r.hidden.borrow();
    let shown: Vec<(String, strip::Rect)> =
        r.own_list.borrow().iter().filter(|(id, c, _)| !hidden.contains(&(*id, c.clone()))).map(|(_, c, rect)| (c.clone(), *rect)).collect();
    *r.own_panels.borrow_mut() = panel::own_panels_payload(&shown);
    send_own_panels(r);
}

/// Sends our panels' rectangles to the launcher (`SetOwnPanels`), fire-and-forget: never starts the launcher (NO_AUTO_START), and a
/// launcher that is not running simply gets them when its name appears (`watch_launcher`).
fn send_own_panels(r: &Running) {
    let payload = r.own_panels.borrow().clone();
    r.connection.call(
        Some(LAUNCHER_NAME),
        "/io/github/terminus_star/NormandyLauncher/Control",
        "io.github.terminus_star.NormandyLauncher.Control",
        "SetOwnPanels",
        Some(&(payload,).to_variant()),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        -1,
        gio::Cancellable::NONE,
        |_| {},
    );
}

/// Sends the panel list again whenever the launcher's name appears (it started after us, or restarted).
fn watch_launcher(r: &Rc<Running>) {
    let weak = Rc::downgrade(r);
    let id = gio::bus_watch_name_on_connection(
        &r.connection,
        LAUNCHER_NAME,
        gio::BusNameWatcherFlags::NONE,
        move |_conn, _name, _owner| {
            if let Some(r) = weak.upgrade() {
                send_own_panels(&r);
            }
        },
        |_conn, _name| {},
    );
    *r.launcher_watch.borrow_mut() = Some(Box::new(move || gio::bus_unwatch_name(id)));
}

/// Receives the shared KWin script's window report on the module's own name, so the bar knows which monitors have
/// windows (transparent when none). Without the tab indicator's script loaded, nothing arrives and the bar stays opaque.
fn register_report_object(r: &Rc<Running>) {
    let xml = format!(
        r#"<node><interface name="{WINDOWS_IFACE}"><method name="UpdateWindows"><arg type="s" name="payload" direction="in"/></method></interface></node>"#
    );
    let Ok(node) = gio::DBusNodeInfo::for_xml(&xml) else { return };
    let Some(interface) = node.lookup_interface(WINDOWS_IFACE) else { return };
    let weak = Rc::downgrade(r);
    let result = r
        .connection
        .register_object(WINDOWS_PATH, &interface)
        .method_call(move |_conn, _sender, _path, _iface, method, params, invocation| {
            if method != "UpdateWindows" {
                invocation.return_error(gio::DBusError::UnknownMethod, "only UpdateWindows is implemented");
                return;
            }
            let (payload,): (String,) = params.get().unwrap_or_default();
            if let Some(r) = weak.upgrade() {
                r.bar.set_busy_outputs(kwin_report::busy_outputs_of(&payload));
            }
            invocation.return_value(None);
        })
        .build();
    match result {
        Ok(id) => *r.report_object.borrow_mut() = Some(id),
        Err(e) => eprintln!("normandy-panel: could not register the KWin window-report object: {e}"),
    }
}

/// The test trigger (see `TEST_ENV`). It calls `bar::open_test_menu`, which calls the right click's `bar::open_menu`.
fn register_test_object(r: &Rc<Running>) {
    let xml = format!(
        r#"<node><interface name="{TEST_IFACE}"><method name="OpenMenu"><arg type="s" name="applet" direction="in"/><arg type="s" name="request_id" direction="out"/></method><method name="OpenPopup"><arg type="s" name="applet_key" direction="in"/></method></interface></node>"#
    );
    let Ok(node) = gio::DBusNodeInfo::for_xml(&xml) else { return };
    let Some(interface) = node.lookup_interface(TEST_IFACE) else { return };
    let weak = Rc::downgrade(r);
    let result = r
        .connection
        .register_object(TEST_PATH, &interface)
        .method_call(move |_conn, _sender, _path, _iface, method, params, invocation| {
            if method != "OpenMenu" && method != "OpenPopup" {
                invocation.return_error(gio::DBusError::UnknownMethod, "only OpenMenu and OpenPopup are implemented");
                return;
            }
            let (applet,): (String,) = params.get().unwrap_or_default();
            let Some(r) = weak.upgrade() else {
                invocation.return_error(gio::DBusError::Failed, "the bar is gone");
                return;
            };
            let first = r.bars.borrow().first().map(|(_, area)| area.clone());
            let Some(area) = first else {
                invocation.return_error(gio::DBusError::Failed, "no bar yet");
                return;
            };
            // C3 test: the left click on a tray applet's icon (`OpenPopup("org.kde.plasma.battery")`), through the same code
            if method == "OpenPopup" {
                match bar::open_test_popup(&r.bar, &area, &r.audio, &applet) {
                    Ok(()) => invocation.return_value(None),
                    Err(e) => invocation.return_error(gio::DBusError::InvalidArgs, &e),
                }
                return;
            }
            match bar::open_test_menu(&r.bar, &area, &r.audio, &applet) {
                Ok(id) => invocation.return_value(Some(&(id,).to_variant())),
                Err(e) => invocation.return_error(gio::DBusError::InvalidArgs, &e),
            }
        })
        .build();
    match result {
        Ok(id) => *r.test_object.borrow_mut() = Some(id),
        Err(e) => eprintln!("normandy-panel: could not register the test trigger: {e}"),
    }
}
