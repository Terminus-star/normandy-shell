//! `normandy-desktop`: the desktop-icon layer as its own program (the module is in lib.rs).
//!
//!   normandy-desktop --folder PATH [--state PATH] [--namespace NAME] [--whole-input]
//!   normandy-desktop --headless [--dir PATH | --folder URL|PATH] [--state PATH]
//!
//! Without `--headless` it puts the icon surfaces on screen (step D2). Until D5's desktop.conf exists, everything comes
//! from flags or `desktop.conf`: `--folder` may not be the desktop folder (`desktop:/`, `~/Desktop` or anything in it);
//! the real desktop is shown only with `enabled = on` in `desktop.conf` (owner's decision 2026-11-30), with the one-time
//! read-only import of Plasma's positions. `--namespace` is the layer-shell namespace (default
//! `normandy-desktop`); `--whole-input` (debug) makes the whole surface take input instead of only the icons' cells.
//! SIGTERM and SIGINT quit cleanly (the surfaces are removed and the guard name given back).
//!
//! `--headless` runs only the backend (no GTK application, no display needed: a plain glib MainLoop) and prints one JSON
//! line on start and after every change: {"t_ms": <ms since start>, "items": [{"name", "path", "icon", "thumb"}…]}
//! sorted by path, flushed per line, until killed. `icon` is the FIRST name of the item's icon chain (a string, as in
//! prototype B, so scratch/desktop-proto-test/compare.py reads both the same way). It is what scratch/desktop-proto-test
//! drives; without a folder it lists the desktop folder (read-only), as in D1.

use std::cell::RefCell;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use gtk::prelude::*;
use gtk::{gio, glib};
use normandy_desktop::model::{Item, Source};
use normandy_desktop::source::gio::GioSource;
use normandy_desktop::surface::{self, Options};
use normandy_desktop::DesktopModule;

const APP_ID: &str = "io.github.terminus_star.NormandyDesktop";
const USAGE: &str = "usage: normandy-desktop --folder PATH [--state PATH] [--namespace NAME] [--whole-input]\n       \
normandy-desktop --headless [--dir PATH | --folder URL|PATH] [--state PATH]";

/// The command line, parsed (no checks against the file system yet: see `gui_options`).
#[derive(Debug, Default, PartialEq)]
struct Cli {
    folder: Option<String>,
    state: Option<PathBuf>,
    headless: bool,
    namespace: Option<String>,
    whole_input: bool,
    help: bool,
}

/// Parses the arguments (without the program name). A flag that needs a value and has none is an error, so a
/// forgotten `--folder` value can never fall back to the desktop folder.
fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let flag = arg.to_string_lossy().into_owned();
        let mut value = |what: &str| -> Result<OsString, String> {
            args.next().filter(|v| !v.is_empty()).ok_or_else(|| format!("{flag} needs {what}"))
        };
        match flag.as_str() {
            "--dir" | "--folder" => cli.folder = Some(value("a folder")?.to_string_lossy().into_owned()),
            "--state" => cli.state = Some(PathBuf::from(value("a file")?)),
            "--namespace" => cli.namespace = Some(value("a name")?.to_string_lossy().into_owned()),
            "--whole-input" => cli.whole_input = true,
            "--headless" => cli.headless = true,
            "--help" | "-h" => cli.help = true,
            _ => return Err(format!("unknown argument {arg:?}")),
        }
    }
    Ok(cli)
}

/// The surfaces' options. `--folder` is always a scratch folder: it may not be the desktop folder `desktop_dir` (or inside it).
/// The real desktop is reached only through `desktop.conf` (`enabled = on`, owner's decision 2026-11-30): the folder is then
/// `[General] folder` (default `desktop:/`) and the one-time import of Plasma's positions is switched on (read-only, once).
fn gui_options(cli: &Cli, desktop_dir: &Path) -> Result<Options, String> {
    let conf = normandy_desktop::settings::parse_conf(&normandy_desktop::settings::load_conf()).0;
    gui_options_in(cli, desktop_dir, &conf)
}

