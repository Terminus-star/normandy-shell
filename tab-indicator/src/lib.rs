//! The tab bar as a start/stop module. It runs as its own program (`normandy-tabbar`, src/main.rs) and could be
//! switched on from another program the same way the panel is.
//!
//! Never twice: the module first asks for the D-Bus name `SERVICE` (DO_NOT_QUEUE) and only builds its bars, registers
//! its D-Bus object and loads the KWin script once it owns the name; a second copy finds the name taken, builds nothing
//! and calls the `on_refused` callback.

pub mod hypr;

use gtk::cairo::{Context, FontSlant, FontWeight};
use gtk::gdk;
use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;
use gtk::prelude::*;
use gtk::{Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const KWIN_SCRIPT_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/kwin-script/watch.js");
const KWIN_SCRIPT_PLUGIN_NAME: &str = "io.github.terminus_star.NormandyTabbar";

// Must match watch.js's SERVICE/PATH/IFACE exactly — the wire contract lives in two
// files by necessity (a KWin script and a Rust process can't share a constants module),
// so it's called out explicitly on both ends rather than left implicit.
//
// Deliberately NOT the same string as APP_ID: GTK's own Application already owns
// APP_ID as a D-Bus name for its single-instance machinery (confirmed empirically —
// reusing APP_ID here made this service's own bus_own_name lose that race every time,
// silently going straight to name_lost with no further explanation beyond "could not
// acquire"). The two need to be distinct names even though they're the same process.
pub const SERVICE: &str = "io.github.terminus_star.NormandyTabbarService";
const DBUS_PATH: &str = "/io/github/terminus_star/NormandyTabbar";
const DBUS_IFACE: &str = "io.github.terminus_star.NormandyTabbar";

// Same ASCII Unit/Record Separator scheme as watch.js — see that file's own comment for
// why this beats both JSON-with-escaping and a naive comma/newline split.
const US: char = '\u{1F}';
const RS: char = '\u{1E}';

// Colors reused verbatim from normandy-hud's own palette, for a consistent look
// across both tools rather than inventing a second theme. COLOR_ROUND is that
// project's blue/cyan accent (used there for round meters and the storage panel's
// VRAM segment); COLOR_DOWNLOAD is its orange (used there for GPU-side dual-bar
// values and the network graph's download line) — reused here as the active-tab
// highlight, continuing the same "orange marks the standout value" convention.
#[derive(Clone, Copy)]
struct Rgb(u8, u8, u8);
const COLOR_ROUND: Rgb = Rgb(71, 187, 228);
const COLOR_DOWNLOAD: Rgb = Rgb(255, 156, 91);
const COLOR_DARK: Rgb = Rgb(5, 27, 52);
const COLOR_FONT: Rgb = Rgb(204, 255, 255);

// As small as the text allows: Slider's full-line ink (caps + descenders) is 11px at
// 11pt, so a 16px bar leaves ~2px above and below the text inside a 1px-inset tab.
const TAB_HEIGHT: i32 = 16;
const TAB_FONT_SIZE: f64 = 11.0;
const TAB_GAP: f64 = 3.0;

// The clock's slot at the top-right is reserved out of the bar's width no matter how many
// tabs there are, sized for the widest possible reading so the tabs don't shift as the
// digits change.
const CLOCK_WIDEST: &str = "12:59 PM";
const CLOCK_PAD: f64 = 8.0;

// How long the bar stays up when you switch to a desktop that has only one window (where
// it would otherwise stay hidden). Shown WITHOUT its exclusive zone, so nothing gets
// resized underneath it.
const FLASH_MS: u64 = 500;

#[derive(Clone)]
struct WindowRecord {
    id: String,
    caption: String,
    active: bool,
    /// The output connector this window is on ("eDP-1", "HDMI-A-1", ...) — matched
    /// against gdk::Monitor::connector() to decide which per-monitor bar shows it. Every
    /// window on the current desktop is sent to every bar; each bar filters by this field
    /// rather than the KWin script pre-splitting by monitor, so a single push stays the
    /// one source of truth and no bar can end up with a stale view of another's windows.
    output: String,
}

/// Payload = a leading flag record ("S" when this push was caused by a virtual-desktop
/// switch, "-" otherwise), then one record per window (across ALL monitors on the
/// current desktop — see WindowRecord::output for how each bar narrows that down to its
/// own screen). Returns (switched, windows).
/// Payload shape: "S"/"-" (switched), RS, fullscreen-outputs (US-joined connector
/// names), RS, then one record per window. Returns (switched, fullscreen_outputs,
/// windows).
fn parse_payload(payload: &str) -> (bool, std::collections::HashSet<String>, Vec<WindowRecord>) {
    let mut records = payload.split(RS);
    let switched = records.next() == Some("S");
    let fullscreen_outputs = records
        .next()
        .map(|field| field.split(US).filter(|s| !s.is_empty()).map(str::to_string).collect())
        .unwrap_or_default();
    let windows = records
        .filter_map(|record| {
            let mut fields = record.split(US);
            let id = fields.next()?.to_string();
            let caption = fields.next()?.to_string();
            let active = fields.next()? == "1";
            let output = fields.next()?.to_string();
            Some(WindowRecord { id, caption, active, output })
        })
        .collect();
    (switched, fullscreen_outputs, windows)
}

/// Local time as "3:05 PM" (glib's %l is space-padded, hence the trim).
fn clock_text() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|d| d.format("%l:%M %p").ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Redraws the bar (only if it's currently showing) at each minute boundary, so the clock
/// stays right without a per-second timer. Re-arms itself with the seconds remaining
/// until the NEXT boundary rather than a fixed 60, so it doesn't drift.
///
/// `alive` is cleared when the bar is removed (its monitor was unplugged): the timer then
/// stops re-arming itself, so a removed bar doesn't leave a once-a-minute wakeup behind
/// for the rest of the process's life.
///
/// The pending timer is kept in `slot` so removing the bar can remove the source itself instead of leaving it to fire
/// (and keep the window alive) for up to a minute.
fn schedule_clock_redraw(
    window: ApplicationWindow,
    area: DrawingArea,
    alive: Rc<Cell<bool>>,
    slot: Rc<RefCell<Option<glib::SourceId>>>,
) {
    let second = glib::DateTime::now_local().map(|d| d.second()).unwrap_or(0);
    let wait = (60 - second).clamp(1, 60) as u32;
    let next_slot = Rc::clone(&slot);
    let id = glib::timeout_add_seconds_local_once(wait, move || {
        // The source has fired: clear the slot first so a later remove() never sees a dead id.
        next_slot.borrow_mut().take();
        if !alive.get() {
            return;
        }
        if window.is_visible() {
            area.queue_draw();
        }
        schedule_clock_redraw(window, area, alive, next_slot);
    });
    *slot.borrow_mut() = Some(id);
}

/// One bar per real monitor — each bound to its own output via gtk4-layer-shell's
/// set_monitor(), showing only the windows whose KWin-reported output connector matches
/// this bar's own (see WindowRecord::output). `flash` and `windows` are per-bar so two
/// monitors on the same desktop never interfere with each other's state: one screen can
/// be showing a persistent 2-tab bar while the other briefly flashes or stays hidden.
struct MonitorBar {
    window: ApplicationWindow,
    area: DrawingArea,
    windows: Rc<RefCell<Vec<WindowRecord>>>,
    flash: Rc<RefCell<Option<glib::SourceId>>>,
    /// The output connector this bar belongs to ("eDP-1", ...), or "" for the no-monitor-
    /// info fallback (see build_ui), which matches every window regardless of output.
    connector: String,
    /// The GDK monitor object this bar is bound to (None for the no-monitor-info fallback).
    /// Kept so sync_monitors can tell "same connector, same monitor" (leave the bar alone)
    /// from "same connector name, but GDK now reports a fresh monitor object" (an unplug
    /// and replug of the same port: the old surface's output is gone, so rebuild).
    monitor: Option<gdk::Monitor>,
    /// Cleared when the bar is removed, so its clock timer stops re-arming.
    alive: Rc<Cell<bool>>,
    /// The pending clock-redraw timer (see schedule_clock_redraw), removed with the bar.
    clock: Rc<RefCell<Option<glib::SourceId>>>,
}

fn build_bar(app: &Application, monitor: Option<&gdk::Monitor>, connector: String, clock_slot: f64) -> MonitorBar {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Normandy Tabbar")
        .decorated(false)
        .resizable(true)
        .default_width(1)
        .default_height(TAB_HEIGHT)
        .build();

    window.add_css_class("normandy-tabbar");
    window.init_layer_shell();
    // Binds this surface to one specific output instead of leaving it to the compositor
    // to pick — without this, EVERY bar would land on whichever single output the
    // compositor happens to choose, defeating the whole point of building one per
    // monitor. None (the no-connector-info fallback) leaves the old compositor-picks
    // behavior as a last resort.
    window.set_monitor(monitor);
    window.set_namespace(Some("normandy-tabbar"));
    // Layer::Overlay, not Top: measured directly, a Layer::Top bar was fully hidden
    // whenever a window went fullscreen (visible with the same window un-fullscreened,
    // gone with it fullscreen) — wlr-layer-shell renders fullscreen windows above the
    // Top layer, and only Overlay sits above them. Seeing the tab list over fullscreen
    // apps is the whole point of this tool, so Top can't work. (And unlike
    // normandy-hud's panels, which live on the bare desktop, Bottom is wrong too.)
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::None);
    // Anchored to Top+Left+Right so the compositor stretches this to the full output
    // width (resizable(true) above is what lets GTK accept that compositor-driven
    // resize — the same lesson as normandy-hud's clock bar), flush against the top
    // edge with no margin, like a real panel.
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, true);
    // A real exclusive zone, so maximized/tiled windows are laid out below the bar
    // instead of underneath it. The zone only exists while the surface is mapped:
    // hiding the window (fewer than 2 tabs) unmaps it, which releases the space. It is
    // switched to 0 for the brief overlay flash on a one-window desktop (see the D-Bus
    // handler), so that flash never resizes anything.
    window.set_exclusive_zone(TAB_HEIGHT);

    let area = DrawingArea::new();
    area.set_content_height(TAB_HEIGHT);

    let windows: Rc<RefCell<Vec<WindowRecord>>> = Rc::new(RefCell::new(Vec::new()));

    let draw_windows = Rc::clone(&windows);
    area.set_draw_func(move |_area, cr, width, height| {
        draw_tab_bar(cr, width, height, clock_slot, &draw_windows.borrow());
    });

    // Pointer input reaches a layer-shell surface regardless of KeyboardMode (that only
    // gates keyboard focus) — same reasoning normandy-hud's own storage-panel click
    // handling already relies on. tab_at uses the SAME tab_width the draw function just
    // used above, so a click can never disagree with what's on screen about which tab
    // index it landed on.
    let click_windows = Rc::clone(&windows);
    let click = gtk::GestureClick::new();
    click.connect_pressed(move |gesture, _n_press, x, y| {
        // Width comes from the widget the gesture is attached to, not a captured clone of
        // the DrawingArea: the area owns this gesture, so capturing the area in its own
        // gesture's closure would be a reference cycle that keeps a removed bar's widgets
        // alive forever.
        let Some(widget) = gesture.widget() else {
            return;
        };
        let width = widget.width();
        let count = click_windows.borrow().len();
        let Some(index) = tab_at(x, y, width, clock_slot, count) else {
            return;
        };
        let id = click_windows.borrow()[index].id.clone();
        activate_window(&id);
    });
    area.add_controller(click);

    window.set_child(Some(&area));
    window.present();
    // Nothing to show until the first real push arrives — starting hidden avoids a
    // one-frame flash of an empty bar before the KWin script's initial pushState().
    window.set_visible(false);

    let alive = Rc::new(Cell::new(true));
    let clock = Rc::new(RefCell::new(None));
    schedule_clock_redraw(window.clone(), area.clone(), Rc::clone(&alive), Rc::clone(&clock));

    MonitorBar {
        window,
        area,
        windows,
        flash: Rc::new(RefCell::new(None)),
        connector,
        monitor: monitor.cloned(),
        alive,
        clock,
    }
}

