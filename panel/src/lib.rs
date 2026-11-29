//! The Normandy panel as a start/stop module. It runs either inside the HUD (switched on with
//! `gapplication action io.github.terminus_star.NormandyHud module "'shell on'"`) or as its own program (`normandy-panel`,
//! src/main.rs), the fallback when the HUD is not running it. The drawing helpers, KDE settings, audio and the KWin
//! window report come from the shared library (common/).
//!
//! Never twice: the module first asks for the D-Bus name `io.github.terminus_star.NormandyPanelService` and only builds its bars
//! once it owns it; a second copy (the HUD's or the standalone program's) finds the name taken and stays off. The shared
//! KWin script pushes its window report to that name, so whichever copy runs receives it.

mod bar;
mod icons;
mod menus;
mod paint;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, gio, glib, Application, DrawingArea};
use normandy_common::clock::{ClockSubscription, ClockTick};
use normandy_common::{audio, kwin_report};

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

/// What runs while the module holds its name.
struct Running {
    bar: Rc<bar::PanelBar>,
    audio: Rc<audio::Audio>,
    /// One bar per monitor (GDK's monitor list), rebuilt when monitors come and go.
    bars: RefCell<Vec<(gdk::Monitor, DrawingArea)>>,
    /// The bar's place on the shared clock tick; dropped (unsubscribed) by `teardown`.
    clock: RefCell<Option<ClockSubscription>>,
    monitors_handler: RefCell<Option<glib::SignalHandlerId>>,
    report_object: RefCell<Option<gio::RegistrationId>>,
    /// The test trigger's object, only registered when NORMANDY_PANEL_TEST_MENUS is set.
    test_object: RefCell<Option<gio::RegistrationId>>,
    connection: gio::DBusConnection,
}

impl Running {
    fn redraw(&self) {
        if let Ok(bars) = self.bars.try_borrow() {
            for (_, area) in bars.iter() {
                area.queue_draw();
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
        r.audio.shutdown();
    }
}

/// One bar per monitor: builds bars for new monitors and destroys the bars of monitors that went away.
fn sync_monitors(app: &Application, r: &Rc<Running>) {
    let Ok(mut bars) = r.bars.try_borrow_mut() else {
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
    let (kept, gone): (Vec<_>, Vec<_>) = bars.drain(..).partition(|(m, _)| monitors.contains(m));
    for (_, area) in gone {
        if let Some(window) = area.root().and_then(|w| w.downcast::<gtk::Window>().ok()) {
            window.destroy();
        }
    }
    *bars = kept;
    for monitor in monitors {
        if !bars.iter().any(|(m, _)| *m == monitor) {
            let area = bar::create_window(app, Some(&monitor), Rc::clone(&r.bar), Rc::clone(&r.audio));
            bars.push((monitor, area));
        }
    }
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
        r#"<node><interface name="{TEST_IFACE}"><method name="OpenMenu"><arg type="s" name="applet" direction="in"/><arg type="s" name="request_id" direction="out"/></method></interface></node>"#
    );
    let Ok(node) = gio::DBusNodeInfo::for_xml(&xml) else { return };
    let Some(interface) = node.lookup_interface(TEST_IFACE) else { return };
    let weak = Rc::downgrade(r);
    let result = r
        .connection
        .register_object(TEST_PATH, &interface)
        .method_call(move |_conn, _sender, _path, _iface, method, params, invocation| {
            if method != "OpenMenu" {
                invocation.return_error(gio::DBusError::UnknownMethod, "only OpenMenu is implemented");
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