/// `gui_options` with the `[General]` settings given (so the tests do not read the owner's desktop.conf).
fn gui_options_in(cli: &Cli, desktop_dir: &Path, conf: &normandy_desktop::settings::General) -> Result<Options, String> {
    use normandy_desktop::settings::Enabled;
    let real_desktop = cli.folder.is_none() && conf.enabled == Enabled::On;
    let from_conf = match conf.enabled {
        Enabled::Test if !conf.test_folder.is_empty() => Some(conf.test_folder.clone()),
        Enabled::On => Some(conf.folder.clone()),
        _ => None,
    };
    let spec = cli.folder.clone().or(from_conf).ok_or("--folder PATH is required, or set [General] enabled = test (with test_folder) or on in desktop.conf (enabled = off is the default)")?;
    let spec = spec.as_str();
    if !real_desktop && spec.starts_with("desktop:") {
        return Err("--folder desktop:/ is not allowed (use a scratch folder, or enabled = on in desktop.conf)".into());
    }
    let folder = folder_path(Some(spec));
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if !real_desktop && real(&folder).starts_with(real(desktop_dir)) {
        return Err(format!("--folder {} is the desktop folder (or inside it): not allowed (use enabled = on in desktop.conf)", folder.display()));
    }
    Ok(Options {
        folder,
        state: cli.state.clone().unwrap_or_else(default_state),
        namespace: cli.namespace.clone().unwrap_or_else(|| surface::DEFAULT_NAMESPACE.to_string()),
        whole_input: cli.whole_input,
        import: real_desktop,
    })
}

/// Ours, next to the other normandy-shell settings; `--state` lets a test use its own file.
fn default_state() -> PathBuf {
    glib::user_config_dir().join("normandy-shell").join("desktop-state.conf")
}

fn desktop_dir() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Desktop).unwrap_or_else(|| glib::home_dir().join("Desktop"))
}

fn main() -> glib::ExitCode {
    let cli = match parse_args(std::env::args_os().skip(1)) {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("normandy-desktop: {e}\n{USAGE}");
            return glib::ExitCode::from(2);
        }
    };
    if cli.help {
        println!("{USAGE}");
        return glib::ExitCode::SUCCESS;
    }
    if cli.headless {
        run_headless(&folder_path(cli.folder.as_deref()));
        return glib::ExitCode::SUCCESS;
    }
    // checked before GTK starts: a bad folder never puts anything on screen
    let opts = match gui_options(&cli, &desktop_dir()) {
        Ok(opts) => opts,
        Err(e) => {
            eprintln!("normandy-desktop: {e}\n{USAGE}");
            return glib::ExitCode::from(2);
        }
    };

    let app = gtk::Application::builder().application_id(APP_ID).build();
    quit_on_signals(&app);
    // GApplication is single-instance (see launcher/src/main.rs): everything runs on the FIRST activation only
    let started = std::cell::Cell::new(false);
    app.connect_activate(move |app| {
        if started.replace(true) {
            return;
        }
        let hold = app.hold();
        let module = DesktopModule::start(opts.clone());
        {
            let app = app.clone();
            module.on_refused(move || app.quit());
        }
        app.connect_shutdown(move |_| {
            module.stop();
            let _ = &hold;
        });
    });
    app.run_with_args::<&str>(&[])
}

// SIGTERM / SIGINT -> app.quit(), from the main loop (GLib's unix-signal source: the handler runs as a normal main-loop
// callback, not inside the signal handler, so it may call anything). glib-rs 0.22 no longer binds
// `g_unix_signal_add` (it moved to a separate crate), so the one function is declared here, as common/src/draw.rs does
// for Fontconfig; no new crate. Linux signal numbers.
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

#[link(name = "glib-2.0")]
extern "C" {
    fn g_unix_signal_add(signum: i32, handler: extern "C" fn(*mut std::ffi::c_void) -> i32, user_data: *mut std::ffi::c_void) -> u32;
}

thread_local! {
    /// The application the signal source quits (the source runs on the main thread, where this was set).
    static QUIT_APP: RefCell<Option<gtk::Application>> = const { RefCell::new(None) };
}

extern "C" fn on_quit_signal(data: *mut std::ffi::c_void) -> i32 {
    let signum = data as usize as i32;
    eprintln!("normandy-desktop: got signal {signum}; quitting");
    QUIT_APP.with(|app| {
        if let Some(app) = app.borrow().as_ref() {
            app.quit();
        }
    });
    // G_SOURCE_CONTINUE: a second signal still lands here (and quits again) instead of killing the process mid-way
    1
}

