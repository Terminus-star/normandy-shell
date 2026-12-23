//! The tab bar as a start/stop module. It runs as its own program (`normandy-tabbar`, src/main.rs) and could be
//! switched on from another program the same way the panel is.
//!
//! Never twice: the module first asks for the D-Bus name `SERVICE` (DO_NOT_QUEUE) and only builds its bars, registers
//! its D-Bus object and loads the KWin script once it owns the name; a second copy finds the name taken, builds nothing
//! and calls the `on_refused` callback.

pub mod hypr;
pub mod switcher;
mod glow;

use gtk::cairo::{Context, FontSlant, FontWeight, Operator};
use gtk::gdk;
use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;
use gtk::prelude::*;
use gtk::{Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use normandy_common::anim;
use normandy_common::tasks::view::{shared_source, TaskView};
use normandy_common::theme;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The KWin script that reports windows to the tab bar: in the repository, or its packaged copy.
fn kwin_script_path() -> String {
    let dev = concat!(env!("CARGO_MANIFEST_DIR"), "/kwin-script/watch.js");
    normandy_common::source_path("tab-indicator/kwin-script/watch.js", dev).to_string_lossy().into_owned()
}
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
/// The interface contract, kept as a file (dbus/): what is registered is exactly what is documented.
const DBUS_XML: &str = include_str!("../dbus/io.github.terminus_star.NormandyTabbar.xml");

// The Alt watcher that normandy-menu (menu/) owns on its existing bus name. It is optional: without it Alt-hold does
// nothing, while the task switcher's SetSwitching still works.
const KEYS_SERVICE: &str = "io.github.terminus_star.NormandyMenu";
const KEYS_PATH: &str = "/io/github/terminus_star/NormandyKeys";
const KEYS_IFACE: &str = "io.github.terminus_star.NormandyKeys";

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

/// The bar's background opacity, unchanged from the flat bar: the active background only changes the colours, never
/// how much of the desktop shows through.
const BAR_ALPHA: f64 = 0.85;

/// The shared palette's tutorial-band colours, read from theme.conf through `common::theme` like `accent` was.
#[derive(Clone, Copy)]
struct ActiveColors {
    band: Rgb,
    glow: Rgb,
    line: Rgb,
}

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

/// The active background's fade tick: ~60 fps, like KWin's own animations.
const ACTIVE_TICK_MS: u64 = 16;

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
    /// The window a task switcher would pick now (SetPending), drawn in the active tab's style instead of the active
    /// tab; "" = none. Only ever set to a window on this bar.
    pending: Rc<RefCell<String>>,
    /// The active background's fade state (glow.rs): on while Alt is held here or a switcher is open on this output.
    active: Rc<RefCell<glow::ActiveBackground>>,
    /// What the last update asked the background to be, kept separately from `active.on`: the safety timeout can
    /// clear `active` without a new source event re-enabling it on the next window push.
    active_desired: Cell<bool>,
    /// A task switcher is open on this output (SetSwitching), one of the two sources of the active background.
    switching_open: Cell<bool>,
    /// The last pushed fullscreen state of this output, so a one-window flash from SetSwitching can respect it.
    has_fullscreen: Cell<bool>,
    /// `active_timeout_ms` from tabbar.conf: the safety clear for both sources.
    active_timeout_ms: u64,
    /// The ticker that fades the background and watches its timeout; None while it is off and fully faded out.
    active_timer: Rc<RefCell<Option<glib::SourceId>>>,
}

