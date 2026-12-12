//! What the launcher shows: the pinned apps (Plasma's own favourites, read from KDE's activity database), all installed
//! applications, and the recent files. The pure parts (time text, resource parsing, file type labels, the database
//! query) are unit-tested; the parts that talk to GIO / GTK are thin wrappers around them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gtk::gio::{self, prelude::*};
use gtk::prelude::RecentManagerExt;
use gtk::glib::{self, Unichar};
use rusqlite::{Connection, OpenFlags};

/// The agent name Plasma's Kickoff / Kicker menus store their favourites under in the activity database.
pub const PIN_AGENT: &str = "org.kde.plasma.favorites.applications";
/// The agent Kickoff uses for favourite files, folders and URLs.
pub const PIN_AGENT_DOCUMENTS: &str = "org.kde.plasma.favorites.documents";
/// How many recent files are kept at most (the Files mode scrolls through them).
const MAX_RECENT: usize = 60;

/// What a click on an entry does.
#[derive(Clone)]
pub enum Launch {
    /// An installed application (a .desktop file).
    App(gio::AppInfo),
    /// A file or folder, opened with its default handler (a folder opens in Dolphin).
    Uri(String),
    /// A pinned jump-list action (`applications:x.desktop?action=y`): its Exec line, run through GIO.
    Action { commandline: String, name: String },
}

/// What search matches an application against besides its name (from its .desktop file; empty for a pinned file).
#[derive(Clone, Default, Debug, PartialEq)]
pub struct AppText {
    /// The plain (untranslated) `Name` key.
    pub name_plain: String,
    pub generic: String,
    pub comment: String,
    pub keywords: Vec<String>,
    pub categories: Vec<String>,
    /// The jump-list actions: (name, Exec line).
    pub actions: Vec<(String, String)>,
    /// The Exec line as GIO reads it (the key apps are deduplicated by).
    pub commandline: String,
    /// The program's file name (`firefox` of `/usr/bin/firefox %u`).
    pub exec: String,
    /// The raw `Icon` key (a theme icon name or an absolute path) and the `StartupWMClass` key.
    pub icon_name: String,
    pub wm_class: String,
    /// Kickoff's second line under an application's name: the Comment, else the GenericName.
    pub description: String,
}

/// One tile: a pinned or installed application, or a pinned file / folder.
#[derive(Clone)]
pub struct Entry {
    pub text: AppText,
    pub name: String,
    /// The icon as GIO knows it, and its serialized form (the key of the icon cache).
    pub icon: Option<gio::Icon>,
    pub icon_key: String,
    pub launch: Launch,
}

/// One card of the recent-files list.
#[derive(Clone)]
pub struct FileCard {
    pub uri: String,
    pub name: String,
    /// "PNG image", "Folder", ...
    pub category: String,
    /// "Documents · 2 h ago"
    pub source: String,
    /// The file type's icon (from its MIME type) and its serialized form (the key of the icon cache).
    pub icon: Option<gio::Icon>,
    pub icon_key: String,
}

#[derive(Default)]
pub struct Data {
    pub pins: Vec<Entry>,
    /// The normalised favourite id of each pin, same order and length as `pins` (the menu needs it: an `Entry` has none).
    pub pin_ids: Vec<String>,
    pub apps: Vec<Entry>,
    /// When each app's .desktop file was last modified (Unix seconds, 0 unknown), same order and length as `apps`: the
    /// "Newest installed" order.
    pub app_installed: Vec<i64>,
    /// How much each application was used in the current activity (desktop id -> KDE's activity score): "Most used".
    pub app_usage: HashMap<String, f64>,
    pub files: Vec<FileCard>,
    /// Each recent file's last use (Unix seconds) and size in bytes (0 when unknown or not a local file), same order and
    /// length as `files`: the "Newest" and "Largest" orders.
    pub file_meta: Vec<(i64, u64)>,
}

impl Data {
    /// Reads everything again (done each time the launcher is shown, so pins and recent files are never stale).
    pub fn load() -> Self {
        // gio-rs has no DesktopAppInfo without an extra crate (gio-unix), so pins are matched against this one list.
        let installed = gio::AppInfo::all();
        let (pin_ids, pins) = load_pins(&installed);
        let (apps, app_installed) = load_apps(&installed);
        let (files, file_meta) = load_recent_files().into_iter().unzip();
        Self { pins, pin_ids, apps, app_installed, app_usage: load_usage(), files, file_meta }
    }

    /// The desktop id of app `i` (`org.kde.dolphin.desktop`; "" for none).
    pub fn app_id(&self, i: usize) -> String {
        match self.apps.get(i).map(|e| &e.launch) {
            Some(Launch::App(app)) => app.id().map(|s| s.to_string()).unwrap_or_default(),
            _ => String::new(),
        }
    }
}