fn quit_on_signals(app: &gtk::Application) {
    QUIT_APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    for signum in [SIGINT, SIGTERM] {
        // SAFETY: a plain C function and an integer smuggled in the user-data pointer; GLib calls it on the default
        // main context (the one `app.run` iterates on this thread).
        unsafe {
            g_unix_signal_add(signum, on_quit_signal, signum as usize as *mut std::ffi::c_void);
        }
    }
}

/// The folder to show: a path, a `file://` URI, or `desktop:/` (= the XDG desktop folder, as KDE's desktop worker
/// does). Nothing given: the XDG desktop folder. Always absolute, so the printed paths are.
fn folder_path(spec: Option<&str>) -> PathBuf {
    let desktop = || glib::user_special_dir(glib::UserDirectory::Desktop).unwrap_or_else(|| glib::home_dir().join("Desktop"));
    let path = match spec {
        None => desktop(),
        Some(s) if s.starts_with("desktop:") => desktop(),
        Some(s) if s.starts_with("file:") => gio::File::for_uri(s).path().unwrap_or_else(desktop),
        Some(s) => PathBuf::from(s),
    };
    std::path::absolute(&path).unwrap_or(path)
}

fn run_headless(dir: &std::path::Path) {
    let start = Instant::now();
    let _watcher = GioSource.open(
        dir,
        Box::new(move |list, _renames| {
            let line = json_line(start.elapsed().as_millis() as u64, list);
            let mut out = std::io::stdout().lock();
            // a closed stdout is not a reason to stop (the contract: run until killed); the line is just lost
            let _ = writeln!(out, "{line}").and_then(|_| out.flush());
        }),
    );
    glib::MainLoop::new(None, false).run();
}

/// One output line: `{"t_ms": …, "items": [{"name", "path", "icon", "thumb"}…]}` (items already sorted by path).
fn json_line(t_ms: u64, items: &[Item]) -> String {
    let mut s = format!("{{\"t_ms\": {t_ms}, \"items\": [");
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        let thumb = item.thumb.as_deref().map(json_string).unwrap_or_else(|| "null".to_string());
        s.push_str(&format!(
            "{{\"name\": {}, \"path\": {}, \"icon\": {}, \"thumb\": {}}}",
            json_string(&item.name),
            json_string(&item.path),
            json_string(item.icon()),
            thumb
        ));
    }
    s.push_str("]}");
    s
}

