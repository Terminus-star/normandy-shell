//! The gio backend: one folder listed with gio, with the `desktop:/` rules KDE's desktop worker adds on top of a plain
//! listing (docs/research-desktop-icons.md section 2): a `.desktop` file shows its `Name=`, and is hidden when its
//! `TryExec=` program is missing or it says `Hidden=true` / `NoDisplay=true`; a folder's `.directory` gives its name and
//! icon. Read-only: nothing here creates, renames or deletes a file.
//!
//! Live updates: a gio `FileMonitor` on the folder (WATCH_MOVES, so a rename is ONE event with both names), whose events
//! are coalesced and then answered with a full rescan. A `thumbs::ThumbIndex` memoises thumbnail validation across
//! rescans and watches the thumbnail cache so newly written valid thumbnails update `Item.thumb` through the same
//! coalescer.
//!
//! Why rescan and not patch: a desktop folder holds tens of files, a rescan costs well under a millisecond per file,
//! and it can never drift from the disk (patching has to get every event order right: rename onto an existing name,
//! create+delete inside one burst, events for the folder itself...). The only thing a rescan loses is "which file was
//! renamed to which", so those pairs are collected from the events and handed out with the new list (the position
//! store moves the icon's cell along). A line is only emitted when the list really differs from the last one.

use std::any::Any;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk::gio::{self, prelude::*};
use gtk::glib;

use crate::model::{Item, OnChange, Source};
use crate::thumbs;

/// The gio backend as a `Source` (uses default `thumbs::ThumbConfig`).
pub struct GioSource;

impl GioSource {
    /// A gio source with an explicit thumbnail configuration (e.g. a temp cache root in tests).
    pub fn with_config(thumbs: thumbs::ThumbConfig) -> ConfiguredGioSource {
        ConfiguredGioSource { thumbs }
    }
}

/// A `GioSource` carrying a custom `thumbs::ThumbConfig`.
pub struct ConfiguredGioSource {
    thumbs: thumbs::ThumbConfig,
}

impl Source for GioSource {
    fn open(&self, folder: &Path, on_change: OnChange) -> Box<dyn Any> {
        Box::new(watch(folder, on_change))
    }
}

impl Source for ConfiguredGioSource {
    fn open(&self, folder: &Path, on_change: OnChange) -> Box<dyn Any> {
        Box::new(watch_with_config(folder, self.thumbs.clone(), on_change))
    }
}

/// The attributes `scan` needs, asked for in one go (gio fetches only these).
const ATTRS: &str = "standard::name,standard::display-name,standard::type,standard::is-hidden,\
standard::content-type,standard::icon,standard::size,time::modified,standard::is-symlink";

/// Lists `dir`. A missing or unreadable folder is an empty desktop, not an error (it may come back; the monitor sees it).
/// Unreadable single entries are skipped. Sorted by path.
pub fn scan(dir: &Path) -> Vec<Item> {
    let mut thumbs = thumbs::ThumbIndex::new(thumbs::ThumbConfig::default());
    scan_with(dir, &mut thumbs)
}

