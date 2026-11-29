//! `normandy-launcher`: the start menu as its own program (the module is in lib.rs).
//!   gapplication action io.github.terminus_star.NormandyLauncher launcher-toggle    shows / hides the launcher
//!   busctl --user call io.github.terminus_star.NormandyLauncher /io/github/terminus_star/NormandyLauncher/Control io.github.terminus_star.NormandyLauncher.Control Toggle
//!   Meta+Space (registered with kglobalaccel as "Normandy Launcher")
//! Starting the program a second time does NOT stop the first (see below); use launcher/normandy-launcher-toggle.sh.
//!   busctl --user call io.github.terminus_star.NormandyLauncher /io/github/terminus_star/NormandyLauncher/Control io.github.terminus_star.NormandyLauncher.Control ReloadIcons
//!                                                                          reloads the icons now (also done when KDE says the icons changed)
//! Restart (new build, or anything wrong):  pkill -x normandy-launch   then   launcher/normandy-launcher-toggle.sh

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib, Application};
use normandy_common::draw;
use normandy_launcher::LauncherModule;

const APP_ID: &str = "io.github.terminus_star.NormandyLauncher";

fn main() -> glib::ExitCode {
    // before anything starts a thread (see the function)
    normandy_launcher::use_one_malloc_arena();
    draw::load_bundled_font();
    let app = Application::builder().application_id(APP_ID).build();
    // GApplication is single-instance: starting the program again does not run a second copy, it sends "activate" to
    // this one. So everything below runs on the FIRST activation only; a later launch changes nothing (starting the
    // module again would be refused the guard name and quit this, the working, copy).
    let started = std::cell::Cell::new(false);
    app.connect_activate(move |app| {
        if started.replace(true) {
            return;
        }
        draw::install_css();
        let hold = app.hold();
        let module = LauncherModule::start(app);
        {
            let app = app.clone();
            module.on_refused(move || app.quit());
        }
        // Meta+Space and the D-Bus Toggle / Show / Hide reach the running window directly (no process is started).
        if let Some(connection) = app.dbus_connection() {
            module.export_control(&connection);
        }
        module.register_shortcut();
        let action = gio::SimpleAction::new("launcher-toggle", None);
        {
            let module = Rc::clone(&module);
            action.connect_activate(move |_action, _param| module.toggle());
        }
        app.add_action(&action);
        // Keep the module and the hold alive for the program's lifetime; stop cleanly on quit.
        app.connect_shutdown(move |_| {
            module.stop();
            let _ = &hold;
        });
    });
    app.run()
}
