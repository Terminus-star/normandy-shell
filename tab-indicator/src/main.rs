//! `normandy-tabbar`: the tab bar as its own program. The bar itself is the `TabBarModule` in lib.rs; this file only
//! sets up the application (font, signals, hold) and starts the module. If another copy already holds the module's
//! guard name, this program quits instead of drawing a second bar.

use std::sync::atomic::{AtomicBool, Ordering};

use gtk::glib;
use gtk::prelude::*;
use gtk::Application;
use normandy_tabbar::{activate_window, hypr, TabBarModule};

const APP_ID: &str = "io.github.terminus_star.NormandyTabbar";
/// The tab bar's assets: tab-indicator/assets in the repository, or its packaged copy.
fn asset_dir() -> std::path::PathBuf {
    normandy_common::source_path("tab-indicator/assets", concat!(env!("CARGO_MANIFEST_DIR"), "/assets"))
}

// Set from the signal handler, polled from the GLib main loop. A raw POSIX signal
// handler can't safely do anything but trivial work (no allocation, no D-Bus calls, no
// GTK) — so it only flips this flag, and the real cleanup (app.quit(), which fires the
// shutdown handler that stops the module and so unloads the KWin script) happens from
// ordinary main-loop context via the timeout in install_quit_on_signal().
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_quit_signal(_signum: libc::c_int) {
    QUIT_REQUESTED.store(true, Ordering::SeqCst);
}

/// Without this, a plain `kill` (SIGTERM) or Ctrl+C terminates the process without ever
/// running GTK's `shutdown` signal — confirmed empirically: killing the process left its
/// KWin script loaded, so every restart would orphan another one. glib-rs doesn't expose
/// g_unix_signal_add in this version (searched glib and glib-sys — no match), so this is
/// a raw libc::signal flag polled by a short timeout instead.
fn install_quit_on_signal(app: &Application) {
    // SAFETY: handle_quit_signal only performs an atomic store, which is
    // async-signal-safe.
    unsafe {
        libc::signal(libc::SIGTERM, handle_quit_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, handle_quit_signal as *const () as libc::sighandler_t);
    }
    let app = app.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        if QUIT_REQUESTED.load(Ordering::SeqCst) {
            app.quit();
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn main() -> glib::ExitCode {
    // Test helpers for the nested-Hyprland run (scripts/hy3-bar-test.sh); no window is opened.
    //   --dump-tabs              prints what the Hyprland source reads (the tab groups)
    //   --hypr-activate <addr>   focuses a window exactly as clicking its tab does
    //   --hypr-request <text>    sends raw text to Hyprland's command socket, prints the reply
    let args: Vec<String> = std::env::args().collect();
    let value_after = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    if args.iter().any(|a| a == "--dump-tabs") {
        match hypr::Hypr::detect() {
            Some(h) => println!("{:#?}", h.snapshot()),
            None => eprintln!("no Hyprland socket found"),
        }
        return glib::ExitCode::SUCCESS;
    }
    // --activate <id> works for both backends: a KWin internalId ("{...}") or a Hyprland address ("0x...").
    if let Some(address) = value_after("--hypr-activate").or_else(|| value_after("--activate")) {
        activate_window(&address);
        return glib::ExitCode::SUCCESS;
    }
    if let Some(text) = value_after("--hypr-request") {
        match hypr::raw_request(&text) {
            Ok(reply) => print!("{reply}"),
            Err(err) => eprintln!("{err}"),
        }
        return glib::ExitCode::SUCCESS;
    }
    load_bundled_font();
    // NON_UNIQUE: single-instance is the module's D-Bus guard name now. With GApplication's own uniqueness a
    // second copy would only forward "activate" to the first, whose handler would then be refused its name and
    // quit the running bar.
    let app = Application::builder().application_id(APP_ID).flags(gtk::gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_activate(|app| {
        install_quit_on_signal(app);
        // The name arrives asynchronously, and with no window yet GApplication would exit after activate:
        // this hold keeps the program up while the module waits for its guard name.
        let hold = app.hold();
        let module = TabBarModule::start(app);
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

// Same FFI/reasoning as normandy-hud's load_bundled_font — copied verbatim rather
// than shared, since these are two independent binaries/repos with no shared crate.
#[link(name = "fontconfig")]
extern "C" {
    fn FcConfigAppFontAddFile(config: *mut std::ffi::c_void, file: *const std::os::raw::c_char) -> i32;
}

fn load_bundled_font() {
    let path = asset_dir().join("Slider.TTF");
    let (Some(path_str), true) = (path.to_str(), path.exists()) else {
        eprintln!("warning: bundled font not found at {}", path.display());
        return;
    };
    let Ok(c_path) = std::ffi::CString::new(path_str) else {
        return;
    };
    // SAFETY: c_path is a valid NUL-terminated string for the duration of this call.
    let ok = unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), c_path.as_ptr()) };
    if ok == 0 {
        eprintln!("warning: FcConfigAppFontAddFile failed for {}", path.display());
    }
}