/// The most recent push from the KWin script. Kept so a bar built AFTER startup (a monitor
/// hot-plugged in) can show the right thing immediately, instead of sitting hidden until
/// the next window event happens to make the script push again.
struct LastPush {
    fullscreen_outputs: std::collections::HashSet<String>,
    windows: Vec<WindowRecord>,
}

/// State shared by the D-Bus handler (which pushes window lists into every bar) and the
/// monitor-list watcher (which adds and removes bars). Both need the SAME live set of
/// bars, which is why it can't be a fixed Vec moved into one of them any more.
struct Shell {
    app: Application,
    clock_slot: f64,
    bars: RefCell<Vec<MonitorBar>>,
    last_push: RefCell<Option<LastPush>>,
    /// How many times in a row sync_monitors has re-armed itself waiting for a monitor's
    /// connector name to appear (see sync_monitors); reset once every monitor has one.
    name_retries: Cell<u8>,
    /// Set when this process runs inside Hyprland: the window list then comes from Hyprland's
    /// sockets (hy3 tab groups, see hypr.rs) instead of from the KWin script.
    hypr: Option<hypr::Hypr>,
    /// The session-bus connection once the service name is owned, to emit VisibilityChanged.
    bus: RefCell<Option<gio::DBusConnection>>,
    /// Whether any bar was visible after the last push (what VisibilityChanged last said).
    visible: Cell<bool>,
    /// Holds the application open. sync_monitors can destroy every bar before it builds the
    /// fallback bar (all monitors unplugged), and GtkApplication quits when its last window
    /// goes; the hold keeps it alive until teardown releases it.
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    /// False once torn down: a pending sync_monitors retry (idle or 300 ms timer) then does nothing.
    active: Cell<bool>,
    /// The monitors-changed handler on GDK's monitor list, disconnected by teardown.
    monitors_handler: RefCell<Option<glib::SignalHandlerId>>,
    /// The registered UpdateWindows/IsVisible object, unregistered by teardown.
    dbus_object: RefCell<Option<gio::RegistrationId>>,
    /// The Hyprland source's 100 ms poll, removed by teardown (None on KWin).
    hypr_poll: RefCell<Option<glib::SourceId>>,
    /// Tells the Hyprland event thread to end (it notices on its next event or reconnect).
    hypr_stop: Arc<AtomicBool>,
    /// Whether this module loaded the KWin script (so teardown unloads it).
    kwin_loaded: Cell<bool>,
}