/// When the file at `path` was last modified, in Unix seconds (0 when it cannot be read): an app's install time.
pub fn installed_time(path: &Path) -> i64 {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

/// KDE's activity database opened READ-ONLY (the launcher never writes it; pins change through kactivitymanagerd's D-Bus
/// API), with a short busy timeout; None (logged) when it cannot be opened.
fn open_activity_database() -> Option<Connection> {
    match Connection::open_with_flags(activity_database(), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) {
        Ok(c) => {
            let _ = c.busy_timeout(std::time::Duration::from_millis(500));
            Some(c)
        }
        Err(e) => {
            eprintln!("normandy-launcher: cannot read the activity database: {e}");
            None
        }
    }
}

/// The apps' usage scores of the current activity (`sort::usage_scores`); empty when the database cannot be read.
fn load_usage() -> HashMap<String, f64> {
    let Some(conn) = open_activity_database() else { return HashMap::new() };
    crate::sort::usage_scores(&conn, current_activity().as_deref()).unwrap_or_else(|e| {
        eprintln!("normandy-launcher: cannot read the app usage: {e}");
        HashMap::new()
    })
}

impl Data {
    /// What identifies the lists (each pin and app's name, launch target and icon, the app count, the file URIs): two
    /// loads with the same signature look and launch the same, so a refresh that changed nothing need not redraw. The
    /// target and icon are in it so an edited .desktop file (a new Exec= or Icon= under the same name) replaces the
    /// old entry instead of launching the old command until the launcher restarts.
    pub fn signature(&self) -> Vec<String> {
        let mut sig: Vec<String> = self.pins.iter().map(Entry::signature).collect();
        sig.push(format!("{} apps", self.apps.len()));
        sig.extend(self.apps.iter().map(Entry::signature));
        sig.extend(self.files.iter().map(|c| c.uri.clone()));
        sig
    }
}

impl Entry {
    /// The entry's name, what a click runs or opens, and its icon key, joined by a unit separator.
    fn signature(&self) -> String {
        let target = match &self.launch {
            Launch::App(_) => &self.text.commandline,
            Launch::Uri(uri) => uri,
            Launch::Action { commandline, .. } => commandline,
        };
        format!("{}\u{1f}{target}\u{1f}{}", self.name, self.icon_key)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Pure helpers

/// "just now" / "N min ago" / "N h ago" / "N d ago" for a file last used `then` seconds (Unix time), seen at `now`.
pub fn relative_time(now: i64, then: i64) -> String {
    let secs = now - then;
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3600 {
        format!("{} min ago", secs / 60)
    } else if secs < 86_400 {
        format!("{} h ago", secs / 3600)
    } else {
        format!("{} d ago", secs / 86_400)
    }
}

/// `applications:steam.desktop` (how Plasma names a pinned app) to the desktop file id `steam.desktop`.
pub fn desktop_id_of(resource: &str) -> Option<&str> {
    let id = resource.strip_prefix("applications:")?;
    (id.len() > ".desktop".len() && id.ends_with(".desktop")).then_some(id)
}

/// A label for a file when the system's MIME database has no description: "PNG file", "Folder", "File".
pub fn fallback_type_label(name: &str, is_dir: bool) -> String {
    if is_dir {
        return "Folder".to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.len() <= 5 => format!("{} file", ext.to_uppercase()),
        _ => "File".to_string(),
    }
}

/// The text of the type label with its first letter upper-cased ("plain text document" -> "Plain text document").
pub fn capitalise_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Is a row of the ResourceLink table (the activity it was pinned for) one this launcher shows? Pins for all activities
/// (":global", ":any") and for the current one.
fn keeps_activity(row_activity: &str, current: Option<&str>) -> bool {
    row_activity == ":global" || row_activity == ":any" || Some(row_activity) == current
}

/// The pinned resources (in database order, each once) from KDE's activity database: the links of both favourites agents
/// (applications; documents = files, folders, URLs), like Kickoff's query. Reads only.
pub fn pin_resources(conn: &Connection, current_activity: Option<&str>) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT usedActivity, targettedResource FROM ResourceLink WHERE initiatingAgent IN (?1, ?2) ORDER BY rowid",
    )?;
    let rows = statement.query_map([PIN_AGENT, PIN_AGENT_DOCUMENTS], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    let mut out: Vec<String> = Vec::new();
    for row in rows {
        let (activity, resource) = row?;
        if keeps_activity(&activity, current_activity) && !out.contains(&resource) {
            out.push(resource);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// Loading

fn icon_key(icon: &Option<gio::Icon>) -> String {
    icon.as_ref().and_then(|i| IconExt::to_string(i)).map(|s| s.to_string()).unwrap_or_default()
}

/// The desktop file of an application id (`org.kde.dolphin.desktop`): the user's data dir first, then the system's.
/// An id from a sub-folder, any depth (`kde4-foo.desktop` is `kde4/foo.desktop`, Wine's
/// `wine-Programs-Microsoft Word.desktop` is `wine/Programs/Microsoft Word.desktop`), is found too.
pub fn desktop_file_of(id: &str) -> Option<PathBuf> {
    let names = id_paths(id);
    data_dirs().into_iter().flat_map(|d| names.iter().map(move |n| d.join("applications").join(n))).find(|p| p.is_file())
}

/// The relative paths a desktop id can stand for: menu ids join folder names with `-`, so every `-` may be a `/` (the
/// id itself first). Up to 10 dashes all 2^n mixes are tried; past that only the id and its single splits.
fn id_paths(id: &str) -> Vec<String> {
    let dashes: Vec<usize> = id.match_indices('-').map(|(i, _)| i).collect();
    if dashes.len() > 10 {
        let mut names = vec![id.to_string()];
        names.extend(dashes.iter().map(|&i| format!("{}/{}", &id[..i], &id[i + 1..])));
        return names;
    }
    (0u32..1 << dashes.len())
        .map(|mask| {
            let mut name = id.as_bytes().to_vec();
            for (bit, &i) in dashes.iter().enumerate() {
                if mask & (1 << bit) != 0 {
                    name[i] = b'/';
                }
            }
            String::from_utf8(name).expect("'-' and '/' are both one byte")
        })
        .collect()
}

/// `$XDG_DATA_HOME` first, then `$XDG_DATA_DIRS` (the order that decides which file wins for one desktop id).
fn data_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for d in std::iter::once(glib::user_data_dir()).chain(glib::system_data_dirs()) {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

/// The generic name, keywords and program name search matches (read with GLib's key file parser; nothing when the desktop
/// file cannot be read).
fn app_text(app: &gio::AppInfo) -> AppText {
    thread_local! {
        /// Desktop files are read once per id: `Data::load` runs at every show and must not re-read hundreds of files.
        static CACHE: std::cell::RefCell<std::collections::HashMap<String, AppText>> = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let id = app.id().map(|s| s.to_string());
    if let Some(hit) = id.as_ref().and_then(|i| CACHE.with(|c| c.borrow().get(i).cloned())) {
        return hit;
    }
    // GIO hands back a quoted Exec program as it is (`"/opt/x/bin/clion"`): the quotes are not part of the file name
    let exec = app.executable().to_string_lossy().trim_matches(|c| c == '"' || c == '\'').rsplit('/').next().unwrap_or_default().to_string();
    let commandline = app.commandline().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let comment = app.description().map(|d| d.to_string()).unwrap_or_default();
    let mut text = AppText { exec, commandline, comment, ..AppText::default() };
    if let Some(path) = id.as_ref().and_then(|id| desktop_file_of(id)) {
        let file = glib::KeyFile::new();
        if file.load_from_file(&path, glib::KeyFileFlags::NONE).is_ok() {
            let group = "Desktop Entry";
            let list = |key: &str| -> Vec<String> { file.string_list(group, key).map(|l| l.iter().map(|s| s.to_string()).collect()).unwrap_or_default() };
            text.name_plain = file.string(group, "Name").map(|s| s.to_string()).unwrap_or_default();
            text.generic = file.locale_string(group, "GenericName", None).map(|s| s.to_string()).unwrap_or_default();
            text.keywords = file.locale_string_list(group, "Keywords", None).map(|l| l.iter().map(|s| s.to_string()).collect()).unwrap_or_default();
            text.categories = list("Categories");
            text.icon_name = file.string(group, "Icon").map(|s| s.to_string()).unwrap_or_default();
            text.wm_class = file.string(group, "StartupWMClass").map(|s| s.to_string()).unwrap_or_default();
            for action in list("Actions") {
                let section = format!("Desktop Action {action}");
                let name = file.locale_string(&section, "Name", None).map(|s| s.to_string()).unwrap_or_default();
                let exec = file.string(&section, "Exec").map(|s| s.to_string()).unwrap_or_default();
                if !name.is_empty() && !exec.is_empty() {
                    text.actions.push((name, exec));
                }
            }
        }
    }
    text.description = description_of(&text.comment, &text.generic);
    if let Some(i) = id {
        CACHE.with(|c| c.borrow_mut().insert(i, text.clone()));
    }
    text
}

/// Kickoff's description of an application (appentry.cpp `init`): the Comment, or the GenericName when there is none.
pub fn description_of(comment: &str, generic: &str) -> String {
    if comment.is_empty() { generic.to_string() } else { comment.to_string() }
}

/// The icon is exactly the desktop file's `Icon` (owner, 2026-11-20): icon choices are managed globally with KMenuEdit
/// ("Edit Application…"), which writes the user's copy of the desktop file to ~/.local/share/applications, so the
/// launcher shows what Kickoff and every other KDE part show. No guessing of our own.
fn app_entry(app: gio::AppInfo) -> Entry {
    let icon = app.icon();
    let text = app_text(&app);
    Entry { name: app.name().to_string(), icon_key: icon_key(&icon), icon, launch: Launch::App(app), text }
}

/// The activity Plasma is on now, from kactivitymanagerd (None if it does not answer).
pub fn current_activity() -> Option<String> {
    let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let reply = connection
        .call_sync(
            Some("org.kde.ActivityManager"),
            "/ActivityManager/Activities",
            "org.kde.ActivityManager.Activities",
            "CurrentActivity",
            None,
            None,
            gio::DBusCallFlags::NONE,
            500,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let (id,): (String,) = reply.get()?;
    Some(id)
}

pub fn activity_database() -> PathBuf {
    glib::user_data_dir().join("kactivitymanagerd/resources/database")
}

/// The pins as (their favourite ids, their tiles), in the same order.
fn load_pins(installed: &[gio::AppInfo]) -> (Vec<String>, Vec<Entry>) {
    pin_items(installed).into_iter().unzip()
}

/// Kickoff's favourites as (normalised id, tile), in Kickoff's order.
pub fn pin_items(installed: &[gio::AppInfo]) -> Vec<(String, Entry)> {
    let Some(conn) = open_activity_database() else { return Vec::new() };
    let resources = match pin_resources(&conn, current_activity().as_deref()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("normandy-launcher: cannot read the pinned apps: {e}");
            return Vec::new();
        }
    };
    // Kickoff's list: every resource in its normalised form (two spellings of one thing collapse), the ones that still
    // resolve, then in the order of the main panel's Kickoff.
    let mut items: Vec<(String, Entry)> = Vec::new();
    for resource in &resources {
        let id = normalize_resource(resource);
        if items.iter().any(|(known, _)| *known == id) {
            continue;
        }
        if let Some(entry) = pin_entry(&id, installed) {
            items.push((id, entry));
        }
    }
    let activity = current_activity();
    let applets = std::fs::read_to_string(appletsrc_path()).unwrap_or_default();
    let stats = std::fs::read_to_string(statsrc_path()).unwrap_or_default();
    let main = main_kickoff(&applets, PRIMARY_SCREEN);
    let client = main.as_ref().map(|k| kickoff_client_id(k.applet)).unwrap_or_default();
    let ordering = pin_ordering(&stats, &client, activity.as_deref().unwrap_or(""), items.len());
    let ordered = order_pins(items, &ordering);
    // our panel widget's first use: keep the adopted order in its own groups (see `seeded_statsrc`; never for a Kickoff)
    let ids: Vec<String> = ordered.iter().map(|(id, _)| id.clone()).collect();
    if let Some(text) = seeded_statsrc(&stats, main.as_ref(), activity.as_deref().unwrap_or(""), &ordering, &ids) {
        if let Err(e) = std::fs::write(statsrc_path(), text) {
            eprintln!("normandy-launcher: could not write {}: {e}", statsrc_path().display());
        }
    }
    ordered
}

/// The normalised id (`normalize_resource`) of a pin as a tile (None for a missing app / file, or a kind of resource that
/// cannot be shown).
fn pin_entry(id: &str, installed: &[gio::AppInfo]) -> Option<Entry> {
    match parse_pin(id) {
        Pin::App { id, action } => {
            let app = installed.iter().find(|a| a.id().is_some_and(|app_id| app_id.as_str() == id))?.clone();
            match action {
                None => Some(app_entry(app)),
                Some(action) => action_entry(app, &id, &action),
            }
        }
        Pin::Preferred(name) => preferred_app(&name).map(app_entry),
        Pin::File(uri) => {
            let file = gio::File::for_uri(&uri);
            let info = file.query_info("standard::display-name,standard::icon", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE).ok()?;
            let icon = info.icon();
            Some(Entry {
                text: AppText::default(),
                name: info.display_name().to_string(),
                icon_key: icon_key(&icon),
                icon,
                launch: Launch::Uri(uri),
            })
        }
    }
}

/// A pinned jump-list action: the action's name and icon, running its Exec line (None if the desktop file has no such action).
fn action_entry(app: gio::AppInfo, id: &str, action: &str) -> Option<Entry> {
    let file = glib::KeyFile::new();
    file.load_from_file(desktop_file_of(id)?, glib::KeyFileFlags::NONE).ok()?;
    let section = format!("Desktop Action {action}");
    let name = file.locale_string(&section, "Name", None).ok()?.to_string();
    let commandline = file.string(&section, "Exec").ok()?.to_string();
    let mut entry = app_entry(app);
    if let Ok(icon_name) = file.string(&section, "Icon") {
        let icon = Some(crate::search::icon_from_name(&icon_name));
        entry.icon_key = icon_key(&icon);
        entry.icon = icon;
    }
    entry.name = name.clone();
    entry.launch = Launch::Action { commandline, name };
    Some(entry)
}

/// The application behind `preferred://<name>` (what Kickoff's default favourites use: `preferred://browser`).
fn preferred_app(name: &str) -> Option<gio::AppInfo> {
    match name {
        "browser" => gio::AppInfo::default_for_uri_scheme("https"),
        "mailer" => gio::AppInfo::default_for_uri_scheme("mailto"),
        "filemanager" => gio::AppInfo::default_for_type("inode/directory", false),
        _ => None,
    }
}

/// All Applications like Kickoff: the visible desktop files (`desktop_entry_visible`), each id once with the user's file
/// winning over the system's, minus what the user hid with kmenuedit, sorted by `entry_sort_key`; with each one's install time
/// (its .desktop file's mtime, `installed_time`), in the same order.
fn load_apps(installed: &[gio::AppInfo]) -> (Vec<Entry>, Vec<i64>) {
    let by_id: HashMap<String, &gio::AppInfo> = installed.iter().filter_map(|a| a.id().map(|id| (id.to_string(), a))).collect();
    let env = Env::current();
    let hidden = kmenuedit_hidden(&std::fs::read_to_string(kmenuedit_menu_path()).unwrap_or_default());
    let mut apps: Vec<(Entry, i64)> = Vec::new();
    for (id, path) in desktop_files() {
        if hidden.contains(&id) || !visible_cached(&path, &env) {
            continue;
        }
        if let Some(app) = by_id.get(&id) {
            apps.push((app_entry((*app).clone()), installed_time(&path)));
        }
    }
    apps.sort_by_cached_key(|(e, _)| entry_sort_key(e));
    apps.into_iter().unzip()
}

// ---------------------------------------------------------------------------------------------------------------
// All Applications: which desktop files, in which order (Kickoff's rules, written afresh from the research)

/// What decides whether an entry is shown: the desktop names (`XDG_CURRENT_DESKTOP`, KDE when empty) and the Qt platform.
#[derive(Clone, Debug, PartialEq)]
pub struct Env {
    pub desktops: Vec<String>,
    /// `wayland` or `xcb`, as Qt names its platform plugin.
    pub platform: String,
}

impl Env {
    pub fn current() -> Self {
        let mut desktops: Vec<String> =
            std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').filter(|d| !d.is_empty()).map(str::to_string).collect();
        if desktops.is_empty() {
            desktops.push("KDE".to_string());
        }
        let platform = if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "x11") { "xcb" } else { "wayland" };
        Self { desktops, platform: platform.to_string() }
    }
}

/// Is the program named by `TryExec` there (an absolute path that is executable, or a name found on `PATH`)?
fn program_exists(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if program.starts_with('/') {
        return std::fs::metadata(program).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    }
    glib::find_program_in_path(program).is_some()
}

/// Would Kickoff list this desktop entry? `Type` is Application (a missing one counts as Application), not `Hidden` or
/// `NoDisplay`, `TryExec` resolves, `OnlyShowIn` / `NotShowIn` match the desktop (OnlyShowIn alone decides if present), and
/// the `X-KDE-OnlyShowOnQtPlatforms` / `X-KDE-NotShowOnQtPlatforms` lists (`;`-separated) allow the platform.
pub fn desktop_entry_visible(file: &glib::KeyFile, env: &Env) -> bool {
    let group = "Desktop Entry";
    let text = |key: &str| file.string(group, key).map(|s| s.to_string()).ok();
    let flag = |key: &str| file.boolean(group, key).unwrap_or(false);
    if flag("Hidden") || flag("NoDisplay") {
        return false;
    }
    if text("Type").is_some_and(|t| t != "Application") {
        return false;
    }
    if text("TryExec").is_some_and(|t| !t.is_empty() && !program_exists(&t)) {
        return false;
    }
    let listed = |value: &str, names: &[String]| value.split(';').any(|v| names.iter().any(|n| n == v));
    if let Some(only) = text("OnlyShowIn") {
        if !listed(&only, &env.desktops) {
            return false;
        }
    } else if text("NotShowIn").is_some_and(|not| listed(&not, &env.desktops)) {
        return false;
    }
    let platform = [env.platform.clone()];
    if text("X-KDE-OnlyShowOnQtPlatforms").is_some_and(|only| !listed(&only, &platform)) {
        return false;
    }
    if text("X-KDE-NotShowOnQtPlatforms").is_some_and(|not| listed(&not, &platform)) {
        return false;
    }
    true
}

/// `desktop_entry_visible` for a file, remembered per path and modification time (`Data::load` runs at every show).
fn visible_cached(path: &Path, env: &Env) -> bool {
    thread_local! {
        static CACHE: std::cell::RefCell<HashMap<PathBuf, (std::time::SystemTime, bool)>> = std::cell::RefCell::new(HashMap::new());
    }
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
    if let Some(hit) = CACHE.with(|c| c.borrow().get(path).filter(|(t, _)| *t == mtime).map(|(_, v)| *v)) {
        return hit;
    }
    let file = glib::KeyFile::new();
    let visible = file.load_from_file(path, glib::KeyFileFlags::NONE).is_ok() && desktop_entry_visible(&file, env);
    CACHE.with(|c| c.borrow_mut().insert(path.to_path_buf(), (mtime, visible)));
    visible
}

/// Every desktop file as (desktop id, path): `$XDG_DATA_HOME/applications` first, then each of `$XDG_DATA_DIRS`; a folder's
/// name is joined to the id with `-` (`kde4/foo.desktop` is `kde4-foo.desktop`); symlinked folders are not entered; an id
/// found again further down the list is dropped (the earlier directory wins, as the XDG spec says).
pub fn desktop_files() -> Vec<(String, PathBuf)> {
    fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<(String, PathBuf)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if depth < 8 {
                    walk(&path, &format!("{prefix}{name}-"), depth + 1, out);
                }
            } else if name.ends_with(".desktop") && std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
                out.push((format!("{prefix}{name}"), path));
            }
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for dir in data_dirs() {
        let mut found = Vec::new();
        walk(&dir.join("applications"), "", 0, &mut found);
        out.extend(found.into_iter().filter(|(id, _)| seen.insert(id.clone())));
    }
    out
}

/// kmenuedit's own edits of the menu (what the user moved, hid or excluded): ~/.config/menus/applications-kmenuedit.menu.
fn kmenuedit_menu_path() -> PathBuf {
    glib::user_config_dir().join("menus").join("applications-kmenuedit.menu")
}

/// The desktop ids kmenuedit hides: those listed under `<Include>` of the `.hidden` menu (kmenuedit's way of hiding an
/// entry: an Exclude in its old menu plus an Include in `.hidden`, a group Kickoff does not show) and not included in
/// another menu of that file (a move). The rules of the system menu file (categories) are NOT evaluated: an entry that only
/// the system menu would hide is not caught (compare with `kbuildsycoca6 --menutest`).
pub fn kmenuedit_hidden(xml: &str) -> HashSet<String> {
    let unescape = |s: &str| s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
    let (mut stack, mut menus): (Vec<&str>, Vec<String>) = (Vec::new(), Vec::new());
    let mut included: Vec<(String, String)> = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else { break };
        let tag = &after[..gt];
        rest = &after[gt + 1..];
        if tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        if let Some(end) = tag.strip_prefix('/') {
            while let Some(top) = stack.pop() {
                if top == end.trim() {
                    break;
                }
            }
            if end.trim() == "Menu" {
                menus.pop();
            }
            continue;
        }
        if tag.ends_with('/') {
            continue;
        }
        let name = tag.split_whitespace().next().unwrap_or("");
        stack.push(name);
        if name == "Menu" {
            menus.push(String::new());
        }
        let parent = stack.len().checked_sub(2).map(|i| stack[i]);
        let text = || unescape(rest[..rest.find('<').unwrap_or(rest.len())].trim());
        match (name, parent) {
            ("Name", Some("Menu")) => {
                if let Some(last) = menus.last_mut() {
                    *last = text();
                }
            }
            ("Filename", Some("Include")) => included.push((menus.last().cloned().unwrap_or_default(), text())),
            _ => {}
        }
    }
    let elsewhere: HashSet<&str> = included.iter().filter(|(menu, _)| menu != ".hidden").map(|(_, f)| f.as_str()).collect();
    included.iter().filter(|(menu, f)| menu == ".hidden" && !elsewhere.contains(f.as_str())).map(|(_, f)| f.clone()).collect()
}

/// Kickoff's group of an application, from its name (appentry.cpp `groupName`): `#` for a digit, `&` for punctuation, a
/// symbol or a space, the first consonant (choseong) of a Hangul syllable, else the first letter upper-cased. (The Han /
/// Katakana transliteration Kickoff does with ICU is not done: those names group under their own first character.)
pub fn app_group(name: &str) -> String {
    let Some(first) = name.chars().next() else { return String::new() };
    let kind = first.unicode_type();
    use glib::UnicodeType as T;
    if kind == T::DecimalNumber {
        return "#".to_string();
    }
    let space = first.is_whitespace() || matches!(kind, T::SpaceSeparator | T::LineSeparator | T::ParagraphSeparator);
    let punct = matches!(
        kind,
        T::ConnectPunctuation | T::DashPunctuation | T::ClosePunctuation | T::FinalPunctuation | T::InitialPunctuation | T::OtherPunctuation | T::OpenPunctuation
    );
    let symbol = matches!(kind, T::CurrencySymbol | T::ModifierSymbol | T::MathSymbol | T::OtherSymbol);
    if space || punct || symbol {
        return "&".to_string();
    }
    // a precomposed Hangul syllable (U+AC00..U+D7A3): 588 syllables per leading consonant, which are U+1100.. in order
    let code = first as u32;
    if (0xAC00..=0xD7A3).contains(&code) {
        return char::from_u32(0x1100 + (code - 0xAC00) / 588).map(String::from).unwrap_or_default();
    }
    first.to_uppercase().collect()
}

/// The sort key of an application (appsmodel.cpp `sortEntries`, All Applications): group first (`#`, then `&`, then letters
/// by the locale's collation), then the name by the same collation. The desktop id breaks ties.
pub fn app_sort_key(name: &str, id: &str) -> (u8, glib::CollationKey, glib::CollationKey, String) {
    let group = app_group(name);
    let rank = match group.as_str() {
        "#" => 0,
        "&" => 1,
        _ => 2,
    };
    (rank, glib::CollationKey::from(&group), glib::CollationKey::from(name), id.to_string())
}

/// `app_sort_key` of an entry (its desktop id breaks ties).
fn entry_sort_key(e: &Entry) -> (u8, glib::CollationKey, glib::CollationKey, String) {
    let id = match &e.launch {
        Launch::App(app) => app.id().map(|s| s.to_string()).unwrap_or_default(),
        _ => String::new(),
    };
    app_sort_key(&e.name, &id)
}

// ---------------------------------------------------------------------------------------------------------------
// Pins: Kickoff's favourites (ids, order, the main panel's instance)

/// The Plasma screen of the primary output (the one with the main panel): kscreen reports eDP-1 with priority 1 = screen 0.
pub const PRIMARY_SCREEN: i32 = 0;

pub fn statsrc_path() -> PathBuf {
    glib::user_config_dir().join("kactivitymanagerd-statsrc")
}

pub fn appletsrc_path() -> PathBuf {
    glib::user_config_dir().join("plasma-org.kde.plasma.desktop-appletsrc")
}

/// A favourite as Kickoff understands it.
#[derive(Clone, Debug, PartialEq)]
pub enum Pin {
    /// `applications:<desktop id>` with an optional `?action=<name>` (a pinned jump-list action).
    App { id: String, action: Option<String> },
    /// `preferred://<name>`: whatever application is the default for the name (browser, filemanager ...).
    Preferred(String),
    /// A file, a folder or another URL (`file:///...`, `smb://...`).
    File(String),
}

/// Kickoff's normalised form of a favourite id (kastatsfavoritesmodel.cpp `NormalizedId`, the string part): `preferred:`
/// and `applications:` ids stay as they are, a plain `foo.desktop` becomes `applications:foo.desktop`, an absolute path
/// becomes a `file://` URL (an absolute `.desktop` path becomes its file name as an application id), anything else with a
/// scheme stays. Following symlinks is not done here.
pub fn normalize_resource(resource: &str) -> String {
    if resource.is_empty() || resource.starts_with("preferred:") || resource.starts_with("applications:") {
        return resource.to_string();
    }
    if resource.starts_with('/') || resource.starts_with("file:/") {
        let path = resource.strip_prefix("file://").unwrap_or(resource);
        if resource.ends_with(".desktop") {
            let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            return format!("applications:{name}");
        }
        return if resource.starts_with('/') { gio::File::for_path(resource).uri().to_string() } else { resource.to_string() };
    }
    let scheme_end = resource.find(':');
    if scheme_end.is_some_and(|i| i > 1 && resource[..i].chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '.' || c == '-')) {
        return resource.to_string();
    }
    format!("applications:{resource}")
}

/// What a normalised id (`normalize_resource`) points at.
pub fn parse_pin(id: &str) -> Pin {
    if let Some(name) = id.strip_prefix("preferred://") {
        return Pin::Preferred(name.trim_end_matches('/').to_string());
    }
    if id.starts_with("applications:") {
        let (base, query) = id.split_once('?').unwrap_or((id, ""));
        if let Some(app) = desktop_id_of(base) {
            let action = query.split('&').find_map(|kv| kv.strip_prefix("action=")).map(str::to_string);
            return Pin::App { id: app.to_string(), action };
        }
    }
    Pin::File(id.to_string())
}

/// Splits a KConfig string list (`a,b\,c`): `,` separates, `\,` and `\\` are literal, `\s` is a space.
pub fn parse_kconfig_list(value: &str) -> Vec<String> {
    if value.is_empty() {
        return Vec::new();
    }
    let (mut items, mut current) = (Vec::new(), String::new());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            ',' => items.push(std::mem::take(&mut current)),
            '\\' => match chars.next() {
                Some('s') => current.push(' '),
                Some('t') => current.push('\t'),
                Some('n') => current.push('\n'),
                Some('r') => current.push('\r'),
                Some(other) => current.push(other),
                None => current.push('\\'),
            },
            other => current.push(other),
        }
    }
    items.push(current);
    items
}