fn build_bar(
    app: &Application,
    monitor: Option<&gdk::Monitor>,
    connector: String,
    clock_slot: f64,
    active_colors: ActiveColors,
    active_timeout_ms: u64,
) -> MonitorBar {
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

    let pending: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    let active = Rc::new(RefCell::new(glow::ActiveBackground::new()));
    let draw_windows = Rc::clone(&windows);
    let draw_pending = Rc::clone(&pending);
    let draw_active = Rc::clone(&active);
    area.set_draw_func(move |_area, cr, width, height| {
        draw_tab_bar(
            cr,
            width,
            height,
            clock_slot,
            &draw_windows.borrow(),
            &draw_pending.borrow(),
            draw_active.borrow().level(),
            active_colors,
        );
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
        pending,
        active,
        active_desired: Cell::new(false),
        switching_open: Cell::new(false),
        has_fullscreen: Cell::new(false),
        active_timeout_ms,
        active_timer: Rc::new(RefCell::new(None)),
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
    /// Watches kdeglobals so KDE's animation speed (normandy_common::anim) follows System Settings while the bar runs.
    anim_monitors: RefCell<Vec<gio::FileMonitor>>,
    /// The task-switcher settings of tabbar.conf (read at start; see switcher.rs).
    switcher: switcher::SwitcherConfig,
    /// The shared palette's tutorial-band colours, the active background (theme.conf; the panel reads the same palette).
    active_colors: ActiveColors,
    /// `active_timeout_ms` from tabbar.conf, handed to every bar.
    active_timeout_ms: u64,
    /// `active_on_alt` from tabbar.conf: whether Alt alone may turn the background on.
    active_on_alt: bool,
    /// Alt is currently held down (the normandy-menu watcher; false without it).
    alt_held: Cell<bool>,
    /// The ModifierChanged subscription on the session bus, dropped by teardown.
    keys_subscription: RefCell<Option<gio::SignalSubscription>>,
    /// One task-service view per output whose switcher order follows a Plasma panel (connector, view). Dropping a
    /// view closes it in the task service.
    panel_views: RefCell<Vec<(String, TaskView)>>,
    /// The last order sent with OrderChanged, per output (so it is only sent when it changes).
    orders_sent: RefCell<HashMap<String, Vec<String>>>,
    /// The output of the active window in the last push: what GetOrder("") answers for.
    active_output: RefCell<String>,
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
        let switcher_config = switcher::load_config();
        let palette = theme::load("normandy-tabbar");
        let active_colors = ActiveColors {
            band: Rgb(palette.tip_band.0, palette.tip_band.1, palette.tip_band.2),
            glow: Rgb(palette.tip_glow.0, palette.tip_glow.1, palette.tip_glow.2),
            line: Rgb(palette.tip_line.0, palette.tip_line.1, palette.tip_line.2),
        };
        let active_timeout_ms = switcher_config.active_timeout_ms;
        let active_on_alt = switcher_config.active_on_alt;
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
            anim_monitors: RefCell::new(anim::watch()),
            switcher: switcher_config,
            active_colors,
            active_timeout_ms,
            active_on_alt,
            alt_held: Cell::new(false),
            keys_subscription: RefCell::new(None),
            panel_views: RefCell::new(Vec::new()),
            orders_sent: RefCell::new(HashMap::new()),
            active_output: RefCell::new(String::new()),
        });
        // Stored first, so a failure further down is still cleaned up by teardown.
        *self.running.borrow_mut() = Some(Rc::clone(&shell));

        register_dbus_object(&shell);
        // Optional: without normandy-menu Alt-hold does nothing, but SetSwitching still works.
        start_modifier_watch(&shell);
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
        // Dropping the SignalSubscription unsubscribes.
        shell.keys_subscription.borrow_mut().take();
        *shell.bus.borrow_mut() = None;
        shell.anim_monitors.borrow_mut().clear(); // stops following the animation speed
        shell.panel_views.borrow_mut().clear(); // closes the task-service views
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
        let bar = build_bar(&shell.app, Some(monitor), connector.clone(), shell.clock_slot, shell.active_colors, shell.active_timeout_ms);
        show_last_push(shell, &bar);
        bars.push(bar);
    }

    if bars.is_empty() && !waiting_for_names {
        // No monitor reported a connector name — hasn't happened on this machine's real
        // session (both outputs did), but rather than building nothing at all, fall back
        // to one bar on whichever output the compositor picks, matching every window
        // regardless of its own output field (see windows_for).
        let bar = build_bar(&shell.app, None, String::new(), shell.clock_slot, shell.active_colors, shell.active_timeout_ms);
        show_last_push(shell, &bar);
        bars.push(bar);
    }
    // The set of outputs may have changed, and with it which outputs follow a panel's order (docked or not).
    drop(bars);
    refresh_panel_views(shell);
}

/// The connectors of the current bars (the outputs the tab bar knows; the no-monitor-info fallback bar has none).
fn bar_connectors(shell: &Shell) -> Vec<String> {
    shell.bars.borrow().iter().map(|b| b.connector.clone()).filter(|c| !c.is_empty()).collect()
}