/// The tab bar module. `start` it once; `stop` removes everything and gives the service name back.
pub struct TabBarModule {
    app: Application,
    owner: RefCell<Option<gio::OwnerId>>,
    running: RefCell<Option<Rc<Shell>>>,
    /// Called once the guard name was refused (another copy runs the tab bar), so a standalone program can quit.
    on_refused: RefCell<Option<Box<dyn Fn()>>>,
    stopped: Cell<bool>,
}

impl TabBarModule {
    /// Asks for the guard name; the bars appear once it is granted (usually within milliseconds).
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
            move |connection, name| {
                if let Some(m) = acquired.upgrade() {
                    m.run(connection, name);
                }
            },
            move |_connection, name| {
                let Some(m) = lost.upgrade() else { return };
                let was_running = m.running.borrow().is_some();
                m.teardown();
                if was_running {
                    eprintln!("normandy-tabbar: lost the name {name}; the tab bar stopped");
                } else if !m.stopped.get() {
                    eprintln!("normandy-tabbar: {name} is taken, another copy runs the tab bar; staying off");
                    if let Some(f) = m.on_refused.borrow().as_ref() {
                        f();
                    }
                }
            },
        );
        *module.owner.borrow_mut() = Some(owner);
        module
    }

    /// What to do if another copy already runs the tab bar (the standalone program quits).
    pub fn on_refused(&self, f: impl Fn() + 'static) {
        *self.on_refused.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    /// Removes the bars, the KWin script and every timer, and gives the name back (so another copy can take over).
    pub fn stop(&self) {
        self.stopped.set(true);
        self.teardown();
        if let Some(owner) = self.owner.borrow_mut().take() {
            gio::bus_unown_name(owner);
        }
    }

    /// Runs once the name is owned: registers the D-Bus object, builds the bars, and only then starts the window source
    /// (the KWin script's first push must find the object already there).
    fn run(self: &Rc<Self>, connection: gio::DBusConnection, name: &str) {
        if self.running.borrow().is_some() || self.stopped.get() {
            return;
        }
        let shell = Rc::new(Shell {
            app: self.app.clone(),
            clock_slot: measure_clock_slot(),
            bars: RefCell::new(Vec::new()),
            last_push: RefCell::new(None),
            name_retries: Cell::new(0),
            hypr: hypr::Hypr::detect(),
            bus: RefCell::new(Some(connection)),
            visible: Cell::new(false),
            hold: RefCell::new(Some(self.app.hold())),
            active: Cell::new(true),
            monitors_handler: RefCell::new(None),
            dbus_object: RefCell::new(None),
            hypr_poll: RefCell::new(None),
            hypr_stop: Arc::new(AtomicBool::new(false)),
            kwin_loaded: Cell::new(false),
        });
        // Stored first, so a failure further down is still cleaned up by teardown.
        *self.running.borrow_mut() = Some(Rc::clone(&shell));

        register_dbus_object(&shell);
        sync_monitors(&shell);

        // GDK's monitor list is a live ListModel: it fires items-changed whenever an output is
        // added or removed after startup. The (position, removed, added) numbers are ignored
        // on purpose — sync_monitors re-reads the whole list and diffs it against the bars
        // that already exist, so a burst of changes (or one arriving out of order) can't
        // leave the bar set out of step with the real monitors.
        let display = gdk::Display::default().expect("a Wayland display");
        let watcher = Rc::clone(&shell);
        let id = display.monitors().connect_items_changed(move |_model, _position, _removed, _added| {
            sync_monitors(&watcher);
        });
        *shell.monitors_handler.borrow_mut() = Some(id);

        if shell.hypr.is_some() {
            eprintln!("acquired bus name {name}, reading hy3 tab groups from Hyprland");
            start_hypr_source(Rc::clone(&shell));
        } else {
            eprintln!("acquired bus name {name}, starting KWin watcher script");
            shell.kwin_loaded.set(load_kwin_script());
        }
    }

    fn teardown(&self) {
        let Some(shell) = self.running.borrow_mut().take() else { return };
        shell.active.set(false);
        // Nothing was loaded into KWin when the source is Hyprland.
        if shell.kwin_loaded.replace(false) {
            unload_kwin_script();
        }
        shell.hypr_stop.store(true, Ordering::SeqCst);
        if let Some(id) = shell.hypr_poll.borrow_mut().take() {
            id.remove();
        }
        if let (Some(id), Some(display)) = (shell.monitors_handler.borrow_mut().take(), gdk::Display::default()) {
            display.monitors().disconnect(id);
        }
        if let (Some(id), Some(connection)) = (shell.dbus_object.borrow_mut().take(), shell.bus.borrow().as_ref()) {
            let _ = connection.unregister_object(id);
        }
        *shell.bus.borrow_mut() = None;
        let bars: Vec<MonitorBar> = shell.bars.borrow_mut().drain(..).collect();
        for bar in bars {
            remove_bar(bar);
        }
        // Released last: until the bars are gone, the hold keeps the application from quitting mid-teardown.
        shell.hold.borrow_mut().take();
    }
}

