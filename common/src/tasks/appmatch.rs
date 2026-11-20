//! Finding the .desktop file that belongs to a window's `app_id`.
//!
//! This follows the BEHAVIOUR of libtaskmanager's `TaskTools::serviceFromMetadata` (plasma-workspace 6.8,
//! libtaskmanager/tasktools.cpp, LGPL-2.1-only OR LGPL-3.0-only): the same rules in the same order. No code was copied;
//! the rules are re-implemented over a plain list of [`DesktopEntry`], so they are testable without any desktop files.
//!
//! Rules, in order (first rule that finds anything wins):
//!   1. `StartupWMClass` equals the app_id, ignoring case. (Plasma treats it as a deliberate mapping rule, so it goes
//!      before the guesses below.)
//!   2. The app_id is an absolute path to a .desktop file (with or without the `.desktop` suffix): that file.
//!      Not handled here: it needs the file system, and Wayland clients do not send paths.
//!   3. The desktop file id (the file name without `.desktop`) equals the app_id, ignoring case. A trailing
//!      `.desktop` on the app_id is ignored.
//!   4. The `Name=` equals the app_id, ignoring case (shaky: Name may be translated), skipping `NoDisplay` entries.
//! Plasma then tries the process environment and the process command line (pid based); that is not done here.
//!
//! When several entries match one rule, Plasma prefers the one whose file id STARTS WITH the app_id (so `steam.desktop`
//! wins over `wine-Programs-Steam-Steam.desktop`); otherwise the first in list order.
//!
//! Extra rules that are OURS (Plasma does not have them), tried only after all of the above failed, because plenty of
//! wlroots clients send ids like `dolphin` for `org.kde.dolphin.desktop`:
//!   5. The last dot-separated component of the app_id equals the file id, or the last component of the file id
//!      (`org.kde.dolphin` -> `dolphin.desktop`; `dolphin` -> `org.kde.dolphin.desktop`), ignoring case.
//!   6. The basename of the first word of `Exec=` equals the app_id, ignoring case.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopEntry {
    /// The file id without `.desktop` (`org.kde.dolphin`).
    pub id: String,
    pub name: String,
    pub startup_wm_class: Option<String>,
    pub exec: String,
    pub no_display: bool,
}

impl DesktopEntry {
    /// `applications:org.kde.dolphin.desktop`, the URL form used for launchers (pins).
    pub fn launcher_url(&self) -> String {
        format!("applications:{}.desktop", self.id)
    }
}

fn eq_ci(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn last_component(s: &str) -> &str {
    s.rsplit('.').next().unwrap_or(s)
}

fn exec_basename(exec: &str) -> &str {
    let first = exec.split_whitespace().next().unwrap_or("");
    first.rsplit('/').next().unwrap_or(first)
}

/// Plasma's `sortServicesByMenuId`: an entry whose id starts with `key` (ignoring case) goes first.
fn pick<'a>(mut hits: Vec<&'a DesktopEntry>, key: &str) -> Option<&'a DesktopEntry> {
    if hits.len() > 1 {
        let key = key.to_lowercase();
        if let Some(pos) = hits.iter().position(|e| e.id.to_lowercase().starts_with(&key)) {
            return Some(hits.remove(pos));
        }
    }
    hits.into_iter().next()
}

/// The desktop entry for a window with this `app_id`, or None.
pub fn match_app_id<'a>(entries: &'a [DesktopEntry], app_id: &str) -> Option<&'a DesktopEntry> {
    if app_id.is_empty() {
        return None;
    }
    let bare = app_id.strip_suffix(".desktop").unwrap_or(app_id);
    let by = |f: &dyn Fn(&DesktopEntry) -> bool| entries.iter().filter(|e| f(e)).collect::<Vec<_>>();

    // 1. StartupWMClass
    let hits = by(&|e| e.startup_wm_class.as_deref().is_some_and(|c| eq_ci(c, app_id)));
    if let Some(e) = pick(hits, app_id) {
        return Some(e);
    }
    // 2. absolute path: not handled (see module comment)
    // 3. desktop file id
    let hits = by(&|e| eq_ci(&e.id, bare));
    if let Some(e) = pick(hits, app_id) {
        return Some(e);
    }
    // 4. Name
    let hits = by(&|e| !e.no_display && eq_ci(&e.name, app_id));
    if let Some(e) = pick(hits, app_id) {
        return Some(e);
    }
    // 5. reverse-DNS last component (ours)
    let tail = last_component(bare);
    let hits = by(&|e| eq_ci(&e.id, tail) || eq_ci(last_component(&e.id), tail));
    if let Some(e) = pick(hits, tail) {
        return Some(e);
    }
    // 6. Exec basename (ours)
    let hits = by(&|e| eq_ci(exec_basename(&e.exec), bare));
    pick(hits, bare)
}

