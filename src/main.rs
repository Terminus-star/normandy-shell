//! `normandy-hud`: the HUD as its own program. The HUD itself is the `HudModule` in lib.rs; this file only sets up
//! the application (font, CSS, signals, hold) and starts the module. If another copy already holds the module's guard
//! name, this program quits instead of drawing a second HUD.

use std::cell::Cell;

use gtk::glib;
use gtk::glib::ffi::{gboolean, gpointer, GSourceFunc, G_SOURCE_CONTINUE};
use gtk::prelude::*;
use gtk::{gio, Application};
use normandy_common::draw;
use normandy_hud::HudModule;

const APP_ID: &str = "io.github.terminus_star.NormandyHud";

// SIGTERM / SIGINT quit the app cleanly: app.quit() runs connect_shutdown below (module.stop(), which also stops the
// `pactl subscribe` child) and drops every window - and the layer-shell surfaces + Wayland objects owned by them -
// through their normal Drop/dispose path, instead of the OS default (immediate termination, no teardown). A raw
// `kill -TERM` exited within ~100-200 ms both before and after clean handling was added, so it is not proven to be the
// cause of a reported logout delay (that likely sits in Plasma's session management or the compositor).
//
// The signals arrive as a GLib "unix signal source": GLib installs the real (async-signal-safe) handler itself and
// wakes the main loop, which then calls `quit_on_signal` like any other source callback - so nothing is polled (this
// replaced a 200 ms timer that checked a flag set by a libc handler). The safe Rust wrapper for this,
// `glib::unix_signal_add_local`, is gone from the glib 0.22 this project uses, so the same C function is declared here.
extern "C" {
    // glib-unix.h, exported by libglib-2.0 (which glib-sys already links).
    fn g_unix_signal_add(signum: libc::c_int, handler: GSourceFunc, user_data: gpointer) -> libc::c_uint;
}

/// Runs on the main loop (dispatched by GLib, not inside the signal handler), so calling into GTK here is safe.
unsafe extern "C" fn quit_on_signal(_user_data: gpointer) -> gboolean {
    if let Some(app) = gio::Application::default() {
        app.quit();
    }
    G_SOURCE_CONTINUE
}

fn main() -> glib::ExitCode {
    // Before anything reads ~/.config/normandy-shell/: copy the old sys-ally (or mass-effect-hud) folder over once (see lib.rs).
    normandy_hud::migrate_legacy_config();
    draw::load_bundled_font();
    // Normal single-instance GApplication (not NON_UNIQUE): `gapplication action io.github.terminus_star.NormandyHud ...` reaches
    // this process. Starting the program again therefore only sends "activate" to the running copy; everything below
    // runs on the FIRST activation only (starting the module again would be refused its guard name and quit the
    // working copy).
    let app = Application::builder().application_id(APP_ID).build();
    // The app is GApplication's default instance from its creation on, which `quit_on_signal` looks up.
    // SAFETY: a plain GLib call with a valid `extern "C"` callback that ignores its (null) user data.
    unsafe {
        g_unix_signal_add(libc::SIGTERM, Some(quit_on_signal), std::ptr::null_mut());
        g_unix_signal_add(libc::SIGINT, Some(quit_on_signal), std::ptr::null_mut());
    }
    let started = Cell::new(false);
    app.connect_activate(move |app| {
        if started.replace(true) {
            return;
        }
        draw::install_css();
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
