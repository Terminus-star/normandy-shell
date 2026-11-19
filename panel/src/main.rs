//! `normandy-panel`: the panel as its own program, the fallback for when the HUD does not run the bar module
//! (lib.rs). If another copy already holds the bar's guard name, this program quits instead of drawing a second bar.
//!   gapplication action io.github.terminus_star.NormandyPanel panel-toggle    hides / shows the bar without stopping it

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib, Application};
use normandy_common::draw;
use normandy_panel::PanelModule;

const APP_ID: &str = "io.github.terminus_star.NormandyPanel";

fn main() -> glib::ExitCode {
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
        let module = PanelModule::start(app);
        {
            let app = app.clone();
            module.on_refused(move || app.quit());
        }
        let action = gio::SimpleAction::new("panel-toggle", None);
        {
            let module = Rc::clone(&module);
            action.connect_activate(move |_action, _param| module.toggle_visible());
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