/// Opens, updates or closes the task-service views so that exactly the outputs whose switcher order follows a Plasma
/// panel (switcher.rs, `order_source`) have one, with that panel's options. Without such a panel in the appletsrc, or
/// without a task service, those outputs follow the tab bar instead. Not on Hyprland (no Plasma panels).
fn refresh_panel_views(shell: &Rc<Shell>) {
    if !shell.active.get() || shell.hypr.is_some() {
        return;
    }
    let outputs = bar_connectors(shell);
    let wanted: Vec<String> = outputs
        .iter()
        .filter(|o| switcher::order_source(shell.switcher.order, o, &outputs) == switcher::OrderSource::Panel)
        .cloned()
        .collect();
    let panel = if wanted.is_empty() {
        None
    } else {
        let path = glib::user_config_dir().join("plasma-org.kde.plasma.desktop-appletsrc");
        let found = switcher::panel_tasks(&std::fs::read_to_string(path).unwrap_or_default(), shell.switcher.panel_screen, shell.switcher.panel_edge);
        if found.is_none() {
            eprintln!(
                "normandy-tabbar: no Plasma panel with a task manager on screen {} ({:?}); the switcher follows the tab bar on {wanted:?}",
                shell.switcher.panel_screen, shell.switcher.panel_edge
            );
        }
        found
    };
    {
        let mut views = shell.panel_views.borrow_mut();
        views.retain(|(o, _)| panel.is_some() && wanted.contains(o));
        if let Some(panel) = &panel {
            for output in &wanted {
                let options = switcher::panel_view_options(panel, output);
                if let Some((_, view)) = views.iter().find(|(o, _)| o == output) {
                    view.set_options(options);
                    continue;
                }
                let Some(source) = shared_source() else { break };
                let weak = Rc::downgrade(shell);
                let on_change: Rc<dyn Fn()> = Rc::new(move || {
                    if let Some(shell) = weak.upgrade() {
                        emit_orders(&shell);
                    }
                });
                views.push((output.clone(), TaskView::open(source, "tabbar-switcher", options, on_change)));
            }
        }
    }
    emit_orders(shell);
}

/// GetOrder: the switcher order of `output` ("" = the active window's output), as window ids, leftmost first.
fn order_for(shell: &Shell, output: &str) -> Vec<String> {
    let output = if output.is_empty() { shell.active_output.borrow().clone() } else { output.to_string() };
    if let Some((_, view)) = shell.panel_views.borrow().iter().find(|(o, _)| *o == output) {
        return switcher::panel_order(&view.tasks(), &view.options());
    }
    let last = shell.last_push.borrow();
    let Some(last) = last.as_ref() else { return Vec::new() };
    let pairs: Vec<(&str, &str)> = last.windows.iter().map(|w| (w.id.as_str(), w.output.as_str())).collect();
    switcher::bar_order(&pairs, &output)
}

/// Sends OrderChanged(output, ids) for every output whose order differs from what was last sent, so a switcher can
/// keep a copy and pick a tab without waiting for a reply when Alt+Tab is pressed.
fn emit_orders(shell: &Shell) {
    for output in bar_connectors(shell) {
        let ids = order_for(shell, &output);
        if shell.orders_sent.borrow().get(&output) == Some(&ids) {
            continue;
        }
        if let Some(connection) = shell.bus.borrow().as_ref() {
            if let Err(e) = connection.emit_signal(None, DBUS_PATH, DBUS_IFACE, "OrderChanged", Some(&(output.as_str(), ids.clone()).to_variant())) {
                eprintln!("warning: could not emit OrderChanged: {e}");
            }
        }
        shell.orders_sent.borrow_mut().insert(output, ids);
    }
}

/// SetPending: gives the pending highlight to the bar that shows `id` (if its output follows the tab bar's order) and
/// takes it from every other bar. "" clears it everywhere.
fn set_pending(shell: &Shell, id: &str) {
    let panel_outputs: Vec<String> = shell.panel_views.borrow().iter().map(|(o, _)| o.clone()).collect();
    let wanted = switcher::normalize_id(id);
    for bar in shell.bars.borrow().iter() {
        let on_bar = !id.is_empty()
            && !panel_outputs.contains(&bar.connector)
            && bar.windows.borrow().iter().any(|w| switcher::normalize_id(&w.id) == wanted);
        let new = if on_bar { id.to_string() } else { String::new() };
        if *bar.pending.borrow() != new {
            *bar.pending.borrow_mut() = new;
            bar.area.queue_draw();
        }
    }
}

