//! `normandy-hud`: the HUD as its own program. The HUD itself is the `HudModule` in lib.rs; this file only sets up
//! the application (font, CSS, signals, hold) and starts the module. If another copy already holds the module's guard
//! name, this program quits instead of drawing a second HUD.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use gtk::Application;
use normandy_common::draw;
use normandy_hud::HudModule;

const APP_ID: &str = "io.github.terminus_star.NormandyHud";

// Set (async-signal-safe: only an atomic store) by the SIGTERM/SIGINT handler below, polled on
// the main loop to request a clean app.quit(). This process installed no signal handler at all
// before this change, relying on the OS default disposition for SIGTERM (immediate termination,
// no GTK/GLib/Wayland teardown) - confirmed that a raw `kill -TERM` against both the old and new
// binary exits within ~100-200ms either way, so this change alone isn't proven to be the cause of
// a reported logout/shutdown delay (that symptom didn't reproduce against a plain signal in
// isolation - most likely explanation is something at the Plasma session-management or compositor
// level that behaves differently from a bare `kill`, which would need a real end-to-end logout to
// diagnose further). Still worth doing regardless: app.quit() drops every window - and the
// layer-shell surfaces + Wayland objects owned by them - through their normal Drop/dispose path
// before the process exits, an explicit clean teardown instead of relying on the compositor to
// infer one from a dead socket. If the delay persists after this, it isn't this process's signal
// handling.
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn request_shutdown(_signum: libc::c_int) {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
}

fn main() -> glib::ExitCode {
    // Before anything reads ~/.config/normandy-shell/: copy the old sys-ally (or mass-effect-hud) folder over once (see lib.rs).
    normandy_hud::migrate_legacy_config();
    draw::load_bundled_font();
    unsafe {
        libc::signal(libc::SIGTERM, request_shutdown as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, request_shutdown as *const () as libc::sighandler_t);
    }
    // Normal single-instance GApplication (not NON_UNIQUE): `gapplication action io.github.terminus_star.NormandyHud ...` reaches
    // this process. Starting the program again therefore only sends "activate" to the running copy; everything below
    // runs on the FIRST activation only (starting the module again would be refused its guard name and quit the
    // working copy).
    let app = Application::builder().application_id(APP_ID).build();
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
        // The name arrives asynchronously, and with no window yet GApplication would exit after activate:
        // this hold keeps the program up while the module waits for its guard name.
        let hold = app.hold();
        let module = HudModule::start(app);
        {
            let app = app.clone();
            module.on_refused(move || app.quit());
        }
        // Keep the module and the hold alive for the program's lifetime; stop cleanly on quit.
        app.connect_shutdown(move |_| {
            module.stop();
            let _ = &hold;
        });
    });
    app.run()
}