/// Reads the `[Desktop Entry]` group of a .desktop file's text. None for entries that are not applications, are
/// `Hidden=true` (deleted), or have no `Name`. Only the keys the matching needs are read; localized `Name[xx]` is
/// ignored on purpose (the match is against the untranslated name, like Plasma's).
pub fn parse_desktop_file(id: &str, text: &str) -> Option<DesktopEntry> {
    let mut in_entry = false;
    let (mut name, mut exec, mut class) = (None, String::new(), None);
    let (mut no_display, mut hidden, mut is_app) = (false, false, true);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        match key.trim() {
            "Name" => name = Some(value.trim().to_string()),
            "Exec" => exec = value.trim().to_string(),
            "StartupWMClass" => class = Some(value.trim().to_string()),
            "NoDisplay" => no_display = value.trim() == "true",
            "Hidden" => hidden = value.trim() == "true",
            "Type" => is_app = value.trim() == "Application",
            _ => {}
        }
    }
    if hidden || !is_app {
        return None;
    }
    Some(DesktopEntry { id: id.to_string(), name: name?, startup_wm_class: class, exec, no_display })
}

fn scan_dir(root: &std::path::Path, dir: &std::path::Path, entries: &mut Vec<DesktopEntry>, seen: &mut std::collections::HashSet<String>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<_> = read.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            scan_dir(root, &path, entries, seen);
        } else if path.extension().is_some_and(|e| e == "desktop") {
            // the file id of applications/sub/x.desktop is "sub-x" (the desktop entry spec's id rule)
            let rel = path.strip_prefix(root).unwrap_or(&path).with_extension("");
            let id = rel.to_string_lossy().replace('/', "-");
            if seen.insert(id.clone()) {
                if let Some(e) = std::fs::read_to_string(&path).ok().and_then(|t| parse_desktop_file(&id, &t)) {
                    entries.push(e);
                }
            }
        }
    }
}

