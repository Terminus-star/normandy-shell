//! `normandy-host`: every component in ONE process (the "monolithic" choice). It runs the same modules the
//! standalone programs run: the HUD (normandy-hud), the panel (normandy-panel) and the tab bar
//! (normandy-tabbar). Start either this host or the standalone programs (host/normandy-host-toggle.sh switches).
//!
//! It takes the HUD's app id, io.github.terminus_star.NormandyHud, so the HUD's commands work the same in both setups
//! (`gapplication action io.github.terminus_star.NormandyHud popup-sddm`, the mpv script's `mpv-state` reports); the shell's
//! `panel-toggle` is an action of this app too:   gapplication action io.github.terminus_star.NormandyHud panel-toggle
//!
//! Each module still guards itself with its own D-Bus name: one that is already running elsewhere (a standalone shell,
//! say) is refused here and stays off, and the rest run normally.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib, Application};
use normandy_common::draw;
use normandy_hud::HudModule;
use normandy_panel::PanelModule;
use normandy_tabbar::TabBarModule;

const APP_ID: &str = "io.github.terminus_star.NormandyHud";

// Same as the HUD program: SIGTERM / SIGINT set this flag (an atomic store is async-signal-safe) and the main loop
// quits cleanly, so every module's stop() runs (the tab bar unloads its KWin script, the HUD releases its media keys).
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn request_shutdown(_signum: libc::c_int) {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
}

fn main() -> glib::ExitCode {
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
        let shell = PanelModule::start(app);
        let tabbar = TabBarModule::start(app);
        // A refused module just stays off here (its standalone copy runs it); the host keeps the others.
        hud.on_refused(|| eprintln!("normandy-host: the HUD runs elsewhere; not starting it here"));
        shell.on_refused(|| eprintln!("normandy-host: the panel runs elsewhere; not starting it here"));
        tabbar.on_refused(|| eprintln!("normandy-host: the tab bar runs elsewhere; not starting it here"));

        let action = gio::SimpleAction::new("panel-toggle", None);
        {
            let shell = Rc::clone(&shell);
            action.connect_activate(move |_action, _param| shell.toggle_visible());
        }
        app.add_action(&action);

        app.connect_shutdown(move |_| {
            tabbar.stop();
            shell.stop();
            hud.stop();
            let _ = &hold;
        });
    });
    app.run()
}