/// A JSON string literal: quotes, backslashes and control characters escaped (everything else is valid UTF-8 as is).
fn json_string(text: &str) -> String {
    let mut s = String::with_capacity(text.len() + 2);
    s.push('"');
    for c in text.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            c if (c as u32) < 0x20 => s.push_str(&format!("\\u{:04x}", c as u32)),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_escaped_and_null_for_no_thumb() {
        let item = Item {
            name: "a \"q\" \\ \n\u{1}é".into(),
            file_name: "f".into(),
            path: "/d/f".into(),
            icons: vec!["text-plain".into(), "text-x-generic".into(), "unknown".into()],
            thumb: None,
            ..Item::default()
        };
        // `icon` is the first name of the chain
        assert_eq!(
            json_line(7, &[item.clone(), Item { thumb: Some("/t.png".into()), ..item }]),
            "{\"t_ms\": 7, \"items\": [{\"name\": \"a \\\"q\\\" \\\\ \\n\\u0001é\", \"path\": \"/d/f\", \"icon\": \"text-plain\", \"thumb\": null}, \
{\"name\": \"a \\\"q\\\" \\\\ \\n\\u0001é\", \"path\": \"/d/f\", \"icon\": \"text-plain\", \"thumb\": \"/t.png\"}]}"
        );
        assert_eq!(json_line(0, &[]), "{\"t_ms\": 0, \"items\": []}");
    }

    fn args(list: &[&str]) -> Result<Cli, String> {
        parse_args(list.iter().map(OsString::from))
    }

    #[test]
    fn cli_flags() {
        let cli = args(&["--folder", "/s/f", "--state", "/s/p.conf", "--namespace", "desktop", "--whole-input"]).unwrap();
        assert_eq!(
            cli,
            Cli {
                folder: Some("/s/f".into()),
                state: Some("/s/p.conf".into()),
                namespace: Some("desktop".into()),
                whole_input: true,
                ..Cli::default()
            }
        );
        // --dir is the same as --folder (compare.py's spelling), --headless and --help are switches
        assert_eq!(args(&["--dir", "/x", "--headless"]).unwrap(), Cli { folder: Some("/x".into()), headless: true, ..Cli::default() });
        assert!(args(&["-h"]).unwrap().help);
        // a flag without its value is an error (never a silent fall-back to the desktop folder)
        assert!(args(&["--folder"]).unwrap_err().contains("--folder needs"));
        assert!(args(&["--folder", ""]).is_err());
        assert!(args(&["--state"]).is_err());
        assert!(args(&["--namespace"]).is_err());
        assert!(args(&["--bogus"]).unwrap_err().contains("unknown argument"));
    }

    #[test]
    fn gui_options_need_a_folder_that_is_not_the_desktop() {
        let desktop = Path::new("/home/u/Desktop");
        let off = normandy_desktop::settings::General::default();
        // defaults: our namespace, icons-only input
        let opts = gui_options_in(&args(&["--folder", "/s/f", "--state", "/s/p.conf"]).unwrap(), desktop, &off).unwrap();
        assert_eq!(
            opts,
            Options { folder: "/s/f".into(), state: "/s/p.conf".into(), namespace: "normandy-desktop".into(), whole_input: false, import: false }
        );
        let opts = gui_options_in(&args(&["--folder", "/s/f", "--namespace", "desktop", "--whole-input"]).unwrap(), desktop, &off).unwrap();
        assert_eq!((opts.namespace.as_str(), opts.whole_input), ("desktop", true));
        // no folder, desktop:/, the desktop folder itself or anything inside it: refused
        assert!(gui_options_in(&args(&[]).unwrap(), desktop, &off).unwrap_err().contains("required"));
        assert!(gui_options_in(&args(&["--folder", "desktop:/"]).unwrap(), desktop, &off).is_err());
        assert!(gui_options_in(&args(&["--folder", "/home/u/Desktop"]).unwrap(), desktop, &off).is_err());
        assert!(gui_options_in(&args(&["--folder", "/home/u/Desktop/sub"]).unwrap(), desktop, &off).is_err());
        assert!(gui_options_in(&args(&["--folder", "file:///home/u/Desktop"]).unwrap(), desktop, &off).is_err());
        // a sibling with the same prefix is fine (path components, not string prefixes)
        assert!(gui_options_in(&args(&["--folder", "/home/u/Desktop2"]).unwrap(), desktop, &off).is_ok());
    }

    #[test]
    fn enabled_on_shows_the_real_desktop_and_imports_once() {
        use normandy_desktop::settings::{Enabled, General};
        let desktop = Path::new("/home/u/Desktop");
        let on = General { enabled: Enabled::On, ..General::default() };
        // no flag: the conf's folder (default desktop:/ = the XDG desktop folder), import switched on
        let opts = gui_options_in(&args(&["--state", "/s/p.conf"]).unwrap(), desktop, &on).unwrap();
        assert_eq!((opts.folder, opts.import), (folder_path(None), true));
        // a flag always wins and stays a scratch folder: no import, and the desktop is still refused as a flag
        let opts = gui_options_in(&args(&["--folder", "/s/f"]).unwrap(), desktop, &on).unwrap();
        assert_eq!((opts.folder, opts.import), (PathBuf::from("/s/f"), false));
        assert!(gui_options_in(&args(&["--folder", "desktop:/"]).unwrap(), desktop, &on).is_err());
        // test mode: the scratch folder, never an import; off: nothing to show
        let test = General { enabled: Enabled::Test, test_folder: "/s/t".into(), ..General::default() };
        let opts = gui_options_in(&args(&[]).unwrap(), desktop, &test).unwrap();
        assert_eq!((opts.folder, opts.import), (PathBuf::from("/s/t"), false));
        assert!(gui_options_in(&args(&[]).unwrap(), desktop, &General::default()).is_err());
    }

    #[test]
    fn folder_specs() {
        assert_eq!(folder_path(Some("/a/b")), PathBuf::from("/a/b"));
        assert_eq!(folder_path(Some("file:///a/b%20c")), PathBuf::from("/a/b c"));
        assert_eq!(folder_path(Some("desktop:/")), folder_path(None));
    }
}
