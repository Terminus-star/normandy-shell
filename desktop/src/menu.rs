//! The desktop's share of its menus (plan D9): the caller's extras for the helper's `PopupMenu` (our "Icons" submenu with
//! the Folder View settings checked from `desktop.conf`, and the settings entries) and what a `MenuActivated` id means.
//! Pure, so the table is tested without a display. The KDE entries (Open With, Create New, service menus) are built by the
//! helper itself.

use crate::grid::Arrangement;
use crate::settings::{Icons, ICON_SIZES};

/// A JSON string literal for `s`.
fn q(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn item(id: &str, label: &str, checked: Option<bool>) -> String {
    match checked {
        Some(c) => format!("{{\"id\":{},\"label\":{},\"checked\":{c}}}", q(id), q(label)),
        None => format!("{{\"id\":{},\"label\":{}}}", q(id), q(label)),
    }
}

fn submenu(label: &str, children: &[String]) -> String {
    format!("{{\"kind\":\"submenu\",\"label\":{},\"children\":[{}]}}", q(label), children.join(","))
}

const SORTS: [(&str, &str, i32); 5] = [("manual", "Unsorted", -1), ("name", "Name", 0), ("size", "Size", 1), ("modified", "Date", 2), ("type", "Type", 6)];

/// `{"view": [...], "end": [...]}` for `PopupMenu` (the item schema of normandy-menu's README): the Icons submenu with each
/// choice checked from `icons`, then Display Configuration, Desktop and Wallpaper, Desktop settings.
pub fn extras_json(icons: &Icons) -> String {
    let sort_by: Vec<String> = SORTS.iter().map(|(id, label, mode)| item(&format!("icons:sort:{id}"), label, Some(icons.sort_mode == *mode))).collect();
    let sizes: Vec<String> = ICON_SIZES.iter().enumerate().map(|(i, px)| item(&format!("icons:size:{i}"), &format!("{px} px"), Some(icons.icon_size == *px))).collect();
    let view = [submenu(
        "Icons",
        &[
            submenu("Sort By", &sort_by),
            item("icons:sortdesc", "Descending", Some(icons.sort_desc)),
            item("icons:dirsfirst", "Folders First", Some(icons.sort_dirs_first)),
            submenu("Size", &sizes),
            submenu(
                "Arrange In",
                &[item("icons:arrange:rows", "Rows", Some(icons.arrangement == Arrangement::Rows)), item("icons:arrange:columns", "Columns", Some(icons.arrangement == Arrangement::Columns))],
            ),
            submenu("Align", &[item("icons:align:left", "Left", Some(!icons.rtl)), item("icons:align:right", "Right", Some(icons.rtl))]),
            item("icons:previews", "Show Previews", Some(icons.previews)),
            item("icons:locked", "Locked", Some(icons.locked)),
        ],
    )];
    let end = [
        item("end:displays", "Display Configuration", None),
        item("end:wallpaper", "Desktop and Wallpaper…", None),
        item("end:settings", "Desktop settings…", None),
    ];
    format!("{{\"view\":[{}],\"end\":[{}]}}", view.join(","), end.join(","))
}

/// What a `MenuActivated` id asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    Delete,
    Properties,
    Undo,
    EmptyTrash,
    /// `desktop.conf [Icons] key = value` (our menu is the writer of these).
    SetIcons(&'static str, String),
    /// Toggle a boolean `[Icons]` key (needs the current value).
    ToggleIcons(&'static str),
    /// Run a program (the settings modules).
    Spawn(Vec<String>),
    Unknown,
}

/// The meaning of a menu id: the helper's own (`cut`, `trash` ...) and the extras above.
pub fn dispatch(id: &str) -> Action {
    let words = |a: &[&str]| Action::Spawn(a.iter().map(|s| s.to_string()).collect());
    match id {
        "cut" => Action::Cut,
        "copy" => Action::Copy,
        "paste" => Action::Paste,
        "rename" => Action::Rename,
        "trash" => Action::Trash,
        "delete" => Action::Delete,
        "properties" => Action::Properties,
        "undo" => Action::Undo,
        "empty-trash" => Action::EmptyTrash,
        "icons:sortdesc" => Action::ToggleIcons("sortDesc"),
        "icons:dirsfirst" => Action::ToggleIcons("sortDirsFirst"),
        "icons:previews" => Action::ToggleIcons("previews"),
        "icons:locked" => Action::ToggleIcons("locked"),
        "icons:arrange:rows" => Action::SetIcons("arrangement", "0".into()),
        "icons:arrange:columns" => Action::SetIcons("arrangement", "1".into()),
        "icons:align:left" => Action::SetIcons("alignment", "0".into()),
        "icons:align:right" => Action::SetIcons("alignment", "1".into()),
        "end:displays" => words(&["kcmshell6", "kcm_kscreen"]),
        "end:wallpaper" => words(&["kcmshell6", "kcm_wallpaper"]),
        "end:settings" => Action::Spawn(vec!["xdg-open".into(), crate::settings::conf_path().to_string_lossy().into_owned()]),
        _ => {
            if let Some(name) = id.strip_prefix("icons:sort:") {
                return SORTS.iter().find(|(n, _, _)| *n == name).map(|(_, _, mode)| Action::SetIcons("sortMode", mode.to_string())).unwrap_or(Action::Unknown);
            }
            if let Some(i) = id.strip_prefix("icons:size:").and_then(|n| n.parse::<usize>().ok()).filter(|i| *i < ICON_SIZES.len()) {
                return Action::SetIcons("iconSize", i.to_string());
            }
            Action::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extras_check_the_current_settings() {
        let icons = Icons { icon_size: 32, sort_mode: -1, locked: true, ..Icons::default() };
        let json = extras_json(&icons);
        assert!(json.starts_with("{\"view\":[{\"kind\":\"submenu\",\"label\":\"Icons\""), "{json}");
        assert!(json.contains("{\"id\":\"icons:size:1\",\"label\":\"32 px\",\"checked\":true}"));
        assert!(json.contains("{\"id\":\"icons:size:3\",\"label\":\"64 px\",\"checked\":false}"));
        assert!(json.contains("{\"id\":\"icons:sort:manual\",\"label\":\"Unsorted\",\"checked\":true}"));
        assert!(json.contains("{\"id\":\"icons:locked\",\"label\":\"Locked\",\"checked\":true}"));
        assert!(json.contains("\"id\":\"end:wallpaper\",\"label\":\"Desktop and Wallpaper…\""));
        // balanced, and valid enough for a JSON reader: quotes and brackets pair up
        assert_eq!(json.matches('{').count(), json.matches('}').count());
        assert_eq!(json.matches('[').count(), json.matches(']').count());
    }

    #[test]
    fn menu_ids_dispatch() {
        assert_eq!(dispatch("trash"), Action::Trash);
        assert_eq!(dispatch("icons:size:3"), Action::SetIcons("iconSize", "3".into()));
        assert_eq!(dispatch("icons:size:9"), Action::Unknown, "out of range");
        assert_eq!(dispatch("icons:sort:modified"), Action::SetIcons("sortMode", "2".into()));
        assert_eq!(dispatch("icons:sort:manual"), Action::SetIcons("sortMode", "-1".into()));
        assert_eq!(dispatch("icons:locked"), Action::ToggleIcons("locked"));
        assert_eq!(dispatch("icons:align:right"), Action::SetIcons("alignment", "1".into()));
        assert_eq!(dispatch("end:displays"), Action::Spawn(vec!["kcmshell6".into(), "kcm_kscreen".into()]));
        assert_eq!(dispatch("nonsense"), Action::Unknown);
        assert!(matches!(dispatch("end:settings"), Action::Spawn(v) if v[0] == "xdg-open" && v[1].ends_with("desktop.conf")));
    }

    #[test]
    fn labels_are_escaped() {
        assert_eq!(q("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }
}