/// The rule for the active background: one of its two sources is on AND this bar shows 2+ windows. Alt is passed as
/// `alt_target` only for the bar on the active window's output (see `bar_follows_alt`), so it is screen-independent.
fn active_background_wanted(alt_target: bool, switching_open: bool, count: usize) -> bool {
    count >= 2 && (switching_open || alt_target)
}

/// Whether this bar is the one Alt-hold applies to: the output with the active window (the same `active_output` the
/// bar's active tab and GetOrder use), or the no-monitor-info fallback bar. 1 window: the rule in
/// `active_background_wanted` still says no, so holding Alt does nothing there.
fn bar_follows_alt(shell: &Shell, bar: &MonitorBar) -> bool {
    shell.active_on_alt
        && shell.alt_held.get()
        && (bar.connector.is_empty() || bar.connector == *shell.active_output.borrow())
}

/// SetSwitching: the task switcher opened (on) or closed on `output`; the bar on that output follows (its active
/// background, or a one-window flash). "" means the active window's output, like GetOrder. A bar that is hidden draws
/// nothing anyway; its state still follows so a bar that appears while the switcher is open is right. The safety
/// timeout (active_timeout_ms) clears a missed off call.
fn set_switching(shell: &Rc<Shell>, output: &str, on: bool) {
    let output = if output.is_empty() { shell.active_output.borrow().clone() } else { output.to_string() };
    for bar in shell.bars.borrow().iter() {
        // The no-monitor-info fallback bar (connector "") shows every output's windows, so it answers every output.
        if !bar.connector.is_empty() && bar.connector != output {
            continue;
        }
        bar.switching_open.set(on);
        if !bar.has_fullscreen.get() {
            if let Some(flash_for) = switching_flash(on, bar.windows.borrow().len(), anim::ms(FLASH_MS)) {
                show_flash(bar, flash_for);
            }
        }
        refresh_active_background(shell, bar);
    }
}

/// Recomputes one bar's active background from the two sources and its window count. Only a change of the wanted
/// state starts a fade, so a window push does not restart a held Alt's fade or its safety timeout.
fn refresh_active_background(shell: &Rc<Shell>, bar: &MonitorBar) {
    let wanted = active_background_wanted(
        bar_follows_alt(shell, bar),
        bar.switching_open.get(),
        bar.windows.borrow().len(),
    );
    if bar.active_desired.replace(wanted) == wanted {
        return;
    }
    bar.active.borrow_mut().set(wanted, now_ms(), anim::ms(glow::FADE_MS));
    bar.area.queue_draw();
    start_active_ticker(shell, bar);
}

fn refresh_all_active(shell: &Rc<Shell>) {
    for bar in shell.bars.borrow().iter() {
        refresh_active_background(shell, bar);
    }
}

/// Alt pressed/released from normandy-menu (`ModifierChanged("alt", pressed)`): screen-independent, so only the bar
/// on the active window's output may turn on; every bar is re-evaluated because the active output may have moved too.
fn set_alt_held(shell: &Rc<Shell>, pressed: bool) {
    if shell.alt_held.replace(pressed) == pressed {
        return;
    }
    refresh_all_active(shell);
}

/// Monotonic milliseconds for the background's fade and timeout (glib's clock is microseconds).
fn now_ms() -> u64 {
    glib::monotonic_time().max(0) as u64 / 1000
}