/// Lists `dir` using `thumbs` for memoised thumbnail lookups and updates its tracked set.
pub fn scan_with(dir: &Path, thumbs: &mut dyn thumbs::ThumbCache) -> Vec<Item> {
    let folder = gio::File::for_path(dir);
    let Ok(entries) = folder.enumerate_children(ATTRS, gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE) else {
        thumbs.sync_tracked(&[]);
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut tracked = Vec::new();
    while let Ok(Some(info)) = entries.next_file(gio::Cancellable::NONE) {
        if let Some(item) = item_of(&folder, &info, thumbs, &mut tracked) {
            items.push(item);
        }
    }
    thumbs.sync_tracked(&tracked);
    items.sort_by(|a, b| a.path.cmp(&b.path));
    items
}

fn item_of(
    folder: &gio::File,
    info: &gio::FileInfo,
    thumbs: &mut dyn thumbs::ThumbCache,
    tracked: &mut Vec<(PathBuf, thumbs::FileMeta)>,
) -> Option<Item> {
    // dotfiles and names listed in a `.hidden` file: hidden, as desktop:/ does without "show hidden files"
    if info.is_hidden() {
        return None;
    }
    let file_name = info.name().to_string_lossy().into_owned();
    let file = folder.child(&file_name);
    let file_path = file.path()?;
    let path = file_path.to_string_lossy().into_owned();
    let mut name = info.display_name().to_string();
    let mut icons = content_icon_names(info);
    let mut thumb = None;
    // an `Icon=` from the file goes in front of what gio knows: if the theme lacks it, the generic ones still show
    let mut put_first = |icon: String| {
        icons.retain(|i| *i != icon);
        icons.insert(0, icon);
    };
    match info.file_type() {
        gio::FileType::Directory => {
            // a folder's own `.directory` (KDE): Name= and Icon=, nothing hidden
            if let Some(keys) = load_key_file(&file_path.join(".directory")) {
                if let Some(n) = read_name(&keys) {
                    name = n;
                }
                if let Some(i) = read_icon(&keys) {
                    put_first(i);
                }
            }
        }
        _ if file_name.ends_with(".desktop") => {
            // a launcher that cannot be read is still a file: shown under its file name (as KDE does)
            if let Some(keys) = load_key_file(&file_path) {
                let rules = launcher_rules(&keys, &program_exists)?;
                name = rules.name.unwrap_or(name);
                if let Some(i) = rules.icon {
                    put_first(i);
                }
            }
        }
        _ => {
            let meta = thumbs::FileMeta {
                mtime: info.attribute_uint64("time::modified"),
                size: info.attribute_uint64("standard::size"),
            };
            thumb = thumbs.lookup(&file_path, meta);
            tracked.push((file_path, meta));
        }
    }
    let is_link = info.is_symlink();
    Some(Item {
        name,
        file_name,
        path,
        icons,
        thumb,
        is_dir: info.file_type() == gio::FileType::Directory,
        is_link,
        is_hidden: info.is_hidden(),
        size: info.attribute_uint64("standard::size"),
        mtime: info.attribute_uint64("time::modified"),
        overlays: if is_link { vec!["emblem-symbolic-link".to_string()] } else { Vec::new() },
    })
}

fn load_key_file(path: &Path) -> Option<glib::KeyFile> {
    let keys = glib::KeyFile::new();
    keys.load_from_file(path, glib::KeyFileFlags::NONE).ok()?;
    Some(keys)
}

const GROUP: &str = "Desktop Entry";

fn read_name(keys: &glib::KeyFile) -> Option<String> {
    // the localised Name (Name[de]=… when LANG says so), like KDesktopFile::readName
    keys.locale_string(GROUP, "Name", None).ok().map(|s| s.to_string()).filter(|s| !s.is_empty())
}

fn read_icon(keys: &glib::KeyFile) -> Option<String> {
    keys.locale_string(GROUP, "Icon", None).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// What a visible launcher overrides.
#[derive(Debug, PartialEq)]
pub struct LauncherShown {
    pub name: Option<String>,
    pub icon: Option<String>,
}

/// The desktop:/ rules for a `.desktop` file: `None` = hidden (`Hidden=true`, `NoDisplay=true`, or a `TryExec=` program
/// that is not there). Deliberately NOT Kickoff's rules (`Type`, `OnlyShowIn`): a `Type=Link` launcher belongs on a
/// desktop. `program_exists` is passed in so tests do not depend on what is installed.
pub fn launcher_rules(keys: &glib::KeyFile, program_exists: &dyn Fn(&str) -> bool) -> Option<LauncherShown> {
    let flag = |key: &str| keys.boolean(GROUP, key).unwrap_or(false);
    if flag("Hidden") || flag("NoDisplay") {
        return None;
    }
    if let Ok(try_exec) = keys.string(GROUP, "TryExec") {
        let try_exec = try_exec.trim();
        if !try_exec.is_empty() && !program_exists(try_exec) {
            return None;
        }
    }
    Some(LauncherShown { name: read_name(keys), icon: read_icon(keys) })
}

/// Is `program` there: an absolute path to an executable file, or a name found on `PATH` (same rule as the launcher).
pub fn program_exists(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if program.starts_with('/') {
        return std::fs::metadata(program).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    }
    glib::find_program_in_path(program).is_some()
}

/// Every icon name gio gives the file, most specific first (from its content type: `text-plain`, then the generic
/// `text-x-generic`; `folder`; `application-x-desktop` …), then `unknown` as the last resort. Prototype B kept only the
/// first name, so a theme without `text-plain` showed a blank instead of its generic text icon. The symbolic variants
/// gio adds are left out: the desktop draws full-colour icons.
fn content_icon_names(info: &gio::FileInfo) -> Vec<String> {
    let icon = info.icon().or_else(|| info.content_type().map(|t| gio::content_type_get_icon(&t)));
    let mut names: Vec<String> = Vec::new();
    if let Some(themed) = icon.and_then(|i| i.downcast::<gio::ThemedIcon>().ok()) {
        for n in themed.names() {
            let n = n.to_string();
            if !n.ends_with("-symbolic") && !names.contains(&n) {
                names.push(n);
            }
        }
    }
    names.retain(|n| n != "unknown");
    names.push("unknown".to_string());
    names
}

/// Coalescing as a pure state machine (times in ms, passed in, so it is unit-tested without a main loop): flush once the
/// folder has been quiet for `quiet` ms, but never later than `max_wait` ms after the first event of a burst (a program
/// writing a file for seconds must not freeze the desktop).
#[derive(Debug)]
pub struct Coalescer {
    quiet: u64,
    max_wait: u64,
    first: Option<u64>,
    last: u64,
}

impl Coalescer {
    pub fn new(quiet: u64, max_wait: u64) -> Self {
        Self { quiet, max_wait, first: None, last: 0 }
    }

    /// An event arrived at `now`.
    pub fn poke(&mut self, now: u64) {
        self.first.get_or_insert(now);
        self.last = now;
    }

    /// The absolute time the pending flush is due, or `None` when nothing is pending.
    pub fn due(&self) -> Option<u64> {
        self.first.map(|first| (self.last + self.quiet).min(first + self.max_wait))
    }

    /// True (and back to idle) when a flush is due at `now`.
    pub fn take_due(&mut self, now: u64) -> bool {
        if self.due().is_some_and(|due| now >= due) {
            self.first = None;
            true
        } else {
            false
        }
    }
}

struct State {
    dir: PathBuf,
    coalescer: Coalescer,
    /// a timer is pending (it re-arms itself until the coalescer says due; never removed early, so no SourceId juggling)
    armed: bool,
    renames: Vec<(String, String)>,
    last: Option<Vec<Item>>,
    on_change: OnChange,
    /// The monitor on the folder, or, while the folder does not exist yet, on its parent. Dropping a `FileMonitor`
    /// stops it, so it lives here and goes with the state.
    monitor: Option<gio::FileMonitor>,
    /// Memoised thumbnail cache and cache-dir monitors; dropped together with `Watcher`.
    thumbs: Box<dyn thumbs::ThumbCache>,
}

/// Keeps the monitors alive. Hold it for as long as updates are wanted.
pub struct Watcher {
    _state: Rc<RefCell<State>>,
}

const QUIET_MS: u64 = 120;
const MAX_WAIT_MS: u64 = 1000;

fn now_ms() -> u64 {
    (glib::monotonic_time() / 1000) as u64
}

/// Scans `dir` now (calls `on_change` with the first list) and then after every coalesced change.
/// A missing `dir` gives an empty list. Prototype B relied on GLib's inotify backend for the missing path, which polls
/// it only every few seconds. Here the parent folder is watched instead and, as soon as it reports the folder, the
/// monitor is moved onto the folder itself, so a late folder shows up after the same quiet window as any other change.
pub fn watch(dir: &Path, on_change: OnChange) -> Watcher {
    watch_with_config(dir, thumbs::ThumbConfig::default(), on_change)
}

/// Like `watch`, using `thumb_config` for thumbnail lookup and cache watching.
pub fn watch_with_config(dir: &Path, thumb_config: thumbs::ThumbConfig, on_change: OnChange) -> Watcher {
    let state = Rc::new(RefCell::new(State {
        dir: dir.to_path_buf(),
        coalescer: Coalescer::new(QUIET_MS, MAX_WAIT_MS),
        armed: false,
        renames: Vec::new(),
        last: None,
        on_change,
        monitor: None,
        thumbs: Box::new(thumbs::ThumbIndex::new(thumb_config)),
    }));
    // monitors first, then the first scan: a file or thumbnail written in between is never missed (it only costs one
    // extra, unchanged rescan, which reports nothing)
    install_monitor(&state);
    install_thumb_watch(&state);
    flush(&state);
    Watcher { _state: state }
}

fn install_thumb_watch(state: &Rc<RefCell<State>>) {
    let weak = Rc::downgrade(state);
    state.borrow_mut().thumbs.start_watch(Rc::new(move |event| {
        let Some(state) = weak.upgrade() else { return };
        let changed = state.borrow_mut().thumbs.handle_watch_event(event);
        if changed {
            state.borrow_mut().coalescer.poke(now_ms());
            arm(&state);
        }
    }));
}

/// Puts the monitor on the folder, or on its parent if the folder is missing and the parent is there.
fn install_monitor(state: &Rc<RefCell<State>>) {
    let dir = state.borrow().dir.clone();
    let parent = dir.parent().filter(|p| !dir.is_dir() && p.is_dir()).map(Path::to_path_buf);
    let watched = parent.clone().unwrap_or_else(|| dir.clone());
    let monitor = match gio::File::for_path(&watched).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("normandy-desktop: cannot watch {}: {e}", watched.display());
            state.borrow_mut().monitor = None;
            return;
        }
    };
    let waiting_for_folder = parent.is_some();
    let weak = Rc::downgrade(state);
    monitor.connect_changed(move |_, file, other, event| {
        let Some(state) = weak.upgrade() else { return };
        if waiting_for_folder {
            // the parent has other files too: only the folder showing up matters
            if !state.borrow().dir.is_dir() {
                return;
            }
            // Moves the monitor onto the folder. The old monitor (the one running this very callback) is dropped here;
            // GLib holds a reference for the duration of the emission, so that is safe.
            install_monitor(&state);
        } else if event == gio::FileMonitorEvent::Renamed {
            if let (Some(old), Some(new)) = (file.basename(), other.and_then(|o| o.basename())) {
                state.borrow_mut().renames.push((old.to_string_lossy().into_owned(), new.to_string_lossy().into_owned()));
            }
        }
        state.borrow_mut().coalescer.poke(now_ms());
        arm(&state);
    });
    let old = state.borrow_mut().monitor.replace(monitor);
    drop(old);
    // the folder may have been made between the check above and the monitor going live: look once more
    if waiting_for_folder && dir.is_dir() {
        install_monitor(state);
        state.borrow_mut().coalescer.poke(now_ms());
        arm(state);
    }
}

