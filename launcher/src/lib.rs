//! The Normandy launcher (start menu) as a start/stop module, with a thin program on top (src/main.rs).
//! Step 1: the window (a layer-shell overlay the compositor centres), the art's frame, the mode tabs (Search, Apps,
//! Files), the pinned apps, the recent files, the app grid, and the Sleep / Shut down buttons. The title plate is the search
//! field (see `search.rs`): applications are matched in memory, files come from Amalgam Search over its Unix socket (its
//! server started on show and stopped after the hide when no socket was there); KRunner's D-Bus runners are only a
//! fallback (launcher.conf `krunner = fallback`; off by default).
//!
//! Never twice: like the panel, the module first asks for the D-Bus name `io.github.terminus_star.NormandyLauncherService` and builds
//! its window only once it owns it; a second copy finds the name taken and stays off.

mod anim;
mod blur;
mod data;
mod layout;
pub mod menu;
mod search;
mod sheet_area;
mod sort;
mod view;
mod warm;
mod wheel;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, gio, glib, Application, ApplicationWindow, DrawingArea};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use normandy_common::kde_settings::{self, KdeSettings};

use data::{Data, Launch};
use layout::{Action, Geo, Grip, Mode, Target};
use search::{Event, HitSource, KeyCmd};
use sheet_area::SheetArea;
use view::{Backing, IconsExt};

thread_local! {
    /// When the last show was requested, and whether its first frame has been logged yet (the latency log: see `mark`).
    static SHOW_TIMING: Cell<Option<(std::time::Instant, bool)>> = const { Cell::new(None) };
}

/// Starts the latency clock of a show (called the moment the toggle / show request arrives).
fn timing_start() {
    SHOW_TIMING.with(|t| t.set(Some((std::time::Instant::now(), false))));
    eprintln!("normandy-launcher: t+0.0 ms show requested");
}

/// Logs `what` with the milliseconds since the show was requested (nothing when no show is being timed).
fn mark(what: &str) {
    SHOW_TIMING.with(|t| {
        if let Some((start, _)) = t.get() {
            eprintln!("normandy-launcher: t+{:.1} ms {what}", start.elapsed().as_secs_f64() * 1000.0);
        }
    });
}

/// Whether the first frame after the last show request has been painted (`mark_first_frame`).
fn first_frame_done() -> bool {
    SHOW_TIMING.with(|t| matches!(t.get(), Some((_, true))))
}

/// Logs the first frame painted after a show request (once per show); true when this call was that first frame.
fn mark_first_frame() -> bool {
    let first = SHOW_TIMING.with(|t| match t.get() {
        Some((start, false)) => {
            t.set(Some((start, true)));
            true
        }
        _ => false,
    });
    if first {
        mark("first frame painted");
        // The same moment on the wall clock (CLOCK_REALTIME, ns since the epoch), so scripts/launcher-memory-test.sh can
        // measure "process started -> first frame" against its own `date +%s%N`.
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        eprintln!("normandy-launcher: first frame wall-clock-ns {ns}");
    }
    first
}

/// How long after the first icon-changed signal the icons are reloaded; signals that arrive meanwhile join that one reload.
const RELOAD_WINDOW_MS: u64 = 300;

/// The text cursor's blink: on and off for this long each (the owner's ~530 ms), and only for this long after the last key
/// or click (GTK's gtk-cursor-blink-timeout, 10 s), then it stays on (`Running::restart_blink`).
const BLINK_MS: u64 = 530;
const BLINK_TIMEOUT_MS: u64 = 10_000;

/// Turns a burst of requests into one action (`Running::request_reload`): the first request starts a window and must arm the
/// timer; requests until the timer fires are absorbed. (KDE sends several signals for one change; an install, many.)
/// A request is light (the app lists only: an application change) or full (the icons too: KDE's icon change); one full
/// request in the window makes the whole window full, so a pending light refresh never swallows an icon change.
#[derive(Default)]
struct Coalesce {
    waiting: Cell<bool>,
    /// Why the icons must be reloaded too (the first full request of the window), None for a light window.
    full: Cell<Option<&'static str>>,
}

impl Coalesce {
    /// A request arrived (`full`: Some(why) when the icons must be reloaded): true when the caller has to arm the timer
    /// (nobody was waiting yet).
    fn request(&self, full: Option<&'static str>) -> bool {
        if self.full.get().is_none() {
            self.full.set(full);
        }
        !self.waiting.replace(true)
    }

    /// The timer fired and the action is about to run: the next request starts a new window. Some(why) when any request
    /// of this window asked for the icons.
    fn fired(&self) -> Option<&'static str> {
        self.waiting.set(false);
        self.full.take()
    }
}

/// What is watched for application changes (`app_watch_paths`): the XDG `applications/` folders and three files.
#[derive(Debug, PartialEq)]
struct AppWatchPaths {
    /// Every `applications/` folder GIO reads, user first (it may not exist; see `watch_app_paths`).
    dirs: Vec<std::path::PathBuf>,
    /// Single files: the user's mimeapps.list (config and data) and KMenuEdit's menu (its hides).
    files: Vec<std::path::PathBuf>,
}

/// The paths whose changes mean "the installed applications changed", from the environment's values (None or "" =
/// unset): XDG_DATA_HOME (default ~/.local/share) and each XDG_DATA_DIRS entry (default /usr/local/share:/usr/share)
/// with `applications` appended, and the files ~/.config/mimeapps.list, ~/.local/share/applications/mimeapps.list and
/// ~/.config/menus/applications-kmenuedit.menu (XDG_CONFIG_HOME default ~/.config). Relative entries are ignored (the
/// XDG spec says so), duplicates are dropped. Pure, so a test can feed it any environment.
///
/// Why not GIO's `AppInfoMonitor`: GLib's desktop-file code watches the whole ~/.config folder (for mimeapps.list), so
/// it fired on every write there; plasmashell rewrites its appletsrc in ~/.config every few seconds, and each firing
/// read all the apps again (35-70 ms CPU, ~every 10 s, measured 2026-11-22).
fn app_watch_paths(home: &std::path::Path, data_home: Option<&str>, data_dirs: Option<&str>, config_home: Option<&str>) -> AppWatchPaths {
    use std::path::PathBuf;
    let absolute = |v: Option<&str>| v.filter(|s| s.starts_with('/')).map(PathBuf::from);
    let data_home = absolute(data_home).unwrap_or_else(|| home.join(".local/share"));
    let config_home = absolute(config_home).unwrap_or_else(|| home.join(".config"));
    let system: Vec<PathBuf> = match data_dirs.filter(|s| !s.is_empty()) {
        Some(list) => list.split(':').filter(|s| s.starts_with('/')).map(PathBuf::from).collect(),
        None => vec![PathBuf::from("/usr/local/share"), PathBuf::from("/usr/share")],
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for d in std::iter::once(data_home.clone()).chain(system) {
        let apps = d.join("applications");
        if !dirs.contains(&apps) {
            dirs.push(apps);
        }
    }
    let files = vec![config_home.join("mimeapps.list"), data_home.join("applications/mimeapps.list"), config_home.join("menus/applications-kmenuedit.menu")];
    AppWatchPaths { dirs, files }
}

/// `app_watch_paths` for this process's environment.
fn app_watch_paths_from_env() -> AppWatchPaths {
    let var = |k: &str| std::env::var(k).ok();
    app_watch_paths(&glib::home_dir(), var("XDG_DATA_HOME").as_deref(), var("XDG_DATA_DIRS").as_deref(), var("XDG_CONFIG_HOME").as_deref())
}

/// The events that mean a file is there, changed or gone (`ChangesDoneHint`, not every `Changed` of one write). With
/// WATCH_MOVES a rename inside the folder is `Renamed`, in or out of it `MovedIn` / `MovedOut` (KDE saves by renaming a
/// new file over the old one).
fn app_watch_event(event: gio::FileMonitorEvent) -> bool {
    use gio::FileMonitorEvent as E;
    matches!(event, E::ChangesDoneHint | E::Created | E::Deleted | E::MovedIn | E::MovedOut | E::Renamed)
}

/// Starts the monitors for `paths` and calls `on_change` for each change that counts. Keep the monitors alive.
/// * An `applications/` folder that exists: it and its subfolders (one monitor each; GIO monitors are not recursive).
/// * One that does not exist: its parent is watched for `applications` appearing (a missing path would make GLib poll
///   for it every few seconds); when the parent is missing too, it is skipped.
/// * A file: watched (GLib watches its folder and passes on that file's events only); skipped when its folder is missing.
///
/// Returns the monitors and one line saying what is watched (for the log). Call again after a change, so a new
/// subfolder or a newly made `applications/` is watched too.
fn watch_app_paths(paths: &AppWatchPaths, on_change: Rc<dyn Fn()>) -> (Vec<gio::FileMonitor>, String) {
    let mut monitors = Vec::new();
    let (mut watched, mut parents, mut skipped) = (0usize, Vec::new(), Vec::new());
    let mut add = |monitor: Result<gio::FileMonitor, glib::Error>, only: Option<&'static str>| {
        let Ok(monitor) = monitor else { return false };
        let on_change = Rc::clone(&on_change);
        monitor.connect_changed(move |_m, file, other, event| {
            if !app_watch_event(event) {
                return;
            }
            // a parent's monitor: only `applications` itself counts (made, moved in, or renamed to it)
            if let Some(name) = only {
                let is = |f: Option<&gio::File>| f.and_then(|f| f.basename()).is_some_and(|b| b == std::path::Path::new(name));
                if !is(Some(file)) && !is(other) {
                    return;
                }
            }
            on_change();
        });
        monitors.push(monitor);
        true
    };
    let flags = gio::FileMonitorFlags::WATCH_MOVES;
    for dir in &paths.dirs {
        if dir.is_dir() {
            // the folder and its subfolders (a few levels: GIO reads them as `sub-name.desktop` ids)
            let mut stack = vec![(dir.clone(), 0)];
            while let Some((d, depth)) = stack.pop() {
                if add(gio::File::for_path(&d).monitor_directory(flags, gio::Cancellable::NONE), None) {
                    watched += 1;
                }
                if depth < 4 {
                    for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                        if e.file_type().is_ok_and(|t| t.is_dir()) {
                            stack.push((e.path(), depth + 1));
                        }
                    }
                }
            }
        } else if let Some(parent) = dir.parent().filter(|p| p.is_dir()) {
            if add(gio::File::for_path(parent).monitor_directory(flags, gio::Cancellable::NONE), Some("applications")) {
                parents.push(parent.display().to_string());
            }
        } else {
            skipped.push(dir.display().to_string());
        }
    }
    for file in &paths.files {
        if file.parent().is_some_and(|p| p.is_dir()) {
            if add(gio::File::for_path(file).monitor_file(flags, gio::Cancellable::NONE), None) {
                watched += 1;
            }
        } else {
            skipped.push(file.display().to_string());
        }
    }
    let line = format!(
        "{watched} folders/files watched; parents watched for a missing applications/: [{}]; skipped (parent missing too): [{}]",
        parents.join(", "),
        skipped.join(", ")
    );
    (monitors, line)
}

/// Makes every thread allocate from ONE malloc arena. Call first thing in `main`, before GTK starts its threads.
/// Why: glibc gives each thread that allocates its own arena, and freed memory goes back only to the arena it came
/// from. An icon reload loads ~330 pixbufs on GLib's pool threads (gdk-pixbuf's glycin loaders), while the theme index
/// is built on the main thread. With many arenas, each reload left more freed-but-kept heap behind. Measured live with
/// 25 ReloadIcons (2026-11-21): heap in use flat at ~47 MB, yet RssAnon went 53 -> 94 MiB; with one arena it went
/// 52 -> 61 MiB and then stayed there. The launcher is a mostly idle, mostly single-threaded GUI, so sharing one arena
/// costs nothing that can be noticed.
pub fn use_one_malloc_arena() {
    // SAFETY: mallopt only changes malloc's tuning; it is called before any other thread exists.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
}

/// Gives the heap the program has freed back to the OS (glibc's `malloc_trim(0)`): free() alone keeps the pages in the
/// process, so the resident size would not shrink. True when memory was released.
fn return_heap_to_os() -> bool {
    // SAFETY: malloc_trim takes only a padding size and touches only malloc's own bookkeeping.
    unsafe { libc::malloc_trim(0) != 0 }
}

/// The D-Bus control interface of the running launcher (exported by `LauncherModule::export_control`).
pub const CONTROL_PATH: &str = "/io/github/terminus_star/NormandyLauncher/Control";
pub const CONTROL_IFACE: &str = "io.github.terminus_star.NormandyLauncher.Control";
/// `OpenMenuForFirstPin` is a TEST-ONLY developer aid (scratch/menu-live/run-launcher-menu.sh): it opens the right-click menu of
/// the first pinned tile exactly as a right-click on it would, with no pointer, and returns the menu's request id ("" when the
/// launcher is hidden or there is no pin). Nothing else calls it.
///
/// `ShowFrom` / `ToggleFrom` (x, y, output) are `Show` / `Toggle` with the place the launcher was asked from: `output` is the
/// connector name of the screen to show it on (empty: whichever the compositor picks). `x` and `y` (output-logical px; the
/// panel's start button) are KEPT FOR COMPATIBILITY and unused: since the scroll animation the sheet unfolds in place (its
/// bottom part stays, the top part rises), not from a line at the caller's place.
///
/// `ShowFileSearch` / `ToggleFileSearch` (output, activation_token) open the files-only pop-up (a separate Alt+Space
/// action): `output` is the connector name (empty: the same compositor-chosen output a plain Show uses), and
/// `activation_token` is accepted for callers that have one. `ShowFrom` has no token argument and the window never
/// receives one, so this token is ignored too; the file opened with Enter gets the window's own xdg-activation token,
/// as every result does. The pop-up starts folded (only the title/search bar) and unfolds on the first character.
///
/// `ReloadIcons` reloads the icons now, like the icon-changed signal does (see `Running::reload_icons`): the icon theme name
/// is read again, the icon cache starts empty, the lists are read again. Use it after changing icon files by hand:
///   busctl --user call io.github.terminus_star.NormandyLauncher /io/github/terminus_star/NormandyLauncher/Control io.github.terminus_star.NormandyLauncher.Control ReloadIcons
/// `SetPanels` (panels) is called by launcher/kwin-script/panels.js, which the launcher loads into KWin itself: the panels'
/// rectangles, so that clicks on them reach them (see `panel_holes`). Format: records separated by U+001E, each
/// `output U+001F x U+001F y U+001F width U+001F height` (global logical coordinates). Nothing else needs to call it.
///
/// `Dismiss` (why) is called by the same script when another window appears or takes over (a screenshot tool, a window
/// opened from its result, a panel's context menu): the launcher is above all of them and would cover them, so it hides,
/// unless it was shown a moment ago (`DISMISS_GRACE`). `why` is only for the log. The panels get no delay of their own: the
/// `.Open` bus name (which makes the panel widget raise its status) goes with the hide, and Plasma decides when a panel hides
/// (the pointer over it, a menu open on it, focus), as when a task is clicked without the launcher.
/// `popup`: the window is a panel's own popup (its context menu). KWin closes a popup when the launcher, the active window,
/// is unmapped (making the panel the active window first was tried: KWin refuses to activate a panel), so the launcher is only
/// parked: shrunk to 1 x 1 px with no anchors, no input, still mapped. `PopupClosed` (the script saw that popup close) ends
/// the parking.
///
/// RESTART (the build changed, or anything else is wrong): `pkill -x normandy-launch`, then `launcher/normandy-launcher-toggle.sh`
/// (it starts the launcher hidden when none runs; the process name is cut to 15 characters, hence `normandy-launch`).
const CONTROL_XML: &str = "<node><interface name='io.github.terminus_star.NormandyLauncher.Control'>\
    <method name='Toggle'/><method name='Show'/><method name='Hide'/><method name='ReloadIcons'/>\
    <method name='SetPanels'><arg type='s' name='panels' direction='in'/></method>\
    <!-- normandy-panel's own panels, same records as SetPanels; replaces only this list -->\
    <method name='SetOwnPanels'><arg type='s' name='panels' direction='in'/></method>\
    <method name='Dismiss'><arg type='s' name='why' direction='in'/><arg type='b' name='popup' direction='in'/></method>\
    <method name='PopupClosed'/>\
    <method name='ShowFrom'><arg type='i' name='x' direction='in'/><arg type='i' name='y' direction='in'/><arg type='s' name='output' direction='in'/></method>\
    <method name='ToggleFrom'><arg type='i' name='x' direction='in'/><arg type='i' name='y' direction='in'/><arg type='s' name='output' direction='in'/></method>\
    <!-- the files-only Alt+Space pop-up: output as in ShowFrom (empty: the compositor chooses); activation_token is accepted and unused (ShowFrom has none) -->\
    <method name='ShowFileSearch'><arg type='s' name='output' direction='in'/><arg type='s' name='activation_token' direction='in'/></method>\
    <method name='ToggleFileSearch'><arg type='s' name='output' direction='in'/><arg type='s' name='activation_token' direction='in'/></method>\
    <method name='OpenMenuForFirstPin'><arg type='s' name='request_id' direction='out'/></method></interface></node>";

/// The output a call asked for: `Some((x, y, output))` is a `ShowFrom` / `ToggleFrom` (x and y are accepted and ignored; an
/// empty output name means "any"), None a plain `Show` / `Toggle`.
fn output_of(args: Option<(i32, i32, String)>) -> Option<String> {
    args.and_then(|(_x, _y, output)| Some(output).filter(|o| !o.is_empty()))
}

/// A panel as KWin reports it (launcher/kwin-script/panels.js): the connector of its output and its rectangle in global
/// logical coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PanelRect {
    output: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

thread_local! {
    /// The panels KWin last reported. Kept apart from the window: the script's first push can arrive before the window exists.
    static PANELS: RefCell<Vec<PanelRect>> = const { RefCell::new(Vec::new()) };
    /// Our own panels (normandy-panel's `SetOwnPanels`): KWin reports layer-shell panels as ordinary untitled windows, so its
    /// script cannot list them; the panel module knows their rectangles itself and sends them. Kept apart from `PANELS` so
    /// each sender only ever replaces its own list.
    static OWN_PANELS: RefCell<Vec<PanelRect>> = const { RefCell::new(Vec::new()) };
}

/// Every panel the launcher must let clicks through to: KWin's (Plasma's) and our own, in that order.
fn all_panels() -> Vec<PanelRect> {
    let mut all = PANELS.with(|p| p.borrow().clone());
    all.extend(OWN_PANELS.with(|p| p.borrow().clone()));
    all
}

/// The panels in a `SetPanels` payload (see `CONTROL_XML`). A record that is not `output, x, y, w, h` with a positive size is
/// skipped, so a damaged call never makes a hole.
fn parse_panels(payload: &str) -> Vec<PanelRect> {
    payload
        .split('\u{1e}')
        .filter_map(|record| {
            let mut fields = record.split('\u{1f}');
            let output = fields.next().filter(|o| !o.is_empty())?.to_string();
            let mut number = || fields.next()?.parse::<i32>().ok();
            let (x, y, w, h) = (number()?, number()?, number()?, number()?);
            (w > 0 && h > 0).then_some(PanelRect { output, x, y, w, h })
        })
        .collect()
}

/// What to cut out of the launcher's input region so the panels can be clicked: the panels on `connector`, moved to
/// surface coordinates (`origin` is the monitor's top-left in global coordinates) and clipped to the surface
/// (`surface` = width, height); as `(x, y, w, h)`. Panels on other outputs, and parts outside the surface, are left out.
fn panel_holes(panels: &[PanelRect], connector: &str, origin: (i32, i32), surface: (i32, i32)) -> Vec<(i32, i32, i32, i32)> {
    panels
        .iter()
        .filter(|p| p.output == connector)
        .filter_map(|p| {
            let (x0, y0) = ((p.x - origin.0).max(0), (p.y - origin.1).max(0));
            let (x1, y1) = ((p.x - origin.0 + p.w).min(surface.0), (p.y - origin.1 + p.h).min(surface.1));
            (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
        })
        .collect()
}

/// A `Dismiss` this soon after a show is ignored: KWin adds and activates windows while the launcher opens, and the
/// first moments are not another window taking over.
const DISMISS_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// The longest a launcher stays parked (see `LauncherModule::dismiss`) when the panel menu's close is never reported.
const PARK_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether a `Dismiss` may hide the launcher: it has been shown for `shown_for` (None: not known), and is not just opening.
fn dismiss_allowed(shown_for: Option<std::time::Duration>) -> bool {
    shown_for.is_some_and(|d| d >= DISMISS_GRACE)
}

/// The plugin name the panels script is loaded under, and where it is (next to the sources, as the tab bar's script is).
const PANELS_SCRIPT_PLUGIN: &str = "io.github.terminus_star.NormandyLauncherPanels";
fn panels_script_path() -> String {
    let dev = concat!(env!("CARGO_MANIFEST_DIR"), "/kwin-script/panels.js");
    normandy_common::source_path("launcher/kwin-script/panels.js", dev).to_string_lossy().into_owned()
}

/// Loads launcher/kwin-script/panels.js into KWin and runs it (nothing is installed in KWin's folders). A copy left from a
/// launcher that was killed is unloaded first: KWin refuses a second script under the same plugin name. Failure only costs
/// the click-through panels (a warning is logged), not the launcher.
fn load_panels_script() {
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        eprintln!("normandy-launcher: no session bus to load the panels script");
        return;
    };
    unload_panels_script();
    let loaded = connection.call_sync(
        Some("org.kde.KWin"),
        "/Scripting",
        "org.kde.kwin.Scripting",
        "loadScript",
        Some(&(panels_script_path(), PANELS_SCRIPT_PLUGIN).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    );
    let id = match loaded.map(|reply| reply.get::<(i32,)>()) {
        Ok(Some((id,))) if id >= 0 => id,
        Ok(_) => {
            eprintln!("normandy-launcher: KWin did not load the panels script (a panel is then a click that closes the launcher)");
            return;
        }
        Err(e) => {
            eprintln!("normandy-launcher: loading the panels script failed: {e}");
            return;
        }
    };
    if let Err(e) = connection.call_sync(Some("org.kde.KWin"), &format!("/Scripting/Script{id}"), "org.kde.kwin.Script", "run", None, None, gio::DBusCallFlags::NONE, -1, gio::Cancellable::NONE) {
        eprintln!("normandy-launcher: running the panels script failed: {e}");
    }
}

/// Unloads the panels script (nothing if it is not loaded).
fn unload_panels_script() {
    if let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let _ = connection.call_sync(
            Some("org.kde.KWin"),
            "/Scripting",
            "org.kde.kwin.Scripting",
            "unloadScript",
            Some(&(PANELS_SCRIPT_PLUGIN,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            -1,
            gio::Cancellable::NONE,
        );
    }
}

/// The monitor with connector name `name` (`eDP-1`), if GDK has one.
fn monitor_named(name: &str) -> Option<gdk::Monitor> {
    let monitors = gdk::Display::default()?.monitors();
    (0..monitors.n_items()).filter_map(|i| monitors.item(i).and_then(|m| m.downcast::<gdk::Monitor>().ok())).find(|m| m.connector().is_some_and(|c| c.as_str() == name))
}

/// normandy-menu, the Qt service that draws the right-click menu (menu/README.md).
const MENU_NAME: &str = "io.github.terminus_star.NormandyMenu";
const MENU_PATH: &str = "/io/github/terminus_star/NormandyMenu";
const MENU_IFACE: &str = "io.github.terminus_star.NormandyMenu";

const KGA: (&str, &str, &str) = ("org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel");
const SHORTCUT_COMPONENT: &str = "normandy-launcher";
const SHORTCUT_ACTION: &str = "toggle";
/// The second action of the same component: the files-only pop-up (`ToggleFileSearch`), so it is listed under
/// "Normandy Launcher" in System Settings > Shortcuts next to Meta+Space and can be changed or cleared there.
const SHORTCUT_FILES_ACTION: &str = "filesearch";
/// kglobalaccel names a component's object `/component/<unique name with every non-alphanumeric character as _>`.
const SHORTCUT_COMPONENT_PATH: &str = "/component/normandy_launcher";
/// Qt::MetaModifier (0x10000000) + Qt::Key_Space (0x20) as the QKeySequence integer.
const SHORTCUT_META_SPACE: i32 = 0x1000_0020;
/// Qt::AltModifier (0x08000000) + Qt::Key_Space (0x20): KRunner's old key, free since KRunner is masked. If another
/// component holds it, kglobalaccel leaves this action without a key (the entry still shows; set one there).
const SHORTCUT_ALT_SPACE: i32 = 0x0800_0020;
/// kglobalaccel's flags of setShortcutKeys: SetPresent = 2, IsDefault = 8.
const KGA_SET_PRESENT: u32 = 2;
const KGA_IS_DEFAULT: u32 = 8;

/// Registers both actions of the component (Meta+Space toggle, Alt+Space file search).
fn register_shortcut_keys() {
    register_action_keys(SHORTCUT_ACTION, "Toggle the launcher", SHORTCUT_META_SPACE);
    register_action_keys(SHORTCUT_FILES_ACTION, "Toggle file search", SHORTCUT_ALT_SPACE);
}

/// doRegister, then setShortcutKeys as the DEFAULT key, then as the active key with autoloading: a key the user
/// changed in System Settings (kglobalshortcutsrc) is kept over the default, and the entry is marked present.
fn register_action_keys(action: &'static str, friendly: &'static str, key: i32) {
    let id = vec![SHORTCUT_COMPONENT, action, "Normandy Launcher", friendly];
    let keys = vec![(vec![key],)];
    let session = gio::BusType::Session;
    let (id2, keys2) = (id.clone(), keys.clone());
    call_then(session, KGA.0, KGA.1, KGA.2, "doRegister", Some((id.clone(),).to_variant()), move || {
        let (id3, keys3) = (id2.clone(), keys2.clone());
        call_then(session, KGA.0, KGA.1, KGA.2, "setShortcutKeys", Some((id2, keys2, KGA_IS_DEFAULT).to_variant()), move || {
            call(session, KGA.0, KGA.1, KGA.2, "setShortcutKeys", Some((id3, keys3, KGA_SET_PRESENT).to_variant()));
        });
    });
}

/// The keyboard mode of the window: `OnDemand` while shown (owner, 2026-11-29), as Kickoff's popup has ordinary focus. The
/// launcher takes the keyboard when it opens (Esc and typing work without a click), but it does not hold it: with KWin's
/// focus-follows-mouse the keyboard follows the pointer, so Esc, Enter and typing reach the launcher only while the pointer is
/// over it. It still closes only by Enter / a launch, Meta again, Esc or its buttons, never because the pointer left it.
/// `Exclusive` was used first (keys wherever the pointer is), but while the launcher held the keyboard exclusively KWin refused
/// a panel menu's popup grab and the first right click on a panel did nothing (checked: every first click worked with
/// `OnDemand`). A right-click menu takes the keyboard from the launcher meanwhile (`show_menu`, `menu_closed`). While hidden it
/// never holds the keyboard.
fn keyboard_mode(shown: bool) -> KeyboardMode {
    if shown { KeyboardMode::OnDemand } else { KeyboardMode::None }
}

/// Where the launcher's settings live (key = value lines; `#` comments): ~/.config/normandy-shell/launcher.conf.
fn config_path() -> std::path::PathBuf {
    glib::user_config_dir().join("normandy-shell").join("launcher.conf")
}

/// The config file's text ("" when there is none).
fn load_conf() -> String {
    std::fs::read_to_string(config_path()).unwrap_or_default()
}

/// The positive number of the last valid `key = <number>` line of a launcher.conf text (None when missing or not a
/// positive number).
fn number_from_conf(text: &str, wanted: &str) -> Option<f64> {
    let mut found = None;
    for line in text.lines() {
        let code = line.split('#').next().unwrap_or("");
        if let Some((key, value)) = code.split_once('=') {
            if key.trim() == wanted {
                if let Some(w) = value.trim().parse::<f64>().ok().filter(|w| w.is_finite() && *w > 0.0) {
                    found = Some(w);
                }
            }
        }
    }
    found
}

/// The `width` of a launcher.conf text: the sheet width in logical px the user resized it to (the last valid line wins;
/// None when missing or not a positive number).
fn width_from_conf(text: &str) -> Option<f64> {
    number_from_conf(text, "width")
}

/// The `height` of a launcher.conf text: the sheet height in logical px the user resized it to (like `width_from_conf`).
fn height_from_conf(text: &str) -> Option<f64> {
    number_from_conf(text, "height")
}

/// The launcher's own size factor when launcher.conf has no valid `scale` line (owner, 2026-11-21): at KDE's Kickoff sizes
/// (scale 1) the text and the gaps between tiles were bigger than the game draws them and the sheet filled the screen; at
/// 0.75 it is a compact box, a little larger than KRunner / wofi. `scale = 1` brings the Kickoff sizes back.
pub const UI_SCALE_DEFAULT: f64 = 0.75;
/// The range a `scale` line is kept within.
const UI_SCALE_RANGE: (f64, f64) = (0.4, 2.0);

/// The `scale` of a launcher.conf text: one factor on everything (fonts, icons, gaps, the art, the base size), on top of
/// KDE's font sizes. Missing or invalid: `UI_SCALE_DEFAULT`.
fn scale_from_conf(text: &str) -> f64 {
    number_from_conf(text, "scale").map_or(UI_SCALE_DEFAULT, |s| s.clamp(UI_SCALE_RANGE.0, UI_SCALE_RANGE.1))
}

/// `text` with its `key` line(s) replaced by one `key = <value>` (where the first one was, else appended at the end);
/// every other line is kept as it was (like the HUD's `HudStyle::with_style_line`).
fn with_line(text: &str, wanted: &str, value: i32) -> String {
    with_text_line(text, wanted, &value.to_string())
}

/// `with_line` for any value (`amalgam_mode = fuzzy`): the `key` line(s) replaced by one `key = <value>`, every other
/// line kept as it was.
fn with_text_line(text: &str, wanted: &str, value: &str) -> String {
    let new_line = format!("{wanted} = {value}");
    let mut out: Vec<String> = Vec::new();
    let mut written = false;
    for line in text.lines() {
        let code = line.split('#').next().unwrap_or("");
        if code.split_once('=').is_some_and(|(key, _)| key.trim() == wanted) {
            if !written {
                out.push(new_line.clone());
                written = true;
            }
        } else {
            out.push(line.to_string());
        }
    }
    if !written {
        out.push(new_line);
    }
    out.join("\n") + "\n"
}

/// `text` with its `width` line replaced by `width = <width>`.
#[cfg_attr(not(test), allow(dead_code))] // the program writes through `save_setting`; the tests pin this wrapper
fn with_width_line(text: &str, width: i32) -> String {
    with_line(text, "width", width)
}

/// `text` with its `height` line replaced by `height = <height>`.
#[cfg_attr(not(test), allow(dead_code))]
fn with_height_line(text: &str, height: i32) -> String {
    with_line(text, "height", height)
}

/// Writes `key = value` into launcher.conf (creating the folder / file if needed); a failure is only logged.
fn save_setting(key: &str, value: i32) {
    save_text_setting(key, &value.to_string());
}

/// Writes `key = value` into launcher.conf like `save_setting` (the file is read again first, so the other keys stay).
fn save_text_setting(key: &str, value: &str) {
    let path = config_path();
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let result = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, with_text_line(&old, key, value)));
    match result {
        Ok(()) => eprintln!("normandy-launcher: {key} = {value} saved to {}", path.display()),
        Err(e) => eprintln!("normandy-launcher: could not save the {key} to {}: {e}", path.display()),
    }
}

/// `text` with all three size levels and `size_scale = 9` written (every other line kept). All three are written, not
/// only the one that changed, so a file still on the old four-level scale never ends up half old, half new: the levels
/// read from it (migrated if need be) are what is saved.
fn with_sizes_lines(text: &str, sizes: layout::Sizes) -> String {
    let mut out = text.to_string();
    for mode in Mode::ALL {
        out = with_line(&out, layout::Sizes::key(mode), sizes.get(mode) as i32);
    }
    with_line(&out, "size_scale", layout::SIZE_SCALE as i32)
}

/// Writes the three icon-size levels and `size_scale` into launcher.conf (the file is read again first, so the other keys
/// stay); a failure is only logged.
fn save_sizes(sizes: layout::Sizes) {
    let path = config_path();
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let result = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, with_sizes_lines(&old, sizes)));
    match result {
        Ok(()) => eprintln!("normandy-launcher: icon sizes pins {} apps {} files {} (size_scale = {}) saved to {}", sizes.pins, sizes.apps, sizes.files, layout::SIZE_SCALE, path.display()),
        Err(e) => eprintln!("normandy-launcher: could not save the icon sizes to {}: {e}", path.display()),
    }
}

/// The module's guard name.
pub const SERVICE: &str = "io.github.terminus_star.NormandyLauncherService";
/// A bus name the launcher owns only while its window is on screen (`Running::announce_open`). The panel widget watches
/// it and tells Plasma its panel needs attention, so an auto-hide or "dodge windows" panel shows while the launcher is
/// open, as it does for Kickoff (owner, 2026-11-29). A name, not a signal or property, because the widget's QML D-Bus
/// module can watch a name's presence but cannot listen to signals.
pub const OPEN_NAME: &str = "io.github.terminus_star.NormandyLauncher.Open";
/// The smallest monitor's logical size (GDK's monitor geometry is already in logical px, i.e. divided by the output's
/// scale): the compositor may centre the window on any output, so the sheet is made to fit the smallest one.
fn smallest_monitor() -> Option<(f64, f64)> {
    let monitors = gdk::Display::default()?.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_then(|m| m.downcast::<gdk::Monitor>().ok()))
        .map(|m| {
            let g = m.geometry();
            (g.width() as f64, g.height() as f64)
        })
        .filter(|(w, h)| *w > 0.0 && *h > 0.0)
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
}

/// The cap of the sheet for a full-screen window: its monitor's logical size when known; else the allocation, but only a
/// whole-output-sized one, i.e. never a small allocation (a surface the compositor left tiny must not shrink the sheet,
/// which would keep it tiny); None: `geo_for` falls back to the smallest monitor.
fn cap_from(monitor: Option<(f64, f64)>, allocation: (f64, f64)) -> Option<(f64, f64)> {
    monitor.filter(|m| m.0 > 0.0 && m.1 > 0.0).or_else(|| smallest_monitor().filter(|s| allocation.0 >= s.0 && allocation.1 >= s.1).map(|_| allocation))
}

/// Every size of the launcher for the current font settings (System Settings > Fonts) times the launcher's own `ui_scale`
/// (launcher.conf `scale`), `width` x `height` logical px (None: the base size; kept between the base size and 96 % of the
/// screen). The screen is this window's output when it is known (`output`: the full-screen window's allocation), else the
/// smallest monitor (the compositor may pick any output). Every size derives from the font, so scaling the font sizes
/// scales the text, the icons, the gaps and the art together.
#[allow(clippy::too_many_arguments)]
fn geo_for(settings: &KdeSettings, ui_scale: f64, width: Option<f64>, height: Option<f64>, output: Option<(f64, f64)>, power: layout::PowerUi, sizes: layout::Sizes) -> Geo {
    let screen = output.or_else(smallest_monitor);
    // the system's sizes (the same screen cap, no launcher scale): the floor of the search results' text
    let system = layout::Metrics::new(settings.font_pt, settings.small_pt, settings.font_dpi, screen);
    // the lists' icon-size levels are relative to all this (level 1 = the sizes at this `scale`)
    let m = layout::Metrics::new(settings.font_pt * ui_scale, settings.small_pt * ui_scale, settings.font_dpi, screen)
        .with_icon_scale(ui_scale)
        .with_text_floor((system.font_px, system.small_px))
        .with_power(power)
        .with_sizes(sizes);
    let extra_h = layout::extra_for_height(height, Geo::base_height(&m), screen.map(|s| s.1));
    Geo::with_extras(&m, layout::extra_for_width(width, m.s, screen.map(|s| s.0)), extra_h)
}

/// A resize drag in progress: which sides are held, how far the pointer was inside the sheet's edge on each axis when it
/// began (kept during the drag), and which sizes changed (only those are saved when it ends).
#[derive(Clone, Copy, Debug)]
struct Drag {
    grip: Grip,
    margin_x: f64,
    margin_y: f64,
    moved_w: bool,
    moved_h: bool,
}

/// What the window's callbacks share.
struct State {
    ui: view::Ui,
    icons: Rc<view::Icons>, // the process-wide one (normandy_common::icons::shared)
    settings: KdeSettings,
    font: String,
    /// Where the pointer last was, in SHEET coordinates (to decide which area a wheel notch scrolls).
    pointer: (f64, f64),
    /// The sheet width / height the user resized to (logical px at `ui_scale`; None: the base size). `geo_for` keeps them
    /// within limits. launcher.conf stores them at scale 1 (divided by `ui_scale`), so changing `scale` keeps the shape.
    width: Option<f64>,
    height: Option<f64>,
    /// launcher.conf `scale` (read at start).
    ui_scale: f64,
    /// The resize drag in progress.
    drag: Option<Drag>,
    /// The resize grip the pointer is over (the cursor shows its arrows).
    grip: Grip,
    /// The full-screen window's size (its output's logical size) once the compositor has sized it: the cap of the sheet.
    output: Option<(f64, f64)>,
    /// A press began on the backdrop (outside every art piece): releasing there too closes the launcher.
    backdrop_press: bool,
    /// A wheel scroll gliding to its target (Kirigami's smooth scrolling, see `anim::wheel_scroll_ms`), and whether a frame
    /// clock tick callback is driving it.
    scroll_anim: Option<ScrollAnim>,
    scroll_ticking: bool,
    /// A finger on a list (touchscreen): which list, its scroll when the finger went down, and whether it has moved past
    /// the drag threshold (only then it scrolls).
    touch_drag: Option<TouchDrag>,
    /// launcher.conf `power` (read at start): the wheel, the rows, or both.
    power: layout::PowerUi,
    /// A button-1 press (or tap) began on the power wheel: its level and the slot under it then. The release chooses only
    /// if both are still the same, so one tap that opens the wheel does not also choose on it.
    wheel_press: Option<(wheel::Level, Option<usize>)>,
    /// The lists' icon-size levels (launcher.conf `size_pins` / `size_apps` / `size_files`; `geo_for` lays them out).
    sizes: layout::Sizes,
    /// The bar emblems' spins (left, right) and whether a frame clock tick callback drives them (`spin_tick`).
    spins: [anim::Spin; 2],
    spin_ticking: bool,
    /// A press on a pin that may become a reorder drag (`PinDrag`), and while it is one: each pin's slide aside (index =
    /// the pin), the pins' tiles cut once as textures (the overlay draws them, `view::PinDragOverlay`), and whether a frame
    /// clock tick drives it (`drag_tick`).
    pin_drag: Option<PinDrag>,
    pin_slides: Vec<anim::Slide>,
    pin_tiles: Vec<Option<gdk::Texture>>,
    drag_ticking: bool,
}

/// A press on pin `from` that may become a reorder drag. A mouse drag starts once the pointer moved
/// `anim::PIN_DRAG_THRESHOLD` (so a click still launches); a finger only after a long press (so a swipe still scrolls),
/// then the same distance. Pure: the gesture glue feeds it the events and does what the answers say.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PinDrag {
    from: usize,
    /// Where the press began, and where the pointer is now (sheet px).
    origin: (f64, f64),
    pointer: (f64, f64),
    touch: bool,
    /// Touch: the long press fired (only then a finger drags), and it ended with the finger still down (its menu then
    /// opens when the finger lifts, unless a drag started meanwhile).
    long_pressed: bool,
    menu_on_lift: bool,
    /// The drag has started: the pin is lifted and the others make room.
    active: bool,
    /// The slot it would drop into now.
    to: usize,
}

/// What a pointer move means for a `PinDrag`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragStep {
    /// Not a drag (yet).
    Nothing,
    /// It became one now: claim the press (the click must not launch), lift the pin.
    Start,
    /// It is one: follow the pointer.
    Move,
}

/// What the end of a press on a pin does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinRelease {
    /// Nothing more (a click: the click gesture launches; or a drag that ended where it began).
    Nothing,
    /// Save the move of pin `from` to slot `to`.
    Move { from: usize, to: usize },
    /// A long press that never dragged, released: the right-click menu, at the press.
    Menu,
}

impl PinDrag {
    fn new(from: usize, origin: (f64, f64), touch: bool) -> Self {
        PinDrag { from, origin, pointer: origin, touch, long_pressed: false, menu_on_lift: false, active: false, to: from }
    }

    /// The pointer is at `p` now.
    fn moved(&mut self, p: (f64, f64)) -> DragStep {
        self.pointer = p;
        if self.active {
            return DragStep::Move;
        }
        let far = (p.0 - self.origin.0).hypot(p.1 - self.origin.1) >= anim::PIN_DRAG_THRESHOLD;
        if far && (!self.touch || self.long_pressed) {
            self.active = true;
            self.menu_on_lift = false;
            return DragStep::Start;
        }
        DragStep::Nothing
    }

    /// The press ended (the button or the finger lifted).
    fn released(&self) -> PinRelease {
        match (self.active, self.menu_on_lift) {
            (true, _) if self.to != self.from => PinRelease::Move { from: self.from, to: self.to },
            (true, _) => PinRelease::Nothing,
            (false, true) => PinRelease::Menu,
            (false, false) => PinRelease::Nothing,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TouchDrag {
    slot: usize,
    start: f64,
    active: bool,
}

/// One animated wheel scroll of list `slot` from `from` to `to` (logical px), OutCubic over `duration_ms`; `last` is the
/// value it set last (if anything else moved the list since, e.g. a key press revealing a card, the glide stops).
#[derive(Clone, Copy, Debug)]
struct ScrollAnim {
    slot: usize,
    from: f64,
    to: f64,
    duration_ms: f64,
    start_us: Option<i64>,
    last: f64,
    /// A touchpad swipe's coast (Kirigami's inertia, OutQuad) rather than a wheel notch's glide (OutCubic).
    inertia: bool,
}

/// What runs while the module holds its name.
struct Running {
    window: ApplicationWindow,
    area: DrawingArea,
    /// The same widget as `area`, as its subclass: the animation hands it the frame to paint from the cached texture.
    sheet_area: SheetArea,
    state: Rc<RefCell<State>>,
    /// The window fills the output (all four edges anchored) and the sheet is centred in it: always, since the open / close
    /// animation (the sheet unfolds from a line that may be anywhere on the output, e.g. at the start button). Without
    /// `Backdrop::GameOver` the surface is transparent and its input region is only the sheet (`update_input_region`), so
    /// the pointer and the clicks outside the sheet reach the windows below as before.
    full_screen: bool,
    /// `Backdrop::GameOver`: a click on the dim backdrop closes the launcher, and the whole surface takes input.
    backdrop_closes: bool,
    /// The open / close animation (shared with the draw function) and what its draw function cost.
    anim: Rc<Cell<anim::Anim>>,
    /// The files-only pop-up's fold: 0 = the title/search bar only, 1 = the whole sheet. Its `Anim` uses the same KDE
    /// speed factor, and 0 = instant.
    fold: Rc<Cell<anim::Anim>>,
    stats: Rc<Cell<anim::Stats>>,
    /// The tick callback of the frame clock while the sheet moves (one at a time; it ends itself).
    tick_id: RefCell<Option<gtk::TickCallbackId>>,
    /// This object, for the tick callback (set right after construction).
    me: RefCell<Weak<Running>>,
    /// The connector the window was last pinned to by a `ShowFrom` / `ToggleFrom` (None: the compositor chooses).
    pinned_output: RefCell<Option<String>>,
    /// The compositor blur of the shown window (with `Backdrop::GameOver` or `Backing::Blur`). It lives on its own raw
    /// layer-shell surface below the launcher, not on `window`'s surface (GDK owns that one's blur slot): see `blur.rs`.
    blur: RefCell<Option<blur::Blur>>,
    /// KWin's blur could not be had once: not asked again (and logged only once).
    blur_unavailable: Cell<bool>,
    /// `blur = on` in launcher.conf: the blur surface is made at the start. Off: no blur object exists at all.
    blur_on: bool,
    /// Counts the shows and hides: a show waiting for the blur's configure gives up when it changed.
    show_gen: Cell<u64>,
    /// The file monitors on KDE's font settings (kept alive so a change in System Settings re-lays the window out).
    monitors: RefCell<Vec<gio::FileMonitor>>,
    /// When the last show happened: key events right after it are ignored (`search::ignore_key_after_show`).
    shown_at: Cell<Option<std::time::Instant>>,
    /// The enabled KRunner D-Bus runners (read at the start and again after each show's first frame), only with
    /// launcher.conf `krunner = fallback`; with `off` (the default) the list stays empty and no runner is ever asked.
    runners: RefCell<Vec<search::RunnerSpec>>,
    /// launcher.conf `krunner` (read at the start).
    krunner: search::KrunnerUse,
    /// Amalgam's server: who owns it (the pure state machine), our `ams daemon` child and its pid, the socket's path
    /// (`ams paths`, asked once at the start), the generation of a search waiting for the socket, and the generation
    /// whose failed connect was already retried once.
    ams_life: RefCell<search::ServerLife>,
    ams_child: RefCell<Option<(gio::Subprocess, i32)>>,
    ams_socket: RefCell<std::path::PathBuf>,
    ams_parked: Cell<Option<u64>>,
    ams_retried: Cell<Option<u64>>,
    /// The Apps tab's matcher through Amalgam (`fire_apps`): which source answered last (logged when it changes), the
    /// ids Amalgam gave that our list lacks (logged once each), and the app counts last compared (logged when they differ).
    apps_source: Cell<Option<bool>>,
    apps_unknown: RefCell<std::collections::HashSet<String>>,
    apps_counts: Cell<Option<(u64, usize)>>,
    /// The debounce timer of the runners' query (while it waits) and the cancellable of the calls in flight.
    search_timer: RefCell<Option<glib::SourceId>>,
    search_cancel: RefCell<Option<gio::Cancellable>>,
    /// The text cursor's blink timer while it runs (`restart_blink`).
    blink: RefCell<Option<glib::SourceId>>,
    /// The ownership of `OPEN_NAME` while the window is on screen (`announce_open`).
    open_name: RefCell<Option<gio::OwnerId>>,
    /// Moves on with every show, so a parking timer from an earlier dismiss does nothing (`dismiss`).
    park_gen: Cell<u64>,
    /// Hidden for the owner but still mapped and holding the keyboard, so that a panel menu opened over it stays open
    /// (`LauncherModule::dismiss`): see `park`. No unmap and no keyboard release until `release_parked`.
    parked: Cell<bool>,
    /// Tell when the installed applications change (kept alive so the lists are read again; `watch_applications`).
    app_monitors: RefCell<Vec<gio::FileMonitor>>,
    /// The subscription to KIconLoader's `iconChanged` signal (kept: dropping it unsubscribes) and the coalescing of the
    /// reload requests (that signal, an application change, see `request_reload`).
    icon_signal: RefCell<Option<gio::SignalSubscription>>,
    reload_gate: Coalesce,
    /// launcher.conf `idle` (read at the start): what to drop once hidden (see `trim`).
    idle: view::Idle,
    /// The opening is decoding the visible icons (`warm.rs`; `start_warm` / `warm_tick`): its log numbers. None: nothing
    /// is deferred.
    warm: RefCell<Option<warm::Stats>>,
    /// The opening's "unfold starts" moment was logged (once per show).
    unfold_logged: Cell<bool>,
    /// The right-click menu: see `MenuState`.
    menu: MenuState,
    /// The sort menu of the right emblem while it is open: its request id and the tab it sorts.
    sort_request: RefCell<Option<(String, Mode)>>,
}

/// What the right-click menu needs between a click and the service's answer.
#[derive(Default)]
struct MenuState {
    /// The request ids and the "a menu is open" guard of the passive hide paths.
    guard: RefCell<menu::MenuGuard>,
    /// What the menus depend on (activities, favourite links, panel ...), read by `Ctx::probe` at the start and again after
    /// each show's first frame, so a click only builds the one menu. None until the first probe.
    ctx: RefCell<Option<menu::Ctx>>,
    /// The subscription to the service's Activated / Closed signals (kept: dropping it unsubscribes).
    subscription: RefCell<Option<gio::SignalSubscription>>,
    /// The service could not be reached: said once, not at every click.
    unavailable_logged: Cell<bool>,
}

impl Running {
    /// Takes new KDE settings (a font change): rebuilds every size, resizes the window, redraws, and moves the blur region.
    fn apply_settings(&self, settings: KdeSettings) {
        // the animation speed (System Settings > General Behavior): from the next show or hide on
        let mut a = self.anim.get();
        a.set_factor(settings.animation_factor);
        self.anim.set(a);
        {
            let mut st = self.state.borrow_mut();
            // kdeglobals also changes for colours, wallpapers... : only a different setting re-lays out
            if st.settings == settings {
                return;
            }
            st.font = settings.font_family.clone();
            st.settings = settings;
        }
        self.relayout();
    }

    /// Rebuilds the sizes from the stored settings and the monitors (the layout itself is rebuilt from them at every draw
    /// and hit-test), and resizes the window and the drawing area to the new sheet.
    fn relayout(&self) {
        {
            let mut st = self.state.borrow_mut();
            let geo = geo_for(&st.settings, st.ui_scale, st.width, st.height, st.output, st.power, st.sizes);
            st.ui.geo = geo;
            st.ui.hover = None;
            st.ui.pressed = None;
        }
        // (the window fills the output, so the sheet's size is not the window's: only the input region follows it)
        self.update_input_region();
        self.area.queue_resize();
        self.area.queue_draw();
        // a hidden window has no surface to blur; `show` sets the region when it maps
        if self.window.is_visible() {
            self.update_blur();
        }
    }

    /// What of the surface takes input. All of it while `backdrop_closes` (a click outside the sheet closes the launcher;
    /// now always). Otherwise only the sheet's rect, so the transparent rest of the full-screen surface is click-through, as
    /// the sheet-sized surface used to be. While the sheet folds shut none of it: the pointer and the keyboard are already the
    /// next window's.
    fn update_input_region(&self) {
        use gtk::cairo::{RectangleInt, Region};
        let Some(surface) = self.window.surface() else { return };
        if self.parked.get() || self.anim.get().phase() == anim::Phase::Closing {
            surface.set_input_region(Some(&Region::create()));
        } else if self.backdrop_closes {
            surface.set_input_region(self.backdrop_region(&surface).as_ref());
        } else {
            let st = self.state.borrow();
            let (ox, oy) = self.offset(&st);
            // the files-only pop-up from the top only takes input where it is shown: the folded bar, then the revealed sheet
            let height = if st.ui.files_only && st.ui.files_from == view::FilesFrom::Top {
                let split = view::scroll_split(&st.ui.geo, st.ui.geo.bar(st.ui.mode));
                let (_, reveal) = view::scroll_unfold(split, st.ui.geo.sheet_h as f64, self.fold_progress(&st.ui), self.area.scale_factor().max(1) as f64, true);
                reveal
            } else {
                st.ui.geo.sheet_h as f64
            };
            surface.set_input_region(Some(&Region::create_rectangle(&RectangleInt::new(ox as i32, oy as i32, st.ui.geo.sheet_w, height.ceil() as i32))));
        }
    }

    /// The input region with the backdrop on: the whole surface, minus the panels of this output (a click on a panel reaches
    /// the panel, owner 2026-11-29), plus the sheet's own rectangle (the sheet can overlap a panel and stays ours). None: all
    /// of the surface (no panel known, or the monitor is not known).
    fn backdrop_region(&self, surface: &gdk::Surface) -> Option<gtk::cairo::Region> {
        use gtk::cairo::{RectangleInt, Region};
        let monitor = WidgetExt::display(&self.window).monitor_at_surface(surface)?;
        let connector = monitor.connector()?;
        let geometry = monitor.geometry();
        let st = self.state.borrow();
        let (width, height) = self.surface_size(&st);
        let holes = panel_holes(&all_panels(), &connector, (geometry.x(), geometry.y()), (width, height));
        if holes.is_empty() {
            return None;
        }
        let region = Region::create_rectangle(&RectangleInt::new(0, 0, width, height));
        for (x, y, w, h) in holes {
            let _ = region.subtract_rectangle(&RectangleInt::new(x, y, w, h));
        }
        let (ox, oy) = self.offset(&st);
        let _ = region.union_rectangle(&RectangleInt::new(ox as i32, oy as i32, st.ui.geo.sheet_w, st.ui.geo.sheet_h));
        Some(region)
    }

    /// The sheet can be clicked: it is on screen and not folding shut.
    fn interactive(&self) -> bool {
        matches!(self.anim.get().phase(), anim::Phase::Opening | anim::Phase::Open)
    }

    /// The window's surface size now (logical px); the sheet's size while the area has no allocation yet.
    fn surface_size(&self, st: &State) -> (i32, i32) {
        match (self.area.width(), self.area.height()) {
            (w, h) if w > 0 && h > 0 => (w, h),
            _ => (st.ui.geo.sheet_w, st.ui.geo.sheet_h),
        }
    }

    /// Where the sheet's top-left corner is in the surface (zero unless the window is full-screen).
    fn offset(&self, st: &State) -> (f64, f64) {
        let (w, h) = self.surface_size(st);
        st.ui.sheet_offset((w as f64, h as f64))
    }

    /// A surface point (what GTK's controllers report) in sheet coordinates (what `Layout` hit-tests).
    fn sheet_point(&self, st: &State, x: f64, y: f64) -> (f64, f64) {
        layout::to_sheet((x, y), self.offset(st))
    }

    /// The surface changed size (the compositor sized the full-screen window, or an output change): its output's size
    /// caps the sheet, and the blur covers the new surface.
    fn surface_changed(&self, w: i32, h: i32) {
        if w <= 0 || h <= 0 {
            return;
        }
        // The cap comes from the monitor the surface is on, never from the allocation alone (see `cap_from`).
        let monitor = self.window.surface().and_then(|s| {
            let g = gdk::Display::default()?.monitor_at_surface(&s)?.geometry();
            Some((g.width() as f64, g.height() as f64))
        });
        let output = cap_from(monitor, (w as f64, h as f64));
        let relayout = {
            let mut st = self.state.borrow_mut();
            let new = self.full_screen && st.output != output;
            if new {
                st.output = output;
            }
            new
        };
        if relayout {
            self.relayout();
        } else if self.window.is_visible() {
            self.update_input_region();
            self.update_blur();
        }
    }

    /// Sets the compositor blur of the shown window: the whole surface under `Backdrop::GameOver`, else (`Backing::Blur`)
    /// the union of the art pieces' outlines of the current mode, else none. Connects on first use. Without the
    /// compositor's blur manager it logs once; `Backing::Blur` then falls back to Opaque, the game-over backdrop is drawn
    /// without blur.
    fn update_blur(&self) -> bool {
        let rects: Vec<(i32, i32, i32, i32)> = {
            let st = self.state.borrow();
            // the blur surface and the launcher's both fill the output: the sheet's pieces are where the sheet is in it
            let (dx, dy) = {
                let (ox, oy) = self.offset(&st);
                (ox as i32, oy as i32)
            };
            if st.ui.backdrop == view::Backdrop::GameOver {
                // the whole blur surface (the compositor clips the region to it); it fills the output, as the launcher does.
                // It does not follow the animated rect: it is there from the first frame and goes with the last (the cheap
                // option; the blur is off by default).
                vec![(0, 0, i16::MAX as i32, i16::MAX as i32)]
            } else if st.ui.backing == Backing::Blur && !self.anim.get().moving() {
                // the pieces' outlines are the final sheet's: set when the opening ends, cleared when the closing starts
                view::piece_outlines(&st.ui.layout())
                    .iter()
                    .flat_map(|p| layout::polygon_rects(p, 2))
                    .map(|(x, y, w, h)| (x + dx, y + dy, w, h))
                    .collect()
            } else {
                Vec::new()
            }
        };
        if rects.is_empty() {
            if let Some(b) = self.blur.borrow_mut().as_mut() {
                b.clear();
            }
            return true;
        }
        if !self.ensure_blur() {
            return true;
        }
        let mapped = self.blur.borrow_mut().as_mut().is_some_and(|b| b.set(&rects));
        if mapped {
            // the blur surface commits itself in `set`; the launcher redraws for the backing change
            self.area.queue_draw();
        }
        mapped
    }

    /// Makes the blur surface (all its Wayland objects) once, unmapped; true when there is one. With `blur = off` nothing is
    /// ever made. Without the compositor's blur manager it logs once; `Backing::Blur` then falls back to Opaque, the
    /// game-over backdrop is drawn without blur.
    fn ensure_blur(&self) -> bool {
        if self.blur.borrow().is_some() {
            return true;
        }
        if !self.blur_on || self.blur_unavailable.get() {
            return false;
        }
        let connected = gdk::Display::default().ok_or_else(|| "no display".to_string()).and_then(|d| blur::Blur::new(&d));
        match connected {
            Ok(b) => {
                eprintln!("normandy-launcher: compositor blur through {}", b.protocol());
                *self.blur.borrow_mut() = Some(b);
                true
            }
            Err(e) => {
                self.blur_unavailable.set(true);
                let mut st = self.state.borrow_mut();
                if st.ui.backdrop == view::Backdrop::GameOver {
                    eprintln!("normandy-launcher: the compositor blur is not available ({e}); the game-over backdrop is drawn without it");
                }
                if st.ui.backing == Backing::Blur {
                    eprintln!("normandy-launcher: backing = blur is not available ({e}); using opaque instead");
                    st.ui.backing = Backing::Opaque;
                }
                drop(st);
                self.area.queue_draw();
                false
            }
        }
    }

    /// Shows the window and the blur below it. Everything was made at the program's start, so this only maps: the blur
    /// surface first (layer-shell stacks one layer in mapping order, so it lies below the launcher), then the window. When the
    /// blur surface still waits for the compositor's configure (after the last hide) the window follows as soon as it came.
    fn show(self: &Rc<Self>, output: Option<&str>, files_only: bool, activation_token: &str) {
        let _ = activation_token;
        timing_start();
        // Amalgam's server, in parallel with the unfold: only a non-blocking look at the socket here (a start if nothing
        // answers follows from its answer), so the first frame is not delayed
        self.ams_show();
        let generation = self.show_gen.get() + 1;
        self.show_gen.set(generation);
        self.place_on(output);
        self.set_files_mode(files_only);
        // the scroll unfolds: the first frame (drawn by the map itself) is the rolled-up scroll, top part on the bottom part
        let mut a = self.anim.get();
        a.show();
        self.anim.set(a);
        self.stats.set(anim::Stats::default());
        // the monitors may have changed since the last time
        self.relayout();
        {
            let mut st = self.state.borrow_mut();
            st.ui.mode = if files_only { Mode::Files } else { Mode::Search };
            st.ui.scroll = [0.0; 3];
            st.ui.hover = None;
            st.ui.pressed = None;
        }
        if files_only {
            let from = self.state.borrow().ui.files_from;
            eprintln!("normandy-launcher: file search pop-up: files-only mode, folded, from {} (launcher.conf `filesearch_from`)", from.as_str());
        }
        self.cancel_search();
        self.state.borrow_mut().ui.refresh_local();
        self.unfold_logged.set(false);
        self.start_warm();
        self.shown_at.set(Some(std::time::Instant::now()));
        self.area.queue_draw();
        mark("state ready");
        self.window.set_keyboard_mode(keyboard_mode(true));
        if self.update_blur() {
            mark("blur region committed (before present)");
            self.present_window();
            return;
        }
        // the blur is not mapped yet: poll the queue (a millisecond apart) for the configure, at most ~100 ms
        let this = Rc::clone(self);
        let mut tries = 0;
        glib::timeout_add_local(std::time::Duration::from_millis(1), move || {
            if this.show_gen.get() != generation {
                return glib::ControlFlow::Break; // hidden (or shown again) meanwhile
            }
            tries += 1;
            let done = this.blur.borrow_mut().as_mut().is_none_or(|b| b.poll());
            if done || tries >= 100 {
                if !done {
                    eprintln!("normandy-launcher: the blur surface was not configured in time; showing without blur");
                    if let Some(b) = this.blur.borrow_mut().as_mut() {
                        b.unmap();
                    }
                }
                mark("blur region committed (before present)");
                this.present_window();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    /// Pins the window to the output a `ShowFrom` / `ToggleFrom` named, or lets the compositor choose again for a plain show. Only while hidden (the layer surface is then made on the right output); a no-op when the
    /// choice did not change.
    fn place_on(&self, output: Option<&str>) {
        let wanted = output.map(str::to_string);
        if *self.pinned_output.borrow() == wanted {
            return;
        }
        match wanted.as_deref().and_then(monitor_named) {
            Some(monitor) => {
                self.window.set_monitor(Some(&monitor));
                *self.pinned_output.borrow_mut() = wanted;
            }
            None => {
                if self.pinned_output.borrow_mut().take().is_some() {
                    self.window.set_monitor(None);
                }
                if let Some(name) = wanted {
                    eprintln!("normandy-launcher: no monitor called {name:?}; the compositor chooses the output");
                }
            }
        }
    }

    /// A show while the scroll is rolling up: it turns round from where it is (no jump) and takes the keyboard and the
    /// pointer back.
    fn reopen(self: &Rc<Self>, files_only: bool) {
        timing_start();
        eprintln!("normandy-launcher: show while closing: opening again");
        self.set_files_mode(files_only);
        let mut a = self.anim.get();
        a.show();
        self.anim.set(a);
        self.sync_fold();
        self.shown_at.set(Some(std::time::Instant::now()));
        self.window.set_keyboard_mode(keyboard_mode(true));
        self.update_input_region();
        self.update_blur();
        self.area.queue_draw();
        self.ensure_tick();
    }

    /// Switches the window into (or out of) the files-only pop-up and resets its fold to folded. The query is the caller's:
    /// a show clears it (`cancel_search`), a mode switch from the open normal launcher does too (`switch_to_files`).
    fn set_files_mode(self: &Rc<Self>, files_only: bool) {
        let factor = self.state.borrow().settings.animation_factor;
        self.state.borrow_mut().ui.set_files_only(files_only);
        let mut f = self.fold.get();
        f.reset();
        f.set_factor(factor);
        self.fold.set(f);
    }

    /// How far the files-only pop-up is unfolded now (0 = the title/search bar only, 1 = the whole sheet), eased like the
    /// unfold; 1 outside the files-only mode (the normal sheet is never folded).
    fn fold_progress(&self, ui: &view::Ui) -> f64 {
        if ui.files_only {
            anim::ease_out(self.fold.get().progress())
        } else {
            1.0
        }
    }

    /// The files-only pop-up is on screen and not yet fully unfolded: the draw function must paint the sliced frame (not
    /// the whole sheet), even at rest after a fold (KDE's factor 0 makes the fold instant).
    fn files_folded_now(&self) -> bool {
        let st = self.state.borrow();
        st.ui.files_only && self.fold_progress(&st.ui) < 1.0
    }

    /// The text became empty or got its first character: fold or unfold the files-only pop-up (KDE's animation speed; the
    /// factor 0 state is instant). A no-op outside the files-only mode.
    fn sync_fold(self: &Rc<Self>) {
        let (files_only, empty) = {
            let st = self.state.borrow();
            (st.ui.files_only, st.ui.search.query.is_empty())
        };
        if !files_only {
            return;
        }
        let mut f = self.fold.get();
        let moving = if empty { f.hide() } else { f.show() };
        self.fold.set(f);
        self.update_input_region();
        self.prepare_frame();
        self.area.queue_draw();
        if moving {
            self.ensure_tick();
        }
    }

    /// From the open normal launcher to the files-only pop-up (a `ShowFileSearch` while it is shown): clear the text, pick
    /// the Files tab, fold, and stop the normal search.
    fn switch_to_files(self: &Rc<Self>) {
        self.cancel_search();
        self.set_files_mode(true);
        self.state.borrow_mut().ui.refresh_local();
        self.query_changed();
        self.update_input_region();
        self.update_blur();
        self.area.queue_draw();
        let from = self.state.borrow().ui.files_from;
        eprintln!("normandy-launcher: file search pop-up: files-only mode, folded, from {} (launcher.conf `filesearch_from`)", from.as_str());
    }


    /// Starts the tick callback of the frame clock (if none runs): it moves the animation one step per frame, queues the
    /// redraw, and ends itself when the sheet stops.
    fn ensure_tick(&self) {
        if self.tick_id.borrow().is_some() {
            return;
        }
        let weak = self.me.borrow().clone();
        let id = self.area.add_tick_callback(move |_area, clock| match weak.upgrade() {
            Some(r) => r.on_tick(clock.frame_time()),
            None => glib::ControlFlow::Break,
        });
        *self.tick_id.borrow_mut() = Some(id);
    }

    /// One frame of the animation (`now_us`: the frame clock's time). The open / close and the files-only pop-up's fold
    /// share it (two `Anim`s), so a fold keeps the clock running while the sheet stays open.
    fn on_tick(&self, now_us: i64) -> glib::ControlFlow {
        let mut a = self.anim.get();
        let result = a.tick(now_us);
        self.anim.set(a);
        let mut f = self.fold.get();
        let fold_result = f.tick(now_us);
        self.fold.set(f);
        if a.phase() == anim::Phase::Opening && a.progress() >= anim::UNFOLD_START && !self.unfold_logged.replace(true) {
            mark(&format!("unfold starts (progress {:.3})", a.progress()));
        }
        if result == anim::Tick::Closed {
            self.tick_id.borrow_mut().take();
            self.log_animation("closed");
            self.unmap();
            return glib::ControlFlow::Break;
        }
        if a.moving() || f.moving() {
            // the icons first: once they are all there the texture is dropped, and `prepare_frame` draws it again.
            // Only while opening: a fold that started before they were ready does not decode them (`unmap` stops it)
            if a.phase() == anim::Phase::Opening {
                self.warm_tick(a.progress(), a.moving());
            }
            if f.moving() {
                self.update_input_region();
            }
            self.prepare_frame();
            self.area.queue_draw();
            if result == anim::Tick::Opened {
                self.warm_tick(1.0, false);
                self.log_animation("opened");
                self.update_blur(); // the pieces' blur region appears with the finished sheet
            }
            if matches!(fold_result, anim::Tick::Opened | anim::Tick::Closed) {
                self.update_input_region();
                self.update_blur();
            }
            return glib::ControlFlow::Continue;
        }
        self.tick_id.borrow_mut().take();
        self.prepare_frame(); // not moving any more: back to the normal paint, which draws the real sheet
        self.area.queue_draw();
        self.update_input_region();
        glib::ControlFlow::Break
    }

    /// The update phase of a frame: hands the area the frame to paint (the slices of the cached texture), making the
    /// texture first if there is none for the sheet as it is. None when nothing moves (and nothing is folded).
    fn prepare_frame(&self) {
        let a = self.anim.get();
        let (w, h) = (self.area.width() as f64, self.area.height() as f64);
        if !a.moving() && !self.fold.get().moving() && !self.files_folded_now() {
            self.sheet_area.set_frame(None);
            return;
        }
        if w <= 0.0 || h <= 0.0 {
            self.sheet_area.set_frame(None);
            return;
        }
        let frame = {
            let st = self.state.borrow();
            let unfold = if st.ui.files_only { self.fold_progress(&st.ui) } else { a.unfold() };
            animated_frame(&a, &st.ui, (w, h), self.area.scale_factor().max(1) as f64, unfold)
        };
        self.ensure_texture();
        self.sheet_area.set_frame(Some(frame));
    }

    /// Caches the sheet as a texture (one full render, ~10 ms at 2x) unless the cached one still shows the sheet as it is.
    /// The opening makes it right after its first frame (`refresh_data`'s moment), off the show's critical path; a fold
    /// reuses it when nothing changed since (`Ui::stamp`).
    fn ensure_texture(&self) {
        let scale = self.area.scale_factor().max(1) as f64;
        let st = self.state.borrow();
        let stamp = st.ui.stamp().wrapping_add(scale as u64);
        if self.sheet_area.texture_stamp() == Some(stamp) {
            return;
        }
        let started = std::time::Instant::now();
        let layout = st.ui.layout();
        let texture = view::sheet_texture(&st.ui, &layout, &st.icons, &st.font, scale);
        mark(&format!("sheet cached as a texture in {:.1} ms (scale {scale})", started.elapsed().as_secs_f64() * 1000.0));
        self.sheet_area.set_texture(texture.map(|t| (t, stamp)));
    }

    /// At a show: the visible tile / card icons the cache lacks (after `idle = trim` dropped them; none when resident) are
    /// decoded during the slide instead of all at once (`warm.rs`): the drawing leaves them out meanwhile
    /// (`Icons::set_defer`) and `warm_tick` decodes a few per frame. With no animation (KDE's speed 0) they are decoded
    /// here, so the first frame (the map's) waits for them.
    fn start_warm(&self) {
        let scale = self.area.scale_factor().max(1) as f64;
        let st = self.state.borrow();
        let pending = warm::pending(&st.ui, &st.ui.layout(), &st.icons, scale);
        *self.warm.borrow_mut() = None;
        st.icons.set_defer(false);
        if pending.is_empty() {
            return;
        }
        if warm::plan(0.0, self.anim.get().moving()) == warm::Plan::Flush {
            let started = std::time::Instant::now();
            for w in &pending {
                st.icons.decode(w);
            }
            mark(&format!("icons ready before the first frame (no animation): {} decoded in {:.1} ms", pending.len(), started.elapsed().as_secs_f64() * 1000.0));
            return;
        }
        st.icons.set_defer(true);
        *self.warm.borrow_mut() = Some(warm::Stats::new());
        mark(&format!("icons deferred: {} visible icons to decode during the slide", pending.len()));
    }

    /// One frame of the opening's icon decoding (`progress`: the animation's): a batch within `warm::BUDGET_MS`, or all
    /// that are left once the unfold starts (`warm::plan`). When none is left, the drawing decodes again on a miss (a tile
    /// scrolled into view later is decoded as it is drawn, as before: never a blank tile) and the cached sheet texture,
    /// drawn without the icons, is dropped so the next `prepare_frame` draws it once more with them.
    fn warm_tick(&self, progress: f64, moving: bool) {
        let Some(mut stats) = *self.warm.borrow() else { return };
        let scale = self.area.scale_factor().max(1) as f64;
        let plan = warm::plan(progress, moving);
        // nothing before the first frame is on screen (the live run had the first batch delay it: t+38 ms, not ~14)
        if plan == warm::Plan::Batch && !first_frame_done() {
            return;
        }
        let started = std::time::Instant::now();
        let left = {
            let st = self.state.borrow();
            // asked again each frame: the pins can change meanwhile (`refresh_data`), or the tab
            let pending = warm::pending(&st.ui, &st.ui.layout(), &st.icons, scale);
            let budget = if plan == warm::Plan::Flush { f64::INFINITY } else { warm::BUDGET_MS };
            let mut slowest = 0.0_f64;
            let decoded = warm::step(&pending, budget, &mut || started.elapsed().as_secs_f64() * 1000.0, &mut |w| {
                let t = std::time::Instant::now();
                st.icons.decode(w);
                slowest = slowest.max(t.elapsed().as_secs_f64() * 1000.0);
            });
            stats.add(decoded, started.elapsed().as_secs_f64() * 1000.0);
            stats.slowest_ms = stats.slowest_ms.max(slowest);
            pending.len() - decoded
        };
        if left > 0 {
            *self.warm.borrow_mut() = Some(stats);
            return;
        }
        *self.warm.borrow_mut() = None;
        self.state.borrow().icons.set_defer(false);
        self.sheet_area.set_texture(None);
        mark(&format!(
            "icons ready at progress {progress:.3} (the unfold starts at {}){}: {} decoded in {} frames over {:.1} ms, longest frame {:.1} ms, slowest decode {:.1} ms; the sheet texture is drawn again",
            anim::UNFOLD_START,
            if plan == warm::Plan::Flush && moving { ", the last ones at once (the unfold started)" } else { "" },
            stats.decoded,
            stats.ticks,
            stats.started.elapsed().as_secs_f64() * 1000.0,
            stats.longest_ms,
            stats.slowest_ms
        ));
    }

    /// Stops the opening's icon decoding (the launcher is gone): the drawing decodes on a miss again.
    fn cancel_warm(&self) {
        if self.warm.borrow_mut().take().is_some() {
            eprintln!("normandy-launcher: the opening's icon decoding stopped (hidden before it finished)");
        }
        self.state.borrow().icons.set_defer(false);
    }

    fn log_animation(&self, what: &str) {
        let cairo = self.stats.replace(anim::Stats::default());
        let texture = self.sheet_area.take_stats();
        mark(&format!(
            "animation {what}: texture path [{}] (CPU side only), cairo path [{}]",
            texture.summary().unwrap_or_else(|| "none".into()),
            cairo.summary().unwrap_or_else(|| "none".into())
        ));
    }

    /// Owns `OPEN_NAME` (`open`) or gives it back (not `open`). Idempotent: owning twice or giving back twice does nothing.
    fn announce_open(&self, open: bool) {
        let mut owner = self.open_name.borrow_mut();
        match (open, owner.is_some()) {
            (true, false) => {
                // no callbacks needed: the name's presence on the bus is the whole message
                *owner = Some(gio::bus_own_name(gio::BusType::Session, OPEN_NAME, gio::BusNameOwnerFlags::DO_NOT_QUEUE, |_, _| {}, |_, _| {}, |_, _| {}));
            }
            (false, true) => {
                if let Some(id) = owner.take() {
                    gio::bus_unown_name(id);
                }
            }
            _ => {}
        }
    }

    /// Parks the launcher (`parked`): invisible for the owner but still mapped, so a panel menu opened over it stays open.
    /// Hiding the drawing area and window opacity both left the sheet visible (owner's screenshots), so the surface itself is
    /// made tiny instead: the content hidden and the size 1 x 1 px (see the margins below). It also takes no input.
    /// `unpark_visuals` undoes it.
    fn park_visuals(&self) {
        let (width, height) = {
            let st = self.state.borrow();
            self.surface_size(&st)
        };
        self.area.set_visible(false);
        // `set_default_size` and anchor changes did nothing on the mapped window (KWin kept 1280 x 800). A layer surface
        // anchored to all four edges is the output size minus its margins, and the compositor applies a margin change
        // itself: margins of (width - 1, height - 1) on the left and top leave 1 x 1 px in the bottom-right corner.
        self.window.set_margin(Edge::Left, (width - 1).max(0));
        self.window.set_margin(Edge::Top, (height - 1).max(0));
    }

    /// Puts the window back as `build_window` made it: content shown, no margins (the compositor sizes it to the output).
    fn unpark_visuals(&self) {
        self.area.set_visible(true);
        self.window.set_margin(Edge::Left, 0);
        self.window.set_margin(Edge::Top, 0);
    }

    /// Ends the parking: unmapped now, the keyboard goes back. A no-op when it is not parked, or when it was shown again
    /// meanwhile (`present_window` clears the parking).
    fn release_parked(&self, why: &str) {
        if !self.parked.replace(false) {
            return;
        }
        eprintln!("normandy-launcher: unparked ({why})");
        if !self.interactive() {
            self.window.set_visible(false);
            self.window.set_keyboard_mode(keyboard_mode(false));
            self.unpark_visuals();
        }
    }

    fn present_window(&self) {
        // a show ends any parking: the window as it always is, before anything is shown
        if self.parked.replace(false) {
            self.unpark_visuals();
        }
        self.update_input_region();
        self.window.set_visible(true);
        self.window.present();
        // again now that the surface exists: the panels' holes must be there even when no animation tick follows
        self.update_input_region();
        // No panel known at a show (the script's first push can be lost right after a start): load the script again, which
        // pushes the list at once, instead of covering the panels until something else makes it send one
        if PANELS.with(|p| p.borrow().is_empty()) {
            eprintln!("normandy-launcher: no panel list at this show; reloading the panels script");
            load_panels_script();
        }
        // a new show: a parking timer from an earlier dismiss must not act on it
        self.park_gen.set(self.park_gen.get() + 1);
        self.announce_open(true);
        mark("present() returned");
        self.update_blur();
        mark("blur region committed (after present)");
        // The clock of the animation starts at its first tick (after the map), not now; the map itself paints the first frame.
        // (No animation, KDE's speed factor 0: the sheet is simply Open and there is nothing to tick.)
        if self.anim.get().moving() {
            self.ensure_tick();
        }
        // Asked again each time: the answer can change (swap, resume settings); the button redraws when it arrives.
        query_can_hibernate(&self.state, &self.area);
    }

    /// Reads pins, apps and recent files again (they change while the launcher is hidden) and redraws if anything differs.
    /// Run after a show's first frame, so the reading never delays it.
    fn refresh_data(&self) {
        let fresh = Data::load();
        if self.krunner == search::KrunnerUse::Fallback {
            *self.runners.borrow_mut() = search::discover_runners();
        }
        // the right-click menu's context is read here too, so a click never waits for it
        *self.menu.ctx.borrow_mut() = Some(menu::Ctx::probe());
        let mut st = self.state.borrow_mut();
        if st.ui.data.signature() != fresh.signature() || st.ui.data.pin_ids != fresh.pin_ids {
            st.ui.data = fresh;
            st.ui.refresh_local(); // the filter's indices pointed into the old list
            drop(st);
            self.area.queue_draw();
        } else {
            // the same lists: what the orders read may still have moved on (usage scores, sizes, install times)
            let before = (st.ui.app_order.clone(), st.ui.file_order.clone());
            st.ui.data.app_usage = fresh.app_usage;
            st.ui.data.app_installed = fresh.app_installed;
            st.ui.data.file_meta = fresh.file_meta;
            st.ui.refresh_order();
            let changed = before != (st.ui.app_order.clone(), st.ui.file_order.clone());
            drop(st);
            if changed {
                self.area.queue_draw();
            }
        }
    }

    /// Listens for KDE's icon change announcement: the signal `iconChanged` of `org.kde.KIconLoader` at `/KIconLoader`
    /// (kiconthemes kiconloader.cpp, `KIconLoader::emitChange`: sent when the icon theme or the icons changed; its argument
    /// is the icon group). The sender is whichever KDE program changed it, so no sender name is matched.
    /// The other signal asked for, KSycoca's "database changed", does not exist in KF6: `kbuildsycoca6 --noincremental` was run
    /// with `busctl --user monitor` listening (scratch/launcher-live/sycoca-monitor.txt) and it rewrote the database without
    /// emitting any signal (KF6's KSycoca watches the database file itself). Application changes come from file
    /// monitors on the applications/ folders instead (`watch_applications`).
    fn subscribe_icon_changes(self: &Rc<Self>) {
        let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
        let weak = Rc::downgrade(self);
        let subscription = connection.subscribe_to_signal(
            None,
            Some("org.kde.KIconLoader"),
            Some("iconChanged"),
            Some("/KIconLoader"),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                eprintln!("normandy-launcher: KIconLoader iconChanged {}", signal.parameters);
                if let Some(r) = weak.upgrade() {
                    r.request_reload("KIconLoader iconChanged", true);
                }
            },
        );
        *self.icon_signal.borrow_mut() = Some(subscription);
    }

    /// Asks, in `RELOAD_WINDOW_MS`, for the app lists to be read again (`icons` false: an application change) or for a full
    /// icon reload (`icons` true: KDE's icon change); requests until then join it, and one full request makes it full
    /// (`Coalesce`).
    fn request_reload(self: &Rc<Self>, why: &'static str, icons: bool) {
        if !self.reload_gate.request(icons.then_some(why)) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(RELOAD_WINDOW_MS), move || {
            if let Some(r) = weak.upgrade() {
                match r.reload_gate.fired() {
                    Some(full_why) => r.reload_icons(full_why),
                    None => {
                        let started = std::time::Instant::now();
                        r.refresh_data();
                        eprintln!("normandy-launcher: lists read again ({why}), {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
                        // a new subfolder, or an applications/ folder that appeared, is watched from now on
                        r.watch_applications();
                    }
                }
            }
        });
    }

    /// (Re)starts the monitors of the applications/ folders and files (`watch_app_paths`); the old ones are cancelled.
    fn watch_applications(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let on_change: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(r) = weak.upgrade() {
                r.request_reload("applications changed", false);
            }
        });
        let (monitors, line) = watch_app_paths(&app_watch_paths_from_env(), on_change);
        for old in self.app_monitors.replace(monitors) {
            old.cancel();
        }
        eprintln!("normandy-launcher: application watch: {line}");
    }

    /// Reloads the icons: the KDE settings are read again (the icon theme name, fonts), the icon theme reads its folders
    /// again and the pixbuf cache starts empty (`Icons::reload`: so a switched theme, a changed icon file or a new one
    /// shows), the cached sheet texture is dropped (it is made again at the next show), the lists are read again and the
    /// window redraws. Its callers: the icon-changed signal and the D-Bus method `ReloadIcons` (an application change only
    /// reads the lists again, see `request_reload`).
    fn reload_icons(self: &Rc<Self>, why: &str) {
        let started = std::time::Instant::now();
        let settings = kde_settings::load();
        let theme = settings.icon_theme.clone();
        self.apply_settings(settings);
        self.state.borrow_mut().icons.reload(&theme);
        self.sheet_area.set_frame(None);
        self.sheet_area.set_texture(None);
        self.refresh_data();
        self.area.queue_draw();
        // hidden and resident: draw every mode once now, so the next show finds the icons cached (as at the start)
        if !self.window.is_visible() && self.idle == view::Idle::Resident {
            prewarm(self);
        }
        // the old theme index and pixbufs were freed: hand those pages back instead of keeping them in malloc's free lists
        let released = return_heap_to_os();
        // malloc's own count over all arenas: in use vs freed-but-kept vs mmapped chunks (a leak grows "in use"; heap
        // fragmentation grows "free")
        // SAFETY: mallinfo2 only reads malloc's statistics.
        let mi = unsafe { libc::mallinfo2() };
        eprintln!(
            "normandy-launcher: reloaded icons ({why}): theme {theme}, malloc_trim released = {released}, {:.1} ms; heap in use {} kB, free {} kB, mmapped {} kB",
            started.elapsed().as_secs_f64() * 1000.0,
            mi.uordblks / 1024,
            mi.fordblks / 1024,
            mi.hblkhd / 1024
        );
    }

    /// `idle = trim`, once hidden: drops the decoded icons (`Icons::drop_pixels`; the same `gtk::IconTheme` and its index
    /// stay), the scaled surfaces of those pixbufs, the search results and every cached texture, then returns the freed
    /// heap to the OS. The lists stay. The next show decodes the visible icons again during its slide (`start_warm`), so
    /// its first frames are not slower; the hidden launcher is smaller. Skipped when the launcher was shown again meanwhile.
    fn trim(&self) {
        if self.window.is_visible() {
            return;
        }
        let started = std::time::Instant::now();
        // every texture: the cached sheet, a spin's or a pin drag's (these two are gone after a hide already)
        self.sheet_area.set_frame(None);
        self.sheet_area.set_texture(None);
        self.sheet_area.set_spin(None);
        self.sheet_area.set_drag(None);
        self.cancel_warm();
        let icons = {
            let mut st = self.state.borrow_mut();
            st.pin_tiles = Vec::new();
            let icons = st.icons.cached();
            // only pixels go: the lists (`ui.data`: names, desktop ids, pins) stay, and so does the icon theme's index
            // (`Icons::drop_pixels`, not `reload`: reading the index again costs 150 - 230 ms in ONE step, which no
            // per-frame budget can hide in the slide; the index is ~15 MiB of the trim's saving, see docs/roadmap.md)
            st.icons.drop_pixels();
            st.ui.search.reset();
            icons
        };
        // the scaled copies of the pixbufs just freed (`draw::scaled_surface`), which would stay until the next miss
        let surfaces = normandy_common::draw::drop_unused_scaled_surfaces();
        let released = return_heap_to_os();
        eprintln!(
            "normandy-launcher: trimmed (idle = trim): {icons} icons, {surfaces} scaled surfaces, the textures and the search results dropped, malloc_trim released = {released}, {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }

    /// Stops everything a search has in flight (the debounce timer, the calls) and forgets its results; late replies are
    /// ignored because the generation moves on.
    fn cancel_search(&self) {
        if let Some(id) = self.search_timer.borrow_mut().take() {
            id.remove();
        }
        if let Some(c) = self.search_cancel.borrow_mut().take() {
            c.cancel();
        }
        self.ams_parked.set(None);
        self.state.borrow_mut().ui.search.reset();
    }

    /// The query (or the mode) changed: the applications are matched at once; Amalgam (and, as a fallback only, the
    /// runners) are asked after a short pause, without blocking; answers of an older query are ignored.
    fn query_changed(self: &Rc<Self>) {
        if let Some(id) = self.search_timer.borrow_mut().take() {
            id.remove();
        }
        if let Some(c) = self.search_cancel.borrow_mut().take() {
            c.cancel();
        }
        self.ams_parked.set(None);
        let avail = self.ams_life.borrow().avail();
        let (gen, plan) = {
            let mut st = self.state.borrow_mut();
            let gen = st.ui.search.begin();
            let slot = layout::scroll_slot(st.ui.mode);
            st.ui.scroll[slot] = 0.0;
            st.ui.refresh_local();
            let plan = search::plan_search(self.krunner, avail, &self.runners.borrow(), st.ui.mode, &st.ui.search.query, st.ui.ams_mode, &st.ui.file_search);
            st.ui.search.pending = plan.expected();
            (gen, plan)
        };
        self.area.queue_draw();
        // the files-only pop-up folds while its text is empty, and unfolds on the first character
        self.sync_fold();
        // the Apps tab: the local matches are shown already (`refresh_local`); Amalgam's replace them when they come
        self.ask_apps(gen, avail);
        if plan.expected() == 0 {
            return;
        }
        let this = Rc::clone(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(search::DEBOUNCE_MS), move || {
            // fired: the id is spent, so it must not be removed later
            this.search_timer.borrow_mut().take();
            this.fire_search(gen, plan);
        });
        *self.search_timer.borrow_mut() = Some(id);
    }

    fn fire_search(self: &Rc<Self>, gen: u64, plan: search::SearchPlan) {
        if plan.amalgam {
            match self.ams_life.borrow().avail() {
                search::AmsAvail::Ready => self.fire_amalgam(gen),
                // the server is being looked for or started: the search waits for it (`ams_ready` / `ams_unavailable`)
                search::AmsAvail::Starting => self.ams_parked.set(Some(gen)),
                // it became unavailable during the debounce: planned again (KRunner's runners with `krunner = fallback`,
                // else the results say Amalgam is unavailable); this plan had no runners, so nothing else is lost
                search::AmsAvail::Unavailable => {
                    let this = Rc::clone(self);
                    glib::idle_add_local_once(move || this.query_changed());
                    return;
                }
            }
        }
        if plan.runners.is_empty() {
            return;
        }
        let cancel = gio::Cancellable::new();
        *self.search_cancel.borrow_mut() = Some(cancel.clone());
        let weak = Rc::downgrade(self);
        let sink: Rc<dyn Fn(Event)> = Rc::new(move |event| {
            if let Some(r) = weak.upgrade() {
                r.on_search_event(gen, event);
            }
        });
        search::query_runners(&plan.runners, &cancel, sink);
    }

    /// A runner answered (or failed): its hits join the list unless the query has moved on.
    fn on_search_event(&self, gen: u64, event: Event) {
        {
            let mut st = self.state.borrow_mut();
            let search = &mut st.ui.search;
            if !search.accept(gen) {
                return;
            }
            match event {
                Event::Hits(order, files, hits) => {
                    search.pending = search.pending.saturating_sub(1);
                    search.add_hits(order, files, hits);
                }
                Event::Failed => search.pending = search.pending.saturating_sub(1),
                Event::Pending(delta) => search.pending = (search.pending as isize + delta).max(0) as usize,
            }
        }
        self.area.queue_draw();
    }

    /// Runs hit `index`: an application is launched, a runner's match gets `Run(id, "")`, or `Run(id, "show-in-folder")`
    /// when `secondary` (file sources only). The launcher hides first.
    fn run_hit(&self, index: usize, secondary: bool) {
        let Some(hit) = self.state.borrow().ui.search.hits.get(index).cloned() else { return };
        match hit.source {
            HitSource::App(app) if !secondary => {
                self.hide("launch app hit");
                launch(&self.window, &Launch::App(app));
            }
            HitSource::Command { commandline, app_id } if !secondary => {
                self.hide("launch app action");
                launch_command(&self.window, &commandline, &hit.name);
                register_app_use(&app_id);
            }
            HitSource::Runner { service, path, id, files } => {
                if secondary && !files {
                    return;
                }
                let token = activation_token(&self.window);
                self.hide("run hit");
                search::run_on_runner(&service, &path, &id, if secondary { "show-in-folder" } else { "" }, token);
            }
            // an Amalgam result: opened with its default handler, or (Shift+Enter) shown in its folder by the file manager
            HitSource::File { path, .. } => {
                let uri = gio::File::for_path(&path).uri().to_string();
                if secondary {
                    let token = activation_token(&self.window).unwrap_or_default();
                    self.hide("show file hit in its folder");
                    call(gio::BusType::Session, "org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1", "ShowItems", Some((vec![uri], token).to_variant()));
                } else {
                    self.hide("open file hit");
                    launch(&self.window, &Launch::Uri(uri));
                }
            }
            _ => {}
        }
    }

    /// `why` names the caller; it is logged so an unexpected hide can be traced.
    ///
    /// Everything the callers rely on happens NOW (the menu is closed, the search stops, the keyboard and the pointer go back
    /// to the other windows, so a program the caller starts next can take the focus); only the unmapping waits for the sheet
    /// to fold shut (`unmap`, from the last tick).
    fn hide(&self, why: &str) {
        let phase = self.anim.get().phase();
        if matches!(phase, anim::Phase::Hidden | anim::Phase::Closing) {
            eprintln!("normandy-launcher: hide ({why}) ignored, the launcher is {phase:?}");
            return;
        }
        eprintln!("normandy-launcher: hide ({why})");
        // the panel widget stops asking for the panel now, so an auto-hide panel starts hiding together with the fold
        // instead of after it (owner, 2026-11-29); `unmap` gives the name back too, harmlessly, as a safety net
        self.announce_open(false);
        // the power wheel returns to rest (before the fold caches the sheet, so it folds closed), and so do the bar's
        // emblems (their tick sees them at rest and ends; the fold draws its own texture of the whole sheet)
        {
            let mut st = self.state.borrow_mut();
            st.ui.wheel = wheel::State::default();
            st.wheel_press = None;
            st.spins = [anim::Spin::Rest; 2];
            st.ui.emblem_angle = [0.0; 2];
            st.ui.caret_on = true;
        }
        self.sheet_area.set_spin(None);
        // a pin drag in progress is dropped, not saved
        if let Some(r) = self.me.borrow().upgrade() {
            r.end_pin_drag(false);
        }
        // the caret stops blinking with the launcher hidden
        if let Some(id) = self.blink.borrow_mut().take() {
            id.remove();
        }
        // a menu still open goes with the launcher (the service ignores the id of one already closed)
        let open_menu = self.menu.guard.borrow().open_request().map(str::to_string);
        if let Some(request) = open_menu {
            call(gio::BusType::Session, MENU_NAME, MENU_PATH, MENU_IFACE, "Close", Some((request.as_str(),).to_variant()));
        }
        self.cancel_search();
        self.show_gen.set(self.show_gen.get() + 1); // cancels a show still waiting for the blur
        // not while parked: letting go of the keyboard changes the active window, which closes a panel menu (`parked`)
        if !self.parked.get() {
            self.window.set_keyboard_mode(keyboard_mode(false));
        }
        if !self.window.is_visible() {
            // an opening still waiting for the blur surface: nothing is on screen, so nothing folds
            let mut a = self.anim.get();
            a.reset();
            self.anim.set(a);
            self.unmap();
            return;
        }
        let mut a = self.anim.get();
        a.hide();
        self.anim.set(a);
        self.stats.set(anim::Stats::default());
        if !a.moving() {
            // KDE's animation speed is 0: nothing rolls up, the window goes at once
            self.unmap();
            return;
        }
        self.update_input_region();
        self.update_blur(); // the pieces' blur region goes at once (the game-over blur stays until the end)
        self.area.queue_draw();
        self.ensure_tick();
    }

    /// The end of the fold (or a hide with nothing to fold): the blur surface is unmapped (kept, not destroyed) and the window.
    fn unmap(&self) {
        // the cached sheet (~8 MB at 2x, plus its GPU copy) goes with the window; in `idle = resident` a new one for the next
        // opening is made just below, a moment after the hide (`prerender_hidden`)
        self.sheet_area.set_frame(None);
        self.sheet_area.set_texture(None);
        let mut f = self.fold.get();
        f.reset();
        self.fold.set(f);
        self.cancel_warm();
        if let Some(b) = self.blur.borrow_mut().as_mut() {
            b.unmap();
        }
        // a parked launcher stays mapped until `release_parked`: the fold is over, the surface blank, so it is shrunk now
        if self.parked.get() {
            self.park_visuals();
        } else {
            self.window.set_visible(false);
        }
        self.announce_open(false);
        // the fold is over: our Amalgam server (only ours) is asked to shut down
        if let Some(r) = self.me.borrow().upgrade() {
            r.ams_hidden();
        }
        if self.idle == view::Idle::Trim {
            // a moment later, not now: GTK lets go of the window's buffers and textures on the frames after the unmap.
            // Not when a show came meanwhile (`show_gen` moved on): one still waiting for the blur surface's configure is
            // not visible yet, and would lose the icons its opening is decoding
            let weak = self.me.borrow().clone();
            let generation = self.show_gen.get();
            glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                if let Some(r) = weak.upgrade() {
                    if r.show_gen.get() == generation {
                        r.trim();
                    }
                }
            });
        } else {
            // resident: the next opening's sheet is rendered now, while nobody waits for it, at the same moment trim would run
            // (GTK has let go of the window's buffers by then). Not when a show came meanwhile: it renders its own.
            let weak = self.me.borrow().clone();
            let generation = self.show_gen.get();
            glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                if let Some(r) = weak.upgrade() {
                    if r.show_gen.get() == generation {
                        r.prerender_hidden();
                    }
                }
            });
        }
    }

    /// `idle = resident`, a moment after a hide: puts the sheet in the state a normal opening starts from (the resets `show`
    /// makes: Search tab, top of the scroll, nothing hovered or pressed, an empty search, the normal sheet rather than the
    /// files-only pop-up) and renders its texture now, so that opening's first frame is drawn from it instead of waiting
    /// ~20 ms for a render. `show` repeats the resets; they change nothing then, the stamp matches (`Ui::stamp` counts only
    /// what is drawn) and `ensure_texture` keeps this texture. New pins, apps or recent files are still read after the
    /// opening's first frame (`refresh_data`), which renders again only when something changed. A parked launcher (still
    /// mapped) is skipped.
    fn prerender_hidden(self: &Rc<Self>) {
        if self.window.is_visible() {
            return;
        }
        self.set_files_mode(false);
        {
            let mut st = self.state.borrow_mut();
            st.ui.mode = Mode::Search;
            st.ui.scroll = [0.0; 3];
            st.ui.hover = None;
            st.ui.pressed = None;
        }
        self.cancel_search();
        self.state.borrow_mut().ui.refresh_local();
        mark("pre-rendering the next opening's sheet (idle = resident)");
        self.ensure_texture();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Amalgam's server and socket: `search.rs` has the protocol and the pure `ServerLife`; this runs its commands.

impl Running {
    /// Runs the state machine's commands (after mirroring what it knows into the view, so a redraw shows it).
    fn ams_run(self: &Rc<Self>, cmds: Vec<search::ServerCmd>) {
        use search::ServerCmd;
        let status = self.ams_life.borrow().avail();
        let changed = {
            let mut st = self.state.borrow_mut();
            let changed = st.ui.ams_status != status;
            st.ui.ams_status = status;
            changed
        };
        if changed && self.window.is_visible() {
            self.area.queue_draw();
        }
        for cmd in cmds {
            match cmd {
                ServerCmd::Probe => self.ams_probe(0),
                ServerCmd::ProbeSoon => self.ams_probe(search::AMS_POLL_MS),
                ServerCmd::Spawn => self.ams_spawn(),
                ServerCmd::Shutdown => self.ams_shutdown(),
                ServerCmd::Terminate => self.ams_terminate("the launcher hid or stopped before it answered"),
                ServerCmd::Ready => self.ams_ready(),
                ServerCmd::Unavailable => self.ams_unavailable(),
            }
        }
    }

    fn ams_child_pid(&self) -> Option<i32> {
        self.ams_child.borrow().as_ref().map(|(_, pid)| *pid)
    }

    /// The launcher starts showing.
    fn ams_show(self: &Rc<Self>) {
        let cmds = self.ams_life.borrow_mut().show();
        self.ams_run(cmds);
    }

    /// The launcher has finished hiding.
    fn ams_hidden(self: &Rc<Self>) {
        self.ams_parked.set(None);
        let cmds = self.ams_life.borrow_mut().hidden();
        self.ams_run(cmds);
    }

    /// The module stops: our child (if any) gets SIGTERM now.
    fn ams_stop(self: &Rc<Self>) {
        let cmds = self.ams_life.borrow_mut().stop();
        self.ams_run(cmds);
    }

    /// Looks at the socket (after `delay_ms`): does it accept a connection, and is its peer our child?
    fn ams_probe(self: &Rc<Self>, delay_ms: u64) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if delay_ms > 0 {
                glib::timeout_future(std::time::Duration::from_millis(delay_ms)).await;
            }
            let Some(path) = weak.upgrade().map(|r| r.ams_socket.borrow().clone()) else { return };
            let found = search::ams_probe(path).await;
            let Some(r) = weak.upgrade() else { return };
            let ours = matches!((found, r.ams_child_pid()), (Some(Some(peer)), Some(child)) if peer == child);
            let cmds = r.ams_life.borrow_mut().probed(found.is_some(), ours);
            r.ams_run(cmds);
        });
    }

    /// Starts our `ams daemon` (tied to the launcher with PR_SET_PDEATHSIG), watches its exit, arms the start's time
    /// limit, and looks at the socket `AMS_POLL_MS` later.
    fn ams_spawn(self: &Rc<Self>) {
        let child = match search::spawn_ams() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("normandy-launcher: could not start Amalgam's server {}: {e}", search::ams_binary().display());
                let cmds = self.ams_life.borrow_mut().spawn_failed();
                self.ams_run(cmds);
                return;
            }
        };
        let pid = child.identifier().and_then(|s| s.parse::<i32>().ok()).unwrap_or(-1);
        eprintln!(
            "normandy-launcher: no Amalgam socket answered; started {} daemon --exit-when-idle {} (pid {pid}, dies with the launcher: PR_SET_PDEATHSIG)",
            search::ams_binary().display(),
            search::AMS_IDLE_EXIT_SECS
        );
        *self.ams_child.borrow_mut() = Some((child.clone(), pid));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let _ = child.wait_future().await;
            let Some(r) = weak.upgrade() else { return };
            if r.ams_child_pid() != Some(pid) {
                return; // not the child we know any more
            }
            r.ams_child.borrow_mut().take();
            let how = if child.has_exited() { format!("exit {}", child.exit_status()) } else if child.has_signaled() { format!("signal {}", child.term_sig()) } else { "?".to_string() };
            eprintln!("normandy-launcher: Amalgam's server (pid {pid}) ended: {how}");
            let cmds = r.ams_life.borrow_mut().child_exited();
            r.ams_run(cmds);
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(search::AMS_START_TIMEOUT_MS), move || {
            let Some(r) = weak.upgrade() else { return };
            if r.ams_child_pid() != Some(pid) {
                return;
            }
            let cmds = r.ams_life.borrow_mut().start_timed_out();
            if !cmds.is_empty() {
                eprintln!("normandy-launcher: Amalgam's server (pid {pid}) did not answer within {} ms", search::AMS_START_TIMEOUT_MS);
            }
            r.ams_run(cmds);
        });
        self.ams_probe(search::AMS_POLL_MS);
    }

    /// Asks OUR server to save and stop (the request is only written when the socket's peer is our child's pid); a child
    /// still there `AMS_STOP_GRACE_MS` later gets SIGTERM.
    fn ams_shutdown(self: &Rc<Self>) {
        let Some(pid) = self.ams_child_pid() else { return };
        let path = self.ams_socket.borrow().clone();
        eprintln!("normandy-launcher: hidden: asking our Amalgam server (pid {pid}) to shut down");
        glib::spawn_future_local(async move {
            let sent = glib::future_with_timeout(std::time::Duration::from_millis(search::AMS_STOP_GRACE_MS), search::ams_exchange(path, search::SHUTDOWN_REQUEST.to_string(), Some(pid))).await;
            match sent {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => eprintln!("normandy-launcher: shutdown not delivered to pid {pid}: {e}"),
                Err(_) => eprintln!("normandy-launcher: shutdown of pid {pid}: no answer in time"),
            }
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(search::AMS_STOP_GRACE_MS), move || {
            if let Some(r) = weak.upgrade() {
                if r.ams_child_pid() == Some(pid) {
                    r.ams_terminate("still running after the shutdown request");
                }
            }
        });
    }

    fn ams_terminate(&self, why: &str) {
        if let Some((child, pid)) = self.ams_child.borrow().as_ref() {
            eprintln!("normandy-launcher: SIGTERM to our Amalgam server (pid {pid}): {why}");
            child.send_signal(libc::SIGTERM);
        }
    }

    /// The socket answers: a search that waited for it goes now.
    fn ams_ready(self: &Rc<Self>) {
        if let Some(gen) = self.ams_parked.take() {
            if self.state.borrow().ui.search.accept(gen) {
                self.fire_amalgam(gen);
            }
        }
    }

    /// No server this show: a search that waited is planned again (KRunner's runners with `krunner = fallback`; else
    /// the results say Amalgam is unavailable).
    fn ams_unavailable(self: &Rc<Self>) {
        eprintln!("normandy-launcher: Amalgam Search is unavailable for this show (krunner = {:?})", self.krunner);
        if let Some(gen) = self.ams_parked.take() {
            if self.state.borrow().ui.search.accept(gen) {
                let this = Rc::clone(self);
                glib::idle_add_local_once(move || this.query_changed());
            }
        }
    }

    /// Sends the current query's file text to the socket (the files prefix taken off: `Ui::amalgam_request`; one
    /// connection, one line each way; `id` = the generation).
    fn fire_amalgam(self: &Rc<Self>, gen: u64) {
        let request = self.state.borrow().ui.amalgam_request(gen);
        let path = self.ams_socket.borrow().clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let answer = glib::future_with_timeout(std::time::Duration::from_millis(search::AMS_REQUEST_TIMEOUT_MS), search::ams_exchange(path, request, None)).await;
            if let Some(r) = weak.upgrade() {
                r.on_ams_answer(gen, answer.map_err(|_| ()));
            }
        });
    }

    /// Amalgam answered (or failed): its hits join the list unless the query has moved on. A connect that fails (the
    /// server went: its idle exit, a closed window) looks for the server again and retries the search once.
    fn on_ams_answer(self: &Rc<Self>, gen: u64, answer: Result<Result<String, search::AmsError>, ()>) {
        if !self.state.borrow().ui.search.accept(gen) {
            return;
        }
        let hits = match answer {
            Ok(Ok(line)) => match search::parse_reply(&line) {
                Ok(search::AmsReply::Results { id, entries, .. }) if id.is_none_or(|i| i == gen) => Some(search::ams_hits(&entries, &glib::home_dir())),
                Ok(search::AmsReply::Results { id, .. }) => {
                    eprintln!("normandy-launcher: Amalgam answered id {id:?} to the request {gen}; ignored");
                    None
                }
                Ok(search::AmsReply::Error(e)) if e == search::AMS_CANCELLED => None,
                Ok(search::AmsReply::Error(e)) => {
                    eprintln!("normandy-launcher: Amalgam: {e}");
                    None
                }
                Err(e) => {
                    eprintln!("normandy-launcher: Amalgam's reply was unreadable: {e}");
                    None
                }
            },
            Ok(Err(search::AmsError::Connect(e))) if self.ams_retried.get() != Some(gen) => {
                eprintln!("normandy-launcher: Amalgam's socket did not accept ({e}); looking for the server again");
                self.ams_retried.set(Some(gen));
                self.ams_parked.set(Some(gen));
                let cmds = self.ams_life.borrow_mut().search_failed();
                self.ams_run(cmds);
                return; // still pending: the search waits for the server
            }
            Ok(Err(e)) => {
                eprintln!("normandy-launcher: Amalgam search failed: {e}");
                None
            }
            Err(()) => {
                eprintln!("normandy-launcher: Amalgam did not answer within {} ms", search::AMS_REQUEST_TIMEOUT_MS);
                None
            }
        };
        {
            let mut st = self.state.borrow_mut();
            let search = &mut st.ui.search;
            search.pending = search.pending.saturating_sub(1);
            match hits {
                Some(hits) => search.add_hits(search::AMS_ORDER, true, hits),
                None => search.rebuild(),
            }
        }
        self.area.queue_draw();
    }

    /// Logs which matcher answers the Apps tab, only when that changes (`amalgam`: Amalgam's search_apps, else the local
    /// one; `why`: the time or the reason).
    fn log_apps_source(&self, amalgam: bool, why: &str) {
        if self.apps_source.replace(Some(amalgam)) != Some(amalgam) {
            let who = if amalgam { "Amalgam's search_apps" } else { "the local matcher" };
            eprintln!("normandy-launcher: Apps tab answered by {who} ({why})");
        }
    }

    /// Asks Amalgam for the Apps tab's matches of the query of generation `gen` when its socket answers
    /// (`search::apps_from_amalgam`; no debounce: it takes ~5 ms). Otherwise the local matches stay (logged).
    fn ask_apps(self: &Rc<Self>, gen: u64, avail: search::AmsAvail) {
        let (mode, has_text) = {
            let st = self.state.borrow();
            (st.ui.mode, !st.ui.search.query.trim().is_empty())
        };
        if mode != Mode::Apps || !has_text {
            return;
        }
        let ask = search::apps_from_amalgam(mode, &self.state.borrow().ui.search.query, avail);
        if !ask {
            self.log_apps_source(false, &format!("Amalgam's socket is {avail:?}"));
            return;
        }
        self.fire_apps(gen);
    }

    /// Sends the app search (session `launcher-apps`, `id` = the generation); the answer goes to `on_apps_answer`.
    fn fire_apps(self: &Rc<Self>, gen: u64) {
        let request = {
            let st = self.state.borrow();
            search::apps_request(st.ui.search.query.trim(), st.ui.ams_mode, gen)
        };
        let path = self.ams_socket.borrow().clone();
        let weak = Rc::downgrade(self);
        let started = std::time::Instant::now();
        glib::spawn_future_local(async move {
            let answer = glib::future_with_timeout(std::time::Duration::from_millis(search::AMS_APPS_TIMEOUT_MS), search::ams_exchange(path, request, None)).await;
            if let Some(r) = weak.upgrade() {
                r.on_apps_answer(gen, answer.map_err(|_| ()), started);
            }
        });
    }

    /// Amalgam answered an app search (or failed): its hits replace the local ones unless the query or the tab moved on
    /// (`search::apps_outcome`); a failure keeps the local ones. A connect that fails looks for the server again (the
    /// next key asks it once it answers).
    fn on_apps_answer(self: &Rc<Self>, gen: u64, answer: Result<Result<String, search::AmsError>, ()>, started: std::time::Instant) {
        let connect_failed = matches!(answer, Ok(Err(search::AmsError::Connect(_))));
        let answer = match answer {
            Ok(Ok(line)) => Ok(line),
            Ok(Err(e)) => Err(e.to_string()),
            Err(()) => Err(format!("no answer within {} ms", search::AMS_APPS_TIMEOUT_MS)),
        };
        let outcome = {
            let st = self.state.borrow();
            let current = st.ui.search.accept(gen) && st.ui.mode == Mode::Apps;
            let (ids, names) = search::app_ids_and_names(&st.ui.data);
            search::apps_outcome(answer.as_deref().map_err(String::clone), gen, current, st.ui.search.query.trim(), st.ui.ams_mode, &ids, &names)
        };
        match outcome {
            search::AppsOutcome::Drop => {}
            search::AppsOutcome::Local(why) => {
                eprintln!("normandy-launcher: Apps tab: Amalgam's search_apps failed ({why}); the local matches stay");
                self.log_apps_source(false, &why);
                if connect_failed {
                    let cmds = self.ams_life.borrow_mut().search_failed();
                    self.ams_run(cmds);
                }
            }
            search::AppsOutcome::Use { hits, unknown, count } => {
                for id in unknown {
                    if self.apps_unknown.borrow_mut().insert(id.clone()) {
                        eprintln!("normandy-launcher: Apps tab: Amalgam returned {id}, which the launcher's list does not have; skipped");
                    }
                }
                let changed = {
                    let mut st = self.state.borrow_mut();
                    let ours = st.ui.data.apps.iter().filter(|e| matches!(e.launch, Launch::App(_))).count();
                    if let Some(count) = count.filter(|&c| c != ours as u64) {
                        if self.apps_counts.replace(Some((count, ours))) != Some((count, ours)) {
                            eprintln!("normandy-launcher: Apps tab: Amalgam knows {count} apps, the launcher {ours}");
                        }
                    }
                    let filter: Vec<usize> = hits.iter().map(|h| h.index).collect();
                    let ranges: Vec<Vec<(usize, usize)>> = hits.into_iter().map(|h| h.ranges).collect();
                    let s = &mut st.ui.search;
                    let changed = s.app_filter.as_ref() != Some(&filter) || s.app_ranges != ranges;
                    s.app_filter = Some(filter);
                    s.app_ranges = ranges;
                    let (_, n) = st.ui.selection_dims();
                    st.ui.search.selected = st.ui.search.selected.min(n.saturating_sub(1));
                    changed
                };
                if changed {
                    self.area.queue_draw();
                }
                self.log_apps_source(true, &format!("{:.1} ms", started.elapsed().as_secs_f64() * 1000.0));
            }
        }
    }

    /// The toggle picked `mode`: remembered in launcher.conf, and the same text searched again that way.
    fn set_ams_mode(self: &Rc<Self>, mode: search::AmsMode) {
        let changed = {
            let mut st = self.state.borrow_mut();
            let changed = st.ui.ams_mode != mode;
            st.ui.ams_mode = mode;
            changed
        };
        if !changed {
            return;
        }
        save_text_setting("amalgam_mode", mode.as_str());
        self.query_changed();
    }
}

/// Asks `ams paths` (once, at the start, without waiting for it) where Amalgam's socket is; until it answers, or if it
/// cannot, the default path (`search::default_socket_path`) is used.
fn resolve_ams_socket(r: &Rc<Running>) {
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE);
    normandy_common::audio::tie_to_parent(&launcher);
    let ams = search::ams_binary();
    let child = match launcher.spawn(&[ams.as_os_str(), std::ffi::OsStr::new("paths")]) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("normandy-launcher: could not run {} paths ({e}); Amalgam's socket: {}", ams.display(), r.ams_socket.borrow().display());
            return;
        }
    };
    let weak = Rc::downgrade(r);
    glib::spawn_future_local(async move {
        let out = child.communicate_utf8_future(None).await;
        let Some(r) = weak.upgrade() else { return };
        match out.ok().and_then(|(stdout, _)| stdout).and_then(|s| search::socket_from_paths_output(&s)) {
            Some(path) => {
                eprintln!("normandy-launcher: Amalgam's socket: {} (ams paths)", path.display());
                *r.ams_socket.borrow_mut() = path;
            }
            None => eprintln!("normandy-launcher: ams paths gave no socket; using {}", r.ams_socket.borrow().display()),
        }
    });
}

/// The animation frame for the scroll's progress now, on a surface `surface` big at device scale `scale`: the sheet's place
/// (centred, or hanging from the top in the files-only pop-up), its cuts (`view::scroll_split`), how far the top part is
/// below its resting place (`view::scroll_shift`) and how far down it is shown (`reveal`; the whole sheet normally).
/// `unfold` is the eased unfold (the open animation's, or the files-only fold's).
fn animated_frame(a: &anim::Anim, ui: &view::Ui, surface: (f64, f64), scale: f64, unfold: f64) -> view::AnimFrame {
    let sheet = (ui.geo.sheet_w as f64, ui.geo.sheet_h as f64);
    let (left, top) = ui.sheet_offset(surface);
    let split = view::scroll_split(&ui.geo, ui.geo.bar(ui.mode));
    let from_top = ui.files_only && ui.files_from == view::FilesFrom::Top;
    let (shift, reveal) = if ui.files_only {
        view::scroll_unfold(split, sheet.1, unfold, scale, from_top)
    } else {
        (view::scroll_shift(split, unfold, scale), sheet.1)
    };
    view::AnimFrame {
        left,
        top,
        sheet,
        split,
        shift,
        reveal,
        slide: view::scroll_slide(surface.1, top, split, a.slide(), scale, from_top),
        fade: a.alpha(),
        dim: ui.backdrop == view::Backdrop::GameOver,
    }
}

/// The launcher module. `start` it once; `stop` removes everything.
pub struct LauncherModule {
    app: Application,
    owner: RefCell<Option<gio::OwnerId>>,
    running: RefCell<Option<Rc<Running>>>,
    /// Called once the guard name was refused (another copy runs the launcher), so the program can quit.
    on_refused: RefCell<Option<Box<dyn Fn()>>>,
    stopped: Cell<bool>,
    /// The subscription to kglobalaccel's pressed signal and the watch on its name (kept: dropping them ends them).
    shortcut: RefCell<Option<(gio::SignalSubscription, Box<dyn std::any::Any>)>>,
}

impl LauncherModule {
    /// Asks for the guard name; the (hidden) window is built once it is granted.
    pub fn start(app: &Application) -> Rc<Self> {
        let module = Rc::new(Self {
            app: app.clone(),
            owner: RefCell::new(None),
            running: RefCell::new(None),
            on_refused: RefCell::new(None),
            stopped: Cell::new(false),
            shortcut: RefCell::new(None),
        });
        let (acquired, lost) = (Rc::downgrade(&module), Rc::downgrade(&module));
        let owner = gio::bus_own_name(
            gio::BusType::Session,
            SERVICE,
            gio::BusNameOwnerFlags::DO_NOT_QUEUE,
            |_connection, _name| {},
            move |_connection, _name| {
                if let Some(m) = acquired.upgrade() {
                    m.run();
                }
            },
            move |_connection, name| {
                let Some(m) = lost.upgrade() else { return };
                let was_running = m.running.borrow().is_some();
                m.teardown();
                if was_running {
                    eprintln!("normandy-launcher: lost the name {name}; the launcher stopped");
                } else if !m.stopped.get() {
                    eprintln!("normandy-launcher: {name} is taken, another copy runs the launcher; staying off");
                    if let Some(f) = m.on_refused.borrow().as_ref() {
                        f();
                    }
                }
            },
        );
        *module.owner.borrow_mut() = Some(owner);
        module
    }

    /// What to do if another copy already runs the launcher (the program quits).
    pub fn on_refused(&self, f: impl Fn() + 'static) {
        *self.on_refused.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    /// Removes the window and gives the name back.
    pub fn stop(&self) {
        self.stopped.set(true);
        unload_panels_script();
        self.teardown();
        if let Some(owner) = self.owner.borrow_mut().take() {
            gio::bus_unown_name(owner);
        }
    }

    /// Shows the launcher, the scroll unfolding (nothing if it is shown; while it rolls up it opens again).
    pub fn show(&self) {
        self.show_from(None);
    }

    /// Shows the launcher on the output called `output` (None: the compositor's choice).
    fn show_from(&self, output: Option<&str>) {
        let Some(r) = self.running.borrow().clone() else { return };
        match r.anim.get().phase() {
            anim::Phase::Hidden => r.show(output, false, ""),
            anim::Phase::Closing => r.reopen(false),
            anim::Phase::Opening | anim::Phase::Open => {}
        }
    }

    /// Shows the files-only pop-up on `output` (None: the compositor chooses, as for `Show` / `ShowFrom` with an empty
    /// output); when the normal launcher is shown it switches to the files-only mode instead. `activation_token` is
    /// accepted for callers that have one and ignored (see `CONTROL_XML`: `ShowFrom` never passes a token either).
    fn show_file_search(&self, output: Option<&str>, activation_token: &str) {
        let _ = activation_token;
        let Some(r) = self.running.borrow().clone() else { return };
        match r.anim.get().phase() {
            anim::Phase::Hidden => r.show(output, true, activation_token),
            anim::Phase::Closing => r.reopen(true),
            anim::Phase::Opening | anim::Phase::Open => {
                if !r.state.borrow().ui.files_only {
                    r.switch_to_files();
                }
            }
        }
    }

    /// `ShowFileSearch` if the files-only pop-up is hidden (or folding away); shown in it: it hides; shown in the normal
    /// launcher: it switches to the files-only pop-up.
    fn toggle_file_search(&self, output: Option<&str>, activation_token: &str) {
        let Some(r) = self.running.borrow().clone() else { return };
        match r.anim.get().phase() {
            anim::Phase::Hidden | anim::Phase::Closing => self.show_file_search(output, activation_token),
            anim::Phase::Opening | anim::Phase::Open => {
                if r.state.borrow().ui.files_only {
                    r.hide("toggle file search");
                } else {
                    r.switch_to_files();
                }
            }
        }
    }

    /// KWin's script reports the panels (`SetPanels`): they are kept, and the input region follows them at once.
    fn set_panels(&self, payload: &str) {
        let panels = parse_panels(payload);
        eprintln!("normandy-launcher: panels: {}", if panels.is_empty() { "none".to_string() } else { panels.iter().map(|p| format!("{} {},{} {}x{}", p.output, p.x, p.y, p.w, p.h)).collect::<Vec<_>>().join("; ") });
        PANELS.with(|p| *p.borrow_mut() = panels);
        if let Some(r) = self.running.borrow().as_ref() {
            r.update_input_region();
        }
    }

    /// normandy-panel reports its own panels (`SetOwnPanels`, same records): only that list is replaced, and the input region
    /// follows at once.
    fn set_own_panels(&self, payload: &str) {
        let panels = parse_panels(payload);
        eprintln!("normandy-launcher: own panels: {}", if panels.is_empty() { "none".to_string() } else { panels.iter().map(|p| format!("{} {},{} {}x{}", p.output, p.x, p.y, p.w, p.h)).collect::<Vec<_>>().join("; ") });
        OWN_PANELS.with(|p| *p.borrow_mut() = panels);
        if let Some(r) = self.running.borrow().as_ref() {
            r.update_input_region();
        }
    }

    /// Another window appeared or took over (KWin's script, `Dismiss`): the launcher hides, if it is shown (not folding) and
    /// has been for `DISMISS_GRACE`.
    fn dismiss(&self, why: &str, popup: bool) {
        let Some(r) = self.running.borrow().clone() else { return };
        if !r.interactive() {
            return;
        }
        if !dismiss_allowed(r.shown_at.get().map(|t| t.elapsed())) {
            eprintln!("normandy-launcher: dismiss ({why}) ignored, just shown");
            return;
        }
        // No delay of its own for the panels: the `.Open` name goes with the hide, so Plasma's own rules (the pointer over
        // the panel, a menu open on it, focus) decide when a panel hides, as when a task is clicked without the launcher
        // (owner, 2026-11-29: a fixed hold made the panel hide later than that).
        if popup {
            // A panel's menu is open (owner, 2026-11-29): KWin closes it when the launcher, the active window, is unmapped
            // (a probe: 0.5 ms after), so the launcher is parked instead, until the script reports that the menu closed
            // (`PopupClosed`) or `PARK_LIMIT` passes.
            eprintln!("normandy-launcher: parked ({why})");
            // only flagged here: the normal fold runs first, and `unmap` (the end of the fold) does the shrinking, when the
            // surface is blank. Shrinking at once moved the stale picture of the sheet away in a swipe (owner).
            r.parked.set(true);
            r.update_input_region();
            let park_generation = r.park_gen.get();
            let weak = Rc::downgrade(&r);
            glib::timeout_add_local_once(PARK_LIMIT, move || {
                if let Some(r) = weak.upgrade() {
                    if r.parked.get() && r.park_gen.get() == park_generation {
                        r.release_parked("PARK_LIMIT passed");
                    }
                }
            });
        }
        r.hide(&format!("another window appeared: {why}"));
    }

    /// The panel's menu closed (`PopupClosed`): a parked launcher goes now.
    fn popup_closed(&self) {
        if let Some(r) = self.running.borrow().as_ref() {
            r.release_parked("the panel menu closed");
        }
    }

    /// Hides the launcher: the sheet folds shut, then the window goes (nothing if it is hidden).
    pub fn hide(&self) {
        let Some(r) = self.running.borrow().clone() else { return };
        r.hide("D-Bus Hide");
    }

    /// Exports `io.github.terminus_star.NormandyLauncher.Control` (Toggle / Show / Hide, no arguments) at `CONTROL_PATH` on `connection`
    /// (the application's own session connection, which owns `io.github.terminus_star.NormandyLauncher`): a call reaches the running
    /// window directly, with no process started (the toggle script and anything else can use it).
    pub fn export_control(self: &Rc<Self>, connection: &gio::DBusConnection) {
        // one place for the "(x, y, output)" arguments of ShowFrom / ToggleFrom
        fn from_args(params: &glib::Variant) -> Option<(i32, i32, String)> {
            params.get::<(i32, i32, String)>()
        }
        let registered = gio::DBusNodeInfo::for_xml(CONTROL_XML)
            .ok()
            .and_then(|node| node.lookup_interface(CONTROL_IFACE))
            .ok_or_else(|| "the Control interface XML is invalid".to_string())
            .and_then(|iface| {
                let weak = Rc::downgrade(self);
                connection
                    .register_object(CONTROL_PATH, &iface)
                    .method_call(move |_conn, _sender, _path, _iface, method, params, invocation| {
                        if let Some(m) = weak.upgrade() {
                            match method {
                                "Toggle" => m.toggle(),
                                "Show" => m.show(),
                                "Hide" => m.hide(),
                                "ReloadIcons" => m.reload_icons(),
                                "SetPanels" => {
                                    let (payload,) = params.get::<(String,)>().unwrap_or_default();
                                    m.set_panels(&payload);
                                }
                                "SetOwnPanels" => {
                                    let (payload,) = params.get::<(String,)>().unwrap_or_default();
                                    m.set_own_panels(&payload);
                                }
                                "Dismiss" => {
                                    let (why, popup) = params.get::<(String, bool)>().unwrap_or_default();
                                    m.dismiss(&why, popup);
                                }
                                "PopupClosed" => m.popup_closed(),                                "ShowFrom" => {
                                    m.show_from(output_of(from_args(&params)).as_deref());
                                }
                                "ToggleFrom" => {
                                    m.toggle_from(output_of(from_args(&params)).as_deref());
                                }
                                "ShowFileSearch" => {
                                    let (output, token) = params.get::<(String, String)>().unwrap_or_default();
                                    m.show_file_search(Some(output).filter(|o| !o.is_empty()).as_deref(), &token);
                                }
                                "ToggleFileSearch" => {
                                    let (output, token) = params.get::<(String, String)>().unwrap_or_default();
                                    m.toggle_file_search(Some(output).filter(|o| !o.is_empty()).as_deref(), &token);
                                }
                                // test-only dev aid (see CONTROL_XML): answers with the request id
                                "OpenMenuForFirstPin" => {
                                    invocation.return_value(Some(&(m.open_menu_for_first_pin(),).to_variant()));
                                    return;
                                }
                                _ => {}
                            }
                        }
                        invocation.return_value(None);
                    })
                    .build()
                    .map(|_id| ())
                    .map_err(|e| e.to_string())
            });
        match registered {
            Ok(()) => eprintln!("normandy-launcher: D-Bus control at {CONTROL_PATH} ({CONTROL_IFACE}: Toggle, Show, Hide, ReloadIcons, SetPanels, ToggleFrom, ShowFrom, ShowFileSearch, ToggleFileSearch, test-only OpenMenuForFirstPin)"),
            Err(e) => eprintln!("normandy-launcher: could not export the D-Bus control: {e}"),
        }
        // after the export: the script's first push (SetPanels) goes to a name that is ready for it
        load_panels_script();
    }

    /// Registers the global shortcuts Meta+Space ("Normandy Launcher" > "Toggle the launcher") and Alt+Space ("Toggle
    /// file search") with KDE's kglobalaccel and acts on its `globalShortcutPressed` signal by action name: one D-Bus
    /// signal from key press to this process. Registered again whenever kglobalaccel (re)appears on the bus. Both
    /// shortcuts then show in System Settings > Shortcuts under "Normandy Launcher".
    pub fn register_shortcut(self: &Rc<Self>) {
        let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
        let weak = Rc::downgrade(self);
        let subscription = connection.subscribe_to_signal(
            Some(KGA.0),
            Some("org.kde.kglobalaccel.Component"),
            Some("globalShortcutPressed"),
            Some(SHORTCUT_COMPONENT_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let Some(m) = weak.upgrade() else { return };
                match signal.parameters.child_value(1).str() {
                    Some(SHORTCUT_ACTION) => m.toggle(),
                    // no output (the compositor's screen, as for Meta+Space) and no token (none comes with the signal)
                    Some(SHORTCUT_FILES_ACTION) => m.toggle_file_search(None, ""),
                    _ => {}
                }
            },
        );
        let watcher = gio::bus_watch_name(
            gio::BusType::Session,
            KGA.0,
            gio::BusNameWatcherFlags::AUTO_START,
            |_connection, _name, _owner| register_shortcut_keys(),
            |_connection, _name| {},
        );
        *self.shortcut.borrow_mut() = Some((subscription, Box::new(watcher)));
    }

    /// TEST-ONLY developer aid behind the D-Bus method `OpenMenuForFirstPin`: opens the right-click menu of the first pinned
    /// tile as a click on it would. Does nothing (returns "") while the launcher is hidden or when there is no pin.
    pub fn open_menu_for_first_pin(&self) -> String {
        let Some(r) = self.running.borrow().clone() else { return String::new() };
        if !r.interactive() {
            return String::new();
        }
        let Some(at) = r.target_centre(Target::Pin(0)) else { return String::new() };
        r.open_menu(Target::Pin(0), at).unwrap_or_default()
    }

    /// Reloads the icons now (the D-Bus method `ReloadIcons`; see `Running::reload_icons`).
    pub fn reload_icons(&self) {
        let Some(r) = self.running.borrow().clone() else { return };
        r.reload_icons("D-Bus ReloadIcons");
    }

    /// Shows the launcher if it is hidden, hides it if it is shown (`launcher-toggle`).
    pub fn toggle(&self) {
        self.toggle_from(None);
    }

    /// `toggle` with the output given. Shown (opening or open): the scroll rolls up, from wherever it is. Hidden: it unfolds.
    /// Rolling up: it turns round and opens again from where it is.
    fn toggle_from(&self, output: Option<&str>) {
        let Some(r) = self.running.borrow().clone() else { return };
        match r.anim.get().phase() {
            anim::Phase::Opening | anim::Phase::Open => r.hide("toggle"),
            anim::Phase::Hidden | anim::Phase::Closing => self.show_from(output),
        }
    }

    fn run(&self) {
        if self.running.borrow().is_some() || self.stopped.get() {
            return;
        }
        *self.running.borrow_mut() = Some(build_window(&self.app));
    }

    fn teardown(&self) {
        if let Some(r) = self.running.borrow_mut().take() {
            // PR_SET_PDEATHSIG only fires when the process dies: a module that stops inside a living host stops its
            // Amalgam server itself
            r.ams_stop();
            r.window.destroy();
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The window

fn build_window(app: &Application) -> Rc<Running> {
    let settings = kde_settings::load();
    let conf = load_conf();
    let ui_scale = scale_from_conf(&conf);
    // stored at scale 1: the sheet keeps its resized shape at any `scale`
    let width = width_from_conf(&conf).map(|w| w * ui_scale);
    let height = height_from_conf(&conf).map(|h| h * ui_scale);
    let backdrop = view::backdrop_from_conf(&conf);
    // A click outside the sheet closes the launcher with either backdrop (owner, 2026-11-29): the surface takes input
    // everywhere, so the click is the launcher's and does not reach the window behind. (It used to pass through, closing
    // the launcher only by the focus moving; that hide is gone, see `keyboard_mode`.)
    let backdrop_closes = true;
    // The surface always fills the output (see `Running::full_screen`).
    let full_screen = true;
    let blur_on = view::blur_from_conf(&conf);
    // Full-screen: the output is only known once the compositor has sized the window (`Running::surface_changed`).
    let power = view::power_from_conf(&conf);
    let sizes = view::sizes_from_conf(&conf);
    eprintln!("normandy-launcher: icon sizes pins {} apps {} files {} (launcher.conf `size_pins|size_apps|size_files = 0..8` with `size_scale = 9`, 3 = default)", sizes.pins, sizes.apps, sizes.files);
    let geo = geo_for(&settings, ui_scale, width, height, None, power, sizes);
    let window = ApplicationWindow::builder().application(app).title("Normandy Launcher").decorated(false).resizable(false).build();
    window.add_css_class("normandy");
    window.init_layer_shell();
    window.set_namespace(Some("normandy-launcher"));
    window.set_layer(Layer::Overlay);
    // All four edges anchored: the compositor sizes the surface to the output (the sheet is centred in it, and can be
    // resized in every direction); -1 = also over the panels (it ignores other surfaces' exclusive zones). No explicit
    // monitor until a ShowFrom names one: the compositor chooses the output.
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
    window.set_exclusive_zone(-1);
    // A non-resizable window is pinned to its own size request (GTK's 200 x 200 default for an empty area), which
    // gtk4-layer-shell then asks the compositor for instead of 0 = "stretch to the output".
    window.set_resizable(true);
    // Hidden at first: no keyboard until `show` takes it (on demand while shown, see `keyboard_mode`).
    window.set_keyboard_mode(keyboard_mode(false));

    let sheet_area = SheetArea::new();
    let area: DrawingArea = sheet_area.clone().upcast();
    area.add_css_class("normandy-area");
    let mut ui = view::Ui::new();
    ui.geo = geo;
    // Read once here; a show draws it at once and re-reads it after its first frame (`Running::refresh_data`).
    ui.data = Data::load();
    ui.backing = view::backing_from_conf(&conf);
    ui.backdrop = backdrop;
    // file search: Amalgam's socket; KRunner's runners only as a fallback (launcher.conf `krunner = off | fallback`)
    let krunner = view::krunner_from_conf(&conf);
    ui.ams_mode = view::ams_mode_from_conf(&conf);
    ui.krunner_fallback = krunner == search::KrunnerUse::Fallback;
    // Search: apps only unless the query starts with the files prefix (launcher.conf `search_files`, `files_prefix`)
    let (file_search, invalid) = view::file_search_from_conf(&conf);
    for key in invalid {
        eprintln!("normandy-launcher: launcher.conf `{key}` has no valid value; using the default");
    }
    ui.file_search = file_search;
    ui.files_from = view::filesearch_from_conf(&conf);
    // each tab's order (the bar's emblems change it)
    ui.sorts = sort::sorts_from_conf(&conf);
    ui.refresh_order();
    eprintln!(
        "normandy-launcher: sort results {:?}, apps {:?}, files {:?} (launcher.conf `sort_results|sort_apps|sort_files`, `sort_desc_*`)",
        ui.sorts.results, ui.sorts.apps, ui.sorts.files
    );
    eprintln!("normandy-launcher: amalgam_mode = {}, krunner = {krunner:?} (launcher.conf `amalgam_mode = exact|fuzzy|both`, `krunner = off|fallback`)", ui.ams_mode.as_str());
    eprintln!(
        "normandy-launcher: search_files = {}, files_prefix = {:?} (launcher.conf `search_files = prompt|always`, `files_prefix = <text>`)",
        ui.file_search.when.as_str(),
        ui.file_search.prefix
    );
    eprintln!(
        "normandy-launcher: filesearch_from = {} (launcher.conf `filesearch_from = top|bottom`)",
        ui.files_from.as_str()
    );
    eprintln!("normandy-launcher: launcher.conf scale = {ui_scale}; UI scale {:.3} (font {:.2} px, small {:.2} px)", geo.s, geo.m.font_px, geo.m.small_px);
    eprintln!("normandy-launcher: power = {power:?} (launcher.conf `power = wheel|rows|both`)");
    eprintln!(
        "normandy-launcher: backing = {:?}, backdrop = {:?}, width = {}, height = {} (config: {})",
        ui.backing,
        ui.backdrop,
        geo.sheet_w,
        geo.sheet_h,
        config_path().display()
    );
    let state = Rc::new(RefCell::new(State {
        ui,
        icons: normandy_common::icons::shared(&settings.icon_theme),
        font: settings.font_family.clone(),
        settings,
        pointer: (-1.0, -1.0),
        width,
        height,
        ui_scale,
        drag: None,
        grip: Grip::default(),
        output: None,
        backdrop_press: false,
        scroll_anim: None,
        scroll_ticking: false,
        touch_drag: None,
        power,
        wheel_press: None,
        sizes,
        spins: [anim::Spin::Rest; 2],
        spin_ticking: false,
        pin_drag: None,
        pin_slides: Vec::new(),
        pin_tiles: Vec::new(),
        drag_ticking: false,
    }));
    let mut anim_at_start = anim::Anim::new();
    anim_at_start.set_factor(state.borrow().settings.animation_factor);
    let anim_state = Rc::new(Cell::new(anim_at_start));
    let mut fold_at_start = anim::Anim::new();
    fold_at_start.set_factor(state.borrow().settings.animation_factor);
    let fold_state = Rc::new(Cell::new(fold_at_start));
    let stats = Rc::new(Cell::new(anim::Stats::default()));
    {
        let (state, anim_state, fold_state, stats) = (Rc::clone(&state), Rc::clone(&anim_state), Rc::clone(&fold_state), Rc::clone(&stats));
        area.set_draw_func(move |area, cr, w, h| {
            let started = std::time::Instant::now();
            // The widget's scale, not cairo's: GTK records this drawing on a scale-1 surface and replays it at the
            // output's scale, so the icons must be cut at full resolution (see `blit` in view.rs).
            let scale = area.scale_factor().max(1) as f64;
            let st = state.borrow();
            let layout = st.ui.layout();
            let a = anim_state.get();
            let f = fold_state.get();
            let unfold = if st.ui.files_only { anim::ease_out(f.progress()) } else { a.unfold() };
            if a.moving() || f.moving() || (st.ui.files_only && unfold < 1.0) {
                // The scroll is unfolding or rolling up (or the files-only pop-up is folding): its slices from one
                // cairo drawing of the sheet. (the cairo path: the first frame, and whenever the texture is missing)
                let surface = (w as f64, h as f64);
                let frame = animated_frame(&a, &st.ui, surface, scale, unfold);
                view::render_scroll(cr, &st.ui, &layout, &st.icons, &st.font, scale, surface, &frame);
                let mut s = stats.get();
                s.add(started.elapsed().as_secs_f64() * 1000.0);
                stats.set(s);
            } else {
                view::render_in_surface(cr, &st.ui, &layout, &st.icons, &st.font, scale, w as f64, h as f64);
            }
        });
    }
    window.set_child(Some(&area));
    window.connect_map(|_| mark("window mapped"));

    let running = Rc::new(Running {
        window: window.clone(),
        area: area.clone(),
        sheet_area,
        state: Rc::clone(&state),
        full_screen,
        backdrop_closes,
        anim: anim_state,
        fold: fold_state,
        stats,
        tick_id: RefCell::new(None),
        me: RefCell::new(Weak::new()),
        pinned_output: RefCell::new(None),
        blur: RefCell::new(None),
        blur_unavailable: Cell::new(false),
        blur_on,
        show_gen: Cell::new(0),
        monitors: RefCell::new(Vec::new()),
        shown_at: Cell::new(None),
        runners: RefCell::new(if krunner == search::KrunnerUse::Fallback { search::discover_runners() } else { Vec::new() }),
        krunner,
        ams_life: RefCell::new(search::ServerLife::default()),
        ams_child: RefCell::new(None),
        ams_socket: RefCell::new(search::default_socket_path()),
        ams_parked: Cell::new(None),
        ams_retried: Cell::new(None),
        apps_source: Cell::new(None),
        apps_unknown: RefCell::new(std::collections::HashSet::new()),
        apps_counts: Cell::new(None),
        search_timer: RefCell::new(None),
        search_cancel: RefCell::new(None),
        blink: RefCell::new(None),
        open_name: RefCell::new(None),
        park_gen: Cell::new(0),
        parked: Cell::new(false),
        app_monitors: RefCell::new(Vec::new()),
        icon_signal: RefCell::new(None),
        reload_gate: Coalesce::default(),
        idle: view::idle_from_conf(&conf),
        warm: RefCell::new(None),
        unfold_logged: Cell::new(false),
        menu: MenuState::default(),
        sort_request: RefCell::new(None),
    });
    *running.me.borrow_mut() = Rc::downgrade(&running);
    // The right-click menu: listens to the service once; its context is read as soon as the loop is idle.
    running.subscribe_menu();
    {
        let weak = Rc::downgrade(&running);
        glib::idle_add_local_once(move || {
            if let Some(r) = weak.upgrade() {
                if r.menu.ctx.borrow().is_none() {
                    *r.menu.ctx.borrow_mut() = Some(menu::Ctx::probe());
                }
            }
        });
    }
    {
        let names: Vec<String> = running.runners.borrow().iter().map(|r| r.id.clone()).collect();
        match krunner {
            search::KrunnerUse::Fallback => eprintln!("normandy-launcher: KRunner fallback runners (asked only without Amalgam's socket): {}", names.join(", ")),
            search::KrunnerUse::Off => eprintln!("normandy-launcher: KRunner runners: off (none is asked)"),
        }
    }
    // where Amalgam's socket is: `ams paths`, once, as soon as the loop is idle (the default path until it answers)
    {
        let weak = Rc::downgrade(&running);
        glib::idle_add_local_once(move || {
            if let Some(r) = weak.upgrade() {
                resolve_ams_socket(&r);
            }
        });
    }
    eprintln!("normandy-launcher: idle = {:?} (launcher.conf `idle = resident|trim`)", running.idle);
    // New or removed applications: the app lists are read again (not the icons: a full icon reload each time is
    // expensive; a new icon theme or icon file comes with KIconLoader's iconChanged, or `ReloadIcons`). KF6 sends no
    // D-Bus signal when KSycoca is rebuilt (checked live, see `subscribe_icon_changes`), so file monitors on the
    // applications/ folders stand in for it (`app_watch_paths`: not GIO's AppInfoMonitor, which fires on any write in
    // ~/.config). Soon, once: installs fire several events in a row (`request_reload`).
    running.watch_applications();
    // Icons update like Kickoff's: KIconLoader announces a theme / icon change on the session bus.
    running.subscribe_icon_changes();
    // A font change in System Settings (kdeglobals / kcmfonts) re-lays the launcher out at once. Weak: the monitors live in
    // `Running`, so a strong reference in their callback would keep it alive forever.
    {
        let weak = Rc::downgrade(&running);
        *running.monitors.borrow_mut() = kde_settings::watch(move || {
            if let Some(r) = weak.upgrade() {
                r.apply_settings(kde_settings::load());
            }
        });
    }
    // What the window really got (a resize changes the content size; the compositor sizes the surface from it). The
    // reaction is deferred: it re-lays the window out, which must not happen inside the allocation. Weak, like the monitors.
    {
        let weak = Rc::downgrade(&running);
        area.connect_resize(move |_, w, h| {
            eprintln!("normandy-launcher: allocation {w} x {h}");
            if let Some(r) = weak.upgrade() {
                glib::idle_add_local_once(move || r.surface_changed(w, h));
            }
        });
    }
    // The first frame the window's clock paints after a show request (the latency log), then the data is read again.
    {
        let weak = Rc::downgrade(&running);
        area.connect_realize(move |area| {
            let Some(clock) = area.frame_clock() else { return };
            let weak = weak.clone();
            clock.connect_after_paint(move |_| {
                if mark_first_frame() {
                    if let Some(r) = weak.upgrade() {
                        glib::idle_add_local_once(move || {
                            // first the cached sheet the opening slices (the next frames need it), then the data
                            if r.anim.get().moving() {
                                r.ensure_texture();
                            }
                            r.refresh_data();
                        });
                    }
                }
            });
        });
    }
    // Made once, now: the window is realized (not mapped), the blur surface exists (not mapped), and one drawing of each mode
    // has filled the icon and font caches, so a show only maps.
    WidgetExt::realize(&window);
    if blur_on && (backdrop == view::Backdrop::GameOver || running.state.borrow().ui.backing == Backing::Blur) {
        running.ensure_blur();
    }
    prewarm(&running);
    connect_pointer(&running);
    connect_resize_drag(&running);
    connect_keys(&running);
    // No hide when the focus or the pointer leaves (owner, 2026-11-29): the launcher closes only by Enter / a launch, Meta
    // again, Esc or its buttons. (It used to close when another window took the focus, like Kickoff's popup.)
    // Alt+F4 and the like hide the launcher instead of destroying it.
    {
        let running = Rc::clone(&running);
        window.connect_close_request(move |_| {
            if !running.menu_open() {
                running.hide("close-request");
            }
            glib::Propagation::Stop
        });
    }
    running
}

/// Draws every mode once on an off-screen surface, so the icon pixbufs (pins, the first screen of apps and files), the font
/// choice and the glyph caches are ready before the first show.
fn prewarm(r: &Rc<Running>) {
    let scale = gdk::Display::default()
        .map(|d| {
            let monitors = d.monitors();
            (0..monitors.n_items()).filter_map(|i| monitors.item(i).and_then(|m| m.downcast::<gdk::Monitor>().ok())).map(|m| m.scale_factor()).max().unwrap_or(1)
        })
        .unwrap_or(1)
        .max(1) as f64;
    let mut st = r.state.borrow_mut();
    let (w, h) = (st.ui.geo.sheet_w, st.ui.geo.sheet_h);
    let Ok(surface) = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, (w as f64 * scale).ceil() as i32, (h as f64 * scale).ceil() as i32) else { return };
    surface.set_device_scale(scale, scale);
    let Ok(cr) = gtk::cairo::Context::new(&surface) else { return };
    let before = st.ui.mode;
    for mode in Mode::ALL {
        st.ui.mode = mode;
        let layout = st.ui.layout();
        view::render(&cr, &st.ui, &layout, &st.icons, &st.font, scale);
    }
    st.ui.mode = before;
}

fn connect_pointer(r: &Rc<Running>) {
    let motion = gtk::EventControllerMotion::new();
    {
        let r = Rc::clone(r);
        motion.connect_motion(move |c, x, y| {
            let (changed, grip_changed, grip) = {
                let mut st = r.state.borrow_mut();
                // the surface point -> the sheet's coordinates (the sheet is centred in a full-screen surface)
                let (x, y) = r.sheet_point(&st, x, y);
                st.pointer = (x, y);
                let layout = st.ui.layout();
                // the power wheel opens under the pointer and follows it (not under a finger: a tap opens it, see the
                // click gesture, so the same tap cannot also choose); over the wheel nothing else is hovered. Only on the
                // sheet at rest: while it unfolds the wheel is not where it is drawn, and a changing wheel would make the
                // animation redraw its cached sheet (`Ui::stamp`) at every motion
                let mut wheel_changed = false;
                let open = r.anim.get().phase() == anim::Phase::Open;
                if let (Some(place), false, true) = (layout.wheel, from_touch(c.current_event_device()), open) {
                    wheel_changed = st.ui.wheel.follow(&place, x, y);
                }
                let on_wheel = layout.wheel.is_some_and(|p| wheel::pick(&p, st.ui.wheel.level, x, y) != wheel::Pick::Outside);
                let hit = if on_wheel { None } else { layout.hit(x, y) };
                let changed = st.ui.hover != hit || wheel_changed;
                st.ui.hover = hit;
                // during a drag the arrows stay, wherever the pointer is
                let grip = st.drag.map_or_else(|| layout.resize_grip(x, y), |d| d.grip);
                let grip_changed = st.grip != grip;
                st.grip = grip;
                (changed, grip_changed, grip)
            };
            if grip_changed {
                r.area.set_cursor_from_name(grip.cursor());
            }
            if changed {
                r.area.queue_draw();
            }
        });
    }
    {
        let r = Rc::clone(r);
        motion.connect_leave(move |c| {
            {
                let mut st = r.state.borrow_mut();
                st.pointer = (-1.0, -1.0);
                st.ui.hover = None;
                // the pointer left the window: the wheel returns to rest (a finger lifting is not a leave)
                if !from_touch(c.current_event_device()) {
                    st.ui.wheel = wheel::State::default();
                }
            }
            r.area.queue_draw();
        });
    }
    r.area.add_controller(motion);

    let click = gtk::GestureClick::new();
    click.set_button(1);
    {
        let r = Rc::clone(r);
        click.connect_pressed(move |g, _n, x, y| {
            // the sheet is unfolding or folding: what is under the pointer is not where the art is drawn yet
            if r.anim.get().phase() != anim::Phase::Open {
                return;
            }
            let mut st = r.state.borrow_mut();
            let (x, y) = r.sheet_point(&st, x, y);
            let layout = st.ui.layout();
            // on the power wheel: remember its level and slot (the release decides)
            let level = st.ui.wheel.level;
            st.wheel_press = layout.wheel.and_then(|p| match wheel::pick(&p, level, x, y) {
                wheel::Pick::Outside => None,
                wheel::Pick::Rest => Some((level, None)),
                wheel::Pick::Open { slot, .. } => Some((level, slot)),
            });
            st.ui.pressed = if st.wheel_press.is_some() { None } else { layout.hit(x, y) };
            // a finger cannot "leave" the wheel: a tap anywhere else returns it to rest
            if st.wheel_press.is_none() && from_touch(g.current_event_device()) {
                st.ui.wheel = wheel::State::default();
            }
            // only the full-screen backdrop closes on a click; a press on a resize grip counts as art (`view::on_art`)
            st.backdrop_press = r.backdrop_closes && !view::on_art(&layout, x, y);
            // a press on the plate's text: the field takes the keys, the cursor goes where the press is
            let placed = match (st.wheel_press.is_none() && st.ui.pressed.is_none(), r.menu_open()) {
                (true, false) => view::field_byte_at(&st.ui, &st.font, x, y),
                _ => None,
            };
            if let Some(byte) = placed {
                st.ui.search.place_cursor(byte);
            }
            drop(st);
            r.area.queue_draw();
            if placed.is_some() {
                r.restart_blink();
            }
        });
    }
    {
        let r = Rc::clone(r);
        click.connect_released(move |g, n, x, y| {
            eprintln!("normandy-launcher: left button released at ({x:.0}, {y:.0}), phase {:?}", r.anim.get().phase());
            if r.anim.get().moving() {
                // a press that began before the fold started (or during it) does nothing
                let mut st = r.state.borrow_mut();
                st.ui.pressed = None;
                st.backdrop_press = false;
                st.wheel_press = None;
                return;
            }
            let touch = from_touch(g.current_event_device());
            let (hit, was_pressed, close, wheel_release) = {
                let mut st = r.state.borrow_mut();
                let (x, y) = r.sheet_point(&st, x, y);
                let layout = st.ui.layout();
                let hit = layout.hit(x, y);
                // a click on the backdrop counts only if it ends on the backdrop too
                let close = std::mem::take(&mut st.backdrop_press) && !view::on_art(&layout, x, y);
                // the power wheel: the press's level and slot, and what is under the release now
                let level = st.ui.wheel.level;
                let wheel_release = st.wheel_press.take().zip(layout.wheel).map(|(press, p)| (press, level, wheel::pick(&p, level, x, y), (x, y)));
                (hit, st.ui.pressed.take(), close, wheel_release)
            };
            r.area.queue_draw();
            // a menu is open: its surface owns the pointer; nothing here hides the launcher or launches anything meanwhile
            if r.menu_open() {
                return;
            }
            if close {
                r.hide("click released on the backdrop");
                return;
            }
            if let Some(((press_level, press_slot), level, pick, (x, y))) = wheel_release {
                match pick {
                    // a finger on the closed wheel opens KDE's touch-friendly logout screen instead (what Ctrl+Alt+Del
                    // shows: every session / power choice as big buttons; owner, 2026-11-21); the small dialogue wheel
                    // stays the mouse's
                    wheel::Pick::Rest if press_level == wheel::Level::Rest && touch => {
                        r.hide("touch on power and session");
                        show_logout_screen();
                    }
                    // a click on the closed wheel opens it (the pointer also opens it by hovering)
                    wheel::Pick::Rest if press_level == wheel::Level::Rest => {
                        let mut st = r.state.borrow_mut();
                        st.ui.wheel.go(wheel::Level::Top);
                        if let Some(p) = st.ui.layout().wheel {
                            st.ui.wheel.follow(&p, x, y);
                        }
                    }
                    // a click counts only if it ends on the slot it started on, at the same level, and only a single
                    // click: the second click of a double-click on "Power" would otherwise land on Hibernate (the same
                    // slot one level down) and act at once
                    wheel::Pick::Open { slot: Some(s), .. } if n == 1 && press_level == level && press_slot == Some(s) => choose_on_wheel(&r, s, !touch),
                    _ => {}
                }
                return;
            }
            // a click counts only if it ends on the thing it started on
            if let (Some(hit), Some(pressed)) = (hit, was_pressed) {
                if hit == pressed {
                    activate(&r, hit);
                }
            }
        });
    }
    r.area.add_controller(click);

    // Right button, on RELEASE: the menu of what is under the pointer, at the pointer. Not on press (as Kickoff does inside
    // plasmashell): the menu is another program's popup, and KWin refuses its popup grab while the button is still held on
    // OUR surface (the pointer's implicit grab), so a menu opened on press was shown and dismissed within ~2 ms (owner,
    // 2026-11-21: "nothing happened on right click"; normandy-menu logged "hidden by user/compositor").
    let context_click = gtk::GestureClick::new();
    context_click.set_button(3);
    {
        let r = Rc::clone(r);
        context_click.connect_pressed(move |_g, _n, x, y| {
            eprintln!("normandy-launcher: right button pressed at ({x:.0}, {y:.0}), phase {:?}", r.anim.get().phase());
        });
    }
    {
        let r = Rc::clone(r);
        context_click.connect_released(move |_g, _n, x, y| {
            // Diagnostics (owner, 2026-11-29: the first right click on a panel did nothing): every button event this window
            // gets is logged, so a click that never shows here went to another surface.
            eprintln!("normandy-launcher: right button released at ({x:.0}, {y:.0}), phase {:?}", r.anim.get().phase());
            if r.anim.get().phase() == anim::Phase::Open {
                // outside the sheet it closes the launcher, as the left button does (owner, 2026-11-29)
                let outside = {
                    let st = r.state.borrow();
                    let (sx, sy) = r.sheet_point(&st, x, y);
                    !view::on_art(&st.ui.layout(), sx, sy)
                };
                if r.backdrop_closes && outside && !r.menu_open() {
                    r.hide("right click released on the backdrop");
                    return;
                }
                r.open_menu_at(x, y);
            }
        });
    }
    r.area.add_controller(context_click);

    // Touch: a long press does the same, the menu opening when the finger LIFTS (same reason as the right button: no popup
    // grab while our surface still holds the touch). Touch only (a held mouse button is a drag). The sequence is claimed at
    // the long press, so the button-1 click gesture that saw the same finger go down is cancelled and launches nothing.
    let long_press = gtk::GestureLongPress::new();
    long_press.set_touch_only(true);
    let pending_touch_menu: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));
    {
        let (r, pending) = (Rc::clone(r), Rc::clone(&pending_touch_menu));
        long_press.connect_pressed(move |g, x, y| {
            if r.anim.get().phase() == anim::Phase::Open {
                pending.set(Some((x, y)));
                g.set_state(gtk::EventSequenceState::Claimed);
                {
                    let mut st = r.state.borrow_mut();
                    st.ui.pressed = None;
                    st.backdrop_press = false;
                    // a finger held on a pin may now drag it (`PinDrag`)
                    if let Some(d) = st.pin_drag.as_mut() {
                        d.long_pressed = true;
                    }
                }
                r.area.queue_draw();
            }
        });
    }
    {
        let (r, pending) = (Rc::clone(r), Rc::clone(&pending_touch_menu));
        long_press.connect_end(move |_g, _sequence| {
            // the long press also ends when the held finger starts to move: on a pin that may be a drag, so the menu
            // waits for the finger to lift (the pin drag's end opens it, unless it became a drag)
            {
                let mut st = r.state.borrow_mut();
                if let Some(d) = st.pin_drag.as_mut().filter(|d| d.long_pressed) {
                    d.menu_on_lift = !d.active && pending.get().is_some();
                    return;
                }
            }
            if let Some((x, y)) = pending.take() {
                if r.anim.get().phase() == anim::Phase::Open {
                    r.open_menu_at(x, y);
                }
            }
        });
    }

    // Reordering the pins: a press on a pin that moves `anim::PIN_DRAG_THRESHOLD` drags it (the mouse; a finger after a
    // long press, `PinDrag`). Grouped with the long press, so the long press claiming the touch does not cancel this
    // drag (grouped gestures share the sequence's state); claiming it here cancels the click, so the drop launches nothing.
    let pin_drag = gtk::GestureDrag::new();
    pin_drag.set_button(1);
    {
        let r = Rc::clone(r);
        pin_drag.connect_drag_begin(move |g, x, y| {
            if r.anim.get().phase() != anim::Phase::Open || r.menu_open() {
                return;
            }
            let touch = from_touch(g.current_event_device());
            let mut st = r.state.borrow_mut();
            let (sx, sy) = r.sheet_point(&st, x, y);
            let resting_pins = st.ui.mode == Mode::Search && !st.ui.results_active() && !st.ui.wheel.is_open();
            st.pin_drag = match st.ui.layout().hit(sx, sy) {
                Some(Target::Pin(i)) if resting_pins => Some(PinDrag::new(i, (sx, sy), touch)),
                _ => None,
            };
        });
    }
    {
        let (r, pending) = (Rc::clone(r), Rc::clone(&pending_touch_menu));
        pin_drag.connect_drag_update(move |g, dx, dy| {
            let Some((x0, y0)) = g.start_point() else { return };
            let step = {
                let mut st = r.state.borrow_mut();
                let p = r.sheet_point(&st, x0 + dx, y0 + dy);
                let Some(d) = st.pin_drag.as_mut() else { return };
                d.moved(p)
            };
            match step {
                DragStep::Nothing => {}
                DragStep::Start => {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    pending.set(None); // a long press that became a drag opens no menu
                    r.start_pin_drag();
                }
                // the tick follows the pointer (`drag_tick`)
                DragStep::Move => {}
            }
        });
    }
    {
        let (r, pending) = (Rc::clone(r), Rc::clone(&pending_touch_menu));
        pin_drag.connect_drag_end(move |_g, _dx, _dy| {
            if r.end_pin_drag(true) == PinRelease::Menu {
                if let Some((x, y)) = pending.take() {
                    if r.anim.get().phase() == anim::Phase::Open {
                        r.open_menu_at(x, y);
                    }
                }
            }
        });
    }
    {
        let r = Rc::clone(r);
        // another gesture took the press (a finger scrolling the list): no drag, nothing saved
        pin_drag.connect_cancel(move |_g, _sequence| {
            r.end_pin_drag(false);
        });
    }
    r.area.add_controller(long_press.clone());
    r.area.add_controller(pin_drag.clone());
    // (both must be on the widget before they can be grouped)
    long_press.group_with(&pin_drag);

    // KINETIC: GTK reports a touchpad swipe's release speed (`decelerate`), from which the list coasts like Kirigami's.
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::KINETIC);
    {
        let r = Rc::clone(r);
        // Like Kickoff (Kirigami's WheelHandler): a wheel notch scrolls 20 px per KDE "wheel scroll line" (60 px by
        // default) and the list glides there (OutCubic, `anim::wheel_scroll_ms`); a notch during a glide adds to where it is
        // heading, so fast wheeling never loses a notch. A touchpad (GTK's Surface unit: a stream of small pixel deltas)
        // moves the list directly with the fingers, with no per-event glide (owner, 2026-11-21: per-event glides made a
        // continuous swipe feel like notches), then coasts on release (`connect_decelerate` below).
        scroll.connect_scroll(move |c, _dx, dy| {
            let mut st = r.state.borrow_mut();
            let layout = st.ui.layout();
            let Some(view) = layout.view else { return glib::Propagation::Proceed };
            let (px, py) = st.pointer;
            // In Search only the pinned tiles scroll, so the wheel counts only over them.
            if st.ui.mode == Mode::Search && !view.contains(px, py) {
                return glib::Propagation::Proceed;
            }
            let slot = layout::scroll_slot(st.ui.mode);
            let device_scale = r.area.scale_factor() as f64;
            if c.unit() == gdk::ScrollUnit::Surface {
                // touchpad: follow the fingers at Kickoff's speed (`anim::touchpad_change`: 6 x the pixels by default; a
                // running glide or coast stops), positions on device pixels
                st.scroll_anim = None;
                let change = anim::touchpad_change(dy, anim::wheel_step(st.settings.wheel_scroll_lines));
                st.ui.scroll[slot] = ((layout.scroll + change).clamp(0.0, layout.max_scroll) * device_scale).round() / device_scale;
                st.ui.hover = st.ui.layout().hit(px, py);
                drop(st);
                r.area.queue_draw();
                return glib::Propagation::Stop;
            }
            let step = anim::wheel_step(st.settings.wheel_scroll_lines);
            let change = dy * step;
            let heading = st.scroll_anim.filter(|a| a.slot == slot && !a.inertia).map_or(layout.scroll, |a| a.to);
            // Kirigami rounds the position to device pixels
            let to = ((heading + change).clamp(0.0, layout.max_scroll) * device_scale).round() / device_scale;
            let refresh_hz = r
                .window
                .surface()
                .and_then(|s| gdk::Display::default()?.monitor_at_surface(&s))
                .map_or(60.0, |m| m.refresh_rate() as f64 / 1000.0);
            let factor = if st.settings.smooth_scroll { st.settings.animation_factor } else { 0.0 };
            let duration_ms = anim::wheel_scroll_ms((to - layout.scroll).abs(), step, factor, refresh_hz, device_scale);
            if duration_ms <= 0.0 {
                st.scroll_anim = None;
                st.ui.scroll[slot] = to;
            } else {
                st.scroll_anim = Some(ScrollAnim { slot, from: layout.scroll, to, duration_ms, start_us: None, last: layout.scroll, inertia: false });
                drop(st);
                r.ensure_scroll_tick();
                st = r.state.borrow_mut();
            }
            // what is under the pointer changed with the scrolling
            st.ui.hover = st.ui.layout().hit(px, py);
            drop(st);
            r.area.queue_draw();
            glib::Propagation::Stop
        });
    }
    {
        let r = Rc::clone(r);
        // the end of a touchpad swipe: coast on like Kirigami's inertia (none with animations off)
        scroll.connect_decelerate(move |c, _vx, vy| {
            if c.unit() != gdk::ScrollUnit::Surface {
                return;
            }
            let mut st = r.state.borrow_mut();
            if st.settings.animation_factor <= 0.0 {
                return;
            }
            let layout = st.ui.layout();
            if layout.view.is_none() {
                return;
            }
            let slot = layout::scroll_slot(st.ui.mode);
            if let Some((to, duration_ms)) = anim::inertia_to(layout.scroll, layout.max_scroll, vy) {
                st.scroll_anim = Some(ScrollAnim { slot, from: layout.scroll, to, duration_ms, start_us: None, last: layout.scroll, inertia: true });
                drop(st);
                r.ensure_scroll_tick();
            }
        });
    }
    r.area.add_controller(scroll);

    // Touchscreen: a finger dragged on a list scrolls it by exactly the distance the finger moved (logical px), like a
    // Flickable in Kickoff, once it has moved `anim::TOUCH_DRAG_THRESHOLD` (so a tap still launches and a long press still
    // opens the menu: the drag claims the touch only from there); released moving, it flicks on (`anim::flick_to`).
    let touch_drag = gtk::GestureDrag::new();
    touch_drag.set_touch_only(true);
    {
        let r = Rc::clone(r);
        touch_drag.connect_drag_begin(move |_g, x, y| {
            let mut st = r.state.borrow_mut();
            let (sx, sy) = r.sheet_point(&st, x, y);
            let layout = st.ui.layout();
            let over_list = layout.view.is_some_and(|v| v.contains(sx, sy));
            st.touch_drag = over_list.then(|| TouchDrag { slot: layout::scroll_slot(st.ui.mode), start: layout.scroll, active: false });
        });
    }
    {
        let r = Rc::clone(r);
        touch_drag.connect_drag_update(move |g, _dx, dy| {
            let mut st = r.state.borrow_mut();
            let Some(mut d) = st.touch_drag else { return };
            if !d.active {
                if dy.abs() < anim::TOUCH_DRAG_THRESHOLD || r.anim.get().phase() != anim::Phase::Open {
                    return;
                }
                // from here it is a scroll, not a tap or a long press. Claimed with the state NOT borrowed: claiming
                // ends the other gestures (the click, the long press and the pin drag) at once, and their handlers
                // borrow the state themselves
                d.active = true;
                drop(st);
                g.set_state(gtk::EventSequenceState::Claimed);
                st = r.state.borrow_mut();
                st.scroll_anim = None;
                st.ui.pressed = None;
                st.backdrop_press = false;
            }
            let device_scale = r.area.scale_factor() as f64;
            let layout = st.ui.layout();
            st.ui.scroll[d.slot] = ((d.start - dy).clamp(0.0, layout.max_scroll) * device_scale).round() / device_scale;
            st.ui.hover = None;
            st.touch_drag = Some(d);
            drop(st);
            r.area.queue_draw();
        });
    }
    r.area.add_controller(touch_drag);
    let touch_swipe = gtk::GestureSwipe::new();
    touch_swipe.set_touch_only(true);
    {
        let r = Rc::clone(r);
        touch_swipe.connect_swipe(move |_g, _vx, vy| {
            let mut st = r.state.borrow_mut();
            let Some(d) = st.touch_drag.take() else { return };
            if !d.active || st.settings.animation_factor <= 0.0 {
                return;
            }
            let layout = st.ui.layout();
            // the finger moving up (vy < 0) scrolls the list down
            if let Some((to, duration_ms)) = anim::flick_to(layout.scroll, layout.max_scroll, -vy) {
                st.scroll_anim = Some(ScrollAnim { slot: d.slot, from: layout.scroll, to, duration_ms, start_us: None, last: layout.scroll, inertia: true });
                drop(st);
                r.ensure_scroll_tick();
            }
        });
    }
    r.area.add_controller(touch_swipe);
}

/// Resizing by dragging the left or right edge (just outside either rail), the top edge (just above the tab row) or the
/// bottom edge (just under the lowest art), or a corner for both: the sheet stays centred in its surface (the compositor
/// centres the window, or the window is full-screen and the sheet is drawn centred), so each size follows the pointer's
/// distance from the SURFACE's middle on that axis, the same on both sides (`layout::drag_width` / `drag_height`;
/// independent of the sheet's current size, so the re-centring cannot feed back). The sizes that changed are saved to
/// launcher.conf when the drag ends.
fn connect_resize_drag(r: &Rc<Running>) {
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    {
        let r = Rc::clone(r);
        drag.connect_drag_begin(move |g, x, y| {
            let mut st = r.state.borrow_mut();
            let (sx, sy) = r.sheet_point(&st, x, y);
            let grip = st.ui.layout().resize_grip(sx, sy);
            if !grip.any() || r.anim.get().phase() != anim::Phase::Open {
                drop(st);
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            let (surface_w, surface_h) = (r.area.width() as f64, r.area.height() as f64);
            let (sheet_w, sheet_h) = (st.ui.geo.sheet_w as f64, st.ui.geo.sheet_h as f64);
            st.grip = grip;
            st.drag = Some(Drag {
                grip,
                margin_x: layout::drag_margin(x, surface_w, sheet_w),
                margin_y: layout::drag_margin(y, surface_h, sheet_h),
                moved_w: false,
                moved_h: false,
            });
            drop(st);
            // claimed: the click gesture does not also see this press
            g.set_state(gtk::EventSequenceState::Claimed);
        });
    }
    {
        let r = Rc::clone(r);
        drag.connect_drag_update(move |g, _dx, _dy| {
            let Some(d) = r.state.borrow().drag else { return };
            // the pointer now, in the area's current coordinates (the surface may have moved since the drag began)
            let Some((x, y)) = g.point(g.current_sequence().as_ref()) else { return };
            let (surface_w, surface_h) = (r.area.width() as f64, r.area.height() as f64);
            let changed = {
                let mut st = r.state.borrow_mut();
                let s = st.ui.geo.s;
                let base_h = Geo::base_height(&st.ui.geo.m);
                let screen = st.output.or_else(smallest_monitor);
                let mut changed = false;
                if d.grip.horizontal() {
                    let wanted = layout::drag_width(x, surface_w, d.margin_x);
                    // kept within limits and even (the centred surface then sits on whole pixels)
                    let w = ((layout::BASE_W * s + layout::extra_for_width(Some(wanted), s, screen.map(|m| m.0))) / 2.0).round() * 2.0;
                    let moved = st.width.is_none_or(|old| (old - w).abs() >= 1.0);
                    st.width = Some(w);
                    changed |= moved;
                }
                if d.grip.vertical() {
                    let wanted = layout::drag_height(y, surface_h, d.margin_y);
                    let h = ((base_h + layout::extra_for_height(Some(wanted), base_h, screen.map(|m| m.1))) / 2.0).round() * 2.0;
                    let moved = st.height.is_none_or(|old| (old - h).abs() >= 1.0);
                    st.height = Some(h);
                    changed |= moved;
                }
                if let Some(drag) = st.drag.as_mut() {
                    drag.moved_w |= d.grip.horizontal();
                    drag.moved_h |= d.grip.vertical();
                }
                changed
            };
            if changed {
                r.relayout();
            }
        });
    }
    {
        let r = Rc::clone(r);
        drag.connect_drag_end(move |_g, _dx, _dy| {
            let (done, width, height, ui_scale) = {
                let mut st = r.state.borrow_mut();
                (st.drag.take(), st.ui.geo.sheet_w, st.ui.geo.sheet_h, st.ui_scale)
            };
            // saved at scale 1 (see `State::width`)
            let at_scale_1 = |px: i32| (px as f64 / ui_scale).round() as i32;
            if let Some(d) = done {
                if d.moved_w {
                    save_setting("width", at_scale_1(width));
                }
                if d.moved_h {
                    save_setting("height", at_scale_1(height));
                }
            }
        });
    }
    r.area.add_controller(drag);
}

fn connect_keys(r: &Rc<Running>) {
    let keys = gtk::EventControllerKey::new();
    // Capture phase: the window sees every key first, whatever widget has the focus, so Esc works from any mode.
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let r = Rc::clone(r);
        // Only presses are handled (a release never closes or types), and none within 150 ms of a show: the keys of the
        // shortcut that showed the launcher (Meta+Space) can still be arriving.
        keys.connect_key_pressed(move |_c, key, _code, mods| {
            let since = r.shown_at.get().map(|t| t.elapsed().as_millis());
            if search::ignore_key_after_show(since) {
                eprintln!("normandy-launcher: key {:?} ignored {} ms after the show", key.name(), since.unwrap_or(0));
                return glib::Propagation::Stop;
            }
            // a menu is open (its surface holds the keyboard, this is only a race): no key hides the launcher or types
            if r.menu_open() {
                return glib::Propagation::Stop;
            }
            // a pin is being dragged: Escape drops it back where it was; other keys wait until it is let go
            if r.state.borrow().pin_drag.is_some_and(|d| d.active) {
                if key == gdk::Key::Escape {
                    r.end_pin_drag(false);
                }
                return glib::Propagation::Stop;
            }
            if is_menu_key(key, mods) {
                r.open_menu_from_keyboard();
                return glib::Propagation::Stop;
            }
            // the open power wheel takes the arrows, Enter and Escape (one level back: level 2 -> level 1 -> rest)
            let wheel_open = r.state.borrow().ui.wheel.is_open();
            let cmd = search::classify_key(key, mods);
            if wheel_open {
                // every arrow steps the wheel, with Shift / Ctrl held too (as before the text field had them)
                if let Some(nav) = cmd.arrow() {
                    r.state.borrow_mut().ui.wheel.step(nav);
                    r.area.queue_draw();
                    return glib::Propagation::Stop;
                }
                match cmd {
                    KeyCmd::Enter { .. } => {
                        let sel = r.state.borrow().ui.wheel.sel;
                        if let Some(s) = sel {
                            choose_on_wheel(&r, s, false);
                        }
                        return glib::Propagation::Stop;
                    }
                    KeyCmd::Escape => {
                        {
                            let mut st = r.state.borrow_mut();
                            // a waiting "click again" is cancelled first; only the next Escape goes back a level
                            if !st.ui.wheel.cancel_confirm() {
                                let level = wheel::back(st.ui.wheel.level);
                                st.ui.wheel.go(level);
                            }
                        }
                        r.area.queue_draw();
                        return glib::Propagation::Stop;
                    }
                    // the wheel owns the keys: Tab does not switch the mode under it
                    KeyCmd::Tab { .. } => return glib::Propagation::Stop,
                    _ => {}
                }
            }
            // Ctrl+arrows on the pin row move the selected pin (in the text field Ctrl+Left / Right still jump by word)
            let on_pin_row = !wheel_open && r.state.borrow().ui.pin_row_selection().is_some();
            if let Some(nav) = search::reorder_nav(key, mods, on_pin_row) {
                r.move_selected_pin(nav);
                return glib::Propagation::Stop;
            }
            match cmd {
                KeyCmd::Zoom(cmd) => r.change_size(cmd),
                KeyCmd::Tab { back } => {
                    let (mode, files_only) = {
                        let st = r.state.borrow();
                        (st.ui.mode, st.ui.files_only)
                    };
                    // the files-only pop-up has no tabs: Tab does nothing there
                    if !files_only {
                        if let Some(next) = search::tab_target(mode, back, wheel_open) {
                            // exactly what a click on that tab does (the typed text stays and is searched in the new mode)
                            activate(&r, Target::Tab(next));
                        }
                    }
                }
                KeyCmd::Escape => {
                    let empty = r.state.borrow().ui.search.query.is_empty();
                    match search::esc_action(empty) {
                        search::EscAction::Hide => r.hide("key"),
                        search::EscAction::Clear => {
                            r.state.borrow_mut().ui.search.query.clear();
                            r.query_changed();
                        }
                    }
                }
                KeyCmd::Enter { shift } => {
                    let target = r.state.borrow().ui.selected_target();
                    match target {
                        Some(Target::Hit(i)) => r.run_hit(i, shift),
                        Some(t) if !shift => activate(&r, t),
                        _ => {}
                    }
                }
                KeyCmd::Other => return glib::Propagation::Proceed,
                // typing, Backspace / Delete, the cursor, the clipboard, the arrows: the field or the list
                _ => r.field_key(cmd),
            }
            glib::Propagation::Stop
        });
    }
    {
        let r = Rc::clone(r);
        keys.connect_key_released(move |_c, key, _code, _mods| {
            if key == gdk::Key::Escape {
                let since = r.shown_at.get().map(|t| t.elapsed().as_millis());
                eprintln!("normandy-launcher: Escape released ({:?} ms after the show); releases do nothing", since);
            }
        });
    }
    r.window.add_controller(keys);
}

impl Running {
    /// Starts the frame clock callback that drives `State::scroll_anim`, unless one already runs.
    fn ensure_scroll_tick(self: &Rc<Self>) {
        let mut st = self.state.borrow_mut();
        if st.scroll_ticking {
            return;
        }
        st.scroll_ticking = true;
        drop(st);
        let r = Rc::clone(self);
        self.area.add_tick_callback(move |_w, clock| r.scroll_tick(clock.frame_time()));
    }

    /// One frame of a wheel scroll's glide (`State::scroll_anim`), at the frame clock time `now_us`: OutCubic from `from` to
    /// `to`, positions rounded to device pixels. Stops when it arrives, or when something else moved the list meanwhile.
    fn scroll_tick(&self, now_us: i64) -> glib::ControlFlow {
        let device_scale = self.area.scale_factor() as f64;
        let mut st = self.state.borrow_mut();
        let Some(mut a) = st.scroll_anim else {
            st.scroll_ticking = false;
            return glib::ControlFlow::Break;
        };
        if (st.ui.scroll[a.slot] - a.last).abs() > 0.5 {
            // a key press, a mode change or a relayout moved the list: that wins
            st.scroll_anim = None;
            st.scroll_ticking = false;
            return glib::ControlFlow::Break;
        }
        let start = *a.start_us.get_or_insert(now_us);
        let t = ((now_us - start) as f64 / 1000.0 / a.duration_ms).clamp(0.0, 1.0);
        let eased = if a.inertia { anim::ease_out_quad(t) } else { anim::ease_out(t) };
        let pos = a.from + (a.to - a.from) * eased;
        let pos = if t >= 1.0 { a.to } else { (pos * device_scale).round() / device_scale };
        st.ui.scroll[a.slot] = pos;
        a.last = pos;
        let (px, py) = st.pointer;
        st.ui.hover = st.ui.layout().hit(px, py);
        let done = t >= 1.0;
        st.scroll_anim = if done { None } else { Some(a) };
        if done {
            st.scroll_ticking = false;
        }
        drop(st);
        self.area.queue_draw();
        if done { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
    }

    /// A key for the text field or the list (`SearchState::key` decides; this does what it says): a redraw, a new search, the
    /// selected card scrolled into view, the clipboard. The caret is then steady and blinks again after a pause.
    fn field_key(self: &Rc<Self>, cmd: KeyCmd) {
        let outcome = {
            let mut st = self.state.borrow_mut();
            let (cols, count) = st.ui.selection_dims();
            st.ui.search.key(cmd, cols, count)
        };
        match outcome {
            search::KeyOutcome::Nothing => return,
            search::KeyOutcome::Redraw => self.area.queue_draw(),
            search::KeyOutcome::TextChanged => self.query_changed(),
            search::KeyOutcome::Select(i) => {
                {
                    let mut st = self.state.borrow_mut();
                    st.ui.hover = None; // the orange hover would hide the selection
                    let layout = st.ui.layout();
                    let slot = layout::scroll_slot(st.ui.mode);
                    st.ui.scroll[slot] = layout.reveal(i);
                }
                self.area.queue_draw();
            }
            search::KeyOutcome::Copy(text) => self.area.display().clipboard().set_text(&text),
            search::KeyOutcome::Cut(text) => {
                self.area.display().clipboard().set_text(&text);
                self.query_changed();
            }
            search::KeyOutcome::Paste => self.paste_clipboard(),
        }
        self.restart_blink();
    }

    /// Ctrl+V: reads the clipboard's text (asynchronously: another program may own it, and answers on the main loop) and
    /// types it at the cursor (`SearchState::paste`: line breaks become spaces). Dropped if the launcher was hidden or shown
    /// again meanwhile. Wayland gives the clipboard only to a surface with the keyboard focus, which the shown launcher has
    /// (OnDemand); without it the read fails, which is logged.
    fn paste_clipboard(self: &Rc<Self>) {
        let clipboard = self.area.display().clipboard();
        let (weak, gen) = (Rc::downgrade(self), self.show_gen.get());
        glib::spawn_future_local(async move {
            let result = clipboard.read_text_future().await;
            let Some(r) = weak.upgrade() else { return };
            if r.show_gen.get() != gen || r.anim.get().phase() != anim::Phase::Open {
                eprintln!("normandy-launcher: paste dropped: the launcher was hidden meanwhile");
                return;
            }
            match result {
                Ok(Some(text)) => {
                    let changed = r.state.borrow_mut().ui.search.paste(&text);
                    if changed {
                        r.query_changed();
                    } else {
                        r.area.queue_draw();
                    }
                    r.restart_blink();
                }
                Ok(None) => eprintln!("normandy-launcher: paste: the clipboard holds no text"),
                Err(e) => eprintln!("normandy-launcher: paste failed (no keyboard focus?): {e}"),
            }
        });
    }

    /// The caret is drawn steady now (a key, a click, a paste) and starts blinking after `BLINK_MS`: on / off every
    /// `BLINK_MS`, for `BLINK_TIMEOUT_MS` after the last key, then steady on again (GTK's gtk-cursor-blink-timeout, so an
    /// idle launcher does not redraw forever). Only while the field has the keys, holds text and the sheet is open; with
    /// KDE's animations off (factor 0) it never blinks. Each toggle redraws the whole sheet (~11 ms of CPU at 2x, see
    /// the report in docs/learning-notes.md), bounded by the timeout to about 19 redraws.
    fn restart_blink(self: &Rc<Self>) {
        if let Some(id) = self.blink.borrow_mut().take() {
            id.remove();
        }
        let wanted = {
            let mut st = self.state.borrow_mut();
            st.ui.caret_on = true;
            st.settings.animation_factor > 0.0 && st.ui.search.focus == search::Focus::Field && !st.ui.search.query.is_empty()
        };
        if !wanted || self.anim.get().phase() != anim::Phase::Open {
            return;
        }
        let weak = Rc::downgrade(self);
        let toggles = Cell::new(0u64);
        let id = glib::timeout_add_local(std::time::Duration::from_millis(BLINK_MS), move || {
            let Some(r) = weak.upgrade() else { return glib::ControlFlow::Break };
            toggles.set(toggles.get() + 1);
            let (stop, changed) = {
                let mut st = r.state.borrow_mut();
                let s = &st.ui.search;
                let stop = toggles.get() * BLINK_MS >= BLINK_TIMEOUT_MS || s.focus != search::Focus::Field || s.query.is_empty() || r.anim.get().phase() != anim::Phase::Open;
                let on = stop || !st.ui.caret_on;
                let changed = on != st.ui.caret_on;
                st.ui.caret_on = on;
                (stop, changed)
            };
            if changed {
                r.area.queue_draw();
            }
            if stop {
                // the source ends here: its id is spent, so it must not be removed later
                r.blink.borrow_mut().take();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        *self.blink.borrow_mut() = Some(id);
    }

    /// The icon size of the current tab's list one level smaller / bigger / back to the default (the pill, Ctrl+minus /
    /// plus / 0): the sheet is laid out again (the grid's columns follow the new cell), the selected
    /// tile stays in view (else the row that was at the top stays there), the scroll is kept within the new list, and the
    /// level is saved to launcher.conf. Nothing happens at either end.
    fn change_size(&self, cmd: layout::SizeCmd) {
        let (mode, anchor, sizes) = {
            let mut st = self.state.borrow_mut();
            let mode = st.ui.mode;
            let new = st.sizes.apply(mode, cmd);
            if new == st.sizes {
                return;
            }
            // only when the list shown is the one resized (not Search's or Files' result cards over it)
            let anchor = (!st.ui.results_active()).then(|| {
                let selected = match st.ui.selected_target() {
                    Some(Target::Pin(i) | Target::App(i) | Target::Card(i)) => Some(i),
                    _ => None,
                };
                (selected, st.ui.layout().first_visible())
            });
            st.sizes = new;
            (mode, anchor, new)
        };
        self.relayout();
        {
            let mut st = self.state.borrow_mut();
            st.scroll_anim = None;
            let layout = st.ui.layout();
            let slot = layout::scroll_slot(mode);
            st.ui.scroll[slot] = match anchor {
                Some((Some(selected), _)) => layout.reveal(selected),
                Some((None, first)) => layout.top_of(first),
                None => layout.scroll,
            };
            let (px, py) = st.pointer;
            st.ui.hover = st.ui.layout().hit(px, py);
        }
        self.area.queue_draw();
        save_sizes(sizes);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The right-click menu: opened here, drawn by normandy-menu (a Qt process, Kvantum-styled), answered by D-Bus signals

/// The Menu key, or Shift+F10 (the two keys every toolkit opens a context menu with).
fn is_menu_key(key: gdk::Key, mods: gdk::ModifierType) -> bool {
    key == gdk::Key::Menu || (key == gdk::Key::F10 && mods.contains(gdk::ModifierType::SHIFT_MASK))
}

impl Running {
    /// A menu is open: the passive hide paths (backdrop click, Esc, close request) do nothing meanwhile. Explicit hides (the
    /// D-Bus Hide / Toggle, a launch from the menu) still work.
    fn menu_open(&self) -> bool {
        self.menu.guard.borrow().blocks_hide()
    }

    /// The cached `Ctx` (probed on the spot if there is none yet).
    fn menu_ctx(&self) -> menu::Ctx {
        if self.menu.ctx.borrow().is_none() {
            *self.menu.ctx.borrow_mut() = Some(menu::Ctx::probe());
        }
        self.menu.ctx.borrow().clone().unwrap_or_default()
    }

    /// The connector name (`eDP-1`, what Qt calls the screen) and the logical size of the monitor the launcher is on.
    fn output_info(&self) -> (String, Option<(f64, f64)>) {
        let monitor = self.window.surface().and_then(|s| gdk::Display::default()?.monitor_at_surface(&s));
        match monitor {
            Some(m) => {
                let g = m.geometry();
                (m.connector().map(|c| c.to_string()).unwrap_or_default(), Some((g.width() as f64, g.height() as f64)))
            }
            None => (String::new(), None),
        }
    }

    /// The centre of `target`, in surface coordinates (where a menu opened from the keyboard goes).
    fn target_centre(&self, target: Target) -> Option<(f64, f64)> {
        let st = self.state.borrow();
        let r = st.ui.layout().rect_of(target)?;
        let (ox, oy) = self.offset(&st);
        Some((ox + r.x + r.w / 2.0, oy + r.y + r.h / 2.0))
    }

    /// A right-click or long-press at the surface point (x, y): the menu of the thing under it. False if nothing has a menu.
    fn open_menu_at(self: &Rc<Self>, x: f64, y: f64) -> bool {
        let target = {
            let st = self.state.borrow();
            let (sx, sy) = self.sheet_point(&st, x, y);
            st.ui.layout().hit(sx, sy)
        };
        target.is_some_and(|t| self.open_menu(t, (x, y)).is_some())
    }

    /// The Menu key / Shift+F10: the menu of the selected card, else of the one under the pointer, at its centre.
    fn open_menu_from_keyboard(self: &Rc<Self>) -> Option<String> {
        let target = {
            let st = self.state.borrow();
            st.ui.selected_target().or(st.ui.hover)?
        };
        let at = self.target_centre(target)?;
        self.open_menu(target, at)
    }

    /// Opens the menu of `target` at `local` (a point of the launcher's surface). Returns the request id once the Popup call is
    /// on its way (None: nothing to show, or a runner's answer is still awaited and the menu opens when it came).
    fn open_menu(self: &Rc<Self>, target: Target, local: (f64, f64)) -> Option<String> {
        // either emblem's menu is the sort menu (a right-click, a long press, the Menu key on it)
        if matches!(target, Target::SortNext | Target::SortMenu) {
            return self.open_sort_menu(local);
        }
        let t0 = std::time::Instant::now();
        let pick = menu::pick_for(&self.state.borrow().ui, target);
        if let menu::Pick::Runner { service, path, match_id } = pick {
            self.open_runner_menu(service, path, match_id, local, t0);
            return None;
        }
        let ctx = self.menu_ctx();
        let resolved = menu::resolve(&pick, &ctx)?;
        self.show_menu(&ctx, resolved, local, t0)
    }

    /// A runner's menu is its own `Actions()`: asked without blocking (300 ms at most), the menu opens in the reply.
    fn open_runner_menu(self: &Rc<Self>, service: String, path: String, match_id: String, local: (f64, f64), t0: std::time::Instant) {
        let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
        let weak = Rc::downgrade(self);
        let (service2, path2) = (service.clone(), path.clone());
        connection.call(Some(&service), &path, search::KRUNNER_IFACE, "Actions", None, None, gio::DBusCallFlags::NONE, 300, gio::Cancellable::NONE, move |reply| {
            let Some(r) = weak.upgrade() else { return };
            if !r.interactive() {
                return;
            }
            let actions = menu::runner_actions_of(reply.ok().as_ref());
            let hit = menu::RunnerHit { service: service2, path: path2, match_id, is_services: false, actions, app: None };
            let ctx = r.menu_ctx();
            r.show_menu(&ctx, menu::Resolved::Runner(hit), local, t0);
        });
    }

    /// Builds the menu, puts the guard up and asks normandy-menu to show it. The call is asynchronous: its error (no service)
    /// takes the guard down again. Returns the request id.
    fn show_menu(self: &Rc<Self>, ctx: &menu::Ctx, resolved: menu::Resolved, local: (f64, f64), t0: std::time::Instant) -> Option<String> {
        let items = menu::build(ctx, &resolved);
        self.popup_items(&items, local, t0)
    }

    /// Puts the guard up and asks normandy-menu to show `items` at `local` (the half of `show_menu` the sort menu shares).
    /// Returns the request id (None: no items, or no session bus).
    fn popup_items(self: &Rc<Self>, items: &[menu::MenuItem], local: (f64, f64), t0: std::time::Instant) -> Option<String> {
        if items.is_empty() {
            return None;
        }
        let json = menu::to_json(items);
        let (output_name, output) = self.output_info();
        let surface = {
            let st = self.state.borrow();
            let (w, h) = self.surface_size(&st);
            (w as f64, h as f64)
        };
        // surface point -> output-logical point: see `menu::output_point`
        let (x, y) = menu::output_point(local, self.full_screen, surface, output);
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let (id, generation) = self.menu.guard.borrow_mut().begin();
        // the menu's surface takes the keyboard: the launcher's exclusive hold is let go until `menu_closed` takes it back
        self.window.set_keyboard_mode(KeyboardMode::None);
        // Safety net: a Closed that never comes must not leave the guard up for good (nor a sort menu's emblem spinning).
        {
            let (weak, request) = (Rc::downgrade(self), id.clone());
            glib::timeout_add_local_once(std::time::Duration::from_millis(menu::GUARD_TIMEOUT_MS), move || {
                if let Some(r) = weak.upgrade() {
                    if r.menu.guard.borrow_mut().expire(generation) {
                        eprintln!("normandy-launcher: menu: no Closed within {} ms; the guard is down", menu::GUARD_TIMEOUT_MS);
                        r.end_sort_menu(&request);
                        if r.interactive() {
                            r.window.set_keyboard_mode(keyboard_mode(true));
                        }
                    }
                }
            });
        }
        let parameters = (id.as_str(), json.as_str(), x, y, output_name.as_str()).to_variant();
        let (weak, request) = (Rc::downgrade(self), id.clone());
        connection.call(Some(MENU_NAME), MENU_PATH, MENU_IFACE, "Popup", Some(&parameters), None, gio::DBusCallFlags::NONE, 3000, gio::Cancellable::NONE, move |reply| {
            let Some(r) = weak.upgrade() else { return };
            match reply {
                Ok(_) => r.menu.unavailable_logged.set(false),
                Err(e) => r.menu_unavailable(&request, &e.to_string()),
            }
        });
        eprintln!(
            "normandy-launcher: menu {id}: {:.2} ms from the click to the Popup call ({} items, {} bytes JSON) at {x},{y} on {output_name:?}",
            t0.elapsed().as_secs_f64() * 1e3,
            items.len(),
            json.len()
        );
        Some(id)
    }

    /// The Popup call failed (the service is not running and could not be started): the guard goes down, and it is said once.
    fn menu_unavailable(self: &Rc<Self>, request: &str, why: &str) {
        self.menu.guard.borrow_mut().failed(request);
        self.end_sort_menu(request);
        if self.interactive() {
            self.window.set_keyboard_mode(keyboard_mode(true)); // no menu came: the keyboard goes back (see `show_menu`)
        }
        if !self.menu.unavailable_logged.replace(true) {
            eprintln!("normandy-launcher: the menu service {MENU_NAME} is not available ({why}); there is no right-click menu until it runs");
        }
    }

    /// normandy-menu's `Activated(request, item)`: a real choice of the user, which does what the item stands for.
    fn menu_activated(self: &Rc<Self>, request: &str, item: &str) {
        if !self.menu.guard.borrow().is_current(request) {
            eprintln!("normandy-launcher: menu: Activated for {request}, which is not the open menu; ignored");
            return;
        }
        // the sort menu's choices only change the order (the launcher stays)
        let sort_mode = self.sort_request.borrow().as_ref().filter(|(id, _)| id == request).map(|(_, mode)| *mode);
        if let Some(mode) = sort_mode {
            let current = self.state.borrow().ui.sorts.get(mode);
            match sort::menu_choice(mode, current, item) {
                Some(new) => self.set_sort(mode, new),
                None => eprintln!("normandy-launcher: sort menu: unknown item {:?}", item.replace('\u{1f}', " | ")),
            }
            return;
        }
        let mut ctx = self.menu_ctx();
        // the display's launch context gives a started program its startup notification / activation token; the own scope
        // keeps what the menus start out of our unit, so a restart or crash of the launcher or the host does not take it along
        let context = WidgetExt::display(&self.window).app_launch_context();
        own_scope_for_launched(&context);
        ctx.launch_context = Some(context.upcast::<gio::AppLaunchContext>());
        let (effects, outcome) = menu::plan(item, &ctx);
        eprintln!("normandy-launcher: menu {request}: chose {:?} ({} effects, {outcome:?})", item.replace('\u{1f}', " | "), effects.len());
        if outcome == menu::Outcome::Close {
            // like any launch: the launcher goes first, so the started program can take the focus
            self.hide("menu choice");
        }
        for effect in &effects {
            menu::run_effect(effect, &ctx);
        }
        if outcome == menu::Outcome::KeepOpen {
            // Favourites and the like change through D-Bus calls that settle a moment later: read the pins and the context again.
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                if let Some(r) = weak.upgrade() {
                    r.refresh_data();
                }
            });
        }
    }

    /// normandy-menu's `Closed(request)`: the guard goes down and the launcher takes its keyboard back (the menu's layer surface
    /// had it exclusively). An older request's `Closed` (a menu replaced by a new one) changes nothing.
    fn menu_closed(self: &Rc<Self>, request: &str) {
        self.end_sort_menu(request);
        if !self.menu.guard.borrow_mut().closed(request) {
            return;
        }
        // Only if the launcher is still shown (an Activated may have hidden it). Asked anew in two steps, a moment apart, so the
        // compositor sees a real change and gives the keyboard back to the launcher's surface.
        if self.interactive() {
            self.window.set_keyboard_mode(KeyboardMode::None);
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(30), move || {
                if let Some(r) = weak.upgrade() {
                    if r.interactive() && !r.menu_open() {
                        r.window.set_keyboard_mode(keyboard_mode(true));
                        r.window.present();
                    }
                }
            });
        }
    }

    /// Subscribes to the service's signals, once. (Sender is the well-known name: GDBus follows its owner, so a service that
    /// starts later is heard too.)
    fn subscribe_menu(self: &Rc<Self>) {
        let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return };
        let weak = Rc::downgrade(self);
        let subscription = connection.subscribe_to_signal(Some(MENU_NAME), Some(MENU_IFACE), None, Some(MENU_PATH), None, gio::DBusSignalFlags::NONE, move |signal| {
            let Some(r) = weak.upgrade() else { return };
            match signal.signal_name {
                "Activated" => {
                    if let Some((request, item)) = signal.parameters.get::<(String, String)>() {
                        r.menu_activated(&request, &item);
                    }
                }
                "Closed" => {
                    if let Some((request,)) = signal.parameters.get::<(String,)>() {
                        r.menu_closed(&request);
                    }
                }
                _ => {}
            }
        });
        *self.menu.subscription.borrow_mut() = Some(subscription);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Sorting through the bar's omni-gel emblems, and their spin

impl Running {
    /// The left emblem: the current tab's next order (`sort::Sorts::next`), and the emblem turns once.
    fn sort_next(self: &Rc<Self>) {
        let (mode, sort) = {
            let st = self.state.borrow();
            let mode = st.ui.mode;
            (mode, st.ui.sorts.next(mode).get(mode))
        };
        self.set_sort(mode, sort);
        self.start_spin(0, false);
    }

    /// `mode`'s order becomes `sort`: the lists are ordered again (from the top), the result cards too, launcher.conf
    /// keeps it.
    fn set_sort(&self, mode: Mode, sort: sort::Sort) {
        {
            let mut st = self.state.borrow_mut();
            if st.ui.sorts.get(mode) == sort {
                return;
            }
            st.ui.sorts = st.ui.sorts.with(mode, sort);
            st.ui.refresh_order();
            st.ui.search.rebuild();
            st.scroll_anim = None;
            st.ui.scroll[layout::scroll_slot(mode)] = 0.0;
            let (px, py) = st.pointer;
            st.ui.hover = st.ui.layout().hit(px, py);
        }
        self.area.queue_draw();
        let (key, desc_key) = sort::Sorts::keys(mode);
        save_text_setting(key, sort.order.conf());
        save_text_setting(desc_key, if sort.desc { "on" } else { "off" });
    }

    /// The right emblem (or a right-click / long press on either): the current tab's sort menu at `local` (a surface point),
    /// and the right emblem turns on until the menu closes (`end_sort_menu`). Returns the request id.
    fn open_sort_menu(self: &Rc<Self>, local: (f64, f64)) -> Option<String> {
        let (mode, current) = {
            let st = self.state.borrow();
            (st.ui.mode, st.ui.sorts.get(st.ui.mode))
        };
        let id = self.popup_items(&sort::menu_items(mode, current), local, std::time::Instant::now())?;
        *self.sort_request.borrow_mut() = Some((id.clone(), mode));
        self.start_spin(1, true);
        Some(id)
    }

    /// The menu `request` is over (closed, failed, or its guard expired): if it was the sort menu, the right emblem stops
    /// after its current turn.
    fn end_sort_menu(self: &Rc<Self>, request: &str) {
        let ours = self.sort_request.borrow().as_ref().is_some_and(|(id, _)| id == request);
        if !ours {
            return;
        }
        self.sort_request.borrow_mut().take();
        self.state.borrow_mut().spins[1].stop();
        self.ensure_spin_tick();
    }

    /// Emblem `side` (0 left, 1 right) turns once, or on and on (`on`), at KDE's animation speed (`anim::SPIN_*_MS` x the
    /// factor; with animations off nothing turns).
    fn start_spin(self: &Rc<Self>, side: usize, on: bool) {
        let moving = {
            let mut st = self.state.borrow_mut();
            let factor = st.settings.animation_factor;
            let spin = &mut st.spins[side];
            if on {
                spin.spin_on(normandy_common::anim::ms_with(anim::SPIN_TURN_MS, factor))
            } else {
                spin.once(normandy_common::anim::ms_with(anim::SPIN_ONCE_MS, factor))
            }
        };
        if moving {
            self.ensure_spin_tick();
        }
    }

    /// Starts the frame clock callback of the spins (`spin_tick`), unless one already runs.
    fn ensure_spin_tick(self: &Rc<Self>) {
        let mut st = self.state.borrow_mut();
        if st.spin_ticking {
            return;
        }
        st.spin_ticking = true;
        drop(st);
        let r = Rc::clone(self);
        self.area.add_tick_callback(move |_w, clock| r.spin_tick(clock.frame_time()));
    }

    /// One frame of the spins: their angles at the frame clock's `now_us`; while one turns the sheet is painted from a
    /// cached texture without it and the emblem over it (`SpinOverlay`), so a frame costs one emblem, not the whole sheet.
    /// Ends (and goes back to the normal paint) when both are at rest, or the sheet is no longer open.
    fn spin_tick(&self, now_us: i64) -> glib::ControlFlow {
        let open = self.anim.get().phase() == anim::Phase::Open;
        let turning = {
            let mut st = self.state.borrow_mut();
            let mut turning = [None; 2];
            for side in 0..2 {
                let angle = st.spins[side].tick(now_us);
                st.ui.emblem_angle[side] = angle;
                if st.spins[side].moving() {
                    turning[side] = Some(angle);
                }
            }
            if turning == [None; 2] || !open {
                st.spins = [anim::Spin::Rest; 2];
                st.ui.emblem_angle = [0.0; 2];
                st.spin_ticking = false;
                None
            } else {
                Some(turning)
            }
        };
        let Some(turning) = turning else {
            self.sheet_area.set_spin(None);
            if open && !self.sheet_area.has_drag() {
                // the spin's texture (the sheet without the emblems) is no use any more: freed now (a pin drag's
                // texture is the drag's to free)
                self.sheet_area.set_texture(None);
            }
            self.area.queue_draw();
            return glib::ControlFlow::Break;
        };
        self.ensure_spin_texture(turning);
        self.area.queue_draw();
        glib::ControlFlow::Continue
    }

    /// Caches the sheet without the turning emblems (one full render) unless the cached one still shows it as it is now
    /// (`Ui::stamp` plus what the spin adds: the hover and press, which emblems are left out), and hands the area the
    /// overlay to paint over it.
    fn ensure_spin_texture(&self, turning: [Option<f64>; 2]) {
        use std::hash::{Hash, Hasher};
        // a pin drag owns the cached texture while it runs (its overlay is painted instead of the spin's)
        if self.sheet_area.has_drag() {
            return;
        }
        let scale = self.area.scale_factor().max(1) as f64;
        let surface = (self.area.width() as f64, self.area.height() as f64);
        let st = self.state.borrow();
        let overlay = view::SpinOverlay::new(&st.ui, surface, turning);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // salted: never the same stamp as the fold's texture of the whole sheet (`ensure_texture`)
        ("spin", st.ui.stamp(), format!("{:?} {:?}", st.ui.hover, st.ui.pressed), overlay.skip(), scale as u64).hash(&mut h);
        let stamp = h.finish();
        if self.sheet_area.texture_stamp() != Some(stamp) {
            let started = std::time::Instant::now();
            let layout = st.ui.layout();
            let texture = view::sheet_texture_with(&st.ui, &layout, &st.icons, &st.font, scale, overlay.skip());
            eprintln!("normandy-launcher: spin: sheet cached without the turning emblem in {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
            self.sheet_area.set_texture(texture.map(|t| (t, stamp)));
        }
        self.sheet_area.set_spin(Some(overlay));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Pin reordering: a drag on the pin row, or Ctrl+arrows on the selected pin. The order is Kickoff's: saved in the same
// kactivitymanagerd-statsrc groups an add / remove writes (`menu::reorder_effect`), then the pins are read again.

impl Running {
    /// Saves pin `from` moved to slot `to` as the main Kickoff's ordering and reads the pins again. False (logged) when
    /// nothing moved or there is no Kickoff panel to keep the order in (the pin then stays where it was).
    fn commit_pin_move(self: &Rc<Self>, from: usize, to: usize) -> bool {
        let Some(ids) = data::move_pin(&self.state.borrow().ui.data.pin_ids, from, to) else { return false };
        if self.menu.ctx.borrow().is_none() {
            *self.menu.ctx.borrow_mut() = Some(menu::Ctx::probe());
        }
        let effect = self.menu.ctx.borrow().as_ref().and_then(|ctx| menu::reorder_effect(ctx, &ids));
        let Some(effect) = effect else {
            eprintln!("normandy-launcher: pin {from} -> {to} not saved: no main-panel Kickoff to keep the order in (or the order is unchanged)");
            return false;
        };
        if let Some(ctx) = self.menu.ctx.borrow().as_ref() {
            menu::run_effect(&effect, ctx);
        }
        eprintln!("normandy-launcher: pin {from} moved to {to}; Kickoff's ordering saved");
        // read back from the file (also re-probes the menus' context, whose `pins` the next add / remove writes)
        self.refresh_data();
        true
    }

    /// Ctrl+arrow on the pin row: the selected pin moves one place that way (wrapping like the arrows), stays selected and
    /// in view.
    fn move_selected_pin(self: &Rc<Self>, nav: search::Nav) {
        let (from, to) = {
            let st = self.state.borrow();
            let Some(from) = st.ui.pin_row_selection() else { return };
            (from, search::move_selection(from, st.ui.data.pins.len(), st.ui.geo.tile_grid.cols, nav))
        };
        if !self.commit_pin_move(from, to) {
            return;
        }
        {
            let mut st = self.state.borrow_mut();
            st.ui.search.selected = to;
            st.ui.search.browsing = true;
            st.ui.hover = None;
            let layout = st.ui.layout();
            st.ui.scroll[layout::scroll_slot(Mode::Search)] = layout.reveal(to);
        }
        self.area.queue_draw();
    }

    /// The press became a drag (`DragStep::Start`): the press no longer clicks, the pins' tiles are cut once, each pin
    /// starts at rest in its cell, and the frame tick takes over the painting.
    fn start_pin_drag(self: &Rc<Self>) {
        let scale = self.area.scale_factor().max(1) as f64;
        // the tiles are cut with their icons: an opening still decoding them finishes now
        self.warm_tick(1.0, false);
        {
            let mut st = self.state.borrow_mut();
            st.ui.pressed = None;
            st.backdrop_press = false;
            st.ui.hover = None;
            let n = st.ui.data.pins.len();
            let from = st.pin_drag.map_or(0, |d| d.from);
            let layout = st.ui.layout();
            st.pin_slides = (0..n).map(|i| anim::Slide::at(layout.pin_rect(i).map_or((0.0, 0.0), |r| (r.x, r.y)))).collect();
            st.pin_tiles = (0..n).map(|i| view::pin_tile_texture(&st.ui, &st.icons, &st.font, scale, i, i == from)).collect();
            st.ui.dragging_pins = true;
        }
        eprintln!("normandy-launcher: pin drag started");
        // the first frame now, so no redraw in between paints the sheet without its pins
        let now_us = self.area.frame_clock().map_or(0, |c| c.frame_time());
        let _ = self.drag_tick(now_us);
        self.ensure_drag_tick();
    }

    /// Ends the drag (or a press that never became one): the overlay, the tiles and the sheet's cached texture go, and
    /// with `commit` the move is saved. Called on release, on Escape (no commit), on a hide and on a cancelled gesture.
    fn end_pin_drag(self: &Rc<Self>, commit: bool) -> PinRelease {
        let (release, was_active) = {
            let mut st = self.state.borrow_mut();
            let Some(d) = st.pin_drag.take() else { return PinRelease::Nothing };
            st.pin_slides.clear();
            st.pin_tiles.clear();
            st.ui.dragging_pins = false;
            (d.released(), d.active)
        };
        if was_active {
            self.sheet_area.set_drag(None);
            self.sheet_area.set_texture(None);
            self.area.queue_draw();
        }
        match release {
            PinRelease::Move { from, to } if commit => {
                if !self.commit_pin_move(from, to) {
                    self.area.queue_draw();
                }
                release
            }
            PinRelease::Move { .. } => {
                eprintln!("normandy-launcher: pin drag cancelled");
                PinRelease::Nothing
            }
            other => other,
        }
    }

    fn ensure_drag_tick(self: &Rc<Self>) {
        let mut st = self.state.borrow_mut();
        if st.drag_ticking {
            return;
        }
        st.drag_ticking = true;
        drop(st);
        let r = Rc::clone(self);
        self.area.add_tick_callback(move |_w, clock| r.drag_tick(clock.frame_time()));
    }

    /// One frame of a pin drag: the slot under the pointer, each other pin heading for its cell in the order the drop would
    /// give (`anim::Slide`, KDE's animation speed), the lifted tile under the pointer where it was grabbed; painted from
    /// the cached sheet (drawn once without the pins) and the tiles' textures (`view::PinDragOverlay`). Runs while the
    /// drag is active (a frame per refresh only then) and stops with it.
    fn drag_tick(&self, now_us: i64) -> glib::ControlFlow {
        use std::hash::{Hash, Hasher};
        let open = self.anim.get().phase() == anim::Phase::Open;
        let mut st = self.state.borrow_mut();
        let Some(mut d) = st.pin_drag.filter(|d| d.active && open) else {
            st.drag_ticking = false;
            return glib::ControlFlow::Break;
        };
        let layout = st.ui.layout();
        let n = st.ui.data.pins.len();
        d.to = layout.pin_slot(n, d.pointer.0, d.pointer.1);
        st.pin_drag = Some(d);
        let order: Vec<usize> = data::move_pin(&(0..n).collect::<Vec<_>>(), d.from, d.to).unwrap_or_else(|| (0..n).collect());
        let ms = normandy_common::anim::ms(anim::PIN_SLIDE_MS);
        let mut tiles = Vec::with_capacity(n);
        for (slot, &pin) in order.iter().enumerate() {
            if pin == d.from {
                continue;
            }
            let target = layout.pin_rect(slot).map_or((0.0, 0.0), |r| (r.x, r.y));
            let Some(slide) = st.pin_slides.get_mut(pin) else { continue };
            slide.retarget(target, ms);
            let pos = slide.pos(now_us);
            if let Some(Some(t)) = st.pin_tiles.get(pin) {
                tiles.push((t.clone(), pos));
            }
        }
        // the lifted tile keeps the point it was grabbed at under the pointer
        let grab = layout.pin_rect(d.from).map_or((0.0, 0.0), |r| (d.origin.0 - r.x, d.origin.1 - r.y));
        let lifted = st.pin_tiles.get(d.from).cloned().flatten().map(|t| (t, (d.pointer.0 - grab.0, d.pointer.1 - grab.1)));
        let surface = (self.area.width() as f64, self.area.height() as f64);
        let overlay = view::PinDragOverlay::new(&st.ui, surface, tiles, lifted);
        // the sheet without the pins, cut once (again only if something else on it changed, e.g. a wheel scroll)
        let scale = self.area.scale_factor().max(1) as f64;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ("pindrag", st.ui.stamp(), scale as u64).hash(&mut h);
        let stamp = h.finish();
        if self.sheet_area.texture_stamp() != Some(stamp) {
            let started = std::time::Instant::now();
            let texture = view::sheet_texture(&st.ui, &layout, &st.icons, &st.font, scale);
            eprintln!("normandy-launcher: pin drag: sheet cached without the pins in {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
            self.sheet_area.set_texture(texture.map(|t| (t, stamp)));
        }
        drop(st);
        self.sheet_area.set_drag(Some(overlay));
        self.area.queue_draw();
        glib::ControlFlow::Continue
    }
}

/// A click (or tap) on `target`.
fn activate(r: &Rc<Running>, target: Target) {
    match target {
        Target::Tab(mode) => {
            {
                let mut st = r.state.borrow_mut();
                st.ui.mode = mode;
                st.ui.hover = None;
                let (px, py) = st.pointer;
                st.ui.hover = st.ui.layout().hit(px, py);
            }
            r.query_changed(); // the same text, searched in the new mode
            r.area.queue_draw();
            // the bar and the power buttons differ between the modes, so does the blur region
            r.update_blur();
        }
        Target::Close => r.hide("close button"),
        Target::SearchMode(mode) => r.set_ams_mode(mode),
        Target::Size(cmd) => r.change_size(cmd),
        Target::SortNext => r.sort_next(),
        Target::SortMenu => {
            if let Some(at) = r.target_centre(Target::SortMenu) {
                r.open_sort_menu(at);
            }
        }
        Target::Pin(i) | Target::App(i) => {
            let entry = {
                let st = r.state.borrow();
                if matches!(target, Target::Pin(_)) { st.ui.data.pins.get(i).cloned() } else { st.ui.app_at(i).cloned() }
            };
            if let Some(entry) = entry {
                r.hide("launch app");
                launch(&r.window, &entry.launch);
            }
        }
        Target::Hit(i) => r.run_hit(i, false),
        Target::Card(i) => {
            // card i of the list as shown (in the tab's order), not of the data
            let uri = r.state.borrow().ui.file_at(i).map(|c| c.uri.clone());
            if let Some(uri) = uri {
                r.hide("open file card");
                launch(&r.window, &Launch::Uri(uri));
            }
        }
        Target::Power(i) => {
            let Some(button) = layout::POWER.get(i) else { return };
            // Hibernate is inactive (drawn dim) when the machine cannot hibernate: the click does nothing.
            if button.action == Action::Hibernate && !r.state.borrow().ui.can_hibernate {
                return;
            }
            r.hide("power button");
            run_action(button.action);
        }
    }
}

/// Chooses slot `slot` of the open power wheel (a click, a tap or Enter): another level swaps the wheel at once (with the
/// selection under the pointer when `follow_pointer`, i.e. for the mouse); an action goes through `activate` like the
/// power button of the same action (the Hibernate guard, the hide, the D-Bus call), and the hide returns the wheel to
/// rest; a hidden or illegal slot does nothing.
///
/// Sleep, Hibernate and Switch User act without a KDE prompt, so their FIRST choice only turns the reply into "click
/// again" (`wheel::State::choose`); the second one, 250 ms to 4 s later, runs it. A timer ends the confirm at 4 s.
fn choose_on_wheel(r: &Rc<Running>, slot: usize, follow_pointer: bool) {
    let outcome = {
        let mut st = r.state.borrow_mut();
        let can_hibernate = st.ui.can_hibernate;
        st.ui.wheel.choose(slot, can_hibernate, std::time::Instant::now())
    };
    match outcome {
        wheel::Outcome::Stay => r.area.queue_draw(),
        wheel::Outcome::Confirm(_) => {
            r.area.queue_draw();
            // the timeout: a stale timer (the confirm was cancelled or replaced) finds nothing old enough and does nothing
            let r = r.clone();
            glib::timeout_add_local_once(wheel::CONFIRM_TTL + std::time::Duration::from_millis(20), move || {
                if r.state.borrow_mut().ui.wheel.expire(std::time::Instant::now()) {
                    r.area.queue_draw();
                }
            });
        }
        wheel::Outcome::Go(level) => {
            {
                let mut st = r.state.borrow_mut();
                st.ui.wheel.go(level);
                let (px, py) = st.pointer;
                if let (true, Some(p)) = (follow_pointer, st.ui.layout().wheel) {
                    st.ui.wheel.follow(&p, px, py);
                }
            }
            r.area.queue_draw();
        }
        wheel::Outcome::Run(action) => {
            if let Some(i) = layout::POWER.iter().position(|b| b.action == action) {
                activate(r, Target::Power(i));
            }
        }
    }
}

/// Whether an event came from a touchscreen (a finger has no hover: the wheel opens on a tap instead).
fn from_touch(device: Option<gdk::Device>) -> bool {
    device.is_some_and(|d| d.source() == gdk::InputSource::Touchscreen)
}

const LOGIN1: (&str, &str, &str) =("org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager");
const LOGOUT_PROMPT: (&str, &str, &str) = ("org.kde.LogoutPrompt", "/LogoutPrompt", "org.kde.LogoutPrompt");

/// KDE's logout screen with every choice (lock, sleep, restart, shut down, log out, ...): what Plasma's Ctrl+Alt+Del
/// ("Show Logout Screen") opens, `SessionManagement::requestLogoutPrompt` → `org.kde.LogoutPrompt.promptAll`
/// (plasma-workspace libkworkspace/sessionmanagement.cpp). Fire-and-forget.
fn show_logout_screen() {
    call(gio::BusType::Session, LOGOUT_PROMPT.0, LOGOUT_PROMPT.1, LOGOUT_PROMPT.2, "promptAll", None);
}

/// The D-Bus call behind each session / power button (fire-and-forget; errors go to stderr).
fn run_action(action: Action) {
    let (session, system) = (gio::BusType::Session, gio::BusType::System);
    match action {
        // the screen saver service of the session (KDE's kscreenlocker answers it)
        Action::Lock => lock_screen(|| {}),
        // KDE's own log-out confirmation
        Action::LogOut => call(session, LOGOUT_PROMPT.0, LOGOUT_PROMPT.1, LOGOUT_PROMPT.2, "promptLogout", None),
        Action::SaveSession => call(session, "org.kde.ksmserver", "/KSMServer", "org.kde.KSMServerInterface", "saveCurrentSession", None),
        // like Plasma 6: lock first, then ask the display manager to show its greeter on this seat
        Action::SwitchUser => lock_screen(move || {
            let seat = std::env::var("XDG_SEAT_PATH").unwrap_or_else(|_| "/org/freedesktop/DisplayManager/Seat0".to_string());
            call(system, "org.freedesktop.DisplayManager", &seat, "org.freedesktop.DisplayManager.Seat", "SwitchToGreeter", None);
        }),
        // systemd-logind's Manager.Suspend / Hibernate (interactive = false)
        Action::Sleep => call(system, LOGIN1.0, LOGIN1.1, LOGIN1.2, "Suspend", Some((false,).to_variant())),
        Action::Hibernate => call(system, LOGIN1.0, LOGIN1.1, LOGIN1.2, "Hibernate", Some((false,).to_variant())),
        Action::Restart => call(session, LOGOUT_PROMPT.0, LOGOUT_PROMPT.1, LOGOUT_PROMPT.2, "promptReboot", None),
        // KDE's own shut-down confirmation (the same prompt Plasma's menu raises).
        Action::ShutDown => call(session, LOGOUT_PROMPT.0, LOGOUT_PROMPT.1, LOGOUT_PROMPT.2, "promptShutDown", None),
    }
}

/// org.freedesktop.ScreenSaver.Lock(); `then` runs when the reply (or the error) came back.
fn lock_screen(then: impl FnOnce() + 'static) {
    call_then(gio::BusType::Session, "org.freedesktop.ScreenSaver", "/ScreenSaver", "org.freedesktop.ScreenSaver", "Lock", None, then);
}

/// Asks login1 whether the machine can hibernate and tells the window (a reply other than "yes", or an error, means no).
fn query_can_hibernate(state: &Rc<RefCell<State>>, area: &DrawingArea) {
    let connection = match gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("normandy-launcher: no system bus for CanHibernate: {e}");
            return;
        }
    };
    let (state, area) = (Rc::clone(state), area.clone());
    connection.call(
        Some(LOGIN1.0),
        LOGIN1.1,
        LOGIN1.2,
        "CanHibernate",
        None,
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
        move |reply| {
            let yes = match reply {
                Ok(v) => v.child_value(0).str() == Some("yes"),
                Err(e) => {
                    eprintln!("normandy-launcher: CanHibernate failed: {e}");
                    false
                }
            };
            state.borrow_mut().ui.can_hibernate = yes;
            area.queue_draw();
        },
    );
}

/// Starts an app, or opens a file or folder with its default handler, with the window's display launch context (so the
/// started program gets a startup notification / activation token).
fn launch(window: &ApplicationWindow, what: &Launch) {
    let context = WidgetExt::display(window).app_launch_context();
    own_scope_for_launched(&context);
    let result = match what {
        Launch::App(app) => {
            if let Some(id) = app.id() {
                register_app_use(&id);
            }
            app.launch(&[], Some(&context))
        }
        Launch::Uri(uri) => gio::AppInfo::launch_default_for_uri(uri, Some(&context)),
        Launch::Action { commandline, name } => {
            launch_command(window, commandline, name);
            return;
        }
    };
    if let Err(e) = result {
        eprintln!("normandy-launcher: could not launch: {e}");
    }
}

/// Moves each program `context` starts into a systemd scope of its own, as Kickoff and GNOME Shell do. Otherwise it stays in
/// the launcher's own unit: System Monitor then counts its memory and network traffic as the launcher's, and systemd stops
/// it along with the launcher when the launcher exits. A child the program forks before the move stays behind (the same
/// small race Kickoff has).
fn own_scope_for_launched(context: &impl IsA<gio::AppLaunchContext>) {
    context.as_ref().connect_launched(|_, info, platform_data| {
        // GIO's platform data is an a{sv} dictionary; "pid" is the started program's process id.
        let pid = glib::VariantDict::new(Some(platform_data)).lookup::<i32>("pid").ok().flatten();
        let Some(pid) = pid.and_then(|p| u32::try_from(p).ok()) else {
            return;
        };
        let unit = app_scope_name(info.id().as_deref(), &glib::uuid_string_random());
        let properties: Vec<(String, glib::Variant)> = vec![
            ("PIDs".into(), vec![pid].to_variant()),
            ("Description".into(), format!("Application launched by normandy-launcher: {}", info.name()).to_variant()),
            // Gone once its programs exit, failed or not, so failed scopes don't pile up.
            ("CollectMode".into(), "inactive-or-failed".to_variant()),
        ];
        let aux: Vec<(String, Vec<(String, glib::Variant)>)> = Vec::new();
        let parameters = (unit, "fail".to_string(), properties, aux).to_variant();
        call(gio::BusType::Session, "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", "StartTransientUnit", Some(parameters));
    });
}

/// A transient scope's name for a program started from `desktop_id` (`org.kde.dolphin.desktop`), Kickoff's pattern:
/// `app-<id>-<random>.scope`. Unit names allow only ASCII letters, digits and `:_.-`; anything else becomes `_`, and
/// `random` (a UUID) loses its dashes.
fn app_scope_name(desktop_id: Option<&str>, random: &str) -> String {
    let id = desktop_id.map(|d| d.strip_suffix(".desktop").unwrap_or(d)).filter(|d| !d.is_empty()).unwrap_or("normandy-launcher-child");
    let id: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || ":_.-".contains(c) { c } else { '_' }).collect();
    let random: String = random.chars().filter(char::is_ascii_hexdigit).collect();
    format!("app-{id}-{random}.scope")
}

/// Tells KDE's activity statistics an application was used (so Kickoff's History / Frequently Used pick it up), the way
/// Kickoff does (`ResourceInstance::notifyAccessed("applications:<id>", "org.kde.plasma.kicker")`): see `menu::report_launch`.
fn register_app_use(desktop_id: &str) {
    let (name, path, interface, method, parameters) = menu::report_launch_call(desktop_id);
    call(gio::BusType::Session, name, path, interface, method, Some(parameters));
}

/// An xdg-activation token from the window's display (None when the display gives none): runners that open a window pass it
/// on so the window may take the focus.
fn activation_token(window: &ApplicationWindow) -> Option<String> {
    let context = WidgetExt::display(window).app_launch_context();
    gio::prelude::AppLaunchContextExt::startup_notify_id(&context, None::<&gio::AppInfo>, &[]).map(|s| s.to_string()).filter(|s| !s.is_empty())
}

/// Runs the Exec line of a jump-list action (GIO drops the field codes).
fn launch_command(window: &ApplicationWindow, commandline: &str, name: &str) {
    let context = WidgetExt::display(window).app_launch_context();
    own_scope_for_launched(&context);
    match gio::AppInfo::create_from_commandline(commandline, Some(name), gio::AppInfoCreateFlags::NONE) {
        Ok(app) => {
            if let Err(e) = app.launch(&[], Some(&context)) {
                eprintln!("normandy-launcher: could not run the action: {e}");
            }
        }
        Err(e) => eprintln!("normandy-launcher: bad action command {commandline:?}: {e}"),
    }
}

/// A D-Bus method call whose reply is only logged if it is an error.
fn call(bus: gio::BusType, name: &str, path: &str, interface: &str, method: &str, parameters: Option<glib::Variant>) {
    call_then(bus, name, path, interface, method, parameters, || {});
}

/// Like `call`, and `then` runs once the reply (or the error, which is logged first) arrived.
fn call_then(bus: gio::BusType, name: &str, path: &str, interface: &str, method: &str, parameters: Option<glib::Variant>, then: impl FnOnce() + 'static) {
    let connection = match gio::bus_get_sync(bus, gio::Cancellable::NONE) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("normandy-launcher: no D-Bus connection for {method}: {e}");
            then();
            return;
        }
    };
    let what = format!("{interface}.{method}");
    connection.call(
        Some(name),
        path,
        interface,
        method,
        parameters.as_ref(),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
        move |reply| {
            if let Err(e) = reply {
                eprintln!("normandy-launcher: {what} failed: {e}");
            }
            then();
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::cairo::{Context, Format, ImageSurface};
    use normandy_common::draw;

    #[test]
    fn app_scope_names_follow_kickoff_and_stay_valid_unit_names() {
        let uuid = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0";
        assert_eq!(app_scope_name(Some("org.kde.dolphin.desktop"), uuid), "app-org.kde.dolphin-0f1e2d3c4b5a69788796a5b4c3d2e1f0.scope");
        assert_eq!(app_scope_name(Some("Prism.desktop"), uuid), "app-Prism-0f1e2d3c4b5a69788796a5b4c3d2e1f0.scope");
        // Characters systemd refuses in a unit name become '_'.
        assert_eq!(app_scope_name(Some("my app+1.desktop"), uuid), "app-my_app_1-0f1e2d3c4b5a69788796a5b4c3d2e1f0.scope");
        // A command or file with no desktop id still gets a name.
        assert_eq!(app_scope_name(None, uuid), "app-normandy-launcher-child-0f1e2d3c4b5a69788796a5b4c3d2e1f0.scope");
        assert_eq!(app_scope_name(Some(""), uuid), "app-normandy-launcher-child-0f1e2d3c4b5a69788796a5b4c3d2e1f0.scope");
    }

    /// This process's anonymous memory (RssAnon + VmSwap) in kB, after giving freed heap back (`malloc_trim`), so what is
    /// counted is memory still in use, not glibc keeping freed pages.
    fn anon_kb() -> i64 {
        return_heap_to_os();
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let field = |name: &str| -> i64 {
            status.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()).unwrap_or(0)
        };
        field("RssAnon:") + field("VmSwap:")
    }

    /// Runs GLib's pending idle work (an `IconTheme` may queue some that holds a reference to it).
    fn pump() {
        while glib::MainContext::default().iteration(false) {}
    }

    /// kB per call of `part`: 5 warm-up calls, then the growth over `n` calls divided by `n`.
    fn growth_per_call(n: i64, mut part: impl FnMut()) -> f64 {
        for _ in 0..5 {
            part();
            pump();
        }
        let before = anon_kb();
        for _ in 0..n {
            part();
            pump();
        }
        (anon_kb() - before) as f64 / n as f64
    }

    /// The bisection of the icon reload's memory growth (`Running::reload_icons`): each part alone, many times, and what it
    /// keeps per call (kB, after malloc_trim). Needs a display (the icon theme).
    /// `cargo test -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 reload_parts_growth`
    #[test]
    #[ignore]
    fn reload_parts_growth() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let theme = settings.icon_theme.clone();
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.geo = Geo::with_extras(&layout::Metrics::reference(), 388.0, 64.0);
        let n = 30;
        // the device scale `prewarm` draws at (2 on the owner's screen); NORMANDY_PROBE_SCALE=1 for scale 1
        let scale: f64 = std::env::var("NORMANDY_PROBE_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(2.0);
        println!("drawing at scale {scale}");
        let render_all = |ui: &mut view::Ui, icons: &view::Icons| {
            let surface = ImageSurface::create(Format::ARgb32, (ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32).unwrap();
            surface.set_device_scale(scale, scale);
            let cr = Context::new(&surface).unwrap();
            for mode in Mode::ALL {
                ui.mode = mode;
                let layout = ui.layout();
                view::render(&cr, ui, &layout, icons, &settings.font_family, scale);
            }
        };
        let mut report = Vec::new();
        report.push(("kde_settings::load", growth_per_call(n, || drop(kde_settings::load()))));
        report.push(("Icons::new (no lookups)", growth_per_call(n, || drop(view::Icons::new(&theme)))));
        {
            let icons = view::Icons::new(&theme);
            report.push(("render all modes, same Icons (prewarm, warm)", growth_per_call(n, || render_all(&mut ui, &icons))));
        }
        report.push(("Icons::new + render all modes", growth_per_call(n, || render_all(&mut ui, &view::Icons::new(&theme)))));
        {
            let icons = view::Icons::new(&theme);
            report.push(("Icons::reload only (no render)", growth_per_call(n, || icons.reload(&theme))));
            // the live launcher grew only with a pause between reloads (reload-leak-test.sh sleeps 1 s): the same here
            let slow = |part: &mut dyn FnMut()| {
                part();
                for _ in 0..10 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    pump();
                }
            };
            report.push(("Icons::reload only, 1 s apart", growth_per_call(15, || slow(&mut || icons.reload(&theme)))));
            report.push(("Icons::reload + has_icon, 1 s apart", growth_per_call(15, || slow(&mut || {
                icons.reload(&theme);
                let _ = icons.named_for_test("firefox", 48);
            }))));
            report.push(("Icons::reload + render all modes, 1 s apart", growth_per_call(15, || slow(&mut || {
                icons.reload(&theme);
                render_all(&mut ui, &icons);
            }))));
            for calls in [30, 90] {
                let label: &'static str = Box::leak(format!("Icons::reload + render all modes, {calls} calls").into_boxed_str());
                report.push((label, growth_per_call(calls, || {
                    icons.reload(&theme);
                    render_all(&mut ui, &icons);
                })));
            }
        }
        report.push(("Data::load", growth_per_call(n, || drop(Data::load()))));
        report.push(("search::discover_runners", growth_per_call(n, || drop(search::discover_runners()))));
        report.push(("menu::Ctx::probe", growth_per_call(n, || drop(menu::Ctx::probe()))));
        for (part, kb) in &report {
            println!("{part:50} {kb:9.1} kB per call ({:.2} MiB)", kb / 1024.0);
        }
        // is the replaced icon theme freed?
        let icons = view::Icons::new(&theme);
        render_all(&mut ui, &icons);
        let (old_theme, pixbufs) = icons.parts_for_test();
        let (weak_theme, weak_pixbuf) = (old_theme.downgrade(), pixbufs.first().map(|p| p.downgrade()));
        drop((old_theme, pixbufs, icons));
        pump();
        println!("old IconTheme freed: {}, old pixbuf freed: {:?}", weak_theme.upgrade().is_none(), weak_pixbuf.map(|w| w.upgrade().is_none()));
    }

    /// Why does GIO's `AppInfoMonitor` fire about once a minute with no application changed? Listens to it for
    /// NORMANDY_WATCH_SECS (default 180) seconds and, twice a second, compares the mtimes of what GLib's desktop-file code
    /// watches (every XDG data dir's applications/, or the parent of a missing one; the XDG config dirs, for mimeapps.list)
    /// and of every top-level entry in them, printing both on one clock. Read-only.
    /// `cargo test -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 watch_app_info_monitor`
    #[test]
    #[ignore]
    fn watch_app_info_monitor() {
        use std::path::PathBuf;
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        let split = |var: &str, default: &str| std::env::var(var).unwrap_or_else(|_| default.into()).split(':').map(PathBuf::from).collect::<Vec<_>>();
        let mut watched: Vec<PathBuf> = Vec::new();
        for data in std::iter::once(home.join(".local/share")).chain(split("XDG_DATA_DIRS", "/usr/local/share:/usr/share")) {
            let apps = data.join("applications");
            watched.push(if apps.is_dir() { apps } else { data });
        }
        watched.push(home.join(".config"));
        watched.extend(split("XDG_CONFIG_DIRS", "/etc/xdg"));
        let stamp = || chrono_like_now();
        let snapshot = |watched: &[PathBuf]| -> std::collections::BTreeMap<PathBuf, Option<std::time::SystemTime>> {
            let mut m = std::collections::BTreeMap::new();
            for w in watched {
                m.insert(w.clone(), std::fs::metadata(w).and_then(|md| md.modified()).ok());
                for e in std::fs::read_dir(w).into_iter().flatten().flatten() {
                    m.insert(e.path(), std::fs::symlink_metadata(e.path()).and_then(|md| md.modified()).ok());
                }
            }
            m
        };
        println!("watched:");
        for w in &watched {
            println!("  {}{}", w.display(), if w.exists() { "" } else { " (missing)" });
        }
        let main_loop = glib::MainLoop::new(None, false);
        let _ = gio::AppInfo::all(); // GLib only reports changes after the list was read
        let monitor = gio::AppInfoMonitor::get();
        let fired = Rc::new(Cell::new(0));
        {
            let fired = Rc::clone(&fired);
            monitor.connect_changed(move |_| {
                fired.set(fired.get() + 1);
                println!("{} AppInfoMonitor changed", stamp());
                let _ = gio::AppInfo::all();
            });
        }
        let last = RefCell::new(snapshot(&watched));
        glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            let now = snapshot(&watched);
            let old = last.replace(now.clone());
            for (p, t) in &now {
                match old.get(p) {
                    None => println!("{}   created  {}", stamp(), p.display()),
                    Some(o) if o != t => println!("{}   modified {}", stamp(), p.display()),
                    _ => {}
                }
            }
            for p in old.keys().filter(|p| !now.contains_key(*p)) {
                println!("{}   gone     {}", stamp(), p.display());
            }
            glib::ControlFlow::Continue
        });
        let secs = std::env::var("NORMANDY_WATCH_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(180);
        {
            let main_loop = main_loop.clone();
            glib::timeout_add_seconds_local_once(secs, move || main_loop.quit());
        }
        main_loop.run();
        println!("AppInfoMonitor fired {} times in {secs} s", fired.get());
    }

    /// The wall clock as HH:MM:SS.mmm (UTC) for the watch log.
    fn chrono_like_now() -> String {
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
        let s = ms / 1000;
        format!("{:02}:{:02}:{:02}.{:03} UTC", (s / 3600) % 24, (s / 60) % 60, s % 60, ms % 1000)
    }

    /// The regression test of the reload leak: 20 icon reloads (`Icons::reload`, what `Running::reload_icons` does), each
    /// followed by a drawing of every mode (what `prewarm` does), keep less than 4 MiB in all (after malloc_trim). With a
    /// new `Icons` per reload (the code before 2026-11-21) they kept ~14.5 MiB EACH (~290 MiB). What stays now is bounded
    /// heap settling, not a leak: ~42 kB per call over 30 calls, ~6 kB per call over 90 (`reload_parts_growth`). Needs a display.
    /// `cargo test -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 icon_reloads_do_not_leak`
    #[test]
    #[ignore]
    fn icon_reloads_do_not_leak() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.geo = Geo::with_extras(&layout::Metrics::reference(), 388.0, 64.0);
        let icons = view::Icons::new(&settings.icon_theme);
        let mut reload_and_draw = || {
            icons.reload(&settings.icon_theme);
            let surface = ImageSurface::create(Format::ARgb32, ui.geo.sheet_w, ui.geo.sheet_h).unwrap();
            let cr = Context::new(&surface).unwrap();
            for mode in Mode::ALL {
                ui.mode = mode;
                let layout = ui.layout();
                view::render(&cr, &ui, &layout, &icons, &settings.font_family, 1.0);
            }
        };
        let per_reload = growth_per_call(20, &mut reload_and_draw);
        println!("{per_reload:.1} kB kept per reload");
        assert!(per_reload * 20.0 < 4096.0, "20 reloads kept {:.1} MiB", per_reload * 20.0 / 1024.0);
    }

    /// A reload still sees the icon files as they are now: an icon whose file is changed, and an icon whose file appears
    /// after the first lookup (a newly installed application), both show after `Icons::reload`. The theme is a tiny one in
    /// scratch/icon-reload-test/ (made here; the "new" file is moved aside and back, never deleted). Needs a display.
    /// `cargo test -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 a_reload_sees_changed_and_new_icon_files`
    #[test]
    #[ignore]
    fn a_reload_sees_changed_and_new_icon_files() {
        gtk::init().expect("GTK needs a display for the icon theme");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/icon-reload-test");
        let dir = root.join("NormandyReloadTest/apps/scalable");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            root.join("NormandyReloadTest/index.theme"),
            "[Icon Theme]\nName=NormandyReloadTest\nDirectories=apps/scalable\n\n[apps/scalable]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n",
        )
        .unwrap();
        let svg = |rgb: &str| format!("<svg xmlns='http://www.w3.org/2000/svg' width='48' height='48'><rect width='48' height='48' fill='#{rgb}'/></svg>");
        let (changed, new, aside) = (dir.join("normandy-probe-changed.svg"), dir.join("normandy-probe-new.svg"), root.join("normandy-probe-new.svg.aside"));
        std::fs::write(&changed, svg("ff0000")).unwrap();
        std::fs::write(&aside, svg("00ff00")).unwrap();
        if new.exists() {
            std::fs::rename(&new, &aside).unwrap();
        }
        let red_of = |p: &gdk_pixbuf::Pixbuf| p.read_pixel_bytes()[0];
        let icons = view::Icons::new("NormandyReloadTest");
        icons.parts_for_test().0.add_search_path(&root);
        assert_eq!(icons.named_for_test("normandy-probe-changed", 48).map(|p| red_of(&p)), Some(255), "red at first");
        assert!(icons.named_for_test("normandy-probe-new", 48).is_none(), "the new icon is not there yet");
        std::fs::write(&changed, svg("0000ff")).unwrap();
        std::fs::rename(&aside, &new).unwrap();
        icons.reload("NormandyReloadTest");
        assert_eq!(icons.named_for_test("normandy-probe-changed", 48).map(|p| red_of(&p)), Some(0), "blue after the reload");
        assert!(icons.named_for_test("normandy-probe-new", 48).is_some(), "the new icon shows after the reload");
        // the search path GTK started with is kept (the reload sets it to itself)
        assert!(icons.parts_for_test().0.search_path().contains(&root));
    }

    /// The sheet drawn at device `scale` into a fresh surface, as bytes (for comparing two drawings).
    fn sheet_bytes(ui: &view::Ui, icons: &view::Icons, font: &str, scale: f64) -> Vec<u8> {
        let (w, h) = ((ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32);
        let mut surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
        surface.set_device_scale(scale, scale);
        {
            let cr = Context::new(&surface).unwrap();
            view::render(&cr, ui, &ui.layout(), icons, font, scale);
        }
        surface.flush();
        let bytes = surface.data().unwrap().to_vec();
        bytes
    }

    /// `idle = trim`'s drop and the opening's decoding, with the real icons (`Running::trim`, `start_warm`, `warm_tick`):
    /// the drop keeps the lists and empties the icon cache; a sheet drawn while deferred lacks the tile icons; once the
    /// visible set (`warm::visible_wants`) is decoded, the sheet drawn STILL deferred is byte for byte the one drawn before
    /// the drop (so the visible set is exactly what the drawing asks for: a miss would leave a tile blank), in every tab,
    /// at the owner's 2x. Needs a display.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 a_reshow_after_the_drop_draws_the_same_sheet`
    #[test]
    #[ignore]
    fn a_reshow_after_the_drop_draws_the_same_sheet() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let font = settings.font_family.clone();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.geo = Geo::with_extras(&layout::Metrics::reference(), 388.0, 64.0);
        ui.refresh_order();
        let scale = 2.0;
        assert!(!ui.data.pins.is_empty() && !ui.data.apps.is_empty(), "needs pins and apps");
        // the drop `Running::trim` ships (pixels only) and the full reload
        for (mode, pixels_only) in Mode::ALL.into_iter().flat_map(|m| [(m, true), (m, false)]) {
            ui.mode = mode;
            let before = sheet_bytes(&ui, &icons, &font, scale);
            let (signature, pin_ids) = (ui.data.signature(), ui.data.pin_ids.clone());
            assert!(icons.cached() > 0, "{mode:?}: the drawing cached its icons");
            if pixels_only {
                icons.drop_pixels();
            } else {
                icons.reload(&settings.icon_theme);
            }
            let surfaces = draw::drop_unused_scaled_surfaces();
            pump();
            assert_eq!(icons.cached(), 0, "{mode:?}: no icon left");
            assert_eq!((ui.data.signature(), &ui.data.pin_ids), (signature, &pin_ids), "{mode:?}: the lists are kept");
            // the opening: deferred, then the visible set decoded in budgeted batches
            icons.set_defer(true);
            let blank = sheet_bytes(&ui, &icons, &font, scale);
            assert_ne!(blank, before, "{mode:?}: drawn without the tile icons while deferred");
            let layout = ui.layout();
            let wants = warm::visible_wants(&ui, &layout, scale);
            let t0 = std::time::Instant::now();
            let mut frames = 0;
            loop {
                let pending = warm::pending(&ui, &layout, &icons, scale);
                if pending.is_empty() {
                    break;
                }
                let started = std::time::Instant::now();
                warm::step(&pending, warm::BUDGET_MS, &mut || started.elapsed().as_secs_f64() * 1000.0, &mut |w| icons.decode(w));
                frames += 1;
            }
            let drop = if pixels_only { "drop_pixels" } else { "reload" };
            println!("{mode:?} after {drop}: {} visible icons decoded in {frames} frames, {:.1} ms; {surfaces} scaled surfaces dropped", wants.len(), t0.elapsed().as_secs_f64() * 1000.0);
            assert!(surfaces > 0, "{mode:?}: the freed pixbufs' surfaces went");
            let warmed = sheet_bytes(&ui, &icons, &font, scale);
            assert!(warmed == before, "{mode:?}: the re-shown sheet (still deferred) is the one before the drop");
            icons.set_defer(false);
            assert!(sheet_bytes(&ui, &icons, &font, scale) == before, "{mode:?}: and the same with decoding allowed again");
        }
    }

    /// What the opening's decoding costs with the real icons at the owner's 2x, after each of the two possible drops
    /// (printed, nothing asserted): `Icons::reload` (pixbufs AND the theme index) and `Icons::drop_pixels` (pixbufs only).
    /// For each: the anonymous memory after the drop, one deferred drawing of the Search sheet (the first frame's cost: the
    /// power buttons' and the wheel's named icons are not deferred), the first decode (after `reload`, GTK reads the theme's
    /// index again: one step that cannot be split) and the others. Needs a display.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 warm_costs`
    #[test]
    #[ignore]
    fn warm_costs() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let font = settings.font_family.clone();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        // the owner's launcher.conf: scale 0.75 and the pins at size level 1 (the live log's "icon sizes pins 1")
        let conf = std::fs::read_to_string(config_path()).unwrap_or_default();
        let m = layout::Metrics::reference().with_sizes(view::sizes_from_conf(&conf));
        ui.geo = Geo::with_extras(&m, 388.0, 64.0);
        ui.refresh_order();
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
        for (kind, round) in [("reload", 0), ("pixels", 0), ("reload", 1), ("pixels", 1)] {
            // every mode drawn first, as `prewarm` does: the theme index and the icons are all there
            for mode in Mode::ALL {
                ui.mode = mode;
                let _ = sheet_bytes(&ui, &icons, &font, 2.0);
            }
            ui.mode = Mode::Search;
            let filled = anon_kb();
            if kind == "reload" {
                icons.reload(&settings.icon_theme);
            } else {
                icons.drop_pixels();
            }
            draw::drop_unused_scaled_surfaces();
            pump();
            let dropped = anon_kb();
            icons.set_defer(true);
            let t = std::time::Instant::now();
            let _ = sheet_bytes(&ui, &icons, &font, 2.0);
            let deferred_draw = ms(t);
            let wants = warm::pending(&ui, &ui.layout(), &icons, 2.0);
            let times: Vec<f64> = wants
                .iter()
                .map(|w| {
                    let t = std::time::Instant::now();
                    icons.decode(w);
                    ms(t)
                })
                .collect();
            icons.set_defer(false);
            let t = std::time::Instant::now();
            let _ = sheet_bytes(&ui, &icons, &font, 2.0);
            let full_draw = ms(t);
            println!(
                "{kind} #{round}: anon {} -> {} kB ({:+.1} MiB); deferred Search draw {deferred_draw:.1} ms; {} pins: first decode {:.1} ms, the other {} {:.1} ms (longest {:.1}); full draw after {full_draw:.1} ms",
                filled,
                dropped,
                (dropped - filled) as f64 / 1024.0,
                wants.len(),
                times.first().copied().unwrap_or(0.0),
                times.len().saturating_sub(1),
                times.iter().skip(1).sum::<f64>(),
                times.iter().skip(1).cloned().fold(0.0, f64::max)
            );
        }
    }

    /// The icon part of `reload_parts_growth` split further: looking icons up in a new theme, loading the files as pixbufs,
    /// and scaling fresh pixbufs through the shared surface cache (`draw::scaled_surface`).
    /// `cargo test -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 icon_parts_growth`
    #[test]
    #[ignore]
    fn icon_parts_growth() {
        use gdk_pixbuf::Pixbuf;
        gtk::init().expect("GTK needs a display for the icon theme");
        let theme = kde_settings::load().icon_theme;
        let data = Data::load();
        let gicons: Vec<gio::Icon> = data.pins.iter().chain(data.apps.iter()).filter_map(|e| e.icon.clone()).chain(data.files.iter().filter_map(|f| f.icon.clone())).collect();
        let px = 48;
        let new_theme = || {
            let t = gtk::IconTheme::new();
            t.set_theme_name(Some(&theme));
            t
        };
        let lookup_all = |t: &gtk::IconTheme| -> Vec<std::path::PathBuf> {
            gicons
                .iter()
                .filter_map(|i| t.lookup_by_gicon(&normandy_common::icons::with_kde_fallbacks(i), px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty()).file().and_then(|f| f.path()))
                .collect()
        };
        let paths = lookup_all(&new_theme());
        let svgs = paths.iter().filter(|p| p.extension().is_some_and(|e| e == "svg" || e == "svgz")).count();
        println!("{} icons, {} files, {svgs} of them SVG", gicons.len(), paths.len());
        let load = |paths: &[std::path::PathBuf]| -> Vec<Pixbuf> { paths.iter().filter_map(|p| Pixbuf::from_file_at_size(p, px, px).ok()).collect() };
        let n = 20;
        let mut report = Vec::new();
        report.push(("new IconTheme + has_icon(one name)", growth_per_call(n, || {
            let _ = new_theme().has_icon("firefox");
        })));
        for other in ["breeze", "hicolor", "Papirus-Dark"] {
            let named = |name: &str| {
                let t = gtk::IconTheme::new();
                t.set_theme_name(Some(name));
                t.has_icon("firefox")
            };
            let label: &'static str = Box::leak(format!("new IconTheme({other}) + has_icon").into_boxed_str());
            report.push((label, growth_per_call(n, || {
                let _ = named(other);
            })));
        }
        {
            let same = new_theme();
            let mut flip = false;
            report.push(("same IconTheme, name flipped to hicolor and back + has_icon", growth_per_call(n, || {
                flip = !flip;
                same.set_theme_name(Some(if flip { "hicolor" } else { &theme }));
                same.has_icon("firefox");
            })));
        }
        report.push(("new IconTheme + lookup_icon(one name)", growth_per_call(n, || drop(new_theme().lookup_icon("firefox", &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty())))));
        report.push(("new IconTheme + lookup all", growth_per_call(n, || drop(lookup_all(&new_theme())))));
        {
            let same = new_theme();
            report.push(("same IconTheme, lookup all", growth_per_call(n, || drop(lookup_all(&same)))));
        }
        report.push(("load all files as pixbufs", growth_per_call(n, || drop(load(&paths)))));
        let pixbufs = load(&paths);
        report.push(("scaled_surface, same pixbufs", growth_per_call(n, || pixbufs.iter().for_each(|p| drop(draw::scaled_surface(p, px, px))))));
        report.push(("load + scaled_surface, fresh pixbufs", growth_per_call(n, || load(&paths).iter().for_each(|p| drop(draw::scaled_surface(p, px, px))))));
        for (part, kb) in &report {
            println!("{part:50} {kb:9.1} kB per call ({:.2} MiB)", kb / 1024.0);
        }
    }

    #[test]
    fn the_menu_key_and_shift_f10_open_the_menu() {
        let none = gdk::ModifierType::empty();
        assert!(is_menu_key(gdk::Key::Menu, none));
        assert!(is_menu_key(gdk::Key::Menu, gdk::ModifierType::SHIFT_MASK));
        assert!(is_menu_key(gdk::Key::F10, gdk::ModifierType::SHIFT_MASK));
        assert!(!is_menu_key(gdk::Key::F10, none), "F10 alone is not the menu key");
        assert!(!is_menu_key(gdk::Key::a, gdk::ModifierType::SHIFT_MASK));
        assert!(!is_menu_key(gdk::Key::Escape, none));
    }

    #[test]
    fn the_keyboard_is_asked_for_only_while_shown_and_never_exclusively() {
        assert_eq!(keyboard_mode(true), KeyboardMode::OnDemand, "not Exclusive: KWin then refuses a panel menu's popup grab");
        assert_eq!(keyboard_mode(false), KeyboardMode::None);
    }

    #[test]
    fn a_dismiss_only_counts_once_the_launcher_has_been_shown_for_a_moment() {
        let ms = std::time::Duration::from_millis;
        assert!(!dismiss_allowed(None), "never shown: nothing to hide");
        assert!(!dismiss_allowed(Some(ms(0))), "KWin's windows during the opening are not another window taking over");
        assert!(!dismiss_allowed(Some(ms(499))));
        assert!(dismiss_allowed(Some(ms(500))));
        assert!(dismiss_allowed(Some(ms(60_000))));
    }

    #[test]
    fn our_own_panels_join_kwins_and_each_list_is_replaced_on_its_own() {
        let kwin = parse_panels("eDP-1\u{1f}0\u{1f}760\u{1f}1280\u{1f}40");
        let ours = parse_panels("eDP-1\u{1f}0\u{1f}0\u{1f}1280\u{1f}30\u{1e}eDP-1\u{1f}1228\u{1f}250\u{1f}52\u{1f}300");
        PANELS.with(|p| *p.borrow_mut() = kwin.clone());
        OWN_PANELS.with(|p| *p.borrow_mut() = ours.clone());
        assert_eq!(all_panels().len(), 3, "KWin's one and our two");
        // a new KWin list does not drop ours, and an empty one of ours does not drop KWin's
        PANELS.with(|p| *p.borrow_mut() = Vec::new());
        assert_eq!(all_panels(), ours);
        PANELS.with(|p| *p.borrow_mut() = kwin.clone());
        OWN_PANELS.with(|p| *p.borrow_mut() = Vec::new());
        assert_eq!(all_panels(), kwin);
        // both lists cut holes on the same output
        OWN_PANELS.with(|p| *p.borrow_mut() = ours);
        let holes = panel_holes(&all_panels(), "eDP-1", (0, 0), (1280, 800));
        assert_eq!(holes.len(), 3);
        assert!(CONTROL_XML.contains("<method name='SetOwnPanels'><arg type='s' name='panels' direction='in'/></method>"));
        PANELS.with(|p| p.borrow_mut().clear());
        OWN_PANELS.with(|p| p.borrow_mut().clear());
    }

    #[test]
    fn a_set_panels_payload_is_parsed_and_damaged_records_are_skipped() {
        let payload = "eDP-1\u{1f}0\u{1f}760\u{1f}1280\u{1f}40\u{1e}eDP-1\u{1f}1228\u{1f}127\u{1f}52\u{1f}322\u{1e}bad\u{1f}x\u{1e}\u{1f}1\u{1f}1\u{1f}1\u{1f}1\u{1e}HDMI-A-1\u{1f}0\u{1f}0\u{1f}0\u{1f}30";
        let panels = parse_panels(payload);
        assert_eq!(
            panels,
            vec![
                PanelRect { output: "eDP-1".into(), x: 0, y: 760, w: 1280, h: 40 },
                PanelRect { output: "eDP-1".into(), x: 1228, y: 127, w: 52, h: 322 },
            ],
            "a record without numbers, without an output, or without a size makes no hole"
        );
        assert!(parse_panels("").is_empty(), "no panels at all");
    }

    #[test]
    fn panels_become_holes_on_their_own_output_only_and_are_clipped_to_the_surface() {
        let panels = vec![
            PanelRect { output: "eDP-1".into(), x: 0, y: 760, w: 1280, h: 40 },
            PanelRect { output: "eDP-1".into(), x: 1228, y: 127, w: 52, h: 322 },
            PanelRect { output: "HDMI-A-1".into(), x: 1280, y: 0, w: 1920, h: 30 },
        ];
        // the laptop screen at the origin: both its panels, the other output's panel is not a hole here
        assert_eq!(panel_holes(&panels, "eDP-1", (0, 0), (1280, 800)), vec![(0, 760, 1280, 40), (1228, 127, 52, 322)]);
        // the second output starts at x = 1280: its panel is at the surface's top
        assert_eq!(panel_holes(&panels, "HDMI-A-1", (1280, 0), (1920, 1080)), vec![(0, 0, 1920, 30)]);
        // a surface smaller than the panel (or partly off it) is clipped, one wholly outside it gives nothing
        assert_eq!(panel_holes(&panels, "eDP-1", (0, 0), (1000, 780)), vec![(0, 760, 1000, 20)]);
        assert!(panel_holes(&panels, "eDP-1", (0, 0), (1000, 500)).is_empty());
        assert!(panel_holes(&[], "eDP-1", (0, 0), (1280, 800)).is_empty());
    }

    #[test]
    fn a_small_allocation_never_caps_the_sheet() {
        // the monitor wins over whatever the surface got
        assert_eq!(cap_from(Some((1280.0, 800.0)), (200.0, 200.0)), Some((1280.0, 800.0)));
        // no monitor: a 200 x 200 allocation (the compositor left the surface tiny) is not a cap, so `geo_for` uses the
        // smallest monitor instead and the sheet keeps its size
        assert_eq!(cap_from(None, (200.0, 200.0)), None);
    }

    #[test]
    fn the_width_config_is_parsed() {
        assert_eq!(width_from_conf(""), None);
        assert_eq!(width_from_conf("width = 1100"), Some(1100.0));
        assert_eq!(width_from_conf("backing = blur\n  width=  950.5 # wider"), Some(950.5));
        assert_eq!(width_from_conf("# width = 1100"), None, "a commented line is ignored");
        assert_eq!(width_from_conf("width = wide"), None, "a bad value counts as missing");
        assert_eq!(width_from_conf("width = -3\nwidth = 0"), None, "only a positive width");
        assert_eq!(width_from_conf("width = 1000\nwidth = x"), Some(1000.0), "a bad later line does not undo a good one");
        assert_eq!(width_from_conf("width = 1000\nwidth = 1200"), Some(1200.0), "the last good line wins");
        assert_eq!(width_from_conf("widths = 1000"), None, "only the key `width` counts");
    }

    #[test]
    fn the_height_config_is_parsed_and_rewritten_apart_from_the_width() {
        assert_eq!(height_from_conf(""), None);
        assert_eq!(height_from_conf("height = 800"), Some(800.0));
        assert_eq!(height_from_conf("width = 1100\nheight=  760.5 # taller"), Some(760.5));
        assert_eq!(height_from_conf("# height = 800"), None, "a commented line is ignored");
        assert_eq!(height_from_conf("height = tall\nwidth = 900"), None, "a bad value counts as missing; width is not height");
        assert_eq!(height_from_conf("height = 700\nheight = x"), Some(700.0), "a bad later line does not undo a good one");
        assert_eq!(width_from_conf("height = 800"), None, "only the key `width` counts for the width");
        assert_eq!(with_height_line("", 800), "height = 800\n");
        assert_eq!(with_height_line("backdrop = none\nwidth = 900\n", 800), "backdrop = none\nwidth = 900\nheight = 800\n", "appended after the others, which are kept");
        assert_eq!(with_height_line("a = 1\nheight = 700\nwidth = 900\nheight=5", 800), "a = 1\nheight = 800\nwidth = 900\n", "replaced where it was, duplicates go");
        assert_eq!(with_height_line("# height = 1\n", 800), "# height = 1\nheight = 800\n", "a commented height line is kept as it is");
        assert_eq!(with_width_line(&with_height_line("width = 900\n", 800), 1000), "width = 1000\nheight = 800\n", "writing one leaves the other");
    }

    #[test]
    fn the_scale_config_is_parsed_and_kept_in_range() {
        assert_eq!(scale_from_conf(""), UI_SCALE_DEFAULT, "no line: the compact default");
        assert!(UI_SCALE_DEFAULT < 1.0, "smaller than Kickoff's sizes by default");
        assert_eq!(scale_from_conf("scale = 1"), 1.0, "Kickoff's sizes back");
        assert_eq!(scale_from_conf("width = 900\nscale=0.6 # small"), 0.6);
        assert_eq!(scale_from_conf("# scale = 0.5"), UI_SCALE_DEFAULT, "a commented line is ignored");
        assert_eq!(scale_from_conf("scale = big"), UI_SCALE_DEFAULT, "a bad value keeps the default");
        assert_eq!(scale_from_conf("scale = 0.01"), UI_SCALE_RANGE.0, "too small is clamped");
        assert_eq!(scale_from_conf("scale = 9"), UI_SCALE_RANGE.1, "too big is clamped");
        // the text and the whole sheet shrink together with it (every size derives from the font)
        let settings = KdeSettings::default();
        let (full, compact) = (geo_for(&settings, 1.0, None, None, Some((3840.0, 2160.0)), layout::PowerUi::DEFAULT, layout::Sizes::default()), geo_for(&settings, 0.75, None, None, Some((3840.0, 2160.0)), layout::PowerUi::DEFAULT, layout::Sizes::default()));
        assert!((compact.m.font_px / full.m.font_px - 0.75).abs() < 1e-9, "the font");
        assert!((compact.sheet_w as f64 / full.sheet_w as f64 - 0.75).abs() < 0.01, "the sheet width");
        // ... except the PINNED tiles, which stay at Kickoff's sizes; the Apps grid shrinks with everything else
        assert_eq!(compact.pin_tile, full.pin_tile, "pins at Kickoff's size");
        assert_eq!((compact.cell, compact.pin_tile.icon, compact.pin_tile.font_px), (full.cell, 48.0, full.m.font_px));
        assert!((compact.app_tile.cell / full.app_tile.cell - 0.75).abs() < 0.01, "the Apps grid's tiles are compact");
        assert!(compact.app_grid.cols > compact.tile_grid.cols, "so more apps fit across than pins");
        println!("compact: pin area {:.0} x {:.0}, tile {:.0}, {} tiles across", compact.pin_view.w, compact.pin_view.h, compact.cell, compact.tile_grid.cols);
        assert!(compact.pin_view.h >= compact.cell, "at least one whole row of pins shows ({} < {})", compact.pin_view.h, compact.cell);
        // ... except the search results' text, which stays at the system's sizes, in cards tall enough for it
        assert_eq!((compact.hit_font_px, compact.hit_small_px), (full.m.font_px, full.m.small_px), "results at the system font");
        assert!(compact.hit_grid.cell_h >= compact.hit_line_h + 2.0 * compact.hit_small_line_h, "the cards fit the text");
        assert_eq!((full.hit_font_px, full.hit_small_px), (full.m.font_px, full.m.small_px), "scale 1 unchanged");
    }

    #[test]
    fn only_the_width_line_is_rewritten() {
        assert_eq!(with_width_line("", 1000), "width = 1000\n", "an empty file gets the line");
        assert_eq!(with_width_line("backing = blur\n# note\n", 1000), "backing = blur\n# note\nwidth = 1000\n", "appended, the rest kept");
        assert_eq!(with_width_line("a = 1\nwidth = 900\nb = 2", 1000), "a = 1\nwidth = 1000\nb = 2\n", "replaced where it was");
        assert_eq!(with_width_line("width = 1\nx = y\nwidth=2", 1000), "width = 1000\nx = y\n", "duplicates go");
        assert_eq!(with_width_line("# width = 1\n", 1000), "# width = 1\nwidth = 1000\n", "a commented width line is kept as it is");
    }

    #[test]
    fn the_amalgam_mode_line_is_written_without_touching_the_rest() {
        let conf = "width = 1125\nheight = 931\n";
        assert_eq!(with_text_line(conf, "amalgam_mode", "fuzzy"), "width = 1125\nheight = 931\namalgam_mode = fuzzy\n");
        let again = with_text_line(&with_text_line(conf, "amalgam_mode", "fuzzy"), "amalgam_mode", "both");
        assert_eq!(again, "width = 1125\nheight = 931\namalgam_mode = both\n", "replaced where it was");
        assert_eq!(view::ams_mode_from_conf(&again), search::AmsMode::Both, "and read back");
        assert_eq!(width_from_conf(&again), Some(1125.0));
        assert_eq!(with_line(conf, "width", 900), with_text_line(conf, "width", "900"), "the number writer is the text writer");
    }

    #[test]
    fn the_file_search_lines_are_written_and_read_back() {
        let conf = "width = 1125\n# my note\namalgam_mode = fuzzy\n";
        assert_eq!(view::file_search_from_conf(conf).0, search::FileSearch::default(), "no lines: prompt and /");
        let written = with_text_line(&with_text_line(conf, "search_files", search::SearchFiles::Always.as_str()), "files_prefix", "f");
        assert_eq!(written, "width = 1125\n# my note\namalgam_mode = fuzzy\nsearch_files = always\nfiles_prefix = f\n");
        let (fs, invalid) = view::file_search_from_conf(&written);
        assert_eq!((fs.when, fs.prefix.as_str(), invalid.len()), (search::SearchFiles::Always, "f", 0), "read back");
        let again = with_text_line(&with_text_line(&written, "search_files", "prompt"), "files_prefix", "//");
        assert_eq!(again, "width = 1125\n# my note\namalgam_mode = fuzzy\nsearch_files = prompt\nfiles_prefix = //\n", "replaced where they were");
        assert_eq!(view::file_search_from_conf(&again).0, search::FileSearch { when: search::SearchFiles::Prompt, prefix: "//".into() });
        assert_eq!(view::ams_mode_from_conf(&again), search::AmsMode::Fuzzy, "the rest untouched");
    }

    #[test]
    fn the_size_levels_are_read_and_written_without_touching_the_rest() {
        let conf = "width = 1125\n# my note\namalgam_mode = fuzzy\n";
        assert_eq!(view::sizes_from_conf(conf), layout::Sizes::default(), "no lines: the default level 3 everywhere (today's sizes)");
        let written = with_sizes_lines(conf, layout::Sizes { pins: 3, apps: 0, files: 8 });
        assert_eq!(
            written,
            "width = 1125\n# my note\namalgam_mode = fuzzy\nsize_pins = 3\nsize_apps = 0\nsize_files = 8\nsize_scale = 9\n",
            "appended, the rest kept"
        );
        assert_eq!(view::sizes_from_conf(&written), layout::Sizes { pins: 3, apps: 0, files: 8 }, "0 is a level, not a missing value");
        let again = with_sizes_lines(&written, layout::Sizes { pins: 3, apps: 5, files: 8 });
        assert_eq!(again, "width = 1125\n# my note\namalgam_mode = fuzzy\nsize_pins = 3\nsize_apps = 5\nsize_files = 8\nsize_scale = 9\n", "replaced where they were");
        assert_eq!(view::ams_mode_from_conf(&again), search::AmsMode::Fuzzy);
        assert_eq!(width_from_conf(&again), Some(1125.0));
        for bad in ["size_pins = 9", "size_pins = -1", "size_pins = big", "size_pins ="] {
            assert_eq!(view::sizes_from_conf(&format!("size_scale = 9\n{bad}")).pins, layout::SIZE_DEFAULT, "{bad:?} is ignored");
        }
        assert_eq!(view::sizes_from_conf("size_scale = 9\nsize_pins = 0\nsize_pins = 9\n").pins, 0, "the last VALID line wins");
        assert_eq!(view::sizes_from_conf("size_scale = 9\nsize_pins = 8\n").pins, 8, "8 is a level of the new scale");
    }

    #[test]
    fn a_conf_without_size_scale_is_read_as_the_old_four_level_scale() {
        // the owner's file when the nine levels arrived
        let old = "width = 1125\nsize_pins = 1\nsize_apps = 2\nsize_files = 1\nsort_files = newest\n";
        assert_eq!(view::sizes_from_conf(old), layout::Sizes { pins: 3, apps: 5, files: 3 }, "old 1 -> 3 (today's size), old 2 -> 5");
        assert_eq!(view::sizes_from_conf("size_pins = 0\nsize_apps = 3\n"), layout::Sizes { pins: 0, apps: 8, files: 3 }, "old 0 -> 0, old 3 -> 8, missing -> default");
        assert_eq!(view::sizes_from_conf("size_pins = 4\n").pins, layout::SIZE_DEFAULT, "4 is no level of the old scale");
        assert_eq!(view::sizes_from_conf("size_scale = 4\nsize_apps = 3\n").apps, 8, "another scale value: still the old scale");
        // reading does not touch the text; the first change writes all three (migrated) levels and the scale, the rest kept
        let sizes = view::sizes_from_conf(old);
        let after = with_sizes_lines(old, layout::Sizes { apps: 6, ..sizes });
        assert_eq!(after, "width = 1125\nsize_pins = 3\nsize_apps = 6\nsize_files = 3\nsort_files = newest\nsize_scale = 9\n");
        assert_eq!(view::sizes_from_conf(&after), layout::Sizes { pins: 3, apps: 6, files: 3 }, "now read as the new scale");
    }

    #[test]
    fn show_from_names_only_the_output_and_ignores_the_position() {
        // Show / Toggle / Meta+Space: whichever screen the compositor chooses
        assert_eq!(output_of(None), None);
        // ShowFrom(24, 760, "eDP-1"): the position is accepted and unused since the scroll animation
        assert_eq!(output_of(Some((24, 760, "eDP-1".to_string()))), Some("eDP-1".to_string()));
        assert_eq!(output_of(Some((999, -5, "eDP-1".to_string()))), Some("eDP-1".to_string()), "x and y do not matter");
        // no output name: the compositor chooses
        assert_eq!(output_of(Some((0, 5, String::new()))), None);
    }

    #[test]
    fn the_control_xml_declares_show_from_and_toggle_from() {
        let node = gio::DBusNodeInfo::for_xml(CONTROL_XML).expect("valid XML");
        let iface = node.lookup_interface(CONTROL_IFACE).expect("the interface");
        // (gio's bindings do not expose a method's arguments, so the signature is read off the text)
        for name in ["ShowFrom", "ToggleFrom"] {
            assert!(iface.lookup_method(name).is_some(), "{name} missing");
            let args = "<arg type='i' name='x' direction='in'/><arg type='i' name='y' direction='in'/><arg type='s' name='output' direction='in'/></method>";
            assert!(CONTROL_XML.contains(&format!("<method name='{name}'>{args}")), "{name}(x, y, output)");
        }
        for name in ["Show", "Toggle", "Hide", "ReloadIcons"] {
            assert!(CONTROL_XML.contains(&format!("<method name='{name}'/>")), "{name} still takes no arguments");
            assert!(iface.lookup_method(name).is_some());
        }
        for name in ["ShowFileSearch", "ToggleFileSearch"] {
            assert!(iface.lookup_method(name).is_some(), "{name} missing");
            let args = "<arg type='s' name='output' direction='in'/><arg type='s' name='activation_token' direction='in'/></method>";
            assert!(CONTROL_XML.contains(&format!("<method name='{name}'>{args}")), "{name}(output, activation_token)");
        }
    }

    #[test]
    fn a_burst_of_reload_requests_arms_the_timer_once() {
        let gate = Coalesce::default();
        assert!(gate.request(None), "the first request arms the timer");
        assert!(!gate.request(None), "a request while it waits joins it");
        assert!(!gate.request(None), "and so does a third");
        assert_eq!(gate.fired(), None, "only app changes: a light refresh");
        assert!(gate.request(None), "after the timer fired, the next request starts a new window");
        assert!(!gate.request(None));
    }

    #[test]
    fn an_icon_change_is_never_swallowed_by_a_pending_app_refresh() {
        let gate = Coalesce::default();
        assert!(gate.request(None), "an app change arms the timer");
        assert!(!gate.request(Some("iconChanged")), "the icon change joins the window...");
        assert!(!gate.request(None));
        assert_eq!(gate.fired(), Some("iconChanged"), "...and makes it a full reload");
        assert!(gate.request(None), "the next window starts light again");
        assert_eq!(gate.fired(), None);
        assert!(gate.request(Some("ReloadIcons")));
        assert!(!gate.request(Some("iconChanged")));
        assert_eq!(gate.fired(), Some("ReloadIcons"), "the first full reason is kept");
    }

    #[test]
    fn a_mouse_press_on_a_pin_drags_only_past_the_threshold_so_a_click_still_launches() {
        let mut d = PinDrag::new(3, (100.0, 100.0), false);
        assert_eq!(d.moved((104.0, 103.0)), DragStep::Nothing, "5 px: still a click");
        assert_eq!(d.released(), PinRelease::Nothing, "released here: the click gesture launches the pin");
        assert_eq!(d.moved((105.0, 106.5)), DragStep::Start, "8 px (5, 6.5 -> 8.2): a drag now");
        assert_eq!(d.moved((300.0, 100.0)), DragStep::Move);
        assert_eq!(d.moved((100.0, 100.0)), DragStep::Move, "back near the start: still the drag, not a click again");
        d.to = 3;
        assert_eq!(d.released(), PinRelease::Nothing, "dropped where it was: nothing saved");
        d.to = 0;
        assert_eq!(d.released(), PinRelease::Move { from: 3, to: 0 });
    }

    #[test]
    fn a_finger_drags_a_pin_only_after_a_long_press_and_its_menu_waits_for_the_lift() {
        // no long press: a finger moving is a scroll (the list's touch drag), never a pin drag
        let mut swipe = PinDrag::new(1, (0.0, 0.0), true);
        assert_eq!(swipe.moved((0.0, 40.0)), DragStep::Nothing);
        assert_eq!(swipe.released(), PinRelease::Nothing);
        // a long press, then the finger lifts without moving: the menu (opened by the end of the press)
        let mut held = PinDrag::new(1, (0.0, 0.0), true);
        held.long_pressed = true;
        held.menu_on_lift = true; // the long press ended with the finger still down
        assert_eq!(held.moved((2.0, 1.0)), DragStep::Nothing, "a small wobble keeps the menu");
        assert_eq!(held.released(), PinRelease::Menu);
        // a long press, then the finger moves: a drag, and no menu
        let mut drag = PinDrag::new(1, (0.0, 0.0), true);
        drag.long_pressed = true;
        drag.menu_on_lift = true;
        assert_eq!(drag.moved((0.0, 9.0)), DragStep::Start);
        assert!(!drag.menu_on_lift, "the drag cancels the menu");
        drag.to = 4;
        assert_eq!(drag.released(), PinRelease::Move { from: 1, to: 4 });
    }

    #[test]
    fn the_application_watch_follows_the_xdg_variables() {
        use std::path::{Path, PathBuf};
        let home = Path::new("/home/u");
        let p = |s: &str| PathBuf::from(s);
        // unset (or empty): the spec's defaults
        for empty in [None, Some("")] {
            let w = app_watch_paths(home, empty, empty, empty);
            assert_eq!(w.dirs, vec![p("/home/u/.local/share/applications"), p("/usr/local/share/applications"), p("/usr/share/applications")]);
            assert_eq!(
                w.files,
                vec![p("/home/u/.config/mimeapps.list"), p("/home/u/.local/share/applications/mimeapps.list"), p("/home/u/.config/menus/applications-kmenuedit.menu")]
            );
        }
        // set: the user's folder first, then each XDG_DATA_DIRS entry in order; relative entries and repeats dropped
        let w = app_watch_paths(home, Some("/d/home"), Some("/flat/share:rel/share:/usr/share::/usr/share:/d/home"), Some("/c"));
        assert_eq!(w.dirs, vec![p("/d/home/applications"), p("/flat/share/applications"), p("/usr/share/applications")]);
        assert_eq!(w.files, vec![p("/c/mimeapps.list"), p("/d/home/applications/mimeapps.list"), p("/c/menus/applications-kmenuedit.menu")]);
        // a relative XDG_DATA_HOME / XDG_CONFIG_HOME is ignored (the default is used)
        let w = app_watch_paths(home, Some("share"), None, Some("cfg"));
        assert_eq!(w.dirs[0], p("/home/u/.local/share/applications"));
        assert_eq!(w.files[0], p("/home/u/.config/mimeapps.list"));
    }

    /// The monitors really hear changes: a .desktop file written into a watched folder, and an `applications/` folder
    /// that appears in a watched parent, each call back; other files in that parent do not. Under target/ (nothing is
    /// deleted: a leftover `applications/` of an earlier run is renamed aside first).
    #[test]
    fn the_application_watch_hears_a_new_desktop_file_and_a_new_applications_folder() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/app-watch-test");
        let apps = root.join("user/applications");
        let (late, aside) = (root.join("system/applications"), root.join("system/staging"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(root.join("system")).unwrap();
        if late.exists() {
            std::fs::rename(&late, &aside).unwrap();
        }
        std::fs::create_dir_all(&aside).unwrap();
        let mimeapps = root.join("user/mimeapps.list");
        let paths = AppWatchPaths { dirs: vec![apps.clone(), late.clone(), root.join("nowhere/applications")], files: vec![mimeapps.clone()] };
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            let fired = Rc::new(Cell::new(0));
            let count = Rc::clone(&fired);
            let (_monitors, line) = watch_app_paths(&paths, Rc::new(move || count.set(count.get() + 1)));
            assert!(line.contains("missing applications/: [") && line.contains("app-watch-test/system]"), "the parent of the missing folder is watched: {line}");
            assert!(line.contains("nowhere/applications"), "a folder whose parent is missing too is skipped: {line}");
            // waits (up to 2 s) until the count passes `above`, or `ms` when nothing is expected
            let settle = |above: usize, ms: u64| {
                let until = std::time::Instant::now() + std::time::Duration::from_millis(ms);
                while std::time::Instant::now() < until && fired.get() <= above {
                    while ctx.iteration(false) {}
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                fired.get()
            };
            let stamp = format!("{:?}", std::time::SystemTime::now());
            std::fs::write(apps.join("watch-test.desktop"), format!("[Desktop Entry]\nType=Application\nName=Watch test {stamp}\nExec=true\n")).unwrap();
            let n = settle(0, 2000);
            assert!(n >= 1, "a written .desktop file is heard");
            std::fs::write(root.join("system/unrelated.txt"), &stamp).unwrap();
            assert_eq!(settle(n, 400), n, "another file in the watched parent is not an application change");
            std::fs::rename(&aside, &late).unwrap();
            let m = settle(n, 2000);
            assert!(m > n, "an applications/ folder that appears is heard");
            std::fs::write(&mimeapps, &stamp).unwrap();
            assert!(settle(m, 2000) > m, "a watched single file is heard");
        })
        .unwrap();
    }

    /// The two routes text takes at the owner's scale 2, compared pixel by pixel. Live (at rest): GTK records the draw
    /// function's cairo calls on a scale-1 recording surface and replays them at scale 2; texture (during the animation):
    /// cairo draws straight onto a scale-2 image (`view::sheet_texture`). Prints the differing pixels with cairo's default
    /// font options and with glyph positions not rounded to the grid (hint metrics off), which is what a fix would set.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 live_and_texture_text`
    #[test]
    #[ignore]
    fn live_and_texture_text() {
        use gtk::cairo::{Content, FontOptions, HintMetrics, HintStyle, RecordingSurface};
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.mode = Mode::Search;
        ui.geo = Geo::with_extras(&layout::Metrics::reference(), 388.0, 64.0);
        let layout = ui.layout();
        let font = settings.font_family.clone();
        let scale = 2.0;
        let (w, h) = ((ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32);
        let draw = |options: Option<(HintMetrics, HintStyle)>, recorded: bool| -> Vec<u8> {
            let mut out = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            out.set_device_scale(scale, scale);
            let paint = |cr: &Context| {
                if let Some((m, s)) = options {
                    let mut o = FontOptions::new().unwrap();
                    o.set_hint_metrics(m);
                    o.set_hint_style(s);
                    cr.set_font_options(&o);
                }
                view::render(cr, &ui, &layout, &icons, &font, scale);
            };
            if recorded {
                let rec = RecordingSurface::create(Content::ColorAlpha, None).unwrap();
                paint(&Context::new(&rec).unwrap());
                let cr = Context::new(&out).unwrap();
                cr.set_source_surface(&rec, 0.0, 0.0).unwrap();
                let _ = cr.paint();
            } else {
                paint(&Context::new(&out).unwrap());
            }
            out.flush();
            let data = out.data().unwrap().to_vec();
            data
        };
        let differing = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
        for (name, options) in [
            ("cairo defaults", None),
            ("hint metrics off", Some((HintMetrics::Off, HintStyle::Default))),
            ("hint metrics off, hint style none", Some((HintMetrics::Off, HintStyle::None))),
        ] {
            let (live, texture) = (draw(options, true), draw(options, false));
            // what ships now: `render_in_surface` paints `sheet_image` (recorded, then replayed at 2x, as GTK does)
            if options.is_none() {
                let rec = RecordingSurface::create(Content::ColorAlpha, None).unwrap();
                view::render_in_surface(&Context::new(&rec).unwrap(), &ui, &layout, &icons, &font, scale, ui.geo.sheet_w as f64, ui.geo.sheet_h as f64);
                let mut out = ImageSurface::create(Format::ARgb32, w, h).unwrap();
                out.set_device_scale(scale, scale);
                let cr = Context::new(&out).unwrap();
                cr.set_source_surface(&rec, 0.0, 0.0).unwrap();
                let _ = cr.paint();
                drop(cr);
                out.flush();
                let shipped = out.data().unwrap().to_vec();
                println!("shipped (at rest = the texture's image): {} of {} pixels differ from the texture", differing(&shipped, &texture), w * h);
            }
            // where the differing pixels are (in 100 x 100 device-px blocks) and how big the largest difference is
            let stride = (w * 4) as usize;
            let mut blocks = std::collections::BTreeMap::new();
            let mut max = 0u8;
            for (i, (x, y)) in live.chunks(4).zip(texture.chunks(4)).enumerate() {
                if x != y {
                    let (px, py) = ((i * 4 % stride) / 4, i * 4 / stride);
                    *blocks.entry((py / 100, px / 100)).or_insert(0usize) += 1;
                    max = max.max(x.iter().zip(y).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0));
                }
            }
            let mut top: Vec<_> = blocks.into_iter().collect();
            top.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            println!("  largest channel difference {max}; busiest 100 px blocks (row, col): {:?}", &top[..top.len().min(6)]);
            println!("{name}: live (recorded at 1x, replayed at 2x) vs texture (drawn at 2x): {} of {} pixels differ", differing(&live, &texture), w * h);
        }
    }

    /// The scroll animation, drawn: 8 frames of the opening (0, 30, 60, 90, 120, 160, 220, 350 ms) and 4 of the closing (from a
    /// fully open sheet: 0, 45, 90, 135 ms) on a 1280 x 800 screen with the 1228 x 768 sheet (the owner's size) and a 40 px panel
    /// along the bottom, as a 4 x 3 contact sheet of half-size frames, over a checkerboard wallpaper with NO backdrop
    /// (`scratch/launcher-preview-anim.png`) and with the game-over backdrop (`scratch/launcher-preview-anim-bottom.png`).
    /// Each frame is drawn twice, by the GSK nodes of the cached texture (the path that ships) and by the cairo path of the
    /// first frame, and the test fails if the two differ. Also prints what one frame costs.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --nocapture --test-threads=1 render_animation_preview`
    #[test]
    #[ignore]
    fn render_animation_preview() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.mode = Mode::Search;
        ui.geo = Geo::with_extras(&layout::Metrics::reference(), 388.0, 64.0);
        let layout = ui.layout();
        let (sheet_w, sheet_h) = (ui.geo.sheet_w as f64, ui.geo.sheet_h as f64);
        println!("sheet {sheet_w} x {sheet_h}");
        let (screen_w, screen_h) = (1280.0, 800.0);
        let wallpaper = |cr: &Context| {
            cr.set_source_rgb(0.42, 0.50, 0.38);
            let _ = cr.paint();
            cr.set_source_rgb(0.55, 0.62, 0.50);
            for gy in 0..(screen_h as i32 / 40) {
                for gx in 0..(screen_w as i32 / 40) {
                    if (gx + gy) % 2 == 0 {
                        cr.rectangle(gx as f64 * 40.0, gy as f64 * 40.0, 40.0, 40.0);
                    }
                }
            }
            let _ = cr.fill();
            // the panel, and the start button on it
            cr.set_source_rgb(0.05, 0.12, 0.2);
            cr.rectangle(0.0, screen_h - 40.0, screen_w, 40.0);
            let _ = cr.fill();
            cr.set_source_rgb(0.9, 0.6, 0.1);
            cr.rectangle(10.0, screen_h - 34.0, 28.0, 28.0);
            let _ = cr.fill();
        };
        let texture = view::sheet_texture(&ui, &layout, &icons, &settings.font_family, 1.0).expect("a texture");
        // the frame times of the opening and of the closing
        let opening = [0.0, 30.0, 60.0, 90.0, 120.0, 160.0, 220.0, 350.0];
        let closing = [0.0, 45.0, 90.0, 135.0];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch");
        for (backdrop, name) in [(view::Backdrop::None, "launcher-preview-anim.png"), (view::Backdrop::GameOver, "launcher-preview-anim-bottom.png")] {
            ui.backdrop = backdrop;
            let half = 0.5;
            let (cols, rows) = (4, 3);
            let sheet = ImageSurface::create(Format::ARgb32, (screen_w * half) as i32 * cols, (screen_h * half) as i32 * rows).unwrap();
            let big = Context::new(&sheet).unwrap();
            let mut index = 0;
            for (kind, times) in [("open", &opening[..]), ("close", &closing[..])] {
                for &ms in times {
                    let mut a = anim::Anim::new();
                    a.show();
                    a.tick(0);
                    if kind == "open" {
                        a.tick((ms * 1000.0) as i64);
                    } else {
                        a.tick(10_000_000);
                        a.hide();
                        a.tick(20_000_000);
                        a.tick(20_000_000 + (ms * 1000.0) as i64);
                    }
                    let frame = ImageSurface::create(Format::ARgb32, screen_w as i32, screen_h as i32).unwrap();
                    {
                        let cr = Context::new(&frame).unwrap();
                        wallpaper(&cr);
                        let f = animated_frame(&a, &ui, (screen_w, screen_h), 1.0, a.unfold());
                        // the path that ships: GSK nodes of the cached texture, drawn here by cairo from the node tree
                        let snapshot = gtk::Snapshot::new();
                        view::snapshot_animated(&snapshot, &texture, (screen_w, screen_h), &f);
                        snapshot.to_node().expect("a node").draw(&cr);
                        // the first frame's path, on its own surface: the same pixels
                        let check = ImageSurface::create(Format::ARgb32, screen_w as i32, screen_h as i32).unwrap();
                        {
                            let cc = Context::new(&check).unwrap();
                            view::render_scroll(&cc, &ui, &layout, &icons, &settings.font_family, 1.0, (screen_w, screen_h), &f);
                        }
                        let mut shipped = ImageSurface::create(Format::ARgb32, screen_w as i32, screen_h as i32).unwrap();
                        {
                            let cc = Context::new(&shipped).unwrap();
                            let snapshot = gtk::Snapshot::new();
                            view::snapshot_animated(&snapshot, &texture, (screen_w, screen_h), &f);
                            snapshot.to_node().expect("a node").draw(&cc);
                        }
                        let mut check = check;
                        let differing = {
                            let (d1, d2) = (shipped.data().unwrap(), check.data().unwrap());
                            d1.iter().zip(d2.iter()).filter(|(x, y)| x.abs_diff(**y) > 3).count()
                        };
                        println!("{kind} {ms} ms: p={:.3} shift={:.1} split={:?}; texture path vs cairo path: {differing} differing bytes", a.progress(), f.shift, f.split);
                        assert!(differing < 4000, "the two paths draw the same scroll ({differing} bytes differ)");
                        cr.set_source_rgb(1.0, 1.0, 0.0);
                        cr.select_font_face("sans-serif", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
                        cr.set_font_size(28.0);
                        cr.move_to(330.0, 40.0);
                        let _ = cr.show_text(&format!("{kind} {ms} ms  p={:.3}  shift {:.0}", a.progress(), f.shift));
                    }
                    let (cx, cy) = ((index % cols) as f64 * screen_w * half, (index / cols) as f64 * screen_h * half);
                    let _ = big.save();
                    big.translate(cx, cy);
                    big.scale(half, half);
                    let _ = big.set_source_surface(&frame, 0.0, 0.0);
                    let _ = big.paint();
                    let _ = big.restore();
                    big.set_source_rgb(0.0, 0.0, 0.0);
                    big.set_line_width(2.0);
                    big.rectangle(cx, cy, screen_w * half, screen_h * half);
                    let _ = big.stroke();
                    index += 1;
                }
            }
            drop(big);
            let (w, h) = (sheet.width(), sheet.height());
            let pixbuf = gdk::pixbuf_get_from_surface(&sheet, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.savev(dir.join(name), "png", &[]).unwrap();
        }

        // What a frame costs at the output's 2x scale (a 2560 x 1600 image surface): drawing the sheet through render_animated at
        // several heights, against painting a cached full render scaled vertically, against the unanimated draw.
        let scale = 2.0;
        let target = ImageSurface::create(Format::ARgb32, (screen_w * scale) as i32, (screen_h * scale) as i32).unwrap();
        target.set_device_scale(scale, scale);
        let time = |label: &str, f: &dyn Fn(&Context)| {
            let cr = Context::new(&target).unwrap();
            f(&cr); // warm-up
            let runs = 30;
            let t0 = std::time::Instant::now();
            for _ in 0..runs {
                cr.set_operator(gtk::cairo::Operator::Clear);
                let _ = cr.paint();
                cr.set_operator(gtk::cairo::Operator::Over);
                f(&cr);
            }
            println!("{label}: {:.2} ms per frame", t0.elapsed().as_secs_f64() * 1000.0 / runs as f64);
        };
        time("render_in_surface (at rest)", &|cr| view::render_in_surface(cr, &ui, &layout, &icons, &settings.font_family, scale, screen_w, screen_h));
        let frame_at = |p: f64| {
            let mut f = animated_frame(&anim::Anim::new(), &ui, (screen_w, screen_h), scale, anim::unfold(p));
            f.shift = view::scroll_shift(f.split, anim::unfold(p), scale);
            f.slide = view::scroll_slide(screen_h, f.top, f.split, anim::slide(p), scale, false);
            f.fade = p;
            f
        };
        for p in [1.0, 0.7, 0.4, 0.0] {
            let f = frame_at(p);
            time(&format!("render_scroll (cairo path) p={p} (shift {:.0})", f.shift), &|cr| {
                view::render_scroll(cr, &ui, &layout, &icons, &settings.font_family, scale, (screen_w, screen_h), &f)
            });
        }
        // the shipped path: the texture at the device scale, and what building a frame's nodes costs on the CPU
        let t0 = std::time::Instant::now();
        let texture2 = view::sheet_texture(&ui, &layout, &icons, &settings.font_family, scale).expect("a texture");
        println!("sheet_texture at scale {scale} (one render + copy): {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
        for p in [1.0, 0.7, 0.4, 0.0] {
            let f = frame_at(p);
            let t0 = std::time::Instant::now();
            for _ in 0..1000 {
                let snapshot = gtk::Snapshot::new();
                view::snapshot_animated(&snapshot, &texture2, (screen_w, screen_h), &f);
                std::hint::black_box(snapshot.to_node());
            }
            println!("snapshot_animated + to_node at p={p}: {:.4} ms per frame (CPU; the GPU draws the nodes)", t0.elapsed().as_secs_f64());
        }
    }

    /// Renders Search over the busy text background at the base width and 333.3 px wider, with backdrop gameover and
    /// none (Opaque backing), plus the frame alone at 0 / 100 / 333.3 for the seam check, to scratch/launcher-gameover/.
    /// `cargo test --release -p normandy-launcher -- --ignored --test-threads=1 --exact tests::render_resize_previews`
    #[test]
    #[ignore]
    fn render_resize_previews() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.mode = Mode::Search;
        ui.hover = Some(Target::Pin(1));
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-gameover");
        std::fs::create_dir_all(&dir).unwrap();
        let scale = 2.0;
        let busy = |cr: &Context, w: f64| {
            cr.set_source_rgb(1.0, 1.0, 1.0);
            let _ = cr.paint();
            cr.set_source_rgb(0.9, 0.1, 0.1);
            cr.rectangle(0.0, 120.0, w, 60.0);
            cr.rectangle(0.0, 520.0, w, 40.0);
            let _ = cr.fill();
            cr.set_source_rgb(0.1, 0.2, 0.9);
            cr.rectangle(0.0, 300.0, w, 50.0);
            let _ = cr.fill();
            cr.select_font_face("sans-serif", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
            cr.set_font_size(20.0);
            cr.set_source_rgb(0.0, 0.0, 0.0);
            for line in 0..52 {
                cr.move_to(4.0, 20.0 + 18.0 * line as f64);
                let _ = cr.show_text("The quick brown fox jumps over the lazy dog 0123456789 THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789 THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789 THE QUICK BROWN FOX");
            }
        };
        // (extra width, extra height, backdrop, mode, name): the GameOver ones are drawn on a full 1440 x 900 logical surface
        // (the sheet centred in it), the None ones on a surface of the sheet's size
        for (extra, extra_h, backdrop, mode, name) in [
            (0.0, 0.0, view::Backdrop::GameOver, Mode::Search, "w0-gameover"),
            (0.0, 0.0, view::Backdrop::None, Mode::Search, "w0-none"),
            (333.3, 0.0, view::Backdrop::GameOver, Mode::Search, "w333-gameover"),
            (333.3, 0.0, view::Backdrop::None, Mode::Search, "w333-none"),
            (333.3, 0.0, view::Backdrop::None, Mode::Apps, "w333-apps-none"),
            (333.3, 0.0, view::Backdrop::None, Mode::Files, "w333-files-none"),
            (0.0, 120.0, view::Backdrop::GameOver, Mode::Search, "h120-gameover"),
            (0.0, 120.0, view::Backdrop::None, Mode::Search, "h120-none"),
            (0.0, 120.0, view::Backdrop::None, Mode::Apps, "h120-apps-none"),
            (0.0, 120.0, view::Backdrop::None, Mode::Files, "h120-files-none"),
            (0.0, 0.0, view::Backdrop::None, Mode::Apps, "h0-apps-none"),
        ] {
            ui.geo = Geo::with_extras(&layout::Metrics::reference(), extra, extra_h);
            ui.backdrop = backdrop;
            ui.mode = mode;
            let layout = ui.layout();
            let (sheet_w, sheet_h) = (ui.geo.sheet_w, ui.geo.sheet_h);
            let (surface_w, surface_h) = if backdrop == view::Backdrop::GameOver { (1440, 900) } else { (sheet_w, sheet_h) };
            let (w, h) = ((surface_w as f64 * scale).ceil() as i32, (surface_h as f64 * scale).ceil() as i32);
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(scale, scale);
            {
                let cr = Context::new(&surface).unwrap();
                busy(&cr, surface_w as f64);
                view::render_in_surface(&cr, &ui, &layout, &icons, &settings.font_family, scale, surface_w as f64, surface_h as f64);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("preview-{name}.png")), "png", &[]).unwrap();
        }
        // the frame alone (no backdrop, no icons or text), for the seam check
        for (extra, name) in [(0.0, "0"), (100.0, "100"), (333.3, "333")] {
            let geo = Geo::with_extra(&layout::Metrics::reference(), extra);
            let surface = view::render_frame_only(&geo, view::Backing::Opaque, scale);
            let (w, h) = (surface.width(), surface.height());
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("frame-{name}.png")), "png", &[]).unwrap();
        }
        // the same for the height (the vertical stretch)
        for (extra_h, name) in [(0.0, "h0"), (100.0, "h100"), (250.0, "h250")] {
            let geo = Geo::with_extras(&layout::Metrics::reference(), 0.0, extra_h);
            let surface = view::render_frame_only(&geo, view::Backing::Opaque, scale);
            let (w, h) = (surface.width(), surface.height());
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("frame-{name}.png")), "png", &[]).unwrap();
        }
    }

    /// Renders the Search view twice over a BUSY background (lines of text, stripes, bright and dark areas), so any
    /// see-through is obvious: scratch/launcher-preview-backing-{opaque,translucent}.png (Blur draws like Translucent).
    /// `cargo test --release -p normandy-launcher -- --ignored --test-threads=1 render_backing_previews`
    #[test]
    #[ignore]
    fn render_backing_previews() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.mode = Mode::Search;
        ui.hover = Some(Target::Pin(1));
        // the art pieces' backing alone (render_resize_previews shows the backdrop)
        ui.backdrop = view::Backdrop::None;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch");
        let scale = 2.0;
        // "opaque-plain" is the Opaque look over a flat grey: diffing it with "opaque" shows what the busy background reaches
        for (backing, name) in [(Backing::Opaque, "opaque"), (Backing::Translucent, "translucent"), (Backing::Opaque, "opaque-plain")] {
            ui.backing = backing;
            let layout = ui.layout();
            let (sheet_w, sheet_h) = (ui.geo.sheet_w, ui.geo.sheet_h);
            let (w, h) = ((sheet_w as f64 * scale).ceil() as i32, (sheet_h as f64 * scale).ceil() as i32);
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(scale, scale);
            {
                let cr = Context::new(&surface).unwrap();
                // a white page of black text lines with a red and a blue band: whatever shows through is readable
                cr.set_source_rgb(1.0, 1.0, 1.0);
                let _ = cr.paint();
                cr.set_source_rgb(0.9, 0.1, 0.1);
                cr.rectangle(0.0, 120.0, sheet_w as f64, 60.0);
                cr.rectangle(0.0, 520.0, sheet_w as f64, 40.0);
                let _ = cr.fill();
                cr.set_source_rgb(0.1, 0.2, 0.9);
                cr.rectangle(0.0, 300.0, sheet_w as f64, 50.0);
                let _ = cr.fill();
                cr.select_font_face("sans-serif", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
                cr.set_font_size(20.0);
                if name == "opaque-plain" {
                    cr.set_source_rgb(0.5, 0.5, 0.5);
                    let _ = cr.paint();
                }
                for line in 0..40 {
                    if name == "opaque-plain" {
                        break;
                    }
                    cr.set_source_rgb(0.0, 0.0, 0.0);
                    cr.move_to(4.0, 20.0 + 18.0 * line as f64);
                    let _ = cr.show_text("The quick brown fox jumps over the lazy dog 0123456789 THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG");
                }
                view::render(&cr, &ui, &layout, &icons, &settings.font_family, scale);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("launcher-preview-backing-{name}.png")), "png", &[]).unwrap();
        }
    }

    /// Renders each mode off-screen at 2x to scratch/launcher-preview-{search,apps,files}.png with the REAL pins,
    /// applications and recent files of this session (read-only). Nothing is shown and no launcher is touched.
    /// GTK must be initialised on the main thread: `cargo test --release -p normandy-launcher -- --ignored --test-threads=1`
    #[test]
    #[ignore]
    fn render_previews() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        // floating over the checkerboard (render_resize_previews shows the backdrop)
        ui.backdrop = view::Backdrop::None;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch");
        std::fs::create_dir_all(&dir).unwrap();
        // (mode, file name, hovered, pressed, scale): a tile hovered in Search, a pressed tile in Apps, a hovered card in
        // Files, all at 2x; plus Search again at 685/704 so it is as tall as the 685 px reference (scratch/launcher-art/compare.py)
        let art_scale = 685.0 / ui.geo.sheet_h as f64;
        let cases = [
            (Mode::Search, "search", Some(Target::Pin(1)), None, 2.0),
            (Mode::Apps, "apps", Some(Target::App(7)), Some(Target::App(7)), 2.0),
            (Mode::Files, "files", Some(Target::Card(2)), None, 2.0),
            (Mode::Search, "search-art", Some(Target::Pin(1)), None, art_scale),
            // an orange (hovered) mode tab, for the tab art and its text contrast
            (Mode::Search, "tab-hover", Some(Target::Tab(Mode::Apps)), None, 2.0),
            // a hovered (orange) and a pressed (cyan) session / power button; and Hibernate inactive
            (Mode::Search, "power-hover", Some(Target::Power(2)), None, 2.0),
            (Mode::Search, "power-pressed", Some(Target::Power(6)), Some(Target::Power(6)), 2.0),
            (Mode::Search, "power-nohibernate", Some(Target::Power(5)), None, 2.0),
        ];
        for (mode, name, hover, pressed, scale) in cases {
            ui.can_hibernate = name != "power-nohibernate";
            ui.mode = mode;
            ui.hover = hover;
            ui.pressed = pressed;
            let layout = ui.layout();
            let (sheet_w, sheet_h) = (ui.geo.sheet_w, ui.geo.sheet_h);
            let (w, h) = ((sheet_w as f64 * scale).ceil() as i32, (sheet_h as f64 * scale).ceil() as i32);
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(scale, scale);
            {
                let cr = Context::new(&surface).unwrap();
                // the sheet is transparent where nothing is drawn: composite over a checkerboard (24 px squares) on a
                // wallpaper-ish colour, so "floating" can be judged
                cr.set_source_rgb(0.42, 0.50, 0.38);
                let _ = cr.paint();
                cr.set_source_rgb(0.55, 0.62, 0.50);
                for gy in 0..(sheet_h / 24 + 1) {
                    for gx in 0..(sheet_w / 24 + 1) {
                        if (gx + gy) % 2 == 0 {
                            cr.rectangle(gx as f64 * 24.0, gy as f64 * 24.0, 24.0, 24.0);
                        }
                    }
                }
                let _ = cr.fill();
                view::render(&cr, &ui, &layout, &icons, &settings.font_family, scale);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("launcher-preview-{name}.png")), "png", &[]).unwrap();
        }
    }

    /// Prints (read-only) every application and pin whose icon file CHANGES with KDE's dash fallbacks (`with_kde_fallbacks`):
    /// the file before and after. `cargo test --release -p normandy-launcher --lib -- --ignored --nocapture
    /// --test-threads=1 print_icons_changed_by_kde_fallbacks`
    #[test]
    #[ignore]
    fn print_icons_changed_by_kde_fallbacks() {
        gtk::init().expect("GTK needs a display for the icon theme");
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let data = Data::load();
        println!("THEME {}", settings.icon_theme);
        let mut changed = 0;
        for e in data.pins.iter().chain(data.apps.iter()) {
            let Some(icon) = &e.icon else { continue };
            let (before, after) = (icons.resolved_path(icon, false), icons.resolved_path(icon, true));
            if before != after {
                changed += 1;
                println!("CHANGED\t{}\t{}\n\tbefore {:?}\n\tafter  {:?}", e.name, e.icon_key, before, after);
            }
        }
        println!("{changed} icons change");
    }

    /// Prints (read-only) the pins in Kickoff's order, every application of All Applications (id, name, description) and
    /// the icon files CLion and PyCharm resolve to. `cargo test --release -p normandy-launcher --lib -- --ignored
    /// --nocapture --test-threads=1 print_apps_and_icons`
    #[test]
    #[ignore]
    fn print_apps_and_icons() {
        gtk::init().expect("GTK needs a display for the icon theme");
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let data = Data::load();
        let id_of = |e: &data::Entry| match &e.launch {
            Launch::App(app) => app.id().map(|s| s.to_string()).unwrap_or_default(),
            Launch::Uri(uri) => uri.clone(),
            Launch::Action { name, .. } => format!("action:{name}"),
        };
        println!("PINS {}", data.pins.len());
        for (i, e) in data.pins.iter().enumerate() {
            println!("PIN\t{}\t{}\t{}", i + 1, id_of(e), e.name);
        }
        println!("APPS {}", data.apps.len());
        for e in &data.apps {
            println!("APP\t{}\t{}\t{}", id_of(e), e.name, e.text.description);
        }
        println!("THEME {}", settings.icon_theme);
        for e in data.apps.iter().filter(|e| id_of(e).starts_with("jetbrains-clion") || id_of(e).starts_with("jetbrains-pycharm")) {
            println!("ICON\t{}\t{}", id_of(e), e.icon_key);
        }
        let _ = icons;
    }

    /// Renders the search views with REAL results (the applications, and the enabled file / window runners asked
    /// synchronously) to scratch/launcher-preview-search-*.png: Search for "search-amalgam-handoff", Search for "term"
    /// (apps + files, second card selected), Files for "amalgam", Apps filtered by "firfox" (a typo).
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --test-threads=1 render_search_previews`
    #[test]
    #[ignore]
    fn render_search_previews() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.backdrop = view::Backdrop::None;
        let runners = search::discover_runners();
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch");
        let scale = 2.0;
        for (mode, query, selected, name) in [
            (Mode::Search, "search-amalgam-handoff", 0, "search-handoff"),
            (Mode::Search, "term", 1, "search-term"),
            (Mode::Files, "amalgam", 0, "search-files"),
            (Mode::Apps, "firfox", 0, "search-apps"),
        ] {
            ui.mode = mode;
            ui.search.reset();
            ui.search.query = query.to_string();
            ui.search.begin();
            ui.refresh_local();
            for (order, spec) in search::plan_runners(&runners, mode, query) {
                if spec.is_wildcard() {
                    continue;
                }
                let reply = conn.call_sync(Some(&spec.service), &spec.path, search::KRUNNER_IFACE, "Match", Some(&(query,).to_variant()), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE);
                match reply {
                    Ok(v) => {
                        let hits = search::parse_matches(&v, &spec, &spec.service);
                        println!("{name}: runner {} gave {} hits", spec.id, hits.len());
                        ui.search.add_hits(order, spec.is_file_source(), hits);
                    }
                    Err(e) => println!("{name}: runner {} failed: {e}", spec.id),
                }
            }
            println!("{name}: {} cards: {:?}", ui.search.hits.len(), ui.search.hits.iter().map(|h| format!("{} [{}]", h.name, h.category)).collect::<Vec<_>>());
            ui.search.selected = selected;
            let layout = ui.layout();
            let (w, h) = ((ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32);
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(scale, scale);
            {
                let cr = Context::new(&surface).unwrap();
                cr.set_source_rgb(0.42, 0.50, 0.38);
                let _ = cr.paint();
                view::render(&cr, &ui, &layout, &icons, &settings.font_family, scale);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("launcher-preview-{name}.png")), "png", &[]).unwrap();
        }
    }

    /// Renders the power wheel at the launcher's default scale 0.75 (10 pt / 8 pt system fonts, so the text floor is the
    /// system's) at the device scale 2, cropped to the bar, to scratch/launcher-wheel/*.png: at rest, level 1 with Power
    /// selected, Power with Shut Down selected, Session with Lock selected, Hibernate illegal (selected); plus the whole
    /// Search sheet at rest and level 1. Nothing is run: only `view::render`.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --test-threads=1 render_wheel_previews`
    #[test]
    #[ignore]
    fn render_wheel_previews() {
        use wheel::{Aim, Level, State as W};
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.backdrop = view::Backdrop::None;
        // like `geo_for` at scale 0.75 (no screen cap)
        let system = layout::Metrics::new(10.0, 8.0, 0.0, None);
        let m = layout::Metrics::new(7.5, 6.0, 0.0, None).with_icon_scale(0.75).with_text_floor((system.font_px, system.small_px));
        ui.geo = Geo::new(&m);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-wheel");
        std::fs::create_dir_all(&dir).unwrap();
        let scale = 2.0;
        let cases = [
            ("rest", W::default(), true, false),
            ("rest-sheet", W::default(), true, true),
            ("l1-power", W { level: Level::Top, sel: Some(0), aim: Aim::Deg(8.0), ..W::default() }, true, false),
            ("l1-sheet", W { level: Level::Top, sel: Some(3), aim: Aim::Deg(175.0), ..W::default() }, true, true),
            ("l1-hub", W { level: Level::Top, sel: None, aim: Aim::Hub, ..W::default() }, true, false),
            ("power-shutdown", W { level: Level::Power, sel: Some(2), aim: Aim::Deg(240.0), ..W::default() }, true, false),
            ("session-lock", W { level: Level::Session, sel: Some(4), aim: Aim::Deg(120.0), ..W::default() }, true, false),
            ("session-logout", W { level: Level::Session, sel: Some(3), aim: Aim::Deg(180.0), ..W::default() }, true, false),
            ("power-hibernate-illegal", W { level: Level::Power, sel: Some(0), aim: Aim::Deg(0.0), ..W::default() }, false, false),
            ("power-sleep", W { level: Level::Power, sel: Some(5), aim: Aim::Deg(60.0), ..W::default() }, true, false),
        ];
        for (name, wheel, can_hibernate, whole) in cases {
            ui.wheel = wheel;
            ui.can_hibernate = can_hibernate;
            ui.mode = Mode::Search;
            let layout = ui.layout();
            let (sheet_w, sheet_h) = (ui.geo.sheet_w, ui.geo.sheet_h);
            let (w, h) = ((sheet_w as f64 * scale).ceil() as i32, (sheet_h as f64 * scale).ceil() as i32);
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(scale, scale);
            {
                let cr = Context::new(&surface).unwrap();
                cr.set_source_rgb(0.20, 0.22, 0.24);
                let _ = cr.paint();
                view::render(&cr, &ui, &layout, &icons, &settings.font_family, scale);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            let out = if whole {
                pixbuf
            } else {
                // the bar and a little above it (the upper text row reaches over the strip)
                let top = ((layout.bar.y - 24.0 * ui.geo.s) * scale).floor().max(0.0) as i32;
                pixbuf.new_subpixbuf(0, top, w, h - top)
            };
            out.savev(dir.join(format!("{name}.png")), "png", &[]).unwrap();
        }
    }

    /// Renders the wheel's "click again" look (Hibernate, Sleep, Switch User; the first also with another reply hovered) at
    /// the default scale to scratch/launcher-wheel-confirm/*.png. Nothing is run: only `view::render`.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --test-threads=1 render_wheel_confirm_previews`
    #[test]
    #[ignore]
    fn render_wheel_confirm_previews() {
        use wheel::{Aim, Confirm, Level, State as W};
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.backdrop = view::Backdrop::None;
        let system = layout::Metrics::new(10.0, 8.0, 0.0, None);
        let m = layout::Metrics::new(7.5, 6.0, 0.0, None).with_icon_scale(0.75).with_text_floor((system.font_px, system.small_px));
        ui.geo = Geo::new(&m);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-wheel-confirm");
        std::fs::create_dir_all(&dir).unwrap();
        let scale = 2.0;
        let now = std::time::Instant::now();
        let c = |level, slot| Some(Confirm { level, slot, since: now });
        let cases = [
            ("power-hibernate-confirm", W { level: Level::Power, sel: Some(0), aim: Aim::Deg(0.0), confirm: c(Level::Power, 0) }),
            ("power-sleep-confirm", W { level: Level::Power, sel: Some(5), aim: Aim::Deg(60.0), confirm: c(Level::Power, 5) }),
            ("power-hibernate-confirm-hover-restart", W { level: Level::Power, sel: Some(1), aim: Aim::Deg(300.0), confirm: c(Level::Power, 0) }),
            ("session-switchuser-confirm", W { level: Level::Session, sel: Some(1), aim: Aim::Deg(300.0), confirm: c(Level::Session, 1) }),
        ];
        for (name, wheel) in cases {
            ui.wheel = wheel;
            ui.can_hibernate = true;
            ui.mode = Mode::Search;
            let layout = ui.layout();
            let (w, h) = ((ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32);
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(scale, scale);
            {
                let cr = Context::new(&surface).unwrap();
                cr.set_source_rgb(0.20, 0.22, 0.24);
                let _ = cr.paint();
                view::render(&cr, &ui, &layout, &icons, &settings.font_family, scale);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            let top = ((layout.bar.y - 24.0 * ui.geo.s) * scale).floor().max(0.0) as i32;
            pixbuf.new_subpixbuf(0, top, w, h - top).savev(dir.join(format!("{name}.png")), "png", &[]).unwrap();
        }
    }

    /// Renders Search, Apps and Files at UI scale 1.0 (10 pt) and 1.25 (12.5 pt), at the device scale 2, to
    /// scratch/launcher-preview-s100-{search,apps,files}.png and scratch/launcher-preview-s125-*.png (real data).
    /// `cargo test --release -p normandy-launcher -- --ignored --test-threads=1 render_scale_previews`
    #[test]
    #[ignore]
    fn render_scale_previews() {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch");
        std::fs::create_dir_all(&dir).unwrap();
        let scale = 2.0;
        for (tag, font_pt) in [("s100", 10.0), ("s125", 12.5)] {
            ui.geo = Geo::new(&layout::Metrics::new(font_pt, 8.0, 0.0, None));
            for (mode, name, hover) in [(Mode::Search, "search", Some(Target::Pin(1))), (Mode::Apps, "apps", Some(Target::App(7))), (Mode::Files, "files", Some(Target::Card(1)))] {
                ui.mode = mode;
                ui.hover = hover;
                let layout = ui.layout();
                let (w, h) = ((ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32);
                let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
                surface.set_device_scale(scale, scale);
                {
                    let cr = Context::new(&surface).unwrap();
                    cr.set_source_rgb(0.42, 0.50, 0.38);
                    let _ = cr.paint();
                    view::render(&cr, &ui, &layout, &icons, &settings.font_family, scale);
                }
                let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
                pixbuf.savev(dir.join(format!("launcher-preview-{tag}-{name}.png")), "png", &[]).unwrap();
            }
        }
    }

    /// The launcher at its default scale 0.75 (device scale 2) with real data, for the feature renders below.
    fn feature_ui() -> (view::Ui, view::Icons, String) {
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.backdrop = view::Backdrop::None;
        ui.geo = feature_geo(layout::Sizes::default());
        (ui, icons, settings.font_family)
    }

    fn feature_geo(sizes: layout::Sizes) -> Geo {
        let system = layout::Metrics::new(10.0, 8.0, 0.0, None);
        Geo::new(&layout::Metrics::new(7.5, 6.0, 0.0, None).with_icon_scale(0.75).with_text_floor((system.font_px, system.small_px)).with_sizes(sizes))
    }

    /// The sheet drawn at device scale 2 on black, as a pixbuf (and saved to scratch/launcher-features/<name>.png).
    fn feature_png(ui: &view::Ui, icons: &view::Icons, font: &str, name: &str) -> gdk_pixbuf::Pixbuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-features");
        std::fs::create_dir_all(&dir).unwrap();
        let scale = 2.0;
        let layout = ui.layout();
        let (w, h) = ((ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32);
        let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
        surface.set_device_scale(scale, scale);
        {
            let cr = Context::new(&surface).unwrap();
            cr.set_source_rgb(0.0, 0.0, 0.0);
            let _ = cr.paint();
            view::render(&cr, ui, &layout, icons, font, scale);
        }
        let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
        pixbuf.savev(dir.join(format!("{name}.png")), "png", &[]).unwrap();
        pixbuf
    }

    /// Feature renders to scratch/launcher-features/: the Apps tab with a Fuzzy query and its highlight (and the same query
    /// Exact and Both), the Apps grid at each size level, the plate with the size pill (crops, at rest, with a long query,
    /// with the − half inactive at level 0).
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --exact tests::render_feature_previews`
    #[test]
    #[ignore]
    fn render_feature_previews() {
        use search::AmsMode;
        let (mut ui, icons, font) = feature_ui();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-features");
        let plate_crop = |pixbuf: &gdk_pixbuf::Pixbuf, g: &Geo, name: &str| {
            let s = 2.0;
            let (cx, cy, cw, ch) = ((g.plate.x * s) as i32, ((g.tab_row.y - 4.0) * s) as i32, (g.plate.w * s) as i32, ((g.plate.bottom() - g.tab_row.y + 8.0) * s) as i32);
            let crop = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, true, 8, cw, ch).unwrap();
            pixbuf.copy_area(cx, cy, cw, ch, &crop, 0, 0);
            crop.savev(dir.join(format!("{name}.png")), "png", &[]).unwrap();
        };
        // the Apps tab: one query in each mode
        ui.mode = Mode::Apps;
        for (mode, query) in [(AmsMode::Fuzzy, "fx"), (AmsMode::Fuzzy, "sttng"), (AmsMode::Exact, "sett"), (AmsMode::Both, "sttng")] {
            ui.ams_mode = mode;
            ui.search.reset();
            ui.search.query = query.to_string();
            ui.search.begin();
            ui.refresh_local();
            let names: Vec<String> = (0..ui.app_count().min(8)).map(|j| format!("{} {:?}", ui.app_at(j).unwrap().name, ui.app_ranges_at(j))).collect();
            println!("Apps {mode:?} {query:?}: {} matches; first: {names:?}", ui.app_count());
            let pixbuf = feature_png(&ui, &icons, &font, &format!("apps-{}-{query}", mode.as_str()));
            plate_crop(&pixbuf, &ui.geo, &format!("plate-apps-{}-{query}", mode.as_str()));
        }
        // Apps at the levels 0, 3 (default) and 8, the pill's ends inactive at 0 and 8
        ui.search.reset();
        ui.refresh_local();
        ui.ams_mode = AmsMode::Exact;
        for level in [0, layout::SIZE_DEFAULT, layout::SIZE_LEVELS - 1] {
            ui.geo = feature_geo(layout::Sizes { apps: level, ..layout::Sizes::default() });
            println!("Apps level {level}: {} columns, cell {} x {}, icon {}", ui.geo.app_grid.cols, ui.geo.app_tile.cell_w, ui.geo.app_tile.cell, ui.geo.app_tile.icon);
            let pixbuf = feature_png(&ui, &icons, &font, &format!("apps-size-{level}"));
            plate_crop(&pixbuf, &ui.geo, &format!("plate-size-{level}"));
        }
        // pins and files at levels 0 and 8
        for (mode, tag) in [(Mode::Search, "pins"), (Mode::Files, "files")] {
            ui.mode = mode;
            for level in [0, layout::SIZE_LEVELS - 1] {
                let sizes = if mode == Mode::Search { layout::Sizes { pins: level, ..Default::default() } } else { layout::Sizes { files: level, ..Default::default() } };
                ui.geo = feature_geo(sizes);
                feature_png(&ui, &icons, &font, &format!("{tag}-size-{level}"));
            }
        }
        // the plate with a long query (does the text still fit left of the pill?) and with the pill hovered
        ui.geo = feature_geo(layout::Sizes::default());
        ui.mode = Mode::Search;
        ui.search.query = "a rather long query typed into the plate".to_string();
        ui.hover = Some(Target::Size(layout::SizeCmd::Bigger));
        let pixbuf = feature_png(&ui, &icons, &font, "search-long-query");
        plate_crop(&pixbuf, &ui.geo, "plate-long-query-hover-plus");
        let g = ui.geo;
        println!(
            "plate {:.1} wide: text room {:.1} px (plate left + pad .. pill), pill {:.1}, toggle {:.1}",
            g.plate.w,
            g.plate_text_right() - g.plate.x - 24.0 * g.s,
            g.size_pill[1].right() - g.size_pill[0].x,
            g.ams_toggle[2].right() - g.ams_toggle[0].x
        );
    }

    /// The search field's text editing, rendered at device scale 2 and cropped to the plate, to scratch/launcher-textfield/:
    /// the caret in the middle of the text, a selection (with the caret at its end), the keys in the list (no caret, no
    /// selection), the caret's off phase, a long text scrolled to show a cursor near its start, and the same text with the
    /// cursor back at its end.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --exact tests::render_textfield_previews`
    #[test]
    #[ignore]
    fn render_textfield_previews() {
        use search::{Focus, KeyCmd, Motion};
        let (mut ui, icons, font) = feature_ui();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-textfield");
        std::fs::create_dir_all(&dir).unwrap();
        let shot = |ui: &view::Ui, name: &str| {
            let s = 2.0;
            let g = ui.geo;
            let layout = ui.layout();
            let (w, h) = ((g.sheet_w as f64 * s).ceil() as i32, (g.sheet_h as f64 * s).ceil() as i32);
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(s, s);
            {
                let cr = Context::new(&surface).unwrap();
                cr.set_source_rgb(0.0, 0.0, 0.0);
                let _ = cr.paint();
                view::render(&cr, ui, &layout, &icons, &font, s);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            let (cx, cy, cw, ch) = ((g.plate.x * s) as i32, ((g.plate.y - 4.0) * s) as i32, (g.plate.w * s) as i32, ((g.plate.h + 8.0) * s) as i32);
            let crop = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, true, 8, cw, ch).unwrap();
            pixbuf.copy_area(cx, cy, cw, ch, &crop, 0, 0);
            crop.savev(dir.join(format!("{name}.png")), "png", &[]).unwrap();
        };
        let key = |ui: &mut view::Ui, cmd| {
            let (cols, count) = ui.selection_dims();
            ui.search.key(cmd, cols, count);
        };
        ui.mode = Mode::Apps;
        ui.search.query = "café ✓ settings".to_string();
        ui.search.field = search::TextField { cursor: "café ✓ set".len(), anchor: None };
        shot(&ui, "1-caret-mid-text");
        key(&mut ui, KeyCmd::Caret { motion: Motion::WordLeft, extend: true });
        key(&mut ui, KeyCmd::Caret { motion: Motion::WordLeft, extend: true });
        println!("selected: {:?}", ui.search.field.selected_text(&ui.search.query));
        shot(&ui, "2-selection");
        ui.caret_on = false;
        shot(&ui, "3-selection-caret-off");
        ui.caret_on = true;
        ui.search.focus = Focus::List;
        shot(&ui, "4-keys-in-the-list");
        ui.search.focus = Focus::Field;
        ui.search.query = "a rather long query typed into the plate to see the text scroll with its cursor".to_string();
        ui.search.field = search::TextField { cursor: ui.search.query.len(), anchor: None };
        shot(&ui, "5-long-cursor-at-end");
        key(&mut ui, KeyCmd::Caret { motion: Motion::Home, extend: false });
        for _ in 0..3 {
            key(&mut ui, KeyCmd::Caret { motion: Motion::WordRight, extend: false });
        }
        println!("long text: cursor {} scroll {:.1}", ui.search.field.cursor, ui.search.text_scroll.get());
        shot(&ui, "6-long-cursor-near-start");
        key(&mut ui, KeyCmd::Caret { motion: Motion::End, extend: true });
        shot(&ui, "7-long-selected-to-end");
        println!("long text: scroll {:.1}", ui.search.text_scroll.get());
    }

    /// Sort and spin renders to scratch/launcher-features/: the Apps tab in each order (bar text), the emblem a third of a
    /// turn round (the full render, and the spin's path: the sheet cached WITHOUT it plus the emblem drawn over it, which
    /// must look the same), a crop of the bar mid-spin, and the sort menus' items as JSON (what normandy-menu is sent). Also
    /// prints what a spin frame costs the CPU: one full render of the sheet against one emblem.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --exact tests::render_sort_previews --nocapture`
    #[test]
    #[ignore]
    fn render_sort_previews() {
        let (mut ui, icons, font) = feature_ui();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-features");
        // Search at rest: the bar's right text is the results' order (does it clear the power wheel?)
        ui.mode = Mode::Search;
        ui.refresh_order();
        feature_png(&ui, &icons, &font, "search-rest");
        ui.mode = Mode::Apps;
        for (i, order) in sort::orders(Mode::Apps).iter().enumerate() {
            ui.sorts = ui.sorts.with(Mode::Apps, sort::Sort { order: *order, desc: false });
            ui.refresh_order();
            let first: Vec<String> = (0..6).filter_map(|j| ui.app_at(j).map(|e| e.name.clone())).collect();
            println!("Apps {order:?}: {first:?}");
            feature_png(&ui, &icons, &font, &format!("sort-apps-{i}-{}", order.conf()));
        }
        ui.mode = Mode::Files;
        ui.sorts = ui.sorts.with(Mode::Files, sort::Sort { order: sort::Order::Largest, desc: false });
        ui.refresh_order();
        let first: Vec<String> = (0..5).filter_map(|i| ui.file_at(i).map(|c| format!("{} ({} B)", c.name, ui.data.file_meta[ui.file_order[i]].1))).collect();
        println!("Files Largest: {first:?}");
        feature_png(&ui, &icons, &font, "sort-files-largest");
        // the emblem mid-spin: the left one a third of a turn round, the right one hovered and an eighth round
        ui.mode = Mode::Apps;
        ui.emblem_angle = [std::f64::consts::TAU / 3.0, std::f64::consts::TAU / 8.0];
        ui.hover = Some(Target::SortMenu);
        let full = feature_png(&ui, &icons, &font, "emblem-mid-spin");
        let g = ui.geo;
        let bar = g.bar(ui.mode);
        let s = 2.0;
        let crop = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, true, 8, (g.sheet_w as f64 * s) as i32, ((bar.h + 8.0) * s) as i32).unwrap();
        full.copy_area(0, ((bar.y - 4.0) * s) as i32, crop.width(), crop.height(), &crop, 0, 0);
        crop.savev(dir.join("emblem-mid-spin-bar.png"), "png", &[]).unwrap();
        // the spin's path: the sheet without both emblems, then each drawn turned over it
        let layout = ui.layout();
        let (w, h) = ((g.sheet_w as f64 * s).ceil() as i32, (g.sheet_h as f64 * s).ceil() as i32);
        let overlaid = ImageSurface::create(Format::ARgb32, w, h).unwrap();
        overlaid.set_device_scale(s, s);
        let still_ms;
        {
            let cr = Context::new(&overlaid).unwrap();
            cr.set_source_rgb(0.0, 0.0, 0.0);
            let _ = cr.paint();
            let t = std::time::Instant::now();
            view::render_with(&cr, &ui, &layout, &icons, &font, s, [true, true]);
            still_ms = t.elapsed().as_secs_f64() * 1000.0;
            let o = view::SpinOverlay::new(&ui, (g.sheet_w as f64, g.sheet_h as f64), [Some(ui.emblem_angle[0]), Some(ui.emblem_angle[1])]);
            for (cx, cy, angle, hovered) in o.emblems.into_iter().flatten() {
                view::draw_emblem_turned(&cr, g.k, cx, cy, angle, hovered);
            }
        }
        let overlaid = gdk::pixbuf_get_from_surface(&overlaid, 0, 0, w, h).unwrap();
        overlaid.savev(dir.join("emblem-mid-spin-overlay-path.png"), "png", &[]).unwrap();
        let (a, b) = (full.read_pixel_bytes(), overlaid.read_pixel_bytes());
        let differing = a.iter().zip(b.iter()).filter(|(x, y)| (**x as i32 - **y as i32).abs() > 2).count();
        println!("overlay path vs full render: {differing} of {} bytes differ by more than 2", a.len());
        assert!(differing * 1000 < a.len(), "the spin's path paints what the full render paints");
        // what one spin frame costs the CPU: the emblem alone, into a node of its size, vs the whole sheet
        let r = layout::emblem_radius(&g) + 2.0;
        let node = ImageSurface::create(Format::ARgb32, (2.0 * r * s).ceil() as i32, (2.0 * r * s).ceil() as i32).unwrap();
        node.set_device_scale(s, s);
        let cr = Context::new(&node).unwrap();
        let t = std::time::Instant::now();
        let n = 200;
        for i in 0..n {
            view::draw_emblem_turned(&cr, g.k, r, r, i as f64 * 0.05, false);
        }
        let emblem_ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let full_ms = {
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(s, s);
            let cr = Context::new(&surface).unwrap();
            let t = std::time::Instant::now();
            for _ in 0..5 {
                view::render(&cr, &ui, &layout, &icons, &font, s);
            }
            t.elapsed().as_secs_f64() * 1000.0 / 5.0
        };
        println!("CPU per frame at device scale 2: one emblem {emblem_ms:.3} ms vs the whole sheet {full_ms:.2} ms (the cached sheet without it: {still_ms:.2} ms, once per spin)");
        // the sort menus as normandy-menu gets them
        let mut json = String::from("{\n");
        for (n, mode) in Mode::ALL.into_iter().enumerate() {
            let items = sort::menu_items(mode, sort::Sorts::default().get(mode));
            json.push_str(&format!("  \"{}\": {}{}\n", mode.label(), menu::to_json(&items), if n < 2 { "," } else { "" }));
        }
        json.push('}');
        std::fs::write(dir.join("sort-menus.json"), &json).unwrap();
        println!("{json}");
    }

    /// Renders Search's Exact | Fuzzy | Both toggle and the highlighted Amalgam results at the launcher's default scale 0.75,
    /// device scale 2, to scratch/launcher-amalgam/*.png: the resting plate (Exact), a query with made-up file results
    /// (Fuzzy, the second card selected, Both hovered), and Amalgam unavailable. Nothing is asked or started: the
    /// results are built from a reply text, as `on_ams_answer` would.
    /// `cargo test --release -p normandy-launcher --lib -- --ignored --exact tests::render_amalgam_previews`
    #[test]
    #[ignore]
    fn render_amalgam_previews() {
        use search::{AmsAvail, AmsMode};
        gtk::init().expect("GTK needs a display for the icon theme");
        draw::load_bundled_font();
        let settings = kde_settings::load();
        let icons = view::Icons::new(&settings.icon_theme);
        let mut ui = view::Ui::new();
        ui.data = Data::load();
        ui.backdrop = view::Backdrop::None;
        let system = layout::Metrics::new(10.0, 8.0, 0.0, None);
        let m = layout::Metrics::new(7.5, 6.0, 0.0, None).with_icon_scale(0.75).with_text_floor((system.font_px, system.small_px));
        ui.geo = Geo::new(&m);
        let home = glib::home_dir();
        let path = |p: &str| format!("[{}]", home.join(p).as_os_str().as_encoded_bytes().iter().map(|b| b.to_string()).collect::<Vec<_>>().join(","));
        let entry = |p: &str, name_len: usize, kind: &str| format!(r#"{{"path": {}, "name_start": {}, "kind": "{kind}"}}"#, path(p), home.join(p).as_os_str().len() - name_len);
        let reply = format!(
            r#"{{"search": {{"entries": [{}, {}, {}, {}], "total": 4, "id": 1, "details": [{{"score": 90, "ranges": [[0, 6]], "mime": "text/markdown"}}, {{"score": 80, "ranges": [[0, 1], [4, 5], [9, 12]], "mime": "text/x-rust"}}, {{"score": 70, "ranges": [[0, 3]], "mime": "inode/directory"}}, {{"score": 60, "ranges": [[2, 4], [7, 9]], "mime": "application/pdf"}}]}}, "error": null}}"#,
            entry("Projects/normandy-shell/docs/roadmap.md", 10, "file"),
            entry("Projects/normandy-shell/launcher/src/search.rs", 9, "file"),
            entry("Projects/normandy-shell/launcher", 8, "folder"),
            entry("Documents/a-very-long-name-of-a-report-about-searching-files-2026.pdf", 59, "file"),
        );
        let search::AmsReply::Results { entries, .. } = search::parse_reply(&reply).expect("the made-up reply") else { panic!() };
        let hits = search::ams_hits(&entries, &home);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scratch/launcher-amalgam");
        std::fs::create_dir_all(&dir).unwrap();
        let scale = 2.0;
        let cases: [(&str, &str, AmsMode, AmsAvail, Option<Target>, usize, bool); 6] = [
            ("rest-exact", "", AmsMode::Exact, AmsAvail::Ready, None, 0, false),
            ("rest-hover-fuzzy", "", AmsMode::Exact, AmsAvail::Ready, Some(Target::SearchMode(AmsMode::Fuzzy)), 0, false),
            ("results-fuzzy", "rdmp srch", AmsMode::Fuzzy, AmsAvail::Ready, Some(Target::SearchMode(AmsMode::Both)), 1, true),
            ("starting-both", "roadmap", AmsMode::Both, AmsAvail::Starting, None, 0, false),
            ("unavailable", "roadmap", AmsMode::Exact, AmsAvail::Unavailable, None, 0, false),
            ("unavailable-krunner-fallback", "roadmap", AmsMode::Exact, AmsAvail::Unavailable, None, 0, false),
        ];
        for (name, query, mode, status, hover, selected, with_hits) in cases {
            ui.krunner_fallback = name.ends_with("fallback");
            ui.mode = Mode::Search;
            ui.search.reset();
            ui.search.query = query.to_string();
            ui.search.begin();
            ui.refresh_local();
            ui.ams_mode = mode;
            ui.ams_status = status;
            ui.hover = hover;
            if status == AmsAvail::Starting {
                ui.search.pending = 1;
            }
            if with_hits {
                ui.search.add_hits(search::AMS_ORDER, true, hits.clone());
            }
            ui.search.selected = selected;
            let layout = ui.layout();
            let (w, h) = ((ui.geo.sheet_w as f64 * scale).ceil() as i32, (ui.geo.sheet_h as f64 * scale).ceil() as i32);
            let surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
            surface.set_device_scale(scale, scale);
            {
                let cr = Context::new(&surface).unwrap();
                cr.set_source_rgb(0.0, 0.0, 0.0);
                let _ = cr.paint();
                view::render(&cr, &ui, &layout, &icons, &settings.font_family, scale);
            }
            let pixbuf = gdk::pixbuf_get_from_surface(&surface, 0, 0, w, h).expect("surface to pixbuf");
            pixbuf.savev(dir.join(format!("amalgam-{name}.png")), "png", &[]).unwrap();
            // the plate alone, larger: the toggle up close
            let g = ui.geo;
            let (cx, cy, cw, ch) = ((g.plate.x * scale) as i32, ((g.tab_row.y - 4.0) * scale) as i32, (g.plate.w * scale) as i32, ((g.plate.bottom() - g.tab_row.y + 8.0) * scale) as i32);
            let crop = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, true, 8, cw, ch).unwrap();
            pixbuf.copy_area(cx, cy, cw, ch, &crop, 0, 0);
            crop.savev(dir.join(format!("amalgam-{name}-plate.png")), "png", &[]).unwrap();
            println!("{name}: {} cards, bar shows results for {query:?}", ui.search.hits.len());
        }
    }
}