/// The reverse of `parse_kconfig_list`: `\\` and `\,` escaped, a leading or trailing space written `\s`.
pub fn format_kconfig_list(items: &[String]) -> String {
    let escape = |item: &str| {
        let mut out = String::new();
        let last = item.chars().count().saturating_sub(1);
        for (i, c) in item.chars().enumerate() {
            match c {
                '\\' => out.push_str("\\\\"),
                ',' => out.push_str("\\,"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                ' ' if i == 0 || i == last => out.push_str("\\s"),
                other => out.push(other),
            }
        }
        out
    };
    items.iter().map(|i| escape(i)).collect::<Vec<_>>().join(",")
}

/// The `[group]` sections of a KConfig file as (name, [(key, value)]) in file order (a value is the raw text after `=`).
fn kconfig_groups(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            groups.push((name.to_string(), Vec::new()));
        } else if let (Some((key, value)), Some(group)) = (line.split_once('='), groups.last_mut()) {
            group.1.push((key.to_string(), value.to_string()));
        }
    }
    groups
}

/// The `ordering` list of one group of kactivitymanagerd-statsrc text (empty when the group or the key is missing).
pub fn stats_ordering(text: &str, group: &str) -> Vec<String> {
    kconfig_groups(text)
        .into_iter()
        .filter(|(name, _)| name == group)
        .flat_map(|(_, keys)| keys)
        .find(|(key, _)| key == "ordering")
        .map(|(_, value)| parse_kconfig_list(&value))
        .unwrap_or_default()
}