/// Brings the set of bars in line with GDK's CURRENT monitor list: builds a bar for every
/// connector that has none, drops bars whose connector has gone, and rebuilds a bar when
/// GDK now reports a different monitor object under the same connector name (an unplug and
/// replug of the same port — the old surface's output no longer exists even though the
/// name matches). Called once at startup and again on every change to the list, which is
/// what lets a monitor hot-plugged after startup get a bar without a restart.
fn sync_monitors(shell: &Rc<Shell>) {
    // A retry queued before the module was torn down must not build bars again.
    if !shell.active.get() {
        return;
    }
    let Ok(mut bars) = shell.bars.try_borrow_mut() else {
        // Re-entered while a bar was being built or removed (a GTK call made below
        // dispatched another monitor-list change). Run again from the main loop once this
        // call has finished, rather than panicking on the RefCell.
        let again = Rc::clone(shell);
        glib::idle_add_local_once(move || sync_monitors(&again));
        return;
    };

    let display = gdk::Display::default().expect("a Wayland display");
    let model = display.monitors();
    let mut current: Vec<(String, gdk::Monitor)> = Vec::new();
    let mut unnamed = false;
    for i in 0..model.n_items() {
        let Some(monitor) = model.item(i).and_then(|o| o.downcast::<gdk::Monitor>().ok()) else {
            continue;
        };
        // Confirmed empirically to match KWin's own per-window w.output.name exactly
        // (both "eDP-1" and "HDMI-A-1" on this machine's real two-monitor session) —
        // that's the whole basis for filtering each bar's windows by this string.
        let Some(connector) = monitor.connector() else {
            unnamed = true;
            continue;
        };
        let connector = connector.to_string();
        // At most one bar per connector, ever — enforced here rather than trusted from the
        // list alone. GDK's monitor list can carry a transient duplicate entry for the
        // same physical output across a hotplug/reconfigure event (the old entry not yet
        // removed while a new one for the same connector has already been added); without
        // this, that would build two full bar+click+flash instances both bound to the same
        // monitor, each independently fighting over exclusive-zone/visibility state for it.
        if current.iter().any(|(c, _)| *c == connector) {
            eprintln!("warning: monitor list reported connector {connector:?} more than once — skipping the duplicate, keeping the first bar built for it");
            continue;
        }
        current.push((connector, monitor));
    }

    // A monitor might appear in the list a moment before its connector name does (assumed,
    // not verified: GDK may hold the monitor back until it has one). Skipping it silently
    // would leave that output with no bar until the next list change, so look again
    // shortly — bounded, so a monitor that never reports a name (the no-connector-info
    // fallback below) can't keep this timer firing forever.
    let waiting_for_names = unnamed && shell.name_retries.get() < 5;
    if waiting_for_names {
        shell.name_retries.set(shell.name_retries.get() + 1);
        let again = Rc::clone(shell);
        glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || sync_monitors(&again));
    } else if !unnamed {
        shell.name_retries.set(0);
    }

    // Drop bars that match nothing current. The no-monitor-info fallback bar (no monitor
    // object) is kept only while NO monitor has a name; once a real connector shows up it
    // is replaced by a real per-monitor bar.
    let mut kept = Vec::new();
    for bar in bars.drain(..) {
        let still_there = if bar.monitor.is_none() {
            current.is_empty()
        } else {
            current.iter().any(|(c, m)| *c == bar.connector && bar.monitor.as_ref() == Some(m))
        };
        if still_there {
            kept.push(bar);
        } else {
            remove_bar(bar);
        }
    }
    *bars = kept;

    for (connector, monitor) in &current {
        if bars.iter().any(|b| b.connector == *connector) {
            continue;
        }
        let bar = build_bar(&shell.app, Some(monitor), connector.clone(), shell.clock_slot);
        show_last_push(shell, &bar);
        bars.push(bar);
    }

    if bars.is_empty() && !waiting_for_names {
        // No monitor reported a connector name — hasn't happened on this machine's real
        // session (both outputs did), but rather than building nothing at all, fall back
        // to one bar on whichever output the compositor picks, matching every window
        // regardless of its own output field (see windows_for).
        let bar = build_bar(&shell.app, None, String::new(), shell.clock_slot);
        show_last_push(shell, &bar);
        bars.push(bar);
    }
}

/// Gives every bar one new window list (from the KWin script or from Hyprland), remembers it
/// for bars built later, and tells the session bus when "is any bar showing" changed. Shared
/// by both sources so they behave identically.
fn apply_push(
    shell: &Shell,
    switched: bool,
    fullscreen_outputs: std::collections::HashSet<String>,
    windows: Vec<WindowRecord>,
) {
    for bar in shell.bars.borrow().iter() {
        update_bar(bar, switched, &fullscreen_outputs, &windows);
    }
    // WM_TAB_DEBUG=1: say what arrived and what each bar decided (for finding out why no bar shows).
    if std::env::var_os("WM_TAB_DEBUG").is_some() {
        let list: Vec<String> = windows
            .iter()
            .map(|w| format!("{}|{}|{}|{:?}", w.output, w.id, if w.active { "ACTIVE" } else { "-" }, w.caption))
            .collect();
        let bars: Vec<String> = shell
            .bars
            .borrow()
            .iter()
            .map(|b| format!("{:?}={}", b.connector, if b.window.is_visible() { "shown" } else { "hidden" }))
            .collect();
        eprintln!("push: switched={switched} fullscreen={fullscreen_outputs:?} windows={list:?} bars={bars:?}");
    }
    // Remembered so a bar built later (monitor hot-plug) can replay it.
    *shell.last_push.borrow_mut() = Some(LastPush { fullscreen_outputs, windows });
    emit_visibility(shell);
}

/// Emits VisibilityChanged(b) when the answer to "is any bar showing" has changed since the
/// last time. The normandy shell listens for this to hide its clock-only panel while this
/// bar (which has its own clock) is up.
fn emit_visibility(shell: &Shell) {
    let visible = shell.bars.borrow().iter().any(|b| b.window.is_visible());
    if shell.visible.replace(visible) == visible {
        return;
    }
    if let Some(connection) = shell.bus.borrow().as_ref() {
        if let Err(e) = connection.emit_signal(None, DBUS_PATH, DBUS_IFACE, "VisibilityChanged", Some(&(visible,).to_variant())) {
            eprintln!("warning: could not emit VisibilityChanged: {e}");
        }
    }
}

