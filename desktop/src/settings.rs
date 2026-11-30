//! The desktop's settings (plan D5, section 2.5). Our own `~/.config/normandy-shell/desktop.conf` (KConfig style, edited
//! by the owner or by our menu), merged key by key with the matching Plasma containment and Plasma's own defaults:
//!
//!   our `[Icons]` key  >  the containment's `[General]` key (only with `follow_plasma = on`)  >  `main.xml`'s default
//!
//! The key names and encodings of `[Icons]` are Plasma's (research doc 1.2), so importing a setting is copying a line.
//! Pure: `resolve` takes the two texts, the file reading and watching are `load_conf` and `watch`.

use std::collections::HashMap;
use std::path::PathBuf;

use gtk::gio::{self, prelude::*};
use normandy_common::kde_settings::parse_kconfig;

use crate::grid::Arrangement;

/// `enabled`: `off` = no surfaces; `test` = surfaces on, but the folder forced to `test_folder`; `on` = the real desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enabled {
    Off,
    Test,
    On,
}

/// D6: who owns clicks on empty desktop space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptySpace {
    /// The input region covers only the icons; Plasma gets the rest.
    Plasma,
    /// The whole surface takes input (our rubber band, empty-space menu and drops anywhere).
    Ours,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screens {
    Primary,
    All,
}

pub use normandy_common::files::Backend;

/// D13: the label colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Labels {
    Me1,
    Plasma,
}

/// Our own `[General]`/`[Look]` keys.
#[derive(Clone, Debug, PartialEq)]
pub struct General {
    pub enabled: Enabled,
    pub test_folder: String,
    /// Plasma's `url`.
    pub folder: String,
    pub backend: Backend,
    pub empty_space: EmptySpace,
    pub screens: Screens,
    pub namespace: String,
    pub snap: bool,
    pub follow_plasma: bool,
    pub labels: Labels,
}

impl Default for General {
    fn default() -> Self {
        Self {
            enabled: Enabled::Off,
            test_folder: String::new(),
            folder: "desktop:/".into(),
            backend: Backend::Auto,
            empty_space: EmptySpace::Plasma,
            screens: Screens::Primary,
            namespace: crate::surface::DEFAULT_NAMESPACE.into(),
            snap: true,
            follow_plasma: true,
            labels: Labels::Me1,
        }
    }
}

/// Folder View's settings, in Plasma's terms (`main.xml`, tag v6.8.2).
#[derive(Clone, Debug, PartialEq)]
pub struct Icons {
    /// Pixels (Plasma stores an index: `ICON_SIZES`).
    pub icon_size: i32,
    pub label_width: i32,
    pub text_lines: i32,
    /// -1 = manual (unsorted); else a KDirModel column: 0 Name, 1 Size, 2 Modified, 6 Type.
    pub sort_mode: i32,
    pub sort_desc: bool,
    pub sort_dirs_first: bool,
    pub arrangement: Arrangement,
    /// `alignment` = 1: right to left.
    pub rtl: bool,
    pub locked: bool,
    pub previews: bool,
    pub preview_plugins: Vec<String>,
    pub show_hidden: bool,
    pub rename_inline: bool,
    pub tool_tips: bool,
}

/// `iconSize` index -> pixels (`FolderTools.js:8-14`).
pub const ICON_SIZES: [i32; 7] = [22, 32, 48, 64, 96, 128, 256];