/// Makes sure one timer is waiting for the coalescer's due time.
fn arm(state: &Rc<RefCell<State>>) {
    let wait = {
        let mut s = state.borrow_mut();
        let Some(due) = s.coalescer.due() else { return };
        if s.armed {
            return;
        }
        s.armed = true;
        due.saturating_sub(now_ms())
    };
    let weak = Rc::downgrade(state);
    glib::timeout_add_local_once(Duration::from_millis(wait), move || {
        let Some(state) = weak.upgrade() else { return };
        state.borrow_mut().armed = false;
        let due = state.borrow_mut().coalescer.take_due(now_ms());
        if due {
            flush(&state);
        } else {
            arm(&state); // more events came in: wait for the new due time
        }
    });
}

/// Rescans and reports, if the list changed (or if it is the first list). An unchanged list is never reported, even
/// after a rename (an atomic save renames a temp file over the real one; a dotfile rename is invisible): its pairs
/// are dropped, because no icon moved.
fn flush(state: &Rc<RefCell<State>>) {
    let list = {
        let mut s = state.borrow_mut();
        let dir = s.dir.clone();
        scan_with(&dir, s.thumbs.as_mut())
    };
    let renames = std::mem::take(&mut state.borrow_mut().renames);
    if state.borrow().last.as_ref() == Some(&list) {
        return;
    }
    state.borrow_mut().last = Some(list.clone());
    // a shared borrow is held during the callback: it must not call back into this watcher (none of ours does)
    let s = state.borrow();
    (s.on_change)(&list, &renames);
}