/// The installed applications, read from `$XDG_DATA_HOME/applications` and `$XDG_DATA_DIRS/*/applications` (earlier
/// directories win for the same file id). (gio-rs has no DesktopAppInfo without the extra gio-unix crate, and that
/// type would not give us StartupWMClass anyway, so the few keys needed are read directly.)
pub fn load_entries() -> Vec<DesktopEntry> {
    let home = std::env::var("XDG_DATA_HOME").ok().filter(|s| !s.is_empty()).or_else(|| std::env::var("HOME").ok().map(|h| format!("{h}/.local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for base in home.into_iter().chain(dirs.split(':').map(str::to_string)) {
        let root = std::path::Path::new(&base).join("applications");
        scan_dir(&root, &root, &mut entries, &mut seen);
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str, wm_class: Option<&str>, exec: &str) -> DesktopEntry {
        DesktopEntry { id: id.into(), name: name.into(), startup_wm_class: wm_class.map(str::to_string), exec: exec.into(), no_display: false }
    }

    fn db() -> Vec<DesktopEntry> {
        vec![
            entry("org.kde.dolphin", "Dolphin", None, "dolphin %u"),
            entry("firefox", "Firefox Web Browser", Some("firefox"), "/usr/lib/firefox/firefox %u"),
            entry("jetbrains-clion", "CLion", Some("jetbrains-clion"), "/opt/clion/bin/clion.sh %f"),
            entry("code", "Visual Studio Code", Some("Code"), "/usr/bin/code --unity-launch %F"),
            entry("org.gnome.Nautilus", "Files", None, "nautilus --new-window %U"),
            entry("wine-Programs-Steam-Steam", "Steam (Wine)", Some("steam"), "wine steam.exe"),
            entry("steam", "Steam", Some("steam"), "/usr/bin/steam %U"),
        ]
    }

    fn id(app_id: &str) -> Option<String> {
        match_app_id(&db(), app_id).map(|e| e.id.clone())
    }

    #[test]
    fn exact_desktop_id() {
        assert_eq!(id("org.kde.dolphin").as_deref(), Some("org.kde.dolphin"));
        assert_eq!(id("org.kde.dolphin.desktop").as_deref(), Some("org.kde.dolphin"), "a .desktop suffix is ignored");
        assert_eq!(id("ORG.KDE.DOLPHIN").as_deref(), Some("org.kde.dolphin"), "case does not matter");
    }

    #[test]
    fn plain_names() {
        assert_eq!(id("firefox").as_deref(), Some("firefox"));
    }

    #[test]
    fn startup_wm_class() {
        assert_eq!(id("jetbrains-clion").as_deref(), Some("jetbrains-clion"));
        // "Code" is the class VS Code reports; the file id is "code": both StartupWMClass (case-insensitive) and the id say so
        assert_eq!(id("Code").as_deref(), Some("code"));
    }

    #[test]
    fn startup_wm_class_beats_the_guesses() {
        let mut entries = db();
        entries.push(entry("calc", "Calc", None, "calc"));
        entries.push(entry("org.example.Other", "Other", Some("calc"), "other"));
        assert_eq!(match_app_id(&entries, "calc").unwrap().id, "org.example.Other", "rule 1 wins over rule 3");
    }

    #[test]
    fn several_hits_prefer_the_id_that_starts_with_the_app_id() {
        // both Steam entries have StartupWMClass=steam; the wine one is listed first
        assert_eq!(id("steam").as_deref(), Some("steam"));
    }

    #[test]
    fn name_match_skips_hidden_entries() {
        assert_eq!(id("Dolphin").as_deref(), Some("org.kde.dolphin"));
        let mut entries = db();
        entries[0].no_display = true;
        entries[0].id = "hidden-thing".into();
        entries[0].exec = "hidden-thing".into(); // so that no later rule finds it either
        assert_eq!(match_app_id(&entries, "Dolphin"), None, "a NoDisplay Name is not used");
    }

    #[test]
    fn reverse_dns_last_component() {
        assert_eq!(id("dolphin").as_deref(), Some("org.kde.dolphin"), "short id finds the long file id");
        assert_eq!(id("org.gnome.nautilus").as_deref(), Some("org.gnome.Nautilus"));
        assert_eq!(id("com.example.nautilus").as_deref(), Some("org.gnome.Nautilus"), "another prefix, same program");
    }

    #[test]
    fn exec_basename() {
        assert_eq!(id("clion.sh").as_deref(), Some("jetbrains-clion"));
    }

    #[test]
    fn unknown_ids_find_nothing() {
        assert_eq!(id("steam_app_123"), None, "a Steam game window has no desktop file of its own");
        assert_eq!(id(""), None);
        assert_eq!(match_app_id(&[], "firefox"), None);
    }

    #[test]
    fn desktop_files_parse() {
        let text = "[Desktop Entry]\nType=Application\nName=Konsole\nName[de]=Konsole DE\nExec=konsole\nStartupWMClass=konsole\n\n[Desktop Action new]\nName=New\nExec=konsole --new\n";
        let e = parse_desktop_file("org.kde.konsole", text).unwrap();
        assert_eq!((e.name.as_str(), e.exec.as_str(), e.startup_wm_class.as_deref(), e.no_display), ("Konsole", "konsole", Some("konsole"), false));
        assert!(parse_desktop_file("x", "[Desktop Entry]\nType=Application\nName=X\nHidden=true\n").is_none(), "Hidden = deleted");
        assert!(parse_desktop_file("x", "[Desktop Entry]\nType=Link\nName=X\n").is_none(), "not an application");
        assert!(parse_desktop_file("x", "[Desktop Entry]\nType=Application\n").is_none(), "no Name");
        assert!(parse_desktop_file("x", "[Desktop Entry]\nName=X\nNoDisplay=true\n").unwrap().no_display);
    }

    #[test]
    fn launcher_url_form() {
        assert_eq!(db()[0].launcher_url(), "applications:org.kde.dolphin.desktop");
    }
}
