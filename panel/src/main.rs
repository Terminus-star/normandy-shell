//! `normandy-panel`: the panel as its own program, the fallback for when the HUD does not run the bar module
//! (lib.rs). If another copy already holds the bar's guard name, this program quits instead of drawing a second bar.
//!   gapplication action io.github.terminus_star.NormandyPanel panel-toggle    hides / shows the bar without stopping it
//!   normandy-panel --shortcuts    also takes over plasmashell's global shortcuts (launcher, Meta+1..0, activities, show desktop)
//!                                 while plasmashell is not running (shortcuts.rs); refused while it is
//!   normandy-panel --shell        shell mode (plasmashell stopped): a `Compare` panel (the main bar's default) becomes the real
//!                                 one, so it hides / reserves space by its visibility and sits under fullscreen windows

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib, Application};
use normandy_common::draw;
use normandy_panel::{PanelModule, Shortcuts};

const APP_ID: &str = "io.github.terminus_star.NormandyPanel";

// With --shortcuts, SIGTERM / SIGINT quit through app.quit(), so connect_shutdown gives the global keys back (the HUD does the same,
// src/main.rs; `glib::unix_signal_add_local` is gone from glib 0.22, hence the C function). Signal numbers: SIGINT 2, SIGTERM 15.
extern "C" {
    fn g_unix_signal_add(signum: i32, handler: glib::ffi::GSourceFunc, user_data: glib::ffi::gpointer) -> u32;
}

unsafe extern "C" fn quit_on_signal(_user_data: glib::ffi::gpointer) -> glib::ffi::gboolean {
    if let Some(app) = gio::Application::default() {
        app.quit();
    }
    glib::ffi::G_SOURCE_CONTINUE
}

fn main() -> glib::ExitCode {
    // GApplication would reject an option it does not know, so the flag is taken out of the arguments it sees.
    let mut args: Vec<String> = std::env::args().collect();
    let want_shortcuts = args.iter().any(|a| a == "--shortcuts");
    normandy_panel::set_shell_mode(args.iter().any(|a| a == "--shell"));
    args.retain(|a| a != "--shortcuts" && a != "--shell");
    draw::load_bundled_font();
    let app = Application::builder().application_id(APP_ID).build();
    if want_shortcuts {
        // SAFETY: plain GLib calls with a valid `extern "C"` callback that ignores its (null) user data; the app is the default instance.
        unsafe {
            g_unix_signal_add(15, Some(quit_on_signal), std::ptr::null_mut());
            g_unix_signal_add(2, Some(quit_on_signal), std::ptr::null_mut());
        }
    }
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
        let shortcuts = if want_shortcuts {
            Shortcuts::start().map_err(|e| eprintln!("normandy-panel: --shortcuts: {e}")).ok()
        } else {
            None
        };
        // Keep the module and the hold alive for the program's lifetime; stop cleanly on quit.
        app.connect_shutdown(move |_| {
            if let Some(s) = &shortcuts {
                s.stop();
            }
            module.stop();
            let _ = &hold;
        });
    });
    app.run_with_args(&args)
}