#[cfg(test)]
#[allow(clippy::type_complexity)] // the tests record (thumb, delay) pairs; an alias would only hide that
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Instant;

    fn keys(text: &str) -> glib::KeyFile {
        let k = glib::KeyFile::new();
        k.load_from_data(&format!("[Desktop Entry]\n{text}"), glib::KeyFileFlags::NONE).unwrap();
        k
    }

    #[test]
    fn launchers_follow_desktop_worker_rules() {
        let only_sh = |p: &str| p == "sh" || p == "/bin/sh";
        let shown = |t: &str| launcher_rules(&keys(t), &only_sh);
        assert_eq!(shown("Name=Steam Big Picture\nIcon=steam"), Some(LauncherShown { name: Some("Steam Big Picture".into()), icon: Some("steam".into()) }));
        assert_eq!(shown("Hidden=true"), None);
        assert_eq!(shown("NoDisplay=true"), None);
        assert_eq!(shown("NoDisplay=false\nName=X").map(|s| s.name), Some(Some("X".into())));
        assert_eq!(shown("TryExec=missing-program"), None);
        assert!(shown("TryExec=sh").is_some());
        assert!(shown("TryExec=/bin/sh").is_some());
        // an empty TryExec is no condition; Type=Link stays (Kickoff would hide it, the desktop does not)
        assert!(shown("TryExec=\nType=Link\nURL=https://kde.org").is_some());
        // no Name: the caller keeps the file name
        assert_eq!(shown("Icon=folder"), Some(LauncherShown { name: None, icon: Some("folder".into()) }));
    }

    #[test]
    fn real_program_lookup() {
        assert!(program_exists("sh"));
        assert!(!program_exists("/nonexistent/definitely-not-here"));
        assert!(!program_exists("no-such-program-anywhere-b"));
    }

    #[test]
    fn generic_icon_is_in_the_chain() {
        let dir = crate::test_dir("icons");
        std::fs::write(dir.join("foo.unknownext"), "x").unwrap();
        std::fs::write(dir.join("note.txt"), "x").unwrap();
        std::fs::write(dir.join("app.desktop"), "[Desktop Entry]\nName=App\nIcon=my-own-icon\n").unwrap();
        let items = scan(&dir);
        let icons = |file: &str| items.iter().find(|i| i.file_name == file).unwrap().icons.clone();
        // text: the specific name first, the generic one after it, `unknown` last
        let txt = icons("note.txt");
        assert_eq!(txt.first().map(String::as_str), Some("text-plain"));
        assert!(txt.contains(&"text-x-generic".to_string()), "{txt:?}");
        assert_eq!(txt.last().map(String::as_str), Some("unknown"));
        // a name nobody knows still gets a generic icon and the last resort
        let unk = icons("foo.unknownext");
        assert!(unk.len() >= 2, "{unk:?}");
        assert!(unk[..unk.len() - 1].iter().any(|n| n.ends_with("-generic") || n == "application-octet-stream"), "{unk:?}");
        assert_eq!(unk.last().map(String::as_str), Some("unknown"));
        // a launcher's Icon= goes in front of the content-type names
        let app = icons("app.desktop");
        assert_eq!(app.first().map(String::as_str), Some("my-own-icon"));
        assert_eq!(app.last().map(String::as_str), Some("unknown"));
        // the JSON `icon` is the first name
        assert_eq!(items.iter().find(|i| i.file_name == "app.desktop").unwrap().icon(), "my-own-icon");
    }

    #[test]
    fn a_burst_flushes_once_after_quiet() {
        let mut c = Coalescer::new(100, 1000);
        assert_eq!(c.due(), None);
        assert!(!c.take_due(0));
        c.poke(0);
        c.poke(30);
        c.poke(60);
        assert_eq!(c.due(), Some(160));
        assert!(!c.take_due(159));
        assert!(c.take_due(160));
        // back to idle: nothing more to flush
        assert_eq!(c.due(), None);
        assert!(!c.take_due(10_000));
    }

    #[test]
    fn a_never_ending_burst_flushes_at_max_wait() {
        let mut c = Coalescer::new(100, 1000);
        let mut flushes = Vec::new();
        // an event every 50 ms for 2.5 s: quiet never happens
        for t in (0..2500).step_by(50) {
            if c.take_due(t) {
                flushes.push(t);
            }
            c.poke(t);
        }
        // the second burst starts with the event at 1000, so it is cut at 2000
        assert_eq!(flushes, [1000, 2000]);
    }

    #[test]
    fn the_monitor_coalesces_a_real_burst() {
        // end to end in a real main loop: 20 files created at once give the start line and ONE change line
        let _loop = crate::main_loop_guard();
        let dir = crate::test_dir("watch-burst");
        // the GLOBAL default context, as in the program: timeout_add_local attaches there (not to a pushed
        // thread-default one), so a private context would never see the timers. main_loop_guard() keeps the tests
        // that use it from running at the same time.
        let seen: Rc<RefCell<Vec<usize>>> = Rc::default();
        let s = seen.clone();
        let _w = watch(&dir, Box::new(move |list, _| s.borrow_mut().push(list.len())));
        for i in 0..20 {
            std::fs::write(dir.join(format!("f{i}")), "x").unwrap();
        }
        let main_loop = glib::MainLoop::new(None, false);
        // after the burst has flushed: an atomic save (temp file renamed over f0) leaves the same list, so no line
        // (an item now carries its modification time, D5: the save puts f0's old time back, else it is a real change)
        let m0 = std::fs::metadata(dir.join("f0")).unwrap().modified().unwrap();
        let d = dir.clone();
        glib::timeout_add_local_once(Duration::from_millis(400), move || {
            std::fs::write(d.join(".f0.tmp"), "y").unwrap();
            std::fs::rename(d.join(".f0.tmp"), d.join("f0")).unwrap();
            std::fs::File::options().write(true).open(d.join("f0")).unwrap().set_modified(m0).unwrap();
        });
        let l = main_loop.clone();
        glib::timeout_add_local_once(Duration::from_millis(900), move || l.quit());
        main_loop.run();
        assert_eq!(*seen.borrow(), [0, 20]);
    }

    #[test]
    fn missing_folder_is_noticed_fast() {
        // the folder does not exist at start; it is made (with a file in it) 200 ms later. GLib's own handling of a
        // missing path polls every few seconds (prototype B); the parent-folder watch must report it within 1 s.
        let _loop = crate::main_loop_guard();
        let parent = crate::test_dir("watch-late");
        let dir = parent.join("later");
        let main_loop = glib::MainLoop::new(None, false);
        let made: Rc<Cell<Option<Instant>>> = Rc::default();
        let seen: Rc<RefCell<Vec<(usize, Option<Duration>)>>> = Rc::default();
        let (s, m, l) = (seen.clone(), made.clone(), main_loop.clone());
        let _w = watch(
            &dir,
            Box::new(move |list, _| {
                s.borrow_mut().push((list.len(), m.get().map(|t| t.elapsed())));
                if !list.is_empty() {
                    l.quit();
                }
            }),
        );
        let (d, m) = (dir.clone(), made.clone());
        glib::timeout_add_local_once(Duration::from_millis(200), move || {
            m.set(Some(Instant::now()));
            std::fs::create_dir(&d).unwrap();
            std::fs::write(d.join("hello.txt"), "x").unwrap();
        });
        // safety net: an old-style 4 s poll would still be waiting here and the asserts below fail
        let l = main_loop.clone();
        glib::timeout_add_local_once(Duration::from_millis(2500), move || l.quit());
        main_loop.run();
        let seen = seen.borrow();
        assert_eq!(seen.first(), Some(&(0, None)), "first an empty list: {seen:?}");
        let (len, after) = seen.last().copied().unwrap();
        assert_eq!(len, 1, "the late folder's file never showed: {seen:?}");
        assert!(after.unwrap() < Duration::from_secs(1), "too slow: {after:?}");
    }

    #[test]
    fn thumbnail_watch_updates_item_and_ignores_unrelated() {
        let _loop = crate::main_loop_guard();
        let dir = crate::test_dir("watch-thumb-dir");
        let cache_root = crate::test_dir("watch-thumb-cache");
        std::fs::create_dir_all(cache_root.join("normal")).unwrap();

        let photo = dir.join("photo.png");
        std::fs::write(&photo, "fake-image-bytes").unwrap();
        let gfile = gio::File::for_path(&photo);
        let info = gfile
            .query_info("standard::size,time::modified", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
            .unwrap();
        let uri = gfile.uri().to_string();
        let mtime = info.attribute_uint64("time::modified").to_string();
        let size = info.attribute_uint64("standard::size").to_string();
        let expected_path = cache_root.join("normal").join(thumbs::thumbnail_name(&uri));

        let main_loop = glib::MainLoop::new(None, false);
        let written_at: Rc<Cell<Option<Instant>>> = Rc::default();
        let seen: Rc<RefCell<Vec<(Option<String>, Option<Duration>)>>> = Rc::default();
        let (s, w, l) = (seen.clone(), written_at.clone(), main_loop.clone());
        let src = GioSource::with_config(thumbs::ThumbConfig { root: cache_root.clone(), ..Default::default() });
        let _handle = src.open(
            &dir,
            Box::new(move |list, _| {
                let thumb = list.iter().find(|i| i.file_name == "photo.png").and_then(|i| i.thumb.clone());
                let got_thumb = thumb.is_some();
                s.borrow_mut().push((thumb, w.get().map(|t| t.elapsed())));
                if got_thumb {
                    l.quit();
                }
            }),
        );

        // Unrelated thumbnail written first: must not trigger any emission.
        let unrelated_root = cache_root.clone();
        glib::timeout_add_local_once(Duration::from_millis(100), move || {
            let other_uri = "file:///somewhere/else/unrelated.png";
            let other_png = thumbs::test_ztxt_png(&[("Thumb::URI", other_uri), ("Thumb::MTime", "1")]);
            std::fs::write(unrelated_root.join("normal").join(thumbs::thumbnail_name(other_uri)), other_png).unwrap();
        });

        // Valid zTXt thumbnail written atomically via temp + rename: must upgrade `Item.thumb` within 1 s.
        let (target_path, w_cell) = (expected_path.clone(), written_at.clone());
        glib::timeout_add_local_once(Duration::from_millis(350), move || {
            let png = thumbs::test_ztxt_png(&[("Thumb::URI", &uri), ("Thumb::MTime", &mtime), ("Thumb::Size", &size)]);
            let tmp = target_path.with_extension("tmp");
            w_cell.set(Some(Instant::now()));
            std::fs::write(&tmp, png).unwrap();
            std::fs::rename(&tmp, &target_path).unwrap();
        });

        let l = main_loop.clone();
        glib::timeout_add_local_once(Duration::from_millis(2000), move || l.quit());
        main_loop.run();

        let seen = seen.borrow();
        assert_eq!(seen.len(), 2, "expected initial None + one thumb update (unrelated must be ignored): {seen:?}");
        assert_eq!(seen[0].0, None);
        assert_eq!(seen[1].0, Some(expected_path.to_string_lossy().into_owned()));
        assert!(seen[1].1.unwrap() < Duration::from_secs(1), "thumb update too slow: {:?}", seen[1].1);
    }

    #[test]
    fn thumbnail_watch_handles_late_size_dir() {
        // `normal/` does not exist at start; creating it and writing a thumbnail must be noticed via the root watch
        // within 1 s (no fallback to GLib's ~4 s missing-path poll).
        let _loop = crate::main_loop_guard();
        let dir = crate::test_dir("watch-thumb-late-dir");
        let cache_root = crate::test_dir("watch-thumb-late-cache");

        let photo = dir.join("late.png");
        std::fs::write(&photo, "img").unwrap();
        let gfile = gio::File::for_path(&photo);
        let info = gfile
            .query_info("standard::size,time::modified", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
            .unwrap();
        let uri = gfile.uri().to_string();
        let mtime = info.attribute_uint64("time::modified").to_string();
        let expected_path = cache_root.join("normal").join(thumbs::thumbnail_name(&uri));

        let main_loop = glib::MainLoop::new(None, false);
        let written_at: Rc<Cell<Option<Instant>>> = Rc::default();
        let seen: Rc<RefCell<Vec<(Option<String>, Option<Duration>)>>> = Rc::default();
        let (s, w, l) = (seen.clone(), written_at.clone(), main_loop.clone());
        let src = GioSource::with_config(thumbs::ThumbConfig { root: cache_root.clone(), ..Default::default() });
        let _handle = src.open(
            &dir,
            Box::new(move |list, _| {
                let thumb = list.iter().find(|i| i.file_name == "late.png").and_then(|i| i.thumb.clone());
                let got_thumb = thumb.is_some();
                s.borrow_mut().push((thumb, w.get().map(|t| t.elapsed())));
                if got_thumb {
                    l.quit();
                }
            }),
        );

        let (root_c, target_path, w_cell) = (cache_root.clone(), expected_path.clone(), written_at.clone());
        glib::timeout_add_local_once(Duration::from_millis(200), move || {
            let png = thumbs::test_ztxt_png(&[("Thumb::URI", &uri), ("Thumb::MTime", &mtime)]);
            w_cell.set(Some(Instant::now()));
            std::fs::create_dir(root_c.join("normal")).unwrap();
            std::fs::write(&target_path, png).unwrap();
        });

        let l = main_loop.clone();
        glib::timeout_add_local_once(Duration::from_millis(2000), move || l.quit());
        main_loop.run();

        let seen = seen.borrow();
        assert_eq!(seen.first().map(|(t, _)| t.clone()), Some(None));
        let (thumb, after) = seen.last().cloned().unwrap();
        assert_eq!(thumb, Some(expected_path.to_string_lossy().into_owned()));
        assert!(after.unwrap() < Duration::from_secs(1), "late size dir too slow: {after:?}");
    }
}