/// The active background's ticker: advances the fade, clears an `on` background whose safety timeout ran out, and
/// stops once there is nothing left to draw (off and fully faded out). One per bar, kept in `active_timer` so
/// remove_bar can stop it. On expiry both sources are cleared (a switcher or Alt watcher died without its closing
/// call), which is what makes the timeout a real safety clear rather than just a one-frame hide.
fn start_active_ticker(shell: &Rc<Shell>, bar: &MonitorBar) {
    if bar.active_timer.borrow().is_some() {
        return;
    }
    let active = Rc::clone(&bar.active);
    let area = bar.area.clone();
    let slot = Rc::clone(&bar.active_timer);
    let timeout_ms = bar.active_timeout_ms;
    let weak = Rc::downgrade(shell);
    let id = glib::timeout_add_local(std::time::Duration::from_millis(ACTIVE_TICK_MS), move || {
        let now = now_ms();
        let before = active.borrow().level();
        let expired = {
            let mut active = active.borrow_mut();
            let expired = active.expired(now, timeout_ms);
            if expired {
                active.set(false, now, anim::ms(glow::FADE_MS));
            }
            active.tick(now);
            expired
        };
        if expired {
            if let Some(shell) = weak.upgrade() {
                shell.alt_held.set(false);
                for bar in shell.bars.borrow().iter() {
                    bar.switching_open.set(false);
                    bar.active_desired.set(false);
                }
            }
        }
        if (active.borrow().level() - before).abs() > f64::EPSILON {
            area.queue_draw();
        }
        if active.borrow().wants_frames() {
            glib::ControlFlow::Continue
        } else {
            slot.borrow_mut().take();
            glib::ControlFlow::Break
        }
    });
    *bar.active_timer.borrow_mut() = Some(id);
}

/// Subscribes to normandy-menu's Alt watcher and asks `GetPressed` once at start (D-Bus auto-start is left on, so an
/// activation file for `io.github.terminus_star.NormandyMenu` starts the helper if it is not running). The helper is optional:
/// when it is absent or fails, Alt-hold simply never turns the background on; the task switcher's SetSwitching still
/// works. Only listens; nothing here sets or latches a key.
fn start_modifier_watch(shell: &Rc<Shell>) {
    let Some(connection) = shell.bus.borrow().clone() else { return };
    match connection.call_sync(
        Some(KEYS_SERVICE),
        KEYS_PATH,
        KEYS_IFACE,
        "GetPressed",
        None,
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
    ) {
        Ok(reply) => {
            if let Some((pressed,)) = reply.get::<(Vec<String>,)>() {
                set_alt_held(shell, alt_is_pressed(&pressed));
            }
        }
        Err(e) => eprintln!(
            "normandy-tabbar: no Alt watcher on {KEYS_SERVICE} ({e}); Alt-hold background is off, SetSwitching still works"
        ),
    }
    let weak = Rc::downgrade(shell);
    let subscription = connection.subscribe_to_signal(
        Some(KEYS_SERVICE),
        Some(KEYS_IFACE),
        Some("ModifierChanged"),
        Some(KEYS_PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let Some((key, pressed)) = parse_modifier_changed(signal.parameters) else { return };
            if key.eq_ignore_ascii_case("alt") {
                if let Some(shell) = weak.upgrade() {
                    set_alt_held(&shell, pressed);
                }
            }
        },
    );
    *shell.keys_subscription.borrow_mut() = Some(subscription);
}

/// The arguments of `ModifierChanged(s key, b pressed)`: None when the call did not carry exactly those two.
fn parse_modifier_changed(params: &glib::Variant) -> Option<(String, bool)> {
    params.get::<(String, bool)>()
}

/// `GetPressed() -> as`: true when the list carries "alt" (the helper's fixed lower-case names).
fn alt_is_pressed(pressed: &[String]) -> bool {
    pressed.iter().any(|key| key.eq_ignore_ascii_case("alt"))
}

