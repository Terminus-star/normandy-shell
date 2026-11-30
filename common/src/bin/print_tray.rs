//! Dev tool: runs a tray host (`tray::host::Host`) and prints every StatusNotifierItem with its fields, then each
//! live change. Read-only towards the items: it registers one extra host with the watcher and reads properties; it
//! never calls Activate, SecondaryActivate, Scroll or ContextMenu. Plasma's own tray host is not affected.
//!
//!     cargo run --release -p normandy-common --bin print_tray -- --seconds 10
//!
//! Without `--seconds` it runs until SIGINT (Ctrl+C) or SIGTERM.

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::glib::ffi::{gboolean, gpointer, GSourceFunc, G_SOURCE_CONTINUE};
use normandy_common::theme;
use normandy_common::tray::host::{Host, TrayEvent};
use normandy_common::tray::{Icon, IconSource, TrayItem};

// The safe `glib::unix_signal_add_local` is not in glib 0.22, so the C function is declared (as in src/main.rs).
extern "C" {
    fn g_unix_signal_add(signum: libc::c_int, handler: GSourceFunc, user_data: gpointer) -> libc::c_uint;
}

thread_local! {
    static MAIN_LOOP: glib::MainLoop = glib::MainLoop::new(None, false);
}

/// Runs on the main loop (GLib dispatches the signal as a normal source), so quitting the loop here is safe.
unsafe extern "C" fn quit_on_signal(_user_data: gpointer) -> gboolean {
    MAIN_LOOP.with(|l| l.quit());
    G_SOURCE_CONTINUE
}

fn icon_text(icon: &Icon, theme_path: &str) -> String {
    let sizes = |icon: &Icon| icon.pixmaps.iter().map(|p| format!("{}x{}", p.width, p.height)).collect::<Vec<_>>().join(",");
    let mut out = match icon.source(theme_path) {
        IconSource::None => "none".to_string(),
        IconSource::File(path) => format!("file:{path}"),
        IconSource::Themed { name, theme_path: Some(dir) } => format!("theme:{name} (IconThemePath {dir})"),
        IconSource::Themed { name, theme_path: None } => format!("theme:{name}"),
        IconSource::Pixmaps(_) => {
            // what the panel would do with it: tint a one-colour glyph with the palette's icon_ink, else draw as sent
            let ink = theme::load("print_tray").icon_ink;
            let decision = match icon.best_pixmap_tinted(24, ink) {
                Some(Cow::Owned(_)) => format!("tint:{}", theme::to_hex(ink)),
                _ => "keep".to_string(),
            };
            format!("pixmap:{} [{decision}]", sizes(icon))
        }
    };
    // a name and pixmaps together: show both
    if !icon.name.is_empty() && !icon.pixmaps.is_empty() {
        out.push_str(&format!(" +pixmap:{}", sizes(icon)));
    }
    out
}

fn describe(item: &TrayItem) -> String {
    let tp = item.icon_theme_path.as_str();
    let tip = if item.tooltip.title.is_empty() && item.tooltip.text.is_empty() {
        String::new()
    } else {
        format!(" tooltip={:?}/{:?}", item.tooltip.title, item.tooltip.text.chars().take(40).collect::<String>())
    };
    format!(
        "id={:?} category={:?} status={:?} title={:?} icon={} attention={} overlay={} menu={} item_is_menu={} window_id={}{tip}",
        item.id,
        item.category,
        item.status,
        item.title,
        icon_text(&item.icon, tp),
        icon_text(&item.attention, tp),
        icon_text(&item.overlay, tp),
        item.menu.as_deref().unwrap_or("-"),
        item.item_is_menu as u8,
        item.window_id,
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let seconds = match args.iter().position(|a| a == "--seconds") {
        Some(i) => match args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
            Some(n) => Some(n),
            None => {
                eprintln!("usage: print_tray [--seconds N]");
                std::process::exit(2);
            }
        },
        None => None,
    };

    // SAFETY: plain GLib calls with a valid `extern "C"` callback that ignores its (null) user data.
    unsafe {
        g_unix_signal_add(libc::SIGINT, Some(quit_on_signal), std::ptr::null_mut());
        g_unix_signal_add(libc::SIGTERM, Some(quit_on_signal), std::ptr::null_mut());
    }

    let Some(host) = Host::new() else {
        eprintln!("print_tray: no session bus");
        std::process::exit(1);
    };
    println!("host: {}", host.host_name());
    let events = Rc::new(Cell::new(0u32));
    let counter = Rc::clone(&events);
    host.connect(move |event| {
        counter.set(counter.get() + 1);
        match event {
            TrayEvent::Added(address, item) => println!("+ {address}\n    {}", describe(item)),
            TrayEvent::Changed(address, item, groups) => {
                println!("~ {address} changed {:?}\n    {}", groups.iter().collect::<Vec<_>>(), describe(item))
            }
            TrayEvent::Removed(address) => println!("- {address}"),
        }
    });

    if let Some(n) = seconds {
        glib::timeout_add_local_once(Duration::from_secs(n), || MAIN_LOOP.with(|l| l.quit()));
    }
    MAIN_LOOP.with(|l| l.run());

    println!("watcher present: {}; {} items at exit; {} events", host.has_watcher(), host.items().len(), events.get());
    drop(host);
    // let the name release go out before the process ends (the bus would release it at exit anyway)
    let ctx = glib::MainContext::default();
    let until = std::time::Instant::now() + Duration::from_millis(100);
    while std::time::Instant::now() < until {
        ctx.iteration(false);
    }
}