/// `org.kde.plasma.kickoff.favorites.instance-<applet id>`: the client id Kickoff stores its favourites' order under.
pub fn kickoff_client_id(applet: u32) -> String {
    format!("org.kde.plasma.kickoff.favorites.instance-{applet}")
}

/// The order Kickoff sorts its favourites by (`KAStatsFavoritesModel::Private`): the `ordering` of the client's group for
/// the current activity followed by that of the `-global` group, every id normalised. With none at all, the ordering of
/// another favourites client (a `.favorites.instance-` group ending in `-global` or in the activity, with as many entries as
/// there are favourites): the one with the highest instance number, the global list added to the activity's when both of
/// an instance exist.
pub fn pin_ordering(statsrc: &str, client: &str, activity: &str, item_count: usize) -> Vec<String> {
    let norm = |list: Vec<String>| -> Vec<String> { list.iter().map(|i| normalize_resource(i)).collect() };
    let mut ordering = norm(stats_ordering(statsrc, &format!("Favorites-{client}-{activity}")));
    ordering.extend(norm(stats_ordering(statsrc, &format!("Favorites-{client}-global"))));
    if !ordering.is_empty() {
        return ordering;
    }
    let mut highest: i64 = -1;
    for (group, _) in kconfig_groups(statsrc) {
        if !(group.contains(".favorites.instance-") && (group.ends_with("-global") || (!activity.is_empty() && group.ends_with(activity)))) {
            continue;
        }
        let parts: Vec<&str> = group.split('-').collect();
        let Some(n) = parts.get(2).and_then(|p| p.parse::<i64>().ok()) else { continue };
        let group_ordering = norm(stats_ordering(statsrc, &group));
        if group_ordering.len() != item_count {
            continue;
        }
        if n == highest {
            if group.ends_with("-global") {
                ordering.extend(group_ordering);
            } else {
                ordering = [group_ordering, std::mem::take(&mut ordering)].concat();
            }
        } else if n > highest {
            highest = n;
            if !group_ordering.is_empty() {
                ordering = group_ordering;
            }
        }
    }
    ordering
}

/// Sorts favourites like Kickoff: by position in `ordering` (first occurrence); those not listed come after the listed
/// ones, in the order of their ids as strings.
pub fn order_pins<T>(mut items: Vec<(String, T)>, ordering: &[String]) -> Vec<(String, T)> {
    use std::cmp::Ordering;
    let index = |id: &str| ordering.iter().position(|o| o == id);
    items.sort_by(|a, b| match (index(&a.0), index(&b.0)) {
        (None, None) => a.0.cmp(&b.0),
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(i), Some(j)) => i.cmp(&j),
    });
    items
}

