//! `normandy-notify [--backend rust|plasma] [--bus-name NAME] [--takeover] [--shadow] [--headless] [--events]`
//!
//! `--backend plasma` (the DEFAULT since 2026-11-30, owner's decision; or `NORMANDY_NOTIFY_BACKEND=plasma`; E2 of
//! docs/plan-notify-engine.md): no server of our own; the cards and the history panel are frontends of normandy-menu's
//! engine over D-Bus (`run_plasma`, dbus_backend.rs). It owns the bell's control name and the portal backend's name (see
//! `run_plasma`). `--backend rust` selects our own server, which is everything below; the options that only it understands
//! (`--bus-name`, `--takeover`, `--shadow`) are refused without it.
//!
//! Cards (plan S3): without `--headless` and `--shadow` it also shows the popup cards (cards.rs) on the Wayland
//! display in WAYLAND_DISPLAY; if GTK cannot start there it runs on without them. `--events` prints the event lines
//! (`--headless`'s, plus the cards' `CARD ...` lines) while the cards show; IDs and keys only, never message text.
//!
//! Owns ONE bus name on the session bus in `DBUS_SESSION_BUS_ADDRESS`: by default `io.github.terminus_star.NormandyNotify.Test`,
//! or with `--shadow` our service name (`[Service] Name` in notify.conf, default `io.github.terminus_star.NormandyNotify`). It
//! refuses `org.freedesktop.Notifications` unless `--takeover` is given (tests give it on a private bus only). The
//! name is requested with DO_NOT_QUEUE and without ALLOW_REPLACEMENT: if it is taken we exit at once instead of
//! waiting in the queue, and nobody can take it from us (plan N3).
//!
//! S6: with `--takeover` (never with `--shadow`) it also owns KDE's job names `org.kde.JobViewServer` and
//! `org.kde.kuiserver`, with the same flags; without `--takeover` it refuses them as `--bus-name` too. Losing any of
//! its names stops it. S8: with `--takeover` it takes the guard name `io.github.terminus_star.NormandyNotifyService` FIRST (same
//! flags) and exits with a clear message if that name is taken, before it asks for any fdo name: a second copy can
//! never race the first for `org.freedesktop.Notifications`.
//!
//! `--shadow` (plan S2): plasmashell stays the server; we register as its watcher (watcher.rs), fill our store and
//! history, and serve the bell's count. It never owns or speaks for `org.freedesktop.Notifications`, so it cannot be
//! combined with `--takeover` or that bus name.
//!
//! It dies with its bus, and every way out goes through the end of `main`, which writes the history file (S4, S3 gap
//! 3): the bus connection closing (e.g. when `dbus-run-session` stops), losing the name, SIGTERM and SIGINT all only
//! stop the main loop (a GLib unix-signal source for the signals, as the HUD's src/main.rs does); then the watcher is
//! unregistered and the history saved. Exit code 0 after a signal, 1 when the bus or the name went away. gio's own
//! exit-on-close is switched off (it would raise SIGTERM behind our back), and the name is owned with our own
//! closures: gio-rs's `bus_own_name_on_connection` unwraps the connection argument of the name-lost callback, which is
//! NULL when the bus died, and that aborted the process before anything was saved.