impl Default for Icons {
    /// Plasma's `main.xml` defaults (research doc 1.2): 64 px, sorted by name, rows, left, folders first, previews on.
    fn default() -> Self {
        Self {
            icon_size: 64,
            label_width: 1,
            text_lines: 2,
            sort_mode: 0,
            sort_desc: false,
            sort_dirs_first: true,
            arrangement: Arrangement::Rows,
            rtl: false,
            locked: false,
            previews: true,
            preview_plugins: Vec::new(),
            show_hidden: false,
            rename_inline: true,
            tool_tips: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopSettings {
    pub general: General,
    pub icons: Icons,
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// `desktop.conf` as text -> our own keys, plus the `[Icons]` overrides as they stand. Unknown values keep the default.
pub fn parse_conf(text: &str) -> (General, HashMap<String, String>) {
    let groups = parse_kconfig(text);
    let empty = HashMap::new();
    let g = groups.get("General").unwrap_or(&empty);
    let look = groups.get("Look").unwrap_or(&empty);
    let enabled = match g.get("enabled").map(String::as_str) {
        Some("on") | Some("true") => Enabled::On,
        Some("test") => Enabled::Test,
        _ => Enabled::Off,
    };
    let mut out = General { enabled, ..General::default() };
    if let Some(v) = g.get("test_folder") {
        out.test_folder = v.clone();
    }
    if let Some(v) = g.get("folder").filter(|v| !v.is_empty()) {
        out.folder = v.clone();
    }
    out.backend = match g.get("backend").map(String::as_str) {
        Some("kio") => Backend::Kio,
        Some("gio") => Backend::Gio,
        _ => Backend::Auto,
    };
    out.empty_space = if g.get("empty_space").map(String::as_str) == Some("ours") { EmptySpace::Ours } else { EmptySpace::Plasma };
    out.screens = if g.get("screens").map(String::as_str) == Some("all") { Screens::All } else { Screens::Primary };
    if let Some(v) = g.get("namespace").filter(|v| !v.is_empty()) {
        out.namespace = v.clone();
    }
    if let Some(v) = g.get("snap").and_then(|v| parse_bool(v)) {
        out.snap = v;
    }
    if let Some(v) = g.get("follow_plasma").and_then(|v| parse_bool(v)) {
        out.follow_plasma = v;
    }
    out.labels = if look.get("labels").map(String::as_str) == Some("plasma") { Labels::Plasma } else { Labels::Me1 };
    (out, groups.get("Icons").cloned().unwrap_or_default())
}

/// The effective Folder View settings: `ours` over `containment` (when `follow_plasma`) over the defaults.
pub fn resolve_icons(ours: &HashMap<String, String>, containment: Option<&HashMap<String, String>>, follow_plasma: bool) -> Icons {
    let theirs = containment.filter(|_| follow_plasma);
    let get = |key: &str| -> Option<&String> { ours.get(key).or_else(|| theirs.and_then(|t| t.get(key))) };
    let int = |key: &str| get(key).and_then(|v| v.trim().parse::<i32>().ok());
    let flag = |key: &str| get(key).and_then(|v| parse_bool(v));
    let mut out = Icons::default();
    if let Some(i) = int("iconSize") {
        out.icon_size = ICON_SIZES[(i.clamp(0, 6)) as usize];
    }
    if let Some(v) = int("labelWidth") {
        out.label_width = v.clamp(0, 2);
    }
    if let Some(v) = int("textLines") {
        out.text_lines = v.clamp(1, 20);
    }
    if let Some(v) = int("sortMode") {
        out.sort_mode = v.max(-1);
    }
    out.sort_desc = flag("sortDesc").unwrap_or(out.sort_desc);
    out.sort_dirs_first = flag("sortDirsFirst").unwrap_or(out.sort_dirs_first);
    if int("arrangement") == Some(1) {
        out.arrangement = Arrangement::Columns;
    }
    out.rtl = int("alignment") == Some(1);
    out.locked = flag("locked").unwrap_or(out.locked);
    out.previews = flag("previews").unwrap_or(out.previews);
    if let Some(v) = get("previewPlugins") {
        out.preview_plugins = v.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    }
    out.show_hidden = flag("showHiddenFiles").unwrap_or(out.show_hidden);
    out.rename_inline = flag("renameInline").unwrap_or(out.rename_inline);
    out.tool_tips = flag("toolTips").unwrap_or(out.tool_tips);
    out
}

impl DesktopSettings {
    /// `conf` = the text of `desktop.conf` (empty when missing); `containment` = the `[General]` keys of the Plasma
    /// containment for (screen, activity), if any.
    pub fn resolve(conf: &str, containment: Option<&HashMap<String, String>>) -> Self {
        let (general, ours) = parse_conf(conf);
        let icons = resolve_icons(&ours, containment, general.follow_plasma);
        Self { general, icons }
    }
}

/// `text` with `key=value` set in `[group]` (replaced in place when the key exists, else added at the end of the group;
/// the group is added at the end of the file when missing). Everything else, comments included, stays byte for byte:
/// the owner edits this file by hand too.
pub fn set_key(text: &str, group: &str, key: &str, value: &str) -> String {
    let header = format!("[{group}]");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let Some(start) = lines.iter().position(|l| l.trim() == header) else {
        let mut out = text.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("{header}\n{key}={value}\n"));
        return out;
    };
    let end = lines[start + 1..].iter().position(|l| l.trim().starts_with('[')).map_or(lines.len(), |i| start + 1 + i);
    let line = format!("{key}={value}");
    if let Some(at) = (start + 1..end).find(|&i| lines[i].split_once('=').is_some_and(|(k, _)| k.trim() == key)) {
        lines[at] = line;
    } else {
        // after the group's last non-blank line
        let last = (start..end).rev().find(|&i| !lines[i].trim().is_empty()).unwrap_or(start);
        lines.insert(last + 1, line);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Sets one key in `desktop.conf` on disk (atomic: a temp file renamed over it).
pub fn save_key(group: &str, key: &str, value: &str) -> std::io::Result<()> {
    let path = conf_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, set_key(&load_conf(), group, key, value))?;
    std::fs::rename(&tmp, path)
}

/// `~/.config/normandy-shell/desktop.conf`.
pub fn conf_path() -> PathBuf {
    gtk::glib::user_config_dir().join("normandy-shell").join("desktop.conf")
}

/// The file's text (empty when it does not exist).
pub fn load_conf() -> String {
    std::fs::read_to_string(conf_path()).unwrap_or_default()
}

/// Watches `desktop.conf` and the appletsrc and calls `on_change` after either changes (the file monitor pattern of
/// `common::kde_settings::watch`; atomic saves arrive as renames). Keep the monitors alive.
pub fn watch(on_change: impl Fn() + 'static) -> Vec<gio::FileMonitor> {
    let on_change = std::rc::Rc::new(on_change);
    [conf_path(), gtk::glib::user_config_dir().join("plasma-org.kde.plasma.desktop-appletsrc")]
        .into_iter()
        .filter_map(|path| {
            let monitor = gio::File::for_path(path).monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).ok()?;
            let on_change = on_change.clone();
            monitor.connect_changed(move |_m, _file, _other, event| {
                if matches!(
                    event,
                    gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Created | gio::FileMonitorEvent::MovedIn | gio::FileMonitorEvent::Renamed
                ) {
                    on_change();
                }
            });
            Some(monitor)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_missing_conf_is_off_with_plasma_defaults() {
        let s = DesktopSettings::resolve("", None);
        assert_eq!(s.general.enabled, Enabled::Off);
        assert_eq!(s.general.folder, "desktop:/");
        assert!(s.general.snap && s.general.follow_plasma);
        assert_eq!(s.icons, Icons::default());
        assert_eq!(s.icons.icon_size, 64);
        assert_eq!(s.icons.sort_mode, 0);
    }

    #[test]
    fn our_general_keys_are_read() {
        let (g, _) = parse_conf("[General]\nenabled=test\ntest_folder=/x/y\nbackend=gio\nempty_space=ours\nscreens=all\nsnap=off\nfollow_plasma=off\nnamespace=desktop\n[Look]\nlabels=plasma\n");
        assert_eq!(g.enabled, Enabled::Test);
        assert_eq!(g.test_folder, "/x/y");
        assert_eq!((g.backend, g.empty_space, g.screens), (Backend::Gio, EmptySpace::Ours, Screens::All));
        assert!(!g.snap && !g.follow_plasma);
        assert_eq!((g.namespace.as_str(), g.labels), ("desktop", Labels::Plasma));
        // junk values keep the defaults; `on` and `true` both switch it on
        assert_eq!(parse_conf("[General]\nenabled=maybe\nbackend=zzz\n").0.enabled, Enabled::Off);
        assert_eq!(parse_conf("[General]\nenabled=on\n").0.enabled, Enabled::On);
    }

    #[test]
    fn the_containment_fills_what_we_did_not_set() {
        // 358-like: 32 px (index 1), manual, rows
        let c = map(&[("iconSize", "1"), ("sortMode", "-1"), ("locked", "true"), ("alignment", "1")]);
        let s = DesktopSettings::resolve("", Some(&c));
        assert_eq!((s.icons.icon_size, s.icons.sort_mode, s.icons.locked, s.icons.rtl), (32, -1, true, true));
        // our key beats the containment's
        let s = DesktopSettings::resolve("[Icons]\niconSize=3\nlocked=false\n", Some(&c));
        assert_eq!((s.icons.icon_size, s.icons.locked, s.icons.sort_mode), (64, false, -1));
        // follow_plasma = off ignores the containment entirely
        let s = DesktopSettings::resolve("[General]\nfollow_plasma=off\n", Some(&c));
        assert_eq!((s.icons.icon_size, s.icons.sort_mode), (64, 0));
    }

    #[test]
    fn indices_and_ranges_are_clamped() {
        let c = map(&[("iconSize", "99"), ("labelWidth", "7"), ("textLines", "0"), ("arrangement", "1"), ("previewPlugins", "imagethumbnail, ,jpegthumbnail")]);
        let i = resolve_icons(&HashMap::new(), Some(&c), true);
        assert_eq!((i.icon_size, i.label_width, i.text_lines), (256, 2, 1));
        assert_eq!(i.arrangement, Arrangement::Columns);
        assert_eq!(i.preview_plugins, ["imagethumbnail", "jpegthumbnail"]);
        assert_eq!(ICON_SIZES[0], 22);
    }

    #[test]
    fn set_key_edits_in_place_and_keeps_the_rest() {
        let text = "# mine\n[General]\nenabled=test\n\n[Icons]\nsortMode=0\nlocked=false\n\n[Look]\nlabels=me1\n";
        let out = set_key(text, "Icons", "sortMode", "-1");
        assert_eq!(out, "# mine\n[General]\nenabled=test\n\n[Icons]\nsortMode=-1\nlocked=false\n\n[Look]\nlabels=me1\n");
        // a new key goes after the group's last line, before the blank line
        let out = set_key(text, "Icons", "iconSize", "2");
        assert!(out.contains("locked=false\niconSize=2\n\n[Look]"), "{out}");
        // a new group goes at the end; an empty file works
        assert!(set_key(text, "Extra", "a", "b").ends_with("[Look]\nlabels=me1\n\n[Extra]\na=b\n"));
        assert_eq!(set_key("", "Icons", "sortMode", "-1"), "[Icons]\nsortMode=-1\n");
        // what was set reads back through the parser
        let again = DesktopSettings::resolve(&set_key(text, "Icons", "sortMode", "-1"), None);
        assert_eq!(again.icons.sort_mode, -1);
    }
}