/// Hyprland as the source: a thread watches Hyprland's event socket and the main loop
/// re-reads the window list (100 ms poll of a flag, so a burst of events costs one read).
fn start_hypr_source(shell: Rc<Shell>) {
    let Some(hypr) = shell.hypr.clone() else { return };
    let dirty = Arc::new(AtomicBool::new(true));
    let switched = Arc::new(AtomicBool::new(false));
    hypr.watch(Arc::clone(&dirty), Arc::clone(&switched), Arc::clone(&shell.hypr_stop));
    let holder = Rc::clone(&shell);
    let poll = glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        if dirty.swap(false, Ordering::SeqCst) {
            let was_switched = switched.swap(false, Ordering::SeqCst);
            let snapshot = hypr.snapshot();
            let windows = snapshot
                .tabs
                .into_iter()
                .map(|t| WindowRecord { id: t.address, caption: t.title, active: t.active, output: t.output })
                .collect();
            apply_push(&shell, was_switched, snapshot.fullscreen_outputs, windows);
        }
        glib::ControlFlow::Continue
    });
    *holder.hypr_poll.borrow_mut() = Some(poll);
}

/// Brings a freshly built bar up to date with the most recent KWin push, if there has been
/// one — otherwise it would sit hidden until the next window event made the script push.
fn show_last_push(shell: &Shell, bar: &MonitorBar) {
    if let Some(last) = shell.last_push.borrow().as_ref() {
        update_bar(bar, false, &last.fullscreen_outputs, &last.windows);
    }
}

/// Tears one bar down: stops its clock timer, cancels any pending flash (its closure holds
/// a clone of the window), and destroys the surface.
fn remove_bar(bar: MonitorBar) {
    bar.alive.set(false);
    if let Some(id) = bar.clock.borrow_mut().take() {
        id.remove();
    }
    if let Some(id) = bar.flash.borrow_mut().take() {
        id.remove();
    }
    bar.window.destroy();
}

/// `bar`'s own slice of `all` — every window if this bar is the no-monitor-info
/// fallback (connector == ""), otherwise only the ones on its own output.
fn windows_for(bar: &MonitorBar, all: &[WindowRecord]) -> Vec<WindowRecord> {
    if bar.connector.is_empty() {
        all.to_vec()
    } else {
        all.iter().filter(|w| w.output == bar.connector).cloned().collect()
    }
}

/// Gives one bar its own slice of a push and applies its own visibility/flash state from
/// it — shared by the D-Bus handler (every push, every bar) and show_last_push (one new
/// bar, replaying the last push), so the two can't drift apart.
fn update_bar(
    bar: &MonitorBar,
    switched: bool,
    fullscreen_outputs: &std::collections::HashSet<String>,
    all: &[WindowRecord],
) {
    let filtered = windows_for(bar, all);
    let count = filtered.len();
    *bar.windows.borrow_mut() = filtered;
    // The no-monitor-info fallback bar (connector == "") shows every window regardless of
    // output, so it hides for a fullscreen window on ANY output, matching that same
    // "treat every output as one" fallback semantics rather than checking a connector
    // string it was never actually bound to.
    let has_fullscreen = if bar.connector.is_empty() {
        !fullscreen_outputs.is_empty()
    } else {
        fullscreen_outputs.contains(&bar.connector)
    };
    apply_bar_state(bar, switched, count, has_fullscreen);
    bar.area.queue_draw();
}

/// Applies one bar's visibility/exclusive-zone/flash state from its OWN window count —
/// unchanged logic from the single-bar version, just per-bar now so e.g. a monitor with
/// 2 windows can stay a persistent bar while another monitor on the same desktop, with 1
/// window, flashes or stays hidden independently.
fn apply_bar_state(bar: &MonitorBar, switched: bool, count: usize, has_fullscreen: bool) {
    if has_fullscreen {
        // A fullscreen window (a game, a video player, ...) is up on this monitor right
        // now — checked ahead of every other case, unconditionally, overriding even a
        // pending flash: Layer::Overlay was chosen specifically so this bar sits ABOVE
        // fullscreen windows (needed so it isn't hidden behind one the way Layer::Top
        // would be), which is exactly why it has to police this itself instead of
        // relying on the compositor to hide it — nothing does that automatically here.
        if let Some(id) = bar.flash.borrow_mut().take() {
            id.remove();
        }
        bar.window.set_visible(false);
        return;
    }
    if count >= 2 {
        // Normal persistent bar: reserves its space so windows sit below it.
        if let Some(id) = bar.flash.borrow_mut().take() {
            id.remove();
        }
        bar.window.set_exclusive_zone(TAB_HEIGHT);
        bar.window.set_visible(true);
    } else if switched && count == 1 {
        // Just switched to a desktop with a single window on THIS monitor: show the bar
        // briefly as a pure overlay (zone 0, so nothing is resized) instead of reserving
        // space and then giving it back.
        if let Some(id) = bar.flash.borrow_mut().take() {
            id.remove();
        }
        bar.window.set_exclusive_zone(0);
        bar.window.set_visible(true);
        let hide_window = bar.window.clone();
        let pending = Rc::clone(&bar.flash);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(FLASH_MS), move || {
            // Clear the slot first: the source has already fired, so a later remove()
            // on this id would be an error.
            pending.borrow_mut().take();
            hide_window.set_visible(false);
        });
        *bar.flash.borrow_mut() = Some(id);
    } else if bar.flash.borrow().is_none() {
        // Ordinary <=1-window state. If a flash is still pending (e.g. the window
        // activation that follows a desktop switch), leave it up.
        bar.window.set_visible(false);
    }
}

/// Width of the reserved clock slot at the right edge, measured from the WIDEST possible
/// reading ("12:59 PM") rather than the current one, so the reservation — and therefore
/// where the tabs end — never shifts as the digits change. Needs only a throwaway Cairo
/// context (text metrics don't depend on which surface they're measured on), computed
/// once in main() after the font is registered and threaded through everywhere both
/// draw_tab_bar and the click handler need it, so the two can never disagree about where
/// the clock ends and the tabs begin.
fn measure_clock_slot() -> f64 {
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1).unwrap();
    let cr = Context::new(&surface).unwrap();
    cr.select_font_face("Slider", FontSlant::Normal, FontWeight::Normal);
    cr.set_font_size(TAB_FONT_SIZE);
    let widest = cr.text_extents(CLOCK_WIDEST).map(|e| e.width()).unwrap_or(48.0);
    widest + CLOCK_PAD * 2.0
}