/// `text` with the `ordering` of `[group]` set to `ids` (the key and the group are added when missing, everything else is
/// kept as it is): what Kickoff writes into kactivitymanagerd-statsrc after a favourite is added or removed.
pub fn set_stats_ordering(text: &str, group: &str, ids: &[String]) -> String {
    let line = format!("ordering={}", format_kconfig_list(ids));
    let header = format!("[{group}]");
    let mut out: Vec<String> = Vec::new();
    let (mut in_group, mut done) = (false, false);
    for l in text.lines() {
        let is_header = l.starts_with('[') && l.trim_end().ends_with(']');
        if in_group && is_header && !done {
            // the group had no `ordering` key: it goes after the group's last line, not after its trailing blank lines
            let at = out.iter().rposition(|o| !o.is_empty()).map_or(0, |i| i + 1);
            out.insert(at, line.clone());
            done = true;
        }
        if is_header {
            in_group = l.trim_end() == header;
        } else if in_group && l.starts_with("ordering=") {
            if !done {
                out.push(line.clone());
                done = true;
            }
            continue;
        }
        out.push(l.to_string());
    }
    if in_group && !done {
        out.push(line.clone());
        done = true;
    }
    if !done {
        if !out.is_empty() && !out.last().is_some_and(|l| l.is_empty()) {
            out.push(String::new());
        }
        out.push(header);
        out.push(line);
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// The pins' order with the one at `from` taken out and put back at `to` (those between close up and open the gap, as
/// Kickoff's `Private::move`); None when nothing would move (the same place, or either index out of range).
pub fn move_pin<T: Clone>(order: &[T], from: usize, to: usize) -> Option<Vec<T>> {
    if from == to || from >= order.len() || to >= order.len() {
        return None;
    }
    let mut out = order.to_vec();
    let item = out.remove(from);
    out.insert(to, item);
    Some(out)
}

/// `statsrc` with the `ordering` of each of `groups` set to `ids` (the whole order shown, as Kickoff's `saveOrdering`
/// writes it to its activity's and its `-global` group): what a reorder saves.
pub fn statsrc_with_ordering(statsrc: &str, groups: &[String], ids: &[String]) -> String {
    groups.iter().fold(statsrc.to_string(), |text, group| set_stats_ordering(&text, group, ids))
}

/// `statsrc` with the pin order SEEDED for our widget, or None when there is nothing to write. Our widget starts without an
/// `ordering` of its own, so `pin_ordering` adopts another favourites client's (the highest-numbered instance with as many
/// entries as there are pins). Writing the order shown (`ids`) into our groups the first time keeps it after the number of
/// pins changes, when that fallback would no longer match. Only when `main` is our widget (a Kickoff keeps its own order),
/// only when the fallback gave an order (`ordering` not empty), and only while our groups have none.
pub fn seeded_statsrc(statsrc: &str, main: Option<&MainKickoff>, activity: &str, ordering: &[String], ids: &[String]) -> Option<String> {
    let main = main.filter(|m| m.ours)?;
    if ordering.is_empty() || ids.is_empty() {
        return None;
    }
    let client = kickoff_client_id(main.applet);
    let mut groups = vec![format!("Favorites-{client}-global")];
    if !activity.is_empty() {
        groups.insert(0, format!("Favorites-{client}-{activity}"));
    }
    if groups.iter().any(|group| !stats_ordering(statsrc, group).is_empty()) {
        return None;
    }
    Some(statsrc_with_ordering(statsrc, &groups, ids))
}

/// The Kickoff of the main panel, found in the text of plasma-org.kde.plasma.desktop-appletsrc.
#[derive(Clone, Debug, PartialEq)]
pub struct MainKickoff {
    pub containment: u32,
    pub applet: u32,
    /// The panel's task manager (`org.kde.plasma.taskmanager`, `.icontasks`, `.expandingiconstaskmanager`): applet id and
    /// the `launchers` it has pinned (as stored).
    pub task_manager: Option<(u32, Vec<String>)>,
    /// `Immutability` of the panel is Mutable (1) or missing.
    pub mutable: bool,
    /// `Immutability` is SystemImmutable (3: kiosk locked down; Kickoff then hides Edit / Uninstall / the add-launcher items).
    pub system_immutable: bool,
    /// `applet` is our panel widget (`NORMANDY_PLUGIN`), not a Kickoff: the main panel has no Kickoff left. Its pin order
    /// is kept under Kickoff's client id with our applet id (`kickoff_client_id`), so a Kickoff added back later reads it.
    pub ours: bool,
}

/// The plugin id of our panel widget (plasmoid/io.github.terminus_star.normandy.launcher), which replaces Kickoff in a panel.
pub const NORMANDY_PLUGIN: &str = "io.github.terminus_star.normandy.launcher";

/// The launcher button of the main panel: among the panels (`org.kde.panel` containments) on `screen` that hold a
/// `org.kde.plasma.kickoff` applet or our widget (`NORMANDY_PLUGIN`), the one with the most applets (the main panel is the
/// full one; a side dock has a couple), lowest containment id on a tie. In that panel its Kickoff, else our widget.
/// (Without our widget anywhere this is exactly the panel's Kickoff, as before.)
pub fn main_kickoff(appletsrc: &str, screen: i32) -> Option<MainKickoff> {
    #[derive(Default)]
    struct Panel {
        plugin: String,
        screen: Option<i32>,
        mutable: Option<bool>,
        system_immutable: bool,
        // applet id -> (plugin, launchers)
        applets: Vec<(u32, String, String)>,
    }
    let mut panels: Vec<(u32, Panel)> = Vec::new();
    let mut current: Option<(u32, Option<usize>, bool)> = None; // (containment, applet index, in the applet's [Configuration][General])
    for line in appletsrc.lines() {
        let line = line.trim_end();
        if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let parts: Vec<&str> = header.split("][").collect();
            current = None;
            // only three kinds of section matter: [Containments][C], [Containments][C][Applets][A] and that applet's
            // [Containments][C][Applets][A][Configuration][General]
            let containment = if parts.first() == Some(&"Containments") { parts.get(1).and_then(|p| p.parse::<u32>().ok()) } else { None };
            let applet_id = if parts.get(2) == Some(&"Applets") { parts.get(3).and_then(|p| p.parse::<u32>().ok()) } else { None };
            let kind = match (parts.len(), containment, applet_id) {
                (2, Some(_), _) => Some((None, false)),
                (4, Some(_), Some(a)) => Some((Some(a), false)),
                (6, Some(_), Some(a)) if parts[4..] == ["Configuration", "General"] => Some((Some(a), true)),
                _ => None,
            };
            if let (Some(c), Some((applet, in_general))) = (containment, kind) {
                if !panels.iter().any(|(id, _)| *id == c) {
                    panels.push((c, Panel::default()));
                }
                let panel = &mut panels.iter_mut().find(|(id, _)| *id == c).unwrap().1;
                let applet_index = applet.map(|a| match panel.applets.iter().position(|(id, _, _)| *id == a) {
                    Some(i) => i,
                    None => {
                        panel.applets.push((a, String::new(), String::new()));
                        panel.applets.len() - 1
                    }
                });
                current = Some((c, applet_index, in_general));
            }
        } else if let (Some((c, applet, in_general)), Some((key, value))) = (current, line.split_once('=')) {
            let panel = &mut panels.iter_mut().find(|(id, _)| *id == c).unwrap().1;
            match (applet, key) {
                (None, "plugin") => panel.plugin = value.to_string(),
                (None, "lastScreen") => panel.screen = value.parse().ok(),
                (None, "immutability") => {
                    panel.mutable = Some(value == "1");
                    panel.system_immutable = value == "3";
                }
                (Some(i), "plugin") if !in_general => panel.applets[i].1 = value.to_string(),
                (Some(i), "launchers") if in_general => panel.applets[i].2 = value.to_string(),
                _ => {}
            }
        }
    }
    let is_launcher = |plugin: &str| plugin == "org.kde.plasma.kickoff" || plugin == NORMANDY_PLUGIN;
    let best = panels
        .iter()
        .filter(|(_, p)| p.plugin == "org.kde.panel" && p.screen == Some(screen) && p.applets.iter().any(|(_, plugin, _)| is_launcher(plugin)))
        .max_by(|a, b| a.1.applets.len().cmp(&b.1.applets.len()).then(b.0.cmp(&a.0)))?;
    let (containment, panel) = (best.0, &best.1);
    let kickoff = panel.applets.iter().find(|(_, plugin, _)| plugin == "org.kde.plasma.kickoff");
    let (applet, ours) = match kickoff {
        Some((id, _, _)) => (*id, false),
        None => (panel.applets.iter().find(|(_, plugin, _)| plugin == NORMANDY_PLUGIN)?.0, true),
    };
    let task_manager = panel
        .applets
        .iter()
        .find(|(_, plugin, _)| ["org.kde.plasma.taskmanager", "org.kde.plasma.icontasks", "org.kde.plasma.expandingiconstaskmanager"].contains(&plugin.as_str()))
        .map(|(id, _, launchers)| (*id, parse_kconfig_list(launchers)));
    Some(MainKickoff { containment, applet, task_manager, mutable: panel.mutable.unwrap_or(true), system_immutable: panel.system_immutable, ours })
}

/// Is there a desktop (a containment that is not a panel) on `screen` for `activity` that is Mutable? (Kickoff offers
/// "Add to Desktop" only then.) An empty `activityId` in the file means the containment belongs to every activity.
pub fn desktop_mutable(appletsrc: &str, screen: i32, activity: &str) -> bool {
    kconfig_groups(appletsrc).into_iter().any(|(name, keys)| {
        let is_containment = name.strip_prefix("Containments][").is_some_and(|n| n.parse::<u32>().is_ok());
        let get = |k: &str| keys.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
        is_containment
            && get("plugin").is_some_and(|p| p != "org.kde.panel" && p != "org.kde.plasma.private.systray")
            && get("lastScreen").and_then(|s| s.parse::<i32>().ok()) == Some(screen)
            && get("formfactor").is_none_or(|f| f == "0")
            && get("activityId").is_none_or(|a| a.is_empty() || a == activity)
            && get("immutability").is_none_or(|i| i == "1")
    })
}

/// The recent files, newest first, each with (its last use, its size in bytes: only a local `file://` file is looked at,
/// never a remote one, 0 otherwise).
fn load_recent_files() -> Vec<(FileCard, (i64, u64))> {
    let now = glib::real_time() / 1_000_000;
    let size_of = |uri: &str| -> u64 {
        if !uri.starts_with("file://") {
            return 0;
        }
        gio::File::for_uri(uri).path().and_then(|p| std::fs::metadata(p).ok()).filter(|m| m.is_file()).map_or(0, |m| m.len())
    };
    let mut items: Vec<(i64, FileCard)> = gtk::RecentManager::default()
        .items()
        .into_iter()
        .filter(|item| item.exists())
        .map(|item| {
            let uri = item.uri().to_string();
            let when = item.modified().to_unix();
            let name = item.display_name().to_string();
            let mime = item.mime_type().to_string();
            let is_dir = mime == "inode/directory";
            let description = gio::content_type_get_description(&mime).to_string();
            let category =
                if mime.is_empty() || description.is_empty() { fallback_type_label(&name, is_dir) } else { capitalise_first(&description) };
            let folder = gio::File::for_uri(&uri)
                .parent()
                .and_then(|p| p.basename())
                .map(|b| b.to_string_lossy().into_owned())
                .unwrap_or_default();
            let when_text = relative_time(now, when);
            let source = if folder.is_empty() { when_text } else { format!("{folder} · {when_text}") };
            let icon = Some(gio::content_type_get_icon(if mime.is_empty() { "application/octet-stream" } else { &mime }));
            (when, FileCard { uri, name, category, source, icon_key: icon_key(&icon), icon })
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items
        .into_iter()
        .take(MAX_RECENT)
        .map(|(when, card)| {
            let size = size_of(&card.uri);
            (card, (when, size))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pin that opens `uri`, with no GIO objects behind it.
    fn uri_entry(name: &str, uri: &str, icon_key: &str) -> Entry {
        Entry {
            text: AppText::default(),
            name: name.to_string(),
            icon: None,
            icon_key: icon_key.to_string(),
            launch: Launch::Uri(uri.to_string()),
        }
    }

    #[test]
    fn signature_sees_a_new_target_or_icon_under_the_same_name() {
        let with = |entry| Data { pins: vec![entry], ..Data::default() };
        let old = with(uri_entry("Prism", "file:///apps/prism-1.2.5", "prism-old"));
        assert_eq!(old.signature(), with(uri_entry("Prism", "file:///apps/prism-1.2.5", "prism-old")).signature());
        assert_ne!(old.signature(), with(uri_entry("Prism", "file:///apps/prism-1.3.3", "prism-old")).signature(), "new target");
        assert_ne!(old.signature(), with(uri_entry("Prism", "file:///apps/prism-1.2.5", "dev.prism.manager")).signature(), "new icon");
    }

    #[test]
    fn relative_time_steps() {
        let now = 1_000_000;
        assert_eq!(relative_time(now, now), "just now");
        assert_eq!(relative_time(now, now - 59), "just now");
        assert_eq!(relative_time(now, now - 60), "1 min ago");
        assert_eq!(relative_time(now, now - 59 * 60), "59 min ago");
        assert_eq!(relative_time(now, now - 3600), "1 h ago");
        assert_eq!(relative_time(now, now - 23 * 3600 - 59 * 60), "23 h ago");
        assert_eq!(relative_time(now, now - 86_400), "1 d ago");
        assert_eq!(relative_time(now, now - 10 * 86_400), "10 d ago");
        assert_eq!(relative_time(now, now + 500), "just now", "a clock slightly in the future is not negative");
    }

    #[test]
    fn desktop_ids_from_nested_folders_map_to_their_paths() {
        let wine = id_paths("wine-Programs-Microsoft Word.desktop");
        assert_eq!(wine[0], "wine-Programs-Microsoft Word.desktop", "the id itself first");
        assert!(wine.contains(&"wine/Programs/Microsoft Word.desktop".to_string()), "two folders deep");
        assert!(wine.contains(&"wine/Programs-Microsoft Word.desktop".to_string()));
        assert_eq!(wine.len(), 4);
        assert_eq!(id_paths("org.kde.dolphin.desktop"), ["org.kde.dolphin.desktop"]);
        let many = "a-b-c-d-e-f-g-h-i-j-k-l.desktop";
        assert_eq!(id_paths(many).len(), 12, "past 10 dashes: the id and its single splits only");
    }

    #[test]
    fn applications_resources() {
        assert_eq!(desktop_id_of("applications:steam.desktop"), Some("steam.desktop"));
        assert_eq!(desktop_id_of("applications:org.kde.filelight.desktop"), Some("org.kde.filelight.desktop"));
        assert_eq!(desktop_id_of("applications:"), None);
        assert_eq!(desktop_id_of("applications:.desktop"), None);
        assert_eq!(desktop_id_of("applications:steam"), None);
        assert_eq!(desktop_id_of("file:///home/x/a.desktop"), None);
    }

    #[test]
    fn type_labels() {
        assert_eq!(fallback_type_label("photo.png", false), "PNG file");
        assert_eq!(fallback_type_label("Documents", true), "Folder");
        assert_eq!(fallback_type_label("Makefile", false), "File");
        assert_eq!(fallback_type_label(".bashrc", false), "File");
        assert_eq!(capitalise_first("plain text document"), "Plain text document");
        assert_eq!(capitalise_first(""), "");
    }

    #[test]
    fn pins_from_the_activity_database() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE ResourceLink (usedActivity TEXT, initiatingAgent TEXT, targettedResource TEXT,
                 PRIMARY KEY(usedActivity, initiatingAgent, targettedResource));
             INSERT INTO ResourceLink VALUES (':global', 'org.kde.plasma.favorites.applications', 'applications:a.desktop');
             INSERT INTO ResourceLink VALUES (':global', 'org.kde.plasma.favorites.applications', 'applications:b.desktop');
             INSERT INTO ResourceLink VALUES ('act-1', 'org.kde.plasma.favorites.applications', 'applications:a.desktop');
             INSERT INTO ResourceLink VALUES ('act-1', 'org.kde.plasma.favorites.applications', 'file:///home/x/Docs');
             INSERT INTO ResourceLink VALUES ('act-2', 'org.kde.plasma.favorites.applications', 'applications:other.desktop');
             INSERT INTO ResourceLink VALUES (':global', 'some.other.agent', 'applications:nope.desktop');",
        )
        .unwrap();
        let pins = pin_resources(&conn, Some("act-1")).unwrap();
        assert_eq!(pins, ["applications:a.desktop", "applications:b.desktop", "file:///home/x/Docs"], "global + current, deduplicated, in order");
        let no_activity = pin_resources(&conn, None).unwrap();
        assert_eq!(no_activity, ["applications:a.desktop", "applications:b.desktop"]);
    }

    #[test]
    fn documents_agent_favourites_are_read_too() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE ResourceLink (usedActivity TEXT, initiatingAgent TEXT, targettedResource TEXT,
                 PRIMARY KEY(usedActivity, initiatingAgent, targettedResource));
             INSERT INTO ResourceLink VALUES (':global', 'org.kde.plasma.favorites.applications', 'preferred://browser');
             INSERT INTO ResourceLink VALUES (':global', 'org.kde.plasma.favorites.documents', 'file:///home/x/Docs');
             INSERT INTO ResourceLink VALUES (':global', 'org.kde.plasma.favorites.documents', '/home/x/notes.txt');",
        )
        .unwrap();
        assert_eq!(pin_resources(&conn, None).unwrap(), ["preferred://browser", "file:///home/x/Docs", "/home/x/notes.txt"]);
    }

    fn key_file(text: &str) -> glib::KeyFile {
        let f = glib::KeyFile::new();
        f.load_from_data(text, glib::KeyFileFlags::NONE).unwrap();
        f
    }

    fn kde_wayland() -> Env {
        Env { desktops: vec!["KDE".into()], platform: "wayland".into() }
    }

    #[test]
    fn desktop_entries_are_shown_like_kickoff() {
        let show = |extra: &str| desktop_entry_visible(&key_file(&format!("[Desktop Entry]\nType=Application\nName=X\n{extra}")), &kde_wayland());
        assert!(show(""));
        assert!(!show("NoDisplay=true"));
        assert!(!show("Hidden=true"));
        assert!(!show("TryExec=/nonexistent/definitely-not-here"));
        assert!(show("TryExec=/bin/sh"));
        assert!(show("TryExec=sh"));
        assert!(!show("TryExec=no-such-program-anywhere"));
        assert!(!show("OnlyShowIn=GNOME;XFCE;"));
        assert!(show("OnlyShowIn=GNOME;KDE;"));
        assert!(!show("NotShowIn=KDE;"));
        assert!(show("NotShowIn=GNOME;"));
        assert!(!show("OnlyShowIn=GNOME;\nNotShowIn=XFCE;"), "OnlyShowIn alone decides when present");
        assert!(show("OnlyShowIn=KDE;\nNotShowIn=KDE;"), "...even if NotShowIn names the desktop");
        assert!(!show("X-KDE-OnlyShowOnQtPlatforms=xcb;"));
        assert!(show("X-KDE-OnlyShowOnQtPlatforms=xcb;wayland;"));
        assert!(!show("X-KDE-NotShowOnQtPlatforms=wayland;"));
        assert!(show("X-KDE-NotShowOnQtPlatforms=xcb;"));
        let service = key_file("[Desktop Entry]\nType=Service\nName=X\n");
        assert!(!desktop_entry_visible(&service, &kde_wayland()), "only Type=Application");
        let no_type = key_file("[Desktop Entry]\nName=X\n");
        assert!(desktop_entry_visible(&no_type, &kde_wayland()), "a missing Type counts as Application");
        let mut x11 = kde_wayland();
        x11.platform = "xcb".into();
        assert!(!desktop_entry_visible(&key_file("[Desktop Entry]\nType=Application\nX-KDE-OnlyShowOnQtPlatforms=wayland;"), &x11));
    }

    const KMENUEDIT: &str = "<!DOCTYPE Menu PUBLIC '-//freedesktop//DTD Menu 1.0//EN' 'x'>
<Menu>
 <Menu>
  <Name>Internet</Name>
  <Exclude><Filename>com.rtosta.zapzap.desktop</Filename><Filename>moved.desktop</Filename></Exclude>
  <Layout><Merge type=\"menus\"/><Filename>steam.desktop</Filename></Layout>
 </Menu>
 <Menu>
  <Name>.hidden</Name>
  <Include>
   <Filename>com.rtosta.zapzap.desktop</Filename>
   <Filename>moved.desktop</Filename>
   <Filename>DEATH &amp; DEBT'S CUT.desktop</Filename>
  </Include>
 </Menu>
 <Menu>
  <Name>Science</Name>
  <Include><Filename>moved.desktop</Filename></Include>
 </Menu>
 <Include/>
 <Exclude><Filename>ltspice.desktop</Filename></Exclude>
</Menu>";

    #[test]
    fn kmenuedit_hides_what_it_put_in_the_hidden_menu() {
        let hidden = kmenuedit_hidden(KMENUEDIT);
        let mut list: Vec<&str> = hidden.iter().map(String::as_str).collect();
        list.sort();
        assert_eq!(list, ["DEATH & DEBT'S CUT.desktop", "com.rtosta.zapzap.desktop"], "an entry also included in another menu was moved, not hidden");
        assert!(kmenuedit_hidden("").is_empty());
    }

    #[test]
    fn groups_and_sort_order_of_all_applications() {
        assert_eq!(app_group("7-Zip"), "#");
        assert_eq!(app_group("(Quick) Notes"), "&");
        assert_eq!(app_group("$cash"), "&");
        assert_eq!(app_group(" lead"), "&");
        assert_eq!(app_group("alacritty"), "A");
        assert_eq!(app_group("Éclair"), "É");
        assert_eq!(app_group("한글"), "\u{1112}", "the Hangul syllable 한 starts with the consonant ㅎ");
        assert_eq!(app_group("가"), "\u{1100}");
        assert_eq!(app_group(""), "");
        let mut names = vec!["Zed", "alacritty", "(Quick)", "7-Zip", "Firefox"];
        names.sort_by_cached_key(|n| app_sort_key(n, ""));
        assert_eq!(&names[..2], ["7-Zip", "(Quick)"], "digits (#) first, then symbols (&), then the letters");
        assert_eq!(names.last(), Some(&"Zed"));
    }

    #[test]
    fn favourite_ids_are_normalised_like_kickoff() {
        assert_eq!(normalize_resource("applications:a.desktop"), "applications:a.desktop");
        assert_eq!(normalize_resource("a.desktop"), "applications:a.desktop");
        assert_eq!(normalize_resource("org.kde.dolphin.desktop"), "applications:org.kde.dolphin.desktop");
        assert_eq!(normalize_resource("applications:a.desktop?action=new-window"), "applications:a.desktop?action=new-window");
        assert_eq!(normalize_resource("preferred://browser"), "preferred://browser");
        assert_eq!(normalize_resource("/usr/share/applications/org.kde.dolphin.desktop"), "applications:org.kde.dolphin.desktop");
        assert_eq!(normalize_resource("/home/x/My Docs"), "file:///home/x/My%20Docs");
        assert_eq!(normalize_resource("file:///home/x/Docs"), "file:///home/x/Docs");
        assert_eq!(normalize_resource("smb://server/share"), "smb://server/share");
        assert_eq!(parse_pin("applications:a.desktop"), Pin::App { id: "a.desktop".into(), action: None });
        assert_eq!(parse_pin("applications:a.desktop?action=new-window"), Pin::App { id: "a.desktop".into(), action: Some("new-window".into()) });
        assert_eq!(parse_pin("preferred://browser"), Pin::Preferred("browser".into()));
        assert_eq!(parse_pin("file:///home/x/Docs"), Pin::File("file:///home/x/Docs".into()));
    }

    #[test]
    fn kconfig_lists_keep_odd_characters() {
        let items: Vec<String> =
            ["applications:a.desktop", "file:///home/x/It's, a \\ test", " lead", "trail ", "applications:Dead Cells.desktop"].iter().map(|s| s.to_string()).collect();
        let text = format_kconfig_list(&items);
        assert_eq!(text, "applications:a.desktop,file:///home/x/It's\\, a \\\\ test,\\slead,trail\\s,applications:Dead Cells.desktop");
        assert_eq!(parse_kconfig_list(&text), items);
        assert!(parse_kconfig_list("").is_empty());
        assert_eq!(parse_kconfig_list("a"), ["a"]);
    }

    #[test]
    fn favourites_are_ordered_by_the_kickoff_list() {
        let ids = |l: &[&str]| -> Vec<(String, ())> { l.iter().map(|s| (s.to_string(), ())).collect() };
        let ordering: Vec<String> = ["b", "a", "c"].iter().map(|s| s.to_string()).collect();
        let sorted: Vec<String> = order_pins(ids(&["z", "c", "y", "a", "b"]), &ordering).into_iter().map(|(i, _)| i).collect();
        assert_eq!(sorted, ["b", "a", "c", "y", "z"], "listed first in list order, the rest after them by id");
    }

    const STATS: &str = "[Favorites-org.kde.plasma.kickoff.favorites.instance-24-global]
ordering=applications:x.desktop,applications:y.desktop

[Favorites-org.kde.plasma.kickoff.favorites.instance-360-ACT]
ordering=applications:b.desktop,applications:a.desktop

[Favorites-org.kde.plasma.kickoff.favorites.instance-360-global]
ordering=applications:b.desktop,applications:a.desktop

[Favorites-org.kde.plasma.kickoff.favorites.instance-522-global]
ordering=applications:a.desktop,applications:b.desktop
";

    #[test]
    fn the_kickoff_of_the_panel_gives_the_order() {
        let list = |client: &str, n: usize| pin_ordering(STATS, client, "ACT", n);
        assert_eq!(list(&kickoff_client_id(360), 2), ["applications:b.desktop", "applications:a.desktop", "applications:b.desktop", "applications:a.desktop"], "activity list, then the global one");
        assert_eq!(list(&kickoff_client_id(522), 2), ["applications:a.desktop", "applications:b.desktop"], "only the global group exists");
        // an instance without a list adopts the highest-numbered other instance with as many entries (here 2)
        assert_eq!(list(&kickoff_client_id(999), 2), ["applications:a.desktop", "applications:b.desktop"], "no list of its own: the highest instance (522) with the right number of entries is adopted");
    }

    #[test]
    fn the_ordering_line_is_replaced_added_or_appended() {
        let ids: Vec<String> = ["applications:n.desktop", "applications:o p.desktop"].iter().map(|s| s.to_string()).collect();
        let replaced = set_stats_ordering(STATS, "Favorites-org.kde.plasma.kickoff.favorites.instance-24-global", &ids);
        assert!(replaced.contains("instance-24-global]\nordering=applications:n.desktop,applications:o p.desktop\n\n[Favorites-org.kde.plasma.kickoff.favorites.instance-360-ACT]"));
        assert!(replaced.contains("instance-522-global]\nordering=applications:a.desktop,applications:b.desktop\n"), "other groups untouched");
        assert_eq!(replaced.matches("ordering=").count(), 4);
        let last = set_stats_ordering(STATS, "Favorites-org.kde.plasma.kickoff.favorites.instance-522-global", &ids);
        assert!(last.ends_with("instance-522-global]\nordering=applications:n.desktop,applications:o p.desktop\n"));
        let added = set_stats_ordering(STATS, "Favorites-new-global", &ids);
        assert!(added.ends_with("\n\n[Favorites-new-global]\nordering=applications:n.desktop,applications:o p.desktop\n"));
        assert_eq!(set_stats_ordering("", "G", &ids), "[G]\nordering=applications:n.desktop,applications:o p.desktop\n");
        let keyless = set_stats_ordering("[G]\nother=1\n\n[H]\nx=2\n", "G", &ids);
        assert_eq!(keyless, "[G]\nother=1\nordering=applications:n.desktop,applications:o p.desktop\n\n[H]\nx=2\n");
        // the round trip
        assert_eq!(stats_ordering(&replaced, "Favorites-org.kde.plasma.kickoff.favorites.instance-24-global"), ids);
    }

    #[test]
    fn a_pin_moves_to_its_new_place_and_the_others_close_up() {
        let order = ["a", "b", "c", "d"];
        assert_eq!(move_pin(&order, 0, 2), Some(vec!["b", "c", "a", "d"]), "forward: the ones between move back");
        assert_eq!(move_pin(&order, 3, 1), Some(vec!["a", "d", "b", "c"]), "backward: the ones between move on");
        assert_eq!(move_pin(&order, 0, 3), Some(vec!["b", "c", "d", "a"]), "to the end");
        assert_eq!(move_pin(&order, 3, 0), Some(vec!["d", "a", "b", "c"]), "to the start");
        assert_eq!(move_pin(&order, 2, 2), None, "the same place: nothing moves (nothing is saved)");
        assert_eq!(move_pin(&order, 4, 0), None, "out of range");
        assert_eq!(move_pin(&order, 0, 4), None);
        assert_eq!(move_pin::<&str>(&[], 0, 0), None);
    }

    /// The saved text read back the way the pins are loaded (`pin_ordering` + `order_pins`) gives the order the drag
    /// left, including a pin Kickoff's list did not have before (it used to sort after the listed ones by its id).
    #[test]
    fn a_saved_reorder_reads_back_in_the_new_order() {
        let client = kickoff_client_id(24);
        let groups = vec![format!("Favorites-{client}-ACT"), format!("Favorites-{client}-global")];
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
        let shown_by = |text: &str, pins: &[&str]| {
            let ordering = pin_ordering(text, &client, "ACT", pins.len());
            order_pins(pins.iter().map(|p| (p.to_string(), ())).collect(), &ordering).into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        };
        // Kickoff lists b and a; z is pinned but not in its list, so it comes last
        let before = "[Favorites-org.kde.plasma.kickoff.favorites.instance-24-global]\nordering=applications:b.desktop,applications:a.desktop\n\n[Other]\nkeep=1\n";
        let pins = ["applications:a.desktop", "applications:b.desktop", "applications:z.desktop"];
        let shown = shown_by(before, &pins);
        assert_eq!(shown, s(&["applications:b.desktop", "applications:a.desktop", "applications:z.desktop"]));
        // z dragged to the front
        let moved = move_pin(&shown, 2, 0).unwrap();
        let after = statsrc_with_ordering(before, &groups, &moved);
        assert_eq!(shown_by(&after, &pins), moved, "read back in the new order");
        assert_eq!(stats_ordering(&after, &groups[0]), moved, "the activity's group");
        assert_eq!(stats_ordering(&after, &groups[1]), moved, "and the global one, as Kickoff writes both");
        assert!(after.contains("[Other]\nkeep=1"), "other groups are kept");
        // then b moved to the end: the previously unlisted z keeps the place it was given
        let again = move_pin(&moved, 1, 2).unwrap();
        let after2 = statsrc_with_ordering(&after, &groups, &again);
        assert_eq!(shown_by(&after2, &pins), s(&["applications:z.desktop", "applications:a.desktop", "applications:b.desktop"]));
    }

    const APPLETS: &str = "[Containments][359]
activityId=
formfactor=2
immutability=1
lastScreen=0
location=4
plugin=org.kde.panel

[Containments][359][Applets][360]
immutability=1
plugin=org.kde.plasma.kickoff

[Containments][359][Applets][360][Configuration][General]
icon=systems-alliance

[Containments][359][Applets][368]
plugin=org.kde.plasma.icontasks

[Containments][359][Applets][368][Configuration][General]
launchers=applications:a.desktop,preferred://browser

[Containments][421]
immutability=1
lastScreen=0
location=6
plugin=org.kde.panel

[Containments][421][Applets][522]
plugin=org.kde.plasma.kickoff

[Containments][421][Applets][523]
plugin=org.kde.plasma.icontasks

[Containments][473]
lastScreen=1
plugin=org.kde.panel

[Containments][473][Applets][474]
plugin=org.kde.plasma.kickoff

[Containments][358]
lastScreen=0
plugin=org.kde.plasma.folder

[Containments][358][Applets][1]
plugin=org.kde.plasma.kickoff
";

    #[test]
    fn the_main_panels_kickoff_is_found() {
        let k = main_kickoff(APPLETS, 0).unwrap();
        assert_eq!((k.containment, k.applet), (359, 360), "the panel with the most applets on the primary screen (359 has 2 here, the side dock 421 has 2: lowest id wins the tie)");
        assert_eq!(k.task_manager, Some((368, vec!["applications:a.desktop".to_string(), "preferred://browser".to_string()])));
        assert!(k.mutable);
        let screen1 = main_kickoff(APPLETS, 1).unwrap();
        assert_eq!((screen1.containment, screen1.applet, screen1.task_manager), (473, 474, None));
        assert_eq!(main_kickoff(APPLETS, 2), None);
        assert_eq!(main_kickoff("", 0), None);
        assert!(!k.ours && !screen1.ours, "Kickoffs, not our widget");
    }

    /// The owner's layout after the swap: the full panel 359 holds our widget (600), the two-applet side dock 421 still
    /// holds Kickoff 522.
    const SWAPPED: &str = "[Containments][359]
immutability=1
lastScreen=0
plugin=org.kde.panel

[Containments][359][Applets][600]
plugin=io.github.terminus_star.normandy.launcher

[Containments][359][Applets][600][Configuration][General]
icon=systems-alliance

[Containments][359][Applets][361]
plugin=luisbocanegra.advanced_separator

[Containments][359][Applets][368]
plugin=org.kde.plasma.icontasks

[Containments][421]
immutability=1
lastScreen=0
plugin=org.kde.panel

[Containments][421][Applets][522]
plugin=org.kde.plasma.kickoff

[Containments][421][Applets][523]
plugin=org.kde.plasma.icontasks
";

    #[test]
    fn our_widget_on_the_main_panel_takes_kickoffs_place() {
        let k = main_kickoff(SWAPPED, 0).unwrap();
        assert_eq!((k.containment, k.applet, k.ours), (359, 600, true), "the full panel wins although only the dock still has a Kickoff");
        assert_eq!(k.task_manager.map(|(id, _)| id), Some(368), "the rest of the panel context is the full panel's");
        assert_eq!(kickoff_client_id(k.applet), "org.kde.plasma.kickoff.favorites.instance-600", "Kickoff's naming, with our applet id");
        // only our widget, no Kickoff anywhere
        let alone = "[Containments][7]\nlastScreen=0\nplugin=org.kde.panel\n[Containments][7][Applets][8]\nplugin=io.github.terminus_star.normandy.launcher\n";
        assert_eq!(main_kickoff(alone, 0).map(|k| (k.applet, k.ours)), Some((8, true)));
        // a panel with both: its Kickoff, as before
        let both = alone.replace("[Containments][7][Applets][8]", "[Containments][7][Applets][9]\nplugin=org.kde.plasma.kickoff\n[Containments][7][Applets][8]");
        assert_eq!(main_kickoff(&both, 0).map(|k| (k.applet, k.ours)), Some((9, false)));
        // the dock's Kickoff on the bigger panel: the Kickoff, as before
        let kickoff_bigger = SWAPPED.replace("[Containments][359][Applets][361]\nplugin=luisbocanegra.advanced_separator\n\n[Containments][359][Applets][368]\nplugin=org.kde.plasma.icontasks\n", "");
        assert_eq!(main_kickoff(&kickoff_bigger, 0).map(|k| (k.containment, k.applet, k.ours)), Some((421, 522, false)));
        // neither: nothing, as before
        assert_eq!(main_kickoff("[Containments][7]\nlastScreen=0\nplugin=org.kde.panel\n[Containments][7][Applets][8]\nplugin=org.kde.plasma.icontasks\n", 0), None);
    }

    #[test]
    fn our_widget_seeds_its_order_from_the_previous_instance_once() {
        let stats = "[Favorites-org.kde.plasma.kickoff.favorites.instance-360-global]\nordering=applications:b.desktop,applications:a.desktop\n\n\
                     [Favorites-org.kde.plasma.kickoff.favorites.instance-522-global]\nordering=applications:a.desktop,applications:b.desktop\n";
        let ours = main_kickoff(SWAPPED, 0).unwrap();
        let client = kickoff_client_id(ours.applet);
        let ordering = pin_ordering(stats, &client, "ACT", 2);
        assert_eq!(ordering, ["applications:a.desktop", "applications:b.desktop"], "the highest-numbered instance (522) is adopted");
        let ids: Vec<String> = ordering.clone();
        let seeded = seeded_statsrc(stats, Some(&ours), "ACT", &ordering, &ids).expect("first use: seeded");
        assert_eq!(stats_ordering(&seeded, "Favorites-org.kde.plasma.kickoff.favorites.instance-600-ACT"), ids);
        assert_eq!(stats_ordering(&seeded, "Favorites-org.kde.plasma.kickoff.favorites.instance-600-global"), ids);
        assert_eq!(stats_ordering(&seeded, "Favorites-org.kde.plasma.kickoff.favorites.instance-360-global"), ["applications:b.desktop", "applications:a.desktop"], "the others are kept");
        assert!(seeded.starts_with(stats), "only added at the end");
        // from now on our own groups give the order, also with a third pin, and nothing is seeded again
        assert_eq!(pin_ordering(&seeded, &client, "ACT", 3)[..2], ids[..]);
        assert_eq!(seeded_statsrc(&seeded, Some(&ours), "ACT", &pin_ordering(&seeded, &client, "ACT", 2), &ids), None);
        // a Kickoff on the main panel: never seeded (its order is Kickoff's business), nor without a main launcher
        let kickoff = main_kickoff(APPLETS, 0).unwrap();
        assert_eq!(seeded_statsrc(stats, Some(&kickoff), "ACT", &ordering, &ids), None);
        assert_eq!(seeded_statsrc(stats, None, "ACT", &ordering, &ids), None);
        // no order to adopt (no instance with as many entries): nothing written, the pins stay sorted by id
        assert_eq!(pin_ordering(stats, &client, "ACT", 5), Vec::<String>::new());
        assert_eq!(seeded_statsrc(stats, Some(&ours), "ACT", &[], &ids), None);
        // no activity known: only the global group
        let global_only = seeded_statsrc(stats, Some(&ours), "", &ordering, &ids).unwrap();
        assert!(!global_only.contains("instance-600-]") && global_only.contains("instance-600-global]"));
    }

    #[test]
    fn a_mutable_desktop_is_found_per_screen_and_activity() {
        let text = "[Containments][358]\nactivityId=ACT\nformfactor=0\nimmutability=1\nlastScreen=0\nplugin=org.kde.plasma.folder\n\n\
                    [Containments][359]\nformfactor=2\nimmutability=1\nlastScreen=0\nplugin=org.kde.panel\n";
        assert!(desktop_mutable(text, 0, "ACT"));
        assert!(!desktop_mutable(text, 0, "OTHER"), "that desktop belongs to another activity");
        assert!(!desktop_mutable(text, 1, "ACT"));
        assert!(!desktop_mutable(&text.replace("immutability=1\nlastScreen=0\nplugin=org.kde.plasma.folder", "immutability=2\nlastScreen=0\nplugin=org.kde.plasma.folder"), 0, "ACT"), "locked");
        assert!(!desktop_mutable("[Containments][359]\nformfactor=2\nlastScreen=0\nplugin=org.kde.panel\n", 0, "ACT"), "a panel is no desktop");
        let immutable = main_kickoff("[Containments][1]\nimmutability=3\nlastScreen=0\nplugin=org.kde.panel\n[Containments][1][Applets][2]\nplugin=org.kde.plasma.kickoff\n", 0).unwrap();
        assert!(immutable.system_immutable && !immutable.mutable);
    }
}
