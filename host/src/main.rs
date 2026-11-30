//! `normandy-host`: the components in use in ONE process (the "monolithic" choice). It runs the same modules the
//! standalone programs run: the HUD (normandy-hud), the tab bar (normandy-tabbar) and the launcher (normandy-launcher),
//! plus the Amalgam Search file index daemon (`ams daemon`, the owner's own project, linked as a library). The panel is
//! not here: it runs as its own program in shell mode (normandy-shell-panel.service). Start either this host or the
//! standalone programs (host/normandy-host-toggle.sh switches).
//!
//! It takes the HUD's app id, io.github.terminus_star.NormandyHud, so the HUD's commands work the same in both setups
//! (`gapplication action io.github.terminus_star.NormandyHud popup-sddm`, the mpv script's `mpv-state` reports). It also owns the
//! launcher program's name, io.github.terminus_star.NormandyLauncher, and exports the launcher's Control object on it, so the panel
//! widget, Meta+Space and launcher/normandy-launcher-toggle.sh reach the launcher here exactly as they reach the
//! standalone program.
//!
//! Each module still guards itself with its own D-Bus name: one that is already running elsewhere (a standalone copy,
//! say) is refused here and stays off, and the rest run normally. The ams daemon likewise stays off when a standalone
//! `ams daemon` already serves its index.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib, Application};
use normandy_common::draw;
use normandy_hud::HudModule;
use normandy_launcher::LauncherModule;
use normandy_tabbar::TabBarModule;

const APP_ID: &str = "io.github.terminus_star.NormandyHud";
/// The standalone launcher's app id, which its callers address (see the module docs above).
const LAUNCHER_NAME: &str = "io.github.terminus_star.NormandyLauncher";

// Same as the HUD program: SIGTERM / SIGINT set this flag (an atomic store is async-signal-safe) and the main loop
// quits cleanly, so every module's stop() runs (the tab bar unloads its KWin script, the HUD releases its media keys,
// the ams daemon saves its pending index updates).
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn request_shutdown(_signum: libc::c_int) {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
}

/// The ams daemon on its own thread: the same steps as `ams daemon` (amalgam-search/src/main.rs, Command::Daemon) with
/// the configured roots, minus its signal handling (this host's SIGTERM handling covers it). Returns the runtime's handle
/// (to stop it) and the thread, or None when it cannot start (logged), e.g. a standalone daemon already holds the index.
fn start_ams() -> Option<(amalgam_search::runtime::Handle, JoinHandle<()>)> {
    use amalgam_search::{config, runtime::Runtime, service, store};
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("ams-daemon".into())
        .spawn(move || {
            let run = || -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
                if let Err(e) = store::migrate_old_name(&store::cache_home(), &config::config_home()) {
                    eprintln!("normandy-host: ams: could not copy the index and settings from the previous name: {e:#}");
                }
                let dir = store::prepare(&store::default_dir())?;
                let (preferences, settings) = config::open_for_roots(&[], &dir)?;
                let runtime = Runtime::configured(settings, dir.clone(), preferences)?;
                let _ = tx.send(Some(runtime.handle.clone()));
                Ok(service::serve(&runtime, &dir, None)?)
            };
            if let Err(e) = run() {
                eprintln!("normandy-host: the ams daemon did not start or stopped: {e}");
                let _ = tx.send(None);
            }
        })
        .ok()?;
    match rx.recv() {
        Ok(Some(handle)) => Some((handle, thread)),
        _ => {
            let _ = thread.join();
            None
        }
    }
}

fn main() -> glib::ExitCode {
    // Before any thread exists: two malloc arenas shared by every thread. ams measured 101 MB kept idle with glibc's
    // default (an arena per thread) and 4 MB with two; the launcher asks for one (normandy_launcher::use_one_malloc_arena)
    // for the same reason. One value applies to the whole process, so the host uses ams's two.
    // SAFETY: mallopt only changes malloc's tuning; no other thread exists yet.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
    // Before anything reads ~/.config/normandy-shell/: copy the old sys-ally (or mass-effect-hud) folder over once (see the HUD's lib.rs).
    normandy_hud::migrate_legacy_config();
    draw::load_bundled_font();
    // SAFETY: request_shutdown only performs an atomic store.
    unsafe {
        libc::signal(libc::SIGTERM, request_shutdown as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, request_shutdown as *const () as libc::sighandler_t);
    }
    let app = Application::builder().application_id(APP_ID).build();
    // Single-instance: launching again only re-activates this copy, so start the modules on the first activation only.
    let started = Cell::new(false);
    app.connect_activate(move |app| {
        if started.replace(true) {
            return;
        }
        draw::install_css();
        let quit_app = app.clone();
        glib::timeout_add_local(Duration::from_millis(200), move || {
            if SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                quit_app.quit();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        let hold = app.hold();

        let hud = HudModule::start(app);
        let tabbar = TabBarModule::start(app);
        let launcher = LauncherModule::start(app);
        // A refused module just stays off here (its standalone copy runs it); the host keeps the others.
        hud.on_refused(|| eprintln!("normandy-host: the HUD runs elsewhere; not starting it here"));
        tabbar.on_refused(|| eprintln!("normandy-host: the tab bar runs elsewhere; not starting it here"));
        launcher.on_refused(|| eprintln!("normandy-host: the launcher runs elsewhere; not starting it here"));
        // The launcher's callers address the standalone program's name: own it here and serve the Control object on
        // this connection (objects belong to the connection, so the name reaches them). Meta+Space as in the program.
        let launcher_name = std::cell::RefCell::new(app.dbus_connection().map(|connection| {
            launcher.export_control(&connection);
            gio::bus_own_name_on_connection(&connection, LAUNCHER_NAME, gio::BusNameOwnerFlags::DO_NOT_QUEUE, |_, _| {}, |_, name| {
                eprintln!("normandy-host: {name} is taken (a standalone launcher?); the launcher here is not reachable by it")
            })
        }));
        launcher.register_shortcut();

        let ams = start_ams();
        if ams.is_some() {
            eprintln!("normandy-host: ams daemon running (file index)");
        }
        let ams = std::cell::RefCell::new(ams);

        app.connect_shutdown(move |_| {
            launcher.stop();
            if let Some(id) = launcher_name.borrow_mut().take() {
                gio::bus_unown_name(id);
            }
            tabbar.stop();
            hud.stop();
            // Saves pending index updates and removes the socket (as `ams stop`), then waits for it to finish.
            if let Some((handle, thread)) = ams.borrow_mut().take() {
                handle.shutdown();
                let _ = thread.join();
            }
            let _ = &hold;
        });
    });
    app.run()
}