/// Width of a single tab when `count` of them split the space left over after the clock
/// slot — shared by draw_tab_bar (to draw them) and the click handler (to hit-test them),
/// so a click can never land on a tab index the drawing disagrees about.
fn tab_width(width: i32, clock_slot: f64, count: usize) -> f64 {
    let n = count.max(1) as f64;
    let tabs_w = width as f64 - clock_slot;
    (tabs_w - TAB_GAP * (n - 1.0)) / n
}

/// Which tab index (if any) contains local point (x, y) — used by the click handler.
/// `y` only needs to be within the bar's own height, which the caller already guarantees
/// by construction (this is a DrawingArea exactly TAB_HEIGHT tall), so it's unused here;
/// kept as a parameter anyway so the hit-test reads the same shape as a real rect test
/// rather than implicitly assuming the whole column always counts.
fn tab_at(x: f64, _y: f64, width: i32, clock_slot: f64, count: usize) -> Option<usize> {
    if count == 0 || x >= width as f64 - clock_slot {
        return None;
    }
    let tab_w = tab_width(width, clock_slot, count);
    let index = (x / (tab_w + TAB_GAP)) as usize;
    (index < count).then_some(index)
}

fn draw_tab_bar(cr: &Context, width: i32, height: i32, clock_slot: f64, windows: &[WindowRecord]) {
    let _ = cr.save();
    set_source(cr, COLOR_DARK, 0.85);
    cr.rectangle(0.0, 0.0, width as f64, height as f64);
    let _ = cr.fill();
    let _ = cr.restore();

    let clock = clock_text();
    // Clock is always plain ASCII (font_for_char classifies every character in it as
    // Slider), so font_runs for it is trivially one run — measuring it directly here is
    // just avoiding a redundant call, not a special case.
    cr.select_font_face("Slider", FontSlant::Normal, FontWeight::Normal);
    cr.set_font_size(TAB_FONT_SIZE);
    let clock_w = cr.text_extents(&clock).map(|e| e.width()).unwrap_or(0.0);
    draw_text(
        cr,
        &clock,
        width as f64 - CLOCK_PAD - clock_w / 2.0,
        height as f64 / 2.0,
        TAB_FONT_SIZE,
        COLOR_FONT,
    );

    // i3-style: the tabs split ALL the remaining width equally (2 tabs = half each, 3 = a
    // third each, ...), computed from the real surface width the draw function is given,
    // since the compositor sets it.
    let tab_w = tab_width(width, clock_slot, windows.len());
    for (i, w) in windows.iter().enumerate() {
        let x = i as f64 * (tab_w + TAB_GAP);
        draw_tab(cr, x, 0.0, tab_w, height as f64, &w.caption, w.active);
    }
}

fn draw_tab(cr: &Context, x: f64, y: f64, w: f64, h: f64, caption: &str, active: bool) {
    let _ = cr.save();

    let (fill, text_color) = if active {
        (COLOR_DOWNLOAD, COLOR_DARK)
    } else {
        (COLOR_ROUND, COLOR_FONT)
    };
    let fill_alpha = if active { 1.0 } else { 0.25 };

    rounded_rect(cr, x + 0.5, y + 1.0, w - 1.0, h - 2.0, 4.0);
    set_source(cr, fill, fill_alpha);
    let _ = cr.fill_preserve();
    set_source(cr, fill, 1.0);
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    let label = fit_label(cr, caption, w - 10.0, TAB_FONT_SIZE);
    draw_text(cr, &label, x + w / 2.0, y + h / 2.0, TAB_FONT_SIZE, text_color);

    let _ = cr.restore();
}

/// Which font to draw a character with. Cairo's "toy" font API (select_font_face, used
/// throughout this file) picks ONE face for a whole string and does not fall back per-
/// glyph the way Pango does — so a caption mixing scripts (real: a browser tab with a
/// Japanese video title, a chat window with Arabic text, alongside Slider's Latin-only
/// coverage) needs to be split into per-script runs and each drawn with its own family,
/// or the characters Slider can't cover show as empty "tofu" boxes — seen directly on
/// this machine's own live YouTube tab title. Classified by Unicode block rather than by
/// querying real glyph coverage (which would need dropping to FreeType): Slider is a
/// Latin-only display font, so this only needs to catch the two block families that
/// actually show up in real window titles and aren't Latin — Arabic and CJK/Hangul —
/// both confirmed installed on this machine (`fc-list | grep -i "noto sans arabic\|noto
/// sans cjk"`), not assumed.
///
/// What this does NOT fix: Arabic is right-to-left and contextually shaped (letters join
/// into different forms depending on their neighbors) — real text shaping, which needs
/// HarfBuzz/Pango, not the toy API this whole file is built on. Verified directly: a
/// rendered Arabic caption shows the correct glyph shapes (no more tofu), but in logical
/// left-to-right character order rather than visual right-to-left, i.e. readable to
/// someone who can piece it together, not correct. That's a real, separate limitation
/// from what was asked ("real glyphs instead of empty squares"), not silently claimed
/// fixed alongside it.
fn font_for_char(c: char) -> &'static str {
    match c as u32 {
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            "Noto Sans Arabic"
        }
        0x3000..=0x303F | 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF => {
            "Noto Sans CJK JP"
        }
        _ => "Slider",
    }
}

/// Splits `text` into maximal runs that each want one font (see font_for_char),
/// preserving order and byte ranges — e.g. an English title glued to an untranslated
/// Japanese one becomes [("...Latin part...", "Slider"), ("...CJK part...", "Noto Sans
/// CJK JP")]. Used by both draw_text (to actually draw each run in its own font) and
/// measure_text_width (fit_label's truncation needs the SAME per-run widths — measuring
/// a mixed-script string as if it were all Slider would give a meaningless number for
/// the non-Slider portion, since Slider's .notdef glyph's advance width isn't the real
/// character's).
fn font_runs(text: &str) -> Vec<(&str, &'static str)> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut current: Option<&'static str> = None;
    for (i, c) in text.char_indices() {
        let font = font_for_char(c);
        match current {
            Some(cf) if cf == font => {}
            Some(cf) => {
                runs.push((&text[start..i], cf));
                start = i;
                current = Some(font);
            }
            None => current = Some(font),
        }
    }
    if let Some(cf) = current {
        runs.push((&text[start..], cf));
    }
    runs
}