use std::cell::{Cell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use glib::ffi::{gboolean, gpointer, GMainLoop, GSourceFunc, G_SOURCE_CONTINUE};
use glib::prelude::ObjectExt;
use glib::translate::{IntoGlib, ToGlibPtr};
use normandy_notify::cards::Cards;
use normandy_notify::dbus_backend::{self, DbusBackend, HistoryStore};
use normandy_notify::frontend::Backend;
use normandy_notify::panel::HistoryPanel;
use normandy_notify::{control, jobs, plasma_control, portal, server, settings::Settings, watcher};

extern "C" {
    // glib-unix.h, exported by libglib-2.0 (which glib-sys already links). glib 0.22 has no safe wrapper for it.
    fn g_unix_signal_add(signum: libc::c_int, handler: GSourceFunc, user_data: gpointer) -> libc::c_uint;
}

/// Runs on the main loop (GLib dispatches it as a source; it is not the signal handler itself), so it may call GLib.
unsafe extern "C" fn quit_on_signal(user_data: gpointer) -> gboolean {
    // SAFETY: user_data is the main loop's pointer, which outlives the loop's run (see main).
    glib::ffi::g_main_loop_quit(user_data as *mut GMainLoop);
    G_SOURCE_CONTINUE
}

/// `g_bus_own_name_on_connection` with closures that never unwrap the connection argument (NULL in the name-lost
/// callback once the bus has died). Returns the owner ID for `g_bus_unown_name`.
fn own_name(conn: &gio::DBusConnection, name: &str, acquired: impl Fn(&str) + 'static, lost: impl Fn(&str) + 'static) -> u32 {
    let name_of = |args: &[glib::Value]| args.get(1).and_then(|v| v.get::<String>().ok()).unwrap_or_default();
    let acquired = glib::Closure::new_local(move |args| {
        acquired(&name_of(args));
        None
    });
    let lost = glib::Closure::new_local(move |args| {
        lost(&name_of(args));
        None
    });
    // SAFETY: plain GIO call with valid pointers; GIO keeps its own references to the closures.
    unsafe {
        gio::ffi::g_bus_own_name_on_connection_with_closures(
            conn.to_glib_none().0,
            name.to_glib_none().0,
            gio::BusNameOwnerFlags::DO_NOT_QUEUE.into_glib(),
            acquired.to_glib_none().0,
            lost.to_glib_none().0,
        )
    }
}

/// Owns `names` one after another, in order: each name is requested only once the one before it was acquired. So with
/// `--takeover` the guard name is held before the fdo name is ever asked for, and a second copy stops at the guard.
fn own_names(
    conn: &gio::DBusConnection,
    names: Vec<String>,
    main_name: String,
    owned: Rc<Cell<bool>>,
    gone: Arc<AtomicBool>,
    ml: glib::MainLoop,
    owners: Rc<RefCell<Vec<u32>>>,
) {
    let Some((name, rest)) = names.split_first() else { return };
    let (name, rest) = (name.clone(), rest.to_vec());
    let acquired = {
        let (conn, ml, owned, gone, owners) = (conn.clone(), ml.clone(), owned.clone(), gone.clone(), owners.clone());
        let (rest, main) = (rest, main_name);
        move |n: &str| {
            // the main name decides whether this run may write the history file
            if n == main {
                owned.set(true);
            }
            eprintln!("normandy-notify: owns {n}");
            if !rest.is_empty() {
                own_names(&conn, rest.clone(), main.clone(), owned.clone(), gone.clone(), ml.clone(), owners.clone());
            }
        }
    };
    let lost = {
        let (ml, gone) = (ml.clone(), gone.clone());
        move |n: &str| {
            if n == server::GUARD_NAME {
                eprintln!("normandy-notify: the guard name {n} is already taken (another normandy-notify is running?); stopping before {}", server::FDO_NAME);
            } else {
                eprintln!("normandy-notify: {n} is taken or was lost (or the bus went away); stopping");
            }
            gone.store(true, Ordering::SeqCst);
            ml.quit();
        }
    };
    let id = own_name(conn, &name, acquired, lost);
    owners.borrow_mut().push(id);
}

fn usage() -> ExitCode {
    eprintln!("usage: normandy-notify [--backend rust|plasma] [--bus-name NAME] [--takeover] [--shadow] [--headless] [--events]");
    ExitCode::from(2)
}

/// E2: `--backend plasma`. The popup cards and the history panel as frontends of normandy-menu's notification engine
/// (`io.github.terminus_star.NormandyNotifications`, started with `normandy-menu --notify-engine`), through `DbusBackend`. This process
/// owns no notification model and none of the notification names (`org.freedesktop.Notifications` and the job names are the
/// engine's): it owns only OUR names, the bell's control name `io.github.terminus_star.NormandyNotify` (`[Service] Name`; the bell, the
/// panel's menus and watch.js use it, served by `plasma_control`) and the portal backend's (`portal`, S7). It feeds the engine
/// what it cannot see itself: the fullscreen window reports (through the control interface) and the mirrored screens (GDK's
/// monitors, below). Losing a name stops it, as in the Rust mode.
fn run_plasma(settings: Settings, headless: bool, events: bool) -> ExitCode {
    let conn = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("normandy-notify: no session bus: {e}");
            return ExitCode::FAILURE;
        }
    };
    conn.set_exit_on_close(false);
    let card_settings = settings.cards.clone();
    let panel_settings = settings.history_panel.clone();
    let service_name = settings.service_name.clone();
    let backend = DbusBackend::connect(conn.clone(), HistoryStore::from_settings(&settings));
    // The control object first, then its name: no call can arrive before the object exists.
    let control = match plasma_control::register(&conn, &backend) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("normandy-notify: could not export {}: {e}", control::CONTROL_PATH);
            return ExitCode::FAILURE;
        }
    };
    // S7: the Flatpak notification route (N9). Nothing reaches it until the portal is configured to use it (the switch-over).
    let portal_backend = match portal::register(&conn) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("normandy-notify: could not export {}: {e}", portal::PATH);
            return ExitCode::FAILURE;
        }
    };
    if backend.engine_present() {
        eprintln!("normandy-notify: connected to {}", dbus_backend::BUS_NAME);
    } else {
        eprintln!("normandy-notify: {} is not on the bus (start normandy-menu --notify-engine); waiting for it", dbus_backend::BUS_NAME);
    }
    if events {
        // IDs only, never message text (like the Rust engine's --events).
        backend.subscribe(Box::new(|c| println!("CHANGE {c:?}")));
    }
    let rc: Rc<dyn Backend> = Rc::new(backend.clone());
    let gtk_ok = !headless
        && match gtk::init() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("normandy-notify: no cards and no history panel (GTK could not start: {e}); serving without them");
                false
            }
        };
    // The mirrored-screens trigger of do-not-disturb: the engine has no eyes (libnotificationmanager tracks nothing), so GDK's
    // monitors are reported to it, as the Rust mode reports them to its own server (none in headless runs).
    let screens = if gtk_ok {
        let b = backend.clone();
        normandy_notify::dnd::watch_screens_with(move |mirrored| b.set_screens_mirrored(mirrored))
    } else {
        None
    };
    let cards = if gtk_ok {
        match Cards::start(rc.clone(), card_settings.clone(), events) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("normandy-notify: no cards (the card art did not load: {e}); serving without them");
                None
            }
        }
    } else {
        None
    };
    let history_panel = if gtk_ok {
        match HistoryPanel::start(rc, card_settings, panel_settings, events) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("normandy-notify: no history panel (the card art did not load: {e})");
                None
            }
        }
    } else {
        None
    };
    let main_loop = glib::MainLoop::new(None, false);
    // SAFETY: as in main: the pointer is the main loop's, alive until the end of this function.
    unsafe {
        let ptr: *mut GMainLoop = main_loop.to_glib_none().0;
        g_unix_signal_add(libc::SIGTERM, Some(quit_on_signal), ptr as gpointer);
        g_unix_signal_add(libc::SIGINT, Some(quit_on_signal), ptr as gpointer);
    }
    let gone = Arc::new(AtomicBool::new(false));
    let closed = {
        let (gone, ml) = (gone.clone(), main_loop.clone());
        conn.connect_closed(move |_, _, _| {
            eprintln!("normandy-notify: the bus connection closed; stopping");
            gone.store(true, Ordering::SeqCst);
            ml.quit();
        })
    };
    // Our own names, one after another (each only once the one before was acquired); losing one stops us.
    let owned = Rc::new(Cell::new(false));
    let owners: Rc<RefCell<Vec<u32>>> = Rc::new(RefCell::new(Vec::new()));
    own_names(&conn, vec![service_name.clone(), portal::BUS_NAME.to_string()], service_name, owned, gone.clone(), main_loop.clone(), owners.clone());
    main_loop.run();
    eprintln!("normandy-notify: stopping");
    match backend.save_now() {
        Some(n) => eprintln!("normandy-notify: history saved ({n} entries)"),
        None => eprintln!("normandy-notify: no history file written"),
    }
    conn.disconnect(closed);
    for owner in owners.borrow().iter().copied() {
        // SAFETY: each ID came from g_bus_own_name_on_connection_with_closures in own_name and is unowned once.
        unsafe { gio::ffi::g_bus_unown_name(owner) };
    }
    drop(portal_backend);
    drop(control);
    drop(screens);
    drop(history_panel);
    drop(cards);
    if gone.load(Ordering::SeqCst) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn main() -> ExitCode {
    let settings = Settings::load();
    let mut bus_name: Option<String> = None;
    let (mut takeover, mut headless, mut shadow, mut events) = (false, false, false, false);
    // "plasma" (the default since 2026-11-30: normandy-menu's engine over D-Bus) or "rust" (our own engine, `Rc<Server>`).
    let mut backend_name = std::env::var("NORMANDY_NOTIFY_BACKEND").ok().filter(|n| !n.is_empty()).unwrap_or_else(|| "plasma".to_string());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--backend" => match args.next() {
                Some(n) => backend_name = n,
                None => return usage(),
            },
            "--bus-name" => match args.next() {
                Some(n) => bus_name = Some(n),
                None => return usage(),
            },
            "--takeover" => takeover = true,
            "--headless" => headless = true,
            "--shadow" => shadow = true,
            "--events" => events = true,
            _ => return usage(),
        }
    }
    match backend_name.as_str() {
        "rust" => {}
        "plasma" => {
            // The names it owns are fixed (the control name, the portal backend's): these options are the Rust engine's.
            if takeover || shadow || bus_name.is_some() {
                eprintln!("normandy-notify: --takeover, --shadow and --bus-name belong to the Rust engine: add --backend rust (the default backend is plasma)");
                return ExitCode::from(2);
            }
            return run_plasma(settings, headless, events);
        }
        other => {
            eprintln!("normandy-notify: unknown backend {other:?} (rust or plasma)");
            return usage();
        }
    }
    let bus_name = bus_name.unwrap_or_else(|| if shadow { settings.service_name.clone() } else { "io.github.terminus_star.NormandyNotify.Test".to_string() });
    // kept for names_to_own below (`settings` itself moves into the server first)
    let control_name = settings.service_name.clone();
    if shadow && (takeover || bus_name == server::FDO_NAME) {
        eprintln!("normandy-notify: --shadow only watches plasmashell; it never takes {}", server::FDO_NAME);
        return ExitCode::from(2);
    }
    // S6/S8: KDE's job names and the guard name follow the same rule as the fdo name.
    let kde_names = [server::FDO_NAME, server::GUARD_NAME, jobs::bus::JOBVIEW_NAME, jobs::bus::KUISERVER_NAME];
    if kde_names.contains(&bus_name.as_str()) && !takeover {
        eprintln!("normandy-notify: refusing {bus_name} without --takeover");
        return ExitCode::from(2);
    }
    if shadow && kde_names.contains(&bus_name.as_str()) {
        eprintln!("normandy-notify: --shadow never takes {bus_name}");
        return ExitCode::from(2);
    }

    let conn = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("normandy-notify: no session bus: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Our own handling below (the loop stops, the history is saved); gio's would raise SIGTERM.
    conn.set_exit_on_close(false);

    // The cards need the server role (in shadow mode plasmashell shows the popups); the history panel runs in both
    // modes (in shadow mode it lists our store, without action buttons: the bell's ToggleHistory opens it).
    let gtk_wanted = !headless;
    let cards_wanted = !headless && !shadow;
    let card_settings = settings.cards.clone();
    let panel_settings = settings.history_panel.clone();
    let cfg = server::Config {
        // `[Cards] Timeout` overrides plasmanotifyrc's PopupTimeout (plan F9).
        popup_timeout_ms: settings.cards.timeout_ms.unwrap_or_else(normandy_notify::popup_timeout_ms),
        headless: headless || events,
        test_methods: std::env::var_os(control::TEST_ENV).is_some(),
        shadow,
        settings,
    };
    // Objects first, then the name: no call can arrive before they exist.
    let srv = match server::Server::new(conn.clone(), cfg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("normandy-notify: could not export the objects: {e}");
            return ExitCode::FAILURE;
        }
    };
    let watcher = if shadow {
        match watcher::Watcher::start(&srv) {
            Ok(w) => Some(w),
            Err(e) => {
                eprintln!("normandy-notify: could not export {}: {e}", watcher::WATCHER_PATH);
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    // The cards: a frontend of the server through frontend::Backend (no access to its internals). GTK runs on the
    // same default main context as the server, so main_loop below drives both.
    let gtk_ok = gtk_wanted
        && match gtk::init() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("normandy-notify: no cards and no history panel (GTK could not start: {e}); serving without them");
                false
            }
        };
    // S5: the mirrored-screens trigger of do-not-disturb needs GDK's monitor list (none in headless runs).
    let screens = if gtk_ok { normandy_notify::dnd::watch_screens(&srv) } else { None };
    let backend: Rc<dyn Backend> = Rc::new(srv.clone());
    let cards = if gtk_ok && cards_wanted {
        match Cards::start(backend.clone(), card_settings.clone(), events) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("normandy-notify: no cards (the card art did not load: {e}); serving without them");
                None
            }
        }
    } else {
        None
    };
    let history_panel = if gtk_ok {
        match HistoryPanel::start(backend, card_settings, panel_settings, events) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("normandy-notify: no history panel (the card art did not load: {e})");
                None
            }
        }
    } else {
        None
    };

    let main_loop = glib::MainLoop::new(None, false);
    // SAFETY: plain GLib calls with a valid `extern "C"` callback; the pointer is the main loop's, alive until the end
    // of main (the sources are only dispatched while main_loop.run() runs).
    unsafe {
        let ptr: *mut GMainLoop = main_loop.to_glib_none().0;
        g_unix_signal_add(libc::SIGTERM, Some(quit_on_signal), ptr as gpointer);
        g_unix_signal_add(libc::SIGINT, Some(quit_on_signal), ptr as gpointer);
    }
    // Whether the name was ever ours (a run that never got it changed nothing and must not overwrite the running
    // instance's history file), and whether the bus or the name went away (exit code 1).
    let owned = Rc::new(Cell::new(false));
    let gone = Arc::new(AtomicBool::new(false));
    // S6/S8: the request order (server::names_to_own): with --takeover (not shadow) the guard name first, then the main
    // name, then KDE's job names, then the control name (`[Service] Name`) the bell / panel / KWin script call; each is
    // asked for only after the previous one was acquired. Losing any stops us.
    // The objects already exist (Server::new exported /JobViewServer).
    let names = server::names_to_own(&bus_name, takeover, shadow, &control_name);
    let owners: Rc<RefCell<Vec<u32>>> = Rc::new(RefCell::new(Vec::new()));
    own_names(&conn, names, bus_name.clone(), owned.clone(), gone.clone(), main_loop.clone(), owners.clone());
    let closed = {
        let (gone, ml) = (gone.clone(), main_loop.clone());
        conn.connect_closed(move |_, _, _| {
            eprintln!("normandy-notify: the bus connection closed; stopping");
            gone.store(true, Ordering::SeqCst);
            ml.quit();
        })
    };
    main_loop.run();
    eprintln!("normandy-notify: stopping");
    if let Some(w) = &watcher {
        w.stop();
    }
    if owned.get() {
        match srv.save_history() {
            Some(n) => eprintln!("normandy-notify: history saved ({n} entries)"),
            None => eprintln!("normandy-notify: no history file written"),
        }
    }
    conn.disconnect(closed);
    for owner in owners.borrow().iter().copied() {
        // SAFETY: each ID came from g_bus_own_name_on_connection_with_closures above and is unowned once.
        unsafe { gio::ffi::g_bus_unown_name(owner) };
    }
    drop(history_panel);
    drop(cards);
    drop(screens);
    drop(watcher);
    drop(srv);
    if gone.load(Ordering::SeqCst) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