/// Gives every bar one new window list (from the KWin script or from Hyprland), remembers it
/// for bars built later, and tells the session bus when "is any bar showing" changed. Shared
/// by both sources so they behave identically.
fn apply_push(
    shell: &Rc<Shell>,
    switched: bool,
    fullscreen_outputs: std::collections::HashSet<String>,
    windows: Vec<WindowRecord>,
) {
    // The active output first: the Alt source picks its bar by it, and both update_bar and the refresh below use it.
    if let Some(active) = windows.iter().find(|w| w.active) {
        *shell.active_output.borrow_mut() = active.output.clone();
    }
    for bar in shell.bars.borrow().iter() {
        update_bar(bar, switched, &fullscreen_outputs, &windows);
    }
    refresh_all_active(shell);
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
    emit_orders(shell);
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
fn show_last_push(shell: &Rc<Shell>, bar: &MonitorBar) {
    if let Some(last) = shell.last_push.borrow().as_ref() {
        update_bar(bar, false, &last.fullscreen_outputs, &last.windows);
    }
    refresh_active_background(shell, bar);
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
    if let Some(id) = bar.active_timer.borrow_mut().take() {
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
    // A pending highlight whose window has left this bar (closed, moved) would never be cleared otherwise.
    let pending = switcher::normalize_id(&bar.pending.borrow());
    if !pending.is_empty() && !filtered.iter().any(|w| switcher::normalize_id(&w.id) == pending) {
        bar.pending.borrow_mut().clear();
    }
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
    bar.has_fullscreen.set(has_fullscreen);
    apply_bar_state(bar, switched, count, has_fullscreen);
    bar.area.queue_draw();
}

/// How long to flash the bar for, if it should: right after a switch to a desktop with a single window, for
/// `scaled_ms` (FLASH_MS under KDE's animation speed). None otherwise. With animations off (0 ms) the bar still
/// shows for the plain FLASH_MS (owner, 2026-11-21): it is a "here's where you are" notice, not motion, like
/// Plasma's on-screen displays, which stay visible with animations off.
fn flash_ms(switched: bool, count: usize, scaled_ms: u64) -> Option<u64> {
    let ms = if scaled_ms == 0 { FLASH_MS } else { scaled_ms };
    (switched && count == 1).then_some(ms)
}

/// The one-window flash when a task switcher opens: `SetSwitching(output, true)` on a bar with exactly one window
/// reuses `FLASH_MS` (KDE's animation-speed scaling included), so Alt+Tab on a one-window desktop shows the bar's
/// existing overlay instead of a second pop-up. Two or more windows take the active background instead; zero nothing.
fn switching_flash(on: bool, count: usize, scaled_ms: u64) -> Option<u64> {
    if on {
        flash_ms(true, count, scaled_ms)
    } else {
        None
    }
}

/// Shows the bar as a pure overlay for `flash_for` ms (zone 0, so nothing is resized), cancelling any pending flash
/// first. Shared by the workspace-switch flash in `apply_bar_state` and by `SetSwitching` on a one-window bar.
fn show_flash(bar: &MonitorBar, flash_for: u64) {
    if let Some(id) = bar.flash.borrow_mut().take() {
        id.remove();
    }
    bar.window.set_exclusive_zone(0);
    bar.window.set_visible(true);
    let hide_window = bar.window.clone();
    let pending = Rc::clone(&bar.flash);
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(flash_for), move || {
        // Clear the slot first: the source has already fired, so a later remove()
        // on this id would be an error.
        pending.borrow_mut().take();
        hide_window.set_visible(false);
    });
    *bar.flash.borrow_mut() = Some(id);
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
    } else if let Some(flash_for) = flash_ms(switched, count, anim::ms(FLASH_MS)) {
        // Just switched to a desktop with a single window on THIS monitor: show the bar
        // briefly as a pure overlay (zone 0, so nothing is resized) instead of reserving
        // space and then giving it back.
        show_flash(bar, flash_for);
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

fn draw_tab_bar(
    cr: &Context,
    width: i32,
    height: i32,
    clock_slot: f64,
    windows: &[WindowRecord],
    pending: &str,
    active_level: f64,
    active_colors: ActiveColors,
) {
    draw_background(cr, width, height, active_level, active_colors);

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
    // While a task switcher is open, the tab it would pick takes the active tab's look (switcher.rs).
    let ids: Vec<&str> = windows.iter().map(|w| w.id.as_str()).collect();
    let highlighted = switcher::highlight_index(&ids, windows.iter().position(|w| w.active), pending);
    for (i, w) in windows.iter().enumerate() {
        let x = i as f64 * (tab_w + TAB_GAP);
        draw_tab(cr, x, 0.0, tab_w, height as f64, &w.caption, highlighted == Some(i));
    }
}

/// Linear mix between two palette colours at `t` (0 = `a`, 1 = `b`), as 0..1 channel values.
fn mix(a: Rgb, b: Rgb, t: f64) -> (f64, f64, f64) {
    let t = t.clamp(0.0, 1.0);
    let channel = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t) / 255.0;
    (channel(a.0, b.0), channel(a.1, b.1), channel(a.2, b.2))
}

/// The bar's background: today's flat `COLOR_DARK` at `level` 0, cross-fading at every stop into the shared palette's
/// tutorial band (`tip_band` at the top and bottom, `tip_glow` in the middle) at `level` 1, plus the 1 px `tip_line`
/// along the top and bottom edges as it comes in. The alpha stays `BAR_ALPHA` (0.85) at every level, so nothing behind
/// the bar changes; the cross-fade is done in the colour stops, not by stacking two fills.
fn draw_background(cr: &Context, width: i32, height: i32, level: f64, colors: ActiveColors) {
    let level = level.clamp(0.0, 1.0);
    if level <= 0.0 {
        // Not in use: exactly today's flat fill, not a gradient whose stops happen to be the same colour.
        let _ = cr.save();
        set_source(cr, COLOR_DARK, BAR_ALPHA);
        cr.rectangle(0.0, 0.0, width as f64, height as f64);
        let _ = cr.fill();
        let _ = cr.restore();
        return;
    }
    let gradient = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, height as f64);
    for (stop, color) in [(0.0, colors.band), (0.5, colors.glow), (1.0, colors.band)] {
        let (r, g, b) = mix(COLOR_DARK, color, level);
        gradient.add_color_stop_rgba(stop, r, g, b, BAR_ALPHA);
    }
    let _ = cr.save();
    let _ = cr.set_source(&gradient);
    cr.rectangle(0.0, 0.0, width as f64, height as f64);
    let _ = cr.fill();
    if level > 0.0 {
        let (r, g, b) = mix(COLOR_DARK, colors.line, level);
        // Source, not Over: the line replaces the pixel at the same 0.85 alpha.
        let _ = cr.set_operator(Operator::Source);
        cr.set_source_rgba(r, g, b, BAR_ALPHA);
        cr.rectangle(0.0, 0.0, width as f64, 1.0);
        let _ = cr.fill();
        cr.rectangle(0.0, height as f64 - 1.0, width as f64, 1.0);
        let _ = cr.fill();
    }
    let _ = cr.restore();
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
/// (Since 2026-11-26 draw_text and measure_text_width send strings with right-to-left characters to Pango instead, so
/// the limitation described next no longer applies to them; it remains for this per-script path.)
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
    if normandy_common::text::needs_shaping(text) {
        return normandy_common::text::shaped_width(cr, text, "Slider", size);
    }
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
    if normandy_common::text::needs_shaping(text) {
        // Right-to-left text: Pango joins the letters and orders them right to left; the line is centred on cy by
        // its logical height. Everything else keeps the per-script toy-API path below, unchanged.
        let line = normandy_common::text::Text::new(
            cr,
            &normandy_common::text::escape(text),
            "Slider",
            size,
            normandy_common::text::TextStyle::default(),
            100_000.0,
        );
        let baseline = cy - line.height() / 2.0 + line.baseline();
        normandy_common::text::draw_shaped_line(cr, text, "Slider", size, cx, baseline, normandy_common::draw::Align::Center, normandy_common::draw::Rgb(color.0, color.1, color.2), 1.0);
        return;
    }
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

/// The arguments of `SetSwitching(s output, b on)`: None when the call did not carry exactly those two (a malformed
/// call then does nothing, like SetPending's empty id). Kept separate so the parsing is testable without a bus.
fn parse_set_switching(params: &glib::Variant) -> Option<(String, bool)> {
    params.get::<(String, bool)>()
}

/// Registers the module's D-Bus object on the connection that owns the service name (must
/// be live before the KWin script's very first push, or that first call goes nowhere);
/// only afterwards does the module tell KWin to load and run watch.js. The reverse order —
/// loading the script first — would race: the script's own immediate startup push could
/// fire before this object exists to receive it.
fn register_dbus_object(shell: &Rc<Shell>) {
    let Some(connection) = shell.bus.borrow().clone() else { return };
    let node_info = gio::DBusNodeInfo::for_xml(DBUS_XML).expect("valid introspection XML (dbus/io.github.terminus_star.NormandyTabbar.xml)");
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
                // The task switcher (kwin-switcher/): the order to cycle, and the tab to highlight meanwhile.
                "GetOrder" => {
                    let (output,): (String,) = params.get().unwrap_or_default();
                    let ids = order_for(&method_shell, &output);
                    invocation.return_value(Some(&(ids,).to_variant()));
                }
                "SetPending" => {
                    let (id,): (String,) = params.get().unwrap_or_default();
                    set_pending(&method_shell, &id);
                    invocation.return_value(None);
                }
                "SetSwitching" => {
                    let (output, on) = parse_set_switching(&params).unwrap_or_default();
                    set_switching(&method_shell, &output, on);
                    invocation.return_value(None);
                }
                _ => invocation.return_error(gio::DBusError::UnknownMethod, "not in dbus/io.github.terminus_star.NormandyTabbar.xml"),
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
    let args = (kwin_script_path(), KWIN_SCRIPT_PLUGIN_NAME);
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

#[cfg(test)]
mod tests {
    use super::*;
    use normandy_common::anim::ms_with;

    #[test]
    fn the_flash_follows_kdes_animation_speed() {
        assert_eq!(flash_ms(true, 1, ms_with(FLASH_MS, 1.0)), Some(500));
        assert_eq!(flash_ms(true, 1, ms_with(FLASH_MS, 0.5)), Some(250));
        assert_eq!(flash_ms(true, 1, ms_with(FLASH_MS, 2.0)), Some(1000));
    }

    #[test]
    fn with_animations_off_the_bar_still_flashes_for_the_plain_duration() {
        assert_eq!(flash_ms(true, 1, ms_with(FLASH_MS, 0.0)), Some(FLASH_MS), "a notice, not motion: still shown");
    }

    #[test]
    fn only_a_switch_to_a_single_window_flashes() {
        assert_eq!(flash_ms(false, 1, 500), None, "no switch");
        assert_eq!(flash_ms(true, 0, 500), None, "empty desktop");
        assert_eq!(flash_ms(true, 2, 500), None, "two windows: the bar is persistent instead");
    }

    #[test]
    fn set_switching_takes_an_output_and_a_bool() {
        use gtk::glib::variant::ToVariant;
        let on = ("eDP-1".to_string(), true).to_variant();
        assert_eq!(parse_set_switching(&on), Some(("eDP-1".to_string(), true)));
        let off = ("HDMI-A-1".to_string(), false).to_variant();
        assert_eq!(parse_set_switching(&off), Some(("HDMI-A-1".to_string(), false)));
        let wrong = ("eDP-1".to_string(),).to_variant();
        assert_eq!(parse_set_switching(&wrong), None, "only one argument");
    }

    #[test]
    fn the_active_background_needs_two_windows_and_one_source() {
        for count in [0, 1] {
            for (alt, switching) in [(false, false), (true, false), (false, true), (true, true)] {
                assert!(!active_background_wanted(alt, switching, count), "{count} windows: nothing");
            }
        }
        assert!(active_background_wanted(true, false, 2), "Alt held on this output");
        assert!(active_background_wanted(false, true, 2), "switcher open on this output");
        assert!(active_background_wanted(true, true, 3), "both sources are harmless together");
        assert!(!active_background_wanted(false, false, 9), "no source, however many windows");
        assert!(
            !active_background_wanted(false, false, 2),
            "active_on_alt = false: the caller passes alt_target = false, so holding Alt does nothing"
        );
    }

    #[test]
    fn only_a_switcher_opening_on_a_one_window_bar_flashes() {
        assert_eq!(switching_flash(true, 1, 500), Some(500));
        assert_eq!(switching_flash(true, 1, 0), Some(FLASH_MS), "animations off: the notice still shows");
        assert_eq!(switching_flash(true, 0, 500), None, "empty desktop");
        assert_eq!(switching_flash(true, 2, 500), None, "two windows: the active background instead");
        assert_eq!(switching_flash(false, 1, 500), None, "closing the switcher never flashes");
    }

    #[test]
    fn modifier_changed_takes_a_key_name_and_a_bool() {
        use gtk::glib::variant::ToVariant;
        let alt = ("alt".to_string(), true).to_variant();
        assert_eq!(parse_modifier_changed(&alt), Some(("alt".to_string(), true)));
        let control = ("control".to_string(), false).to_variant();
        assert_eq!(parse_modifier_changed(&control), Some(("control".to_string(), false)));
        let wrong = ("alt".to_string(),).to_variant();
        assert_eq!(parse_modifier_changed(&wrong), None, "only one argument");
        let wrong_type = (1i32, true).to_variant();
        assert_eq!(parse_modifier_changed(&wrong_type), None, "the key must be a string");
    }
}