fn measure_text_width(cr: &Context, text: &str, size: f64) -> f64 {
    font_runs(text)
        .into_iter()
        .map(|(run, font)| {
            cr.select_font_face(font, FontSlant::Normal, FontWeight::Normal);
            cr.set_font_size(size);
            cr.text_extents(run).map(|e| e.width()).unwrap_or(0.0)
        })
        .sum()
}

/// Rounded rectangle via four arcs. new_sub_path() before the first arc is required —
/// without it Cairo connects the arc to whatever path point is left over from the
/// previous draw call, producing a stray line across the shape (the exact bug
/// normandy-hud's own round meter hit and fixed the same way).
fn rounded_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
    cr.close_path();
}

/// Truncates `text` (adding "…" if needed) to fit `max_width` at the given size — same
/// measure-with-real-metrics approach as normandy-hud's fit_label, since Cairo text
/// width can't be guessed reliably from character count alone. Uses measure_text_width
/// (per-script-run, see font_runs), not a single text_extents call on the whole string:
/// a mixed-script caption measured as if it were all one font would size the non-Slider
/// portion wrong.
fn fit_label(cr: &Context, text: &str, max_width: f64, size: f64) -> String {
    if measure_text_width(cr, text, size) <= max_width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate: String = chars.iter().collect::<String>() + "\u{2026}";
        if measure_text_width(cr, &candidate, size) <= max_width {
            return candidate;
        }
    }
    "\u{2026}".to_string()
}

/// Draws `text` centered on (cx, cy), one script run at a time (see font_runs) so a
/// mixed-script caption gets each part drawn in a font that actually has its glyphs,
/// instead of Slider's tofu boxes for anything outside Latin. Each run keeps its own
/// vertical centering around the same cy (via its own extents), which is just applying
/// the original single-font centering math per run rather than something new — different
/// fonts having different metrics at the "same" pixel size doesn't need special handling
/// beyond that, since every run is still centered on the one shared line.
fn draw_text(cr: &Context, text: &str, cx: f64, cy: f64, size: f64, color: Rgb) {
    let _ = cr.save();
    set_source(cr, color, 1.0);

    let runs = font_runs(text);
    let mut widths = Vec::with_capacity(runs.len());
    let mut total_width = 0.0;
    for &(run, font) in &runs {
        cr.select_font_face(font, FontSlant::Normal, FontWeight::Normal);
        cr.set_font_size(size);
        let w = cr.text_extents(run).map(|e| e.width()).unwrap_or(0.0);
        widths.push(w);
        total_width += w;
    }

    let mut x = cx - total_width / 2.0;
    for (&(run, font), &w) in runs.iter().zip(&widths) {
        cr.select_font_face(font, FontSlant::Normal, FontWeight::Normal);
        cr.set_font_size(size);
        if let Ok(extents) = cr.text_extents(run) {
            let draw_x = x - extents.x_bearing();
            let draw_y = cy - extents.height() / 2.0 - extents.y_bearing();
            cr.move_to(draw_x, draw_y);
            let _ = cr.show_text(run);
        }
        x += w;
    }

    let _ = cr.restore();
}

fn set_source(cr: &Context, rgb: Rgb, alpha: f64) {
    cr.set_source_rgba(rgb.0 as f64 / 255.0, rgb.1 as f64 / 255.0, rgb.2 as f64 / 255.0, alpha);
}

/// Registers the module's D-Bus object on the connection that owns the service name (must
/// be live before the KWin script's very first push, or that first call goes nowhere);
/// only afterwards does the module tell KWin to load and run watch.js. The reverse order —
/// loading the script first — would race: the script's own immediate startup push could
/// fire before this object exists to receive it.
fn register_dbus_object(shell: &Rc<Shell>) {
    let Some(connection) = shell.bus.borrow().clone() else { return };
    let introspection_xml = format!(
        r#"<node>
  <interface name="{DBUS_IFACE}">
    <method name="UpdateWindows">
      <arg type="s" name="payload" direction="in"/>
    </method>
    <method name="IsVisible">
      <arg type="b" name="visible" direction="out"/>
    </method>
    <signal name="VisibilityChanged">
      <arg type="b" name="visible"/>
    </signal>
  </interface>
</node>"#
    );
    let node_info = gio::DBusNodeInfo::for_xml(&introspection_xml).expect("valid introspection XML");
    let interface_info = node_info
        .lookup_interface(DBUS_IFACE)
        .expect("interface present in the XML it was just parsed from");

    // One push updates every bar: each gets its own slice of the same window list (see
    // windows_for) and applies its own visibility/flash state from its own count, so one
    // monitor's bar can stay persistent while another's flashes or stays hidden. The set
    // of bars is read from `shell` at each push, not captured once, so bars added or
    // removed by a monitor hot-plug are picked up automatically.
    let method_shell = Rc::clone(shell);
    let result = connection
        .register_object(DBUS_PATH, &interface_info)
        .method_call(move |_conn, _sender, _path, _iface, method, params, invocation| {
            match method {
                "UpdateWindows" => {
                    // The KWin script's push. (On Hyprland nothing sends this.)
                    let (payload,): (String,) = params.get().unwrap_or_default();
                    let (switched, fullscreen_outputs, parsed) = parse_payload(&payload);
                    apply_push(&method_shell, switched, fullscreen_outputs, parsed);
                    invocation.return_value(None);
                }
                "IsVisible" => {
                    let visible = method_shell.bars.borrow().iter().any(|b| b.window.is_visible());
                    invocation.return_value(Some(&(visible,).to_variant()));
                }
                _ => invocation.return_error(
                    gio::DBusError::UnknownMethod,
                    "only UpdateWindows and IsVisible are implemented",
                ),
            }
        })
        .build();
    match result {
        Ok(id) => *shell.dbus_object.borrow_mut() = Some(id),
        Err(e) => eprintln!("failed to register D-Bus object: {e}"),
    }
}

/// Calls into KWin's own org.kde.kwin.Scripting D-Bus interface directly (over the same
/// session bus connection machinery gio already gives us for hosting our own service)
/// rather than shelling out to qdbus6 — avoids depending on that specific CLI being
/// installed just to make one D-Bus call this process can make itself.
///
/// Returns whether the script was started, so the module knows to unload it when it stops.
fn load_kwin_script() -> bool {
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        eprintln!("warning: could not connect to session bus to load KWin script");
        return false;
    };
    let args = (KWIN_SCRIPT_PATH, KWIN_SCRIPT_PLUGIN_NAME);
    let result = connection.call_sync(
        Some("org.kde.KWin"),
        "/Scripting",
        "org.kde.kwin.Scripting",
        "loadScript",
        Some(&args.to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    );
    let script_id: i32 = match result {
        Ok(reply) => match reply.get::<(i32,)>() {
            Some((id,)) => id,
            None => {
                eprintln!("warning: unexpected reply shape from KWin loadScript");
                return false;
            }
        },
        Err(e) => {
            eprintln!("warning: KWin loadScript failed: {e}");
            return false;
        }
    };

    let path = format!("/Scripting/Script{script_id}");
    if let Err(e) = connection.call_sync(
        Some("org.kde.KWin"),
        &path,
        "org.kde.kwin.Script",
        "run",
        None,
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    ) {
        eprintln!("warning: KWin script run() failed: {e}");
    }
    true
}

fn unload_kwin_script() {
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return;
    };
    let args = (KWIN_SCRIPT_PLUGIN_NAME,);
    let _ = connection.call_sync(
        Some("org.kde.KWin"),
        "/Scripting",
        "org.kde.kwin.Scripting",
        "unloadScript",
        Some(&args.to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    );
}

/// KWin's internalId always stringifies as a QUuid: "{8-4-4-4-12 hex}", 38 characters —
/// confirmed empirically (both plain string concatenation and an explicit String() gave
/// the identical braced, lowercase form). Requiring exactly that shape is both a
/// correctness guard (refuse to act on something that isn't really an id) and the
/// complete escaping story for embedding it in the generated activation script below:
/// every byte is checked to be a hex digit or one of the fixed separator positions, so a
/// string that passes this can't contain a quote, backslash, or newline to begin with.
fn looks_like_kwin_uuid(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 38
        && b[0] == b'{'
        && b[37] == b'}'
        && [9, 14, 19, 24].iter().all(|&i| b[i] == b'-')
        && b.iter().enumerate().all(|(i, &c)| matches!(i, 0 | 9 | 14 | 19 | 24 | 37) || c.is_ascii_hexdigit())
}

static ACTIVATE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Activates the window with this internalId, by loading a tiny, single-purpose KWin
/// script that finds it and sets it active, then unloading that script — the same
/// loadScript/run/unloadScript machinery watch.js itself is started and stopped with,
/// just fired per click instead of once at startup.
///
/// This is the only viable channel, confirmed empirically: KWin scripts have no way to
/// receive anything from outside once running (callDBus's callback is a one-shot
/// method-reply handler, not a signal subscription — an external `gdbus emit` matching
/// its registration never fired it, even with the probe script kept alive the same way
/// watch.js stays alive via a connected workspace signal) and no setTimeout/setInterval
/// to poll with either (typeof both is "undefined" in KWin's JS engine) — so watch.js
/// itself cannot be turned into this bridge. run() blocks until the script's own
/// top-level code has finished (timed a deliberate 50-million-iteration busy-loop
/// script: both its log lines appeared, and the run() D-Bus call itself did not return,
/// until the loop was done), so unloading immediately after run() returns is safe.
///
/// Two dead ends hit while confirming that, worth knowing about if this ever looks
/// broken again: (1) calling run() twice on the same already-run script silently does
/// nothing the second time — every retry here has to be a genuinely fresh loadScript
/// under a fresh plugin name, which the counter below guarantees. (2) checking success
/// via a SEPARATE probe script run afterward is unreliable on a real desktop: between
/// the activation and the check, something as mundane as the terminal a test command was
/// typed into regaining input focus looks identical to the activation "not sticking".
/// The only clean check is the activated window's own .active flag read inside the SAME
/// script, immediately after the assignment — confirmed true that way, with zero delay
/// before the following unloadScript call.
pub fn activate_window(id: &str) {
    // Hyprland addresses ("0x...") come from the Hyprland source (hypr.rs) and are focused
    // over its socket; everything else is a KWin id.
    if id.starts_with("0x") {
        match hypr::Hypr::detect() {
            Some(hypr) => hypr.activate(id),
            None => eprintln!("warning: no Hyprland to focus window {id}"),
        }
        return;
    }
    if !looks_like_kwin_uuid(id) {
        eprintln!("warning: refusing to activate window with unexpected id shape: {id:?}");
        return;
    }
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        eprintln!("warning: could not connect to session bus to activate window");
        return;
    };

    // Safe to embed `id` directly: looks_like_kwin_uuid already proved every byte in it
    // is a hex digit or one of the brace/dash positions.
    let script = format!(
        "var id = \"{id}\";\n\
         var all = workspace.windowList();\n\
         for (var i = 0; i < all.length; i++) {{\n\
         \x20   if (String(all[i].internalId) === id) {{\n\
         \x20       workspace.activeWindow = all[i];\n\
         \x20       break;\n\
         \x20   }}\n\
         }}\n"
    );
    let n = ACTIVATE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let script_path = std::env::temp_dir().join(format!("normandy-tabbar-activate-{}-{n}.js", std::process::id()));
    if let Err(e) = std::fs::write(&script_path, &script) {
        eprintln!("warning: could not write activation script: {e}");
        return;
    }
    let plugin_name = format!("io.github.terminus_star.NormandyTabbarActivate{n}");

    let script_path_str = script_path.to_string_lossy();
    let load_args = (script_path_str.as_ref(), plugin_name.as_str());
    let result = connection.call_sync(
        Some("org.kde.KWin"),
        "/Scripting",
        "org.kde.kwin.Scripting",
        "loadScript",
        Some(&load_args.to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    );
    let script_id: i32 = match result.ok().and_then(|r| r.get::<(i32,)>()) {
        Some((script_id,)) => script_id,
        None => {
            eprintln!("warning: KWin loadScript failed while activating a window");
            let _ = std::fs::remove_file(&script_path);
            return;
        }
    };

    let run_path = format!("/Scripting/Script{script_id}");
    if let Err(e) = connection.call_sync(
        Some("org.kde.KWin"),
        &run_path,
        "org.kde.kwin.Script",
        "run",
        None,
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    ) {
        eprintln!("warning: KWin script run() failed while activating a window: {e}");
    }

    // Only removed now, after run() has returned — not right after loadScript, in case
    // KWin reads the file lazily rather than at load time. Not verified either way; this
    // ordering is safe regardless of which it turns out to be.
    let _ = std::fs::remove_file(&script_path);

    let unload_args = (plugin_name.as_str(),);
    let _ = connection.call_sync(
        Some("org.kde.KWin"),
        "/Scripting",
        "org.kde.kwin.Scripting",
        "unloadScript",
        Some(&unload_args.to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    );
}
