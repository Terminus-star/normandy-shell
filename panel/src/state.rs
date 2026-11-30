//! Persistent per-panel UI state (`panel-state.conf`, plan A5 section 4).
//!
//! Stored in KConfig format under `[Pinned]` with keys `<panel id>.<screen index> = true|false`
//! so panels sharing a definition (e.g. `right-dock` on screens 0 and 1) can be pinned
//! independently. Reads use `normandy_common::kde_settings::parse_kconfig`; writes update one key
//! and replace the file atomically (temp file in the same directory + rename) while preserving all
//! other groups, keys, and comments for later steps (A7 launchers, C3 tray state).
//!
//! No GTK, no glib, and no hardcoded paths: the caller supplies the file path.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use normandy_common::kde_settings::parse_kconfig;

/// KConfig group holding panel pin toggles.
pub const PINNED_GROUP: &str = "Pinned";

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// In-memory pin state keyed by `(panel_id, screen_index)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinState {
    pins: BTreeMap<(String, usize), bool>,
}

fn parse_pin_key(key: &str) -> Option<(&str, usize)> {
    // Split from the right so a panel id containing a dot still parses its trailing screen index.
    let (panel_id, screen) = key.rsplit_once('.')?;
    let panel_id = panel_id.trim();
    if panel_id.is_empty() {
        return None;
    }
    Some((panel_id, screen.trim().parse::<usize>().ok()?))
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn format_pin_key(panel_id: &str, screen: usize) -> String {
    format!("{panel_id}.{screen}")
}

impl PinState {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses `[Pinned]` entries from KConfig text; malformed keys or values are ignored.
    pub fn parse(text: &str) -> Self {
        let mut pins = BTreeMap::new();
        let groups = parse_kconfig(text);
        if let Some(entries) = groups.get(PINNED_GROUP) {
            for (key, value) in entries {
                if let (Some((panel_id, screen)), Some(pinned)) =
                    (parse_pin_key(key), parse_bool(value))
                {
                    pins.insert((panel_id.to_string(), screen), pinned);
                }
            }
        }
        Self { pins }
    }

    /// Loads pin state from `path`. A missing file is treated as empty state.
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Whether `(panel_id, screen)` is currently pinned (`false` if absent).
    pub fn is_pinned(&self, panel_id: &str, screen: usize) -> bool {
        self.pins.get(&(panel_id.to_string(), screen)).copied().unwrap_or(false)
    }

    /// Updates `(panel_id, screen)` in memory without writing to disk.
    pub fn set(&mut self, panel_id: &str, screen: usize, pinned: bool) {
        self.pins.insert((panel_id.to_string(), screen), pinned);
    }

    /// Toggles `(panel_id, screen)` in memory and returns the new pinned state.
    pub fn toggle(&mut self, panel_id: &str, screen: usize) -> bool {
        let next = !self.is_pinned(panel_id, screen);
        self.set(panel_id, screen, next);
        next
    }

    /// Updates `(panel_id, screen)` in memory and persists that single key atomically to `path`.
    #[cfg(test)]
    pub fn set_and_save(
        &mut self,
        path: &Path,
        panel_id: &str,
        screen: usize,
        pinned: bool,
    ) -> io::Result<()> {
        self.set(panel_id, screen, pinned);
        save_pin(path, panel_id, screen, pinned)
    }
}

/// Persists one `[Pinned]` entry (`<panel_id>.<screen>=true|false`) to `path` atomically,
/// preserving every other group, key, and comment already in the file.
pub fn save_pin(path: &Path, panel_id: &str, screen: usize, pinned: bool) -> io::Result<()> {
    let existing = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let key = format_pin_key(panel_id, screen);
    let value = if pinned { "true" } else { "false" };
    let updated = update_kconfig_key(&existing, PINNED_GROUP, &key, value);
    write_atomic(path, &updated)
}

/// KConfig group holding each panel's pinned launchers: `<panel id> = url,url,...` (shared by that panel on every screen, D2).
pub const LAUNCHERS_GROUP: &str = "Launchers";

/// The launcher list stored for `panel_id` in KConfig text, None when there is no entry (the preset's list applies; an
/// entry that is present but empty is an empty list: the owner unpinned everything). A URL containing a comma cannot be stored.
pub fn parse_launchers(text: &str, panel_id: &str) -> Option<Vec<String>> {
    let groups = parse_kconfig(text);
    let value = groups.get(LAUNCHERS_GROUP)?.get(panel_id)?;
    Some(value.split(',').map(str::trim).filter(|u| !u.is_empty()).map(str::to_string).collect())
}

/// `parse_launchers` on the file at `path` (None for a missing or unreadable file).
pub fn load_launchers(path: &Path, panel_id: &str) -> Option<Vec<String>> {
    parse_launchers(&fs::read_to_string(path).ok()?, panel_id)
}

/// Persists `panel_id`'s launcher list atomically, keeping everything else in the file.
pub fn save_launchers(path: &Path, panel_id: &str, launchers: &[String]) -> io::Result<()> {
    let existing = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    write_atomic(path, &update_kconfig_key(&existing, LAUNCHERS_GROUP, panel_id, &launchers.join(",")))
}

/// KConfig group holding where each tray entry shows: `<entry key> = bar | popup | hidden` (C3, tray_widget.rs). An entry with no key
/// follows Plasma's defaults.
pub const TRAY_GROUP: &str = "Tray";

/// Every `[Tray]` entry in KConfig text, as written (the values are checked by the caller).
pub fn parse_tray(text: &str) -> BTreeMap<String, String> {
    parse_kconfig(text).get(TRAY_GROUP).map(|g| g.iter().map(|(k, v)| (k.clone(), v.trim().to_string())).collect()).unwrap_or_default()
}

/// `parse_tray` on the file at `path` (empty for a missing or unreadable file).
pub fn load_tray(path: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(path).map(|t| parse_tray(&t)).unwrap_or_default()
}

/// Persists one tray entry's place atomically, keeping everything else in the file. A key with `=`, `[`, `]` or a line break
/// cannot be stored in KConfig text and is refused.
pub fn save_tray(path: &Path, key: &str, value: &str) -> io::Result<()> {
    if key.is_empty() || key.contains(['=', '[', ']', '\n', '\r']) || value.contains(['\n', '\r']) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "tray key not storable"));
    }
    let existing = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    write_atomic(path, &update_kconfig_key(&existing, TRAY_GROUP, key, value))
}

/// Pure KConfig single-key update: replaces `key` in `[group]` in place (or inserts it at the end
/// of `[group]`, creating `[group]` if absent) while keeping all unrelated groups, keys, and
/// comments intact.
pub fn update_kconfig_key(text: &str, group: &str, key: &str, value: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut current_group: Option<String> = None;
    let mut group_seen = false;
    let mut key_written = false;
    let mut in_first_target = false;
    // Insertion point right after the last non-blank line in the first `[group]` block.
    let mut insert_at: Option<usize> = None;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            let name = &trimmed[1..trimmed.len() - 1];
            let is_target = name == group;
            if is_target && !group_seen {
                group_seen = true;
                in_first_target = true;
                out.push(raw_line.to_string());
                insert_at = Some(out.len());
            } else {
                in_first_target = false;
                out.push(raw_line.to_string());
            }
            current_group = Some(name.to_string());
            continue;
        }

        if current_group.as_deref() == Some(group)
            && !trimmed.is_empty()
            && !trimmed.starts_with('#')
        {
            if let Some((k, _)) = trimmed.split_once('=') {
                if k.trim() == key {
                    if !key_written {
                        out.push(format!("{key}={value}"));
                        key_written = true;
                        if in_first_target {
                            insert_at = Some(out.len());
                        }
                    }
                    // Drop duplicate occurrences of the same key so parse_kconfig stays unambiguous.
                    continue;
                }
            }
        }

        out.push(raw_line.to_string());
        if in_first_target && !trimmed.is_empty() {
            insert_at = Some(out.len());
        }
    }

    if !key_written {
        if let Some(pos) = insert_at {
            out.insert(pos, format!("{key}={value}"));
        } else {
            if !out.is_empty() && !out.last().unwrap().trim().is_empty() {
                out.push(String::new());
            }
            out.push(format!("[{group}]"));
            out.push(format!("{key}={value}"));
        }
    }

    let mut result = out.join("\n");
    if !result.is_empty() {
        result.push('\n');
    }
    result
}

/// Writes `content` to a new sibling temp file in `path`'s directory, fsyncs it, and renames it
/// over `path` so readers never observe a half-written file.
fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("panel-state.conf");

    let (tmp_path, mut file) = loop {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(f) => break (candidate, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };

    let write_res = file.write_all(content.as_bytes()).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            static DIR_SEQ: AtomicU64 = AtomicU64::new(0);
            // Prefer Cargo's CARGO_TARGET_TMPDIR when set; fall back to workspace target/tmp
            // (never /tmp) because Cargo only defines CARGO_TARGET_TMPDIR for integration tests
            // in some versions.
            let base = option_env!("CARGO_TARGET_TMPDIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/tmp"));
            let dir = base.join(format!(
                "normandy-panel-state-{name}-{}-{}",
                std::process::id(),
                DIR_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_file_loads_as_empty() {
        let dir = TempDir::new("missing");
        let path = dir.path().join("panel-state.conf");
        let state = PinState::load(&path).unwrap();
        assert_eq!(state, PinState::default());
        assert!(!state.is_pinned("right-dock", 0));
    }

    #[test]
    fn round_trip_pinned_booleans_per_panel_and_screen() {
        let dir = TempDir::new("roundtrip");
        let path = dir.path().join("panel-state.conf");

        let mut state = PinState::new();
        state.set_and_save(&path, "right-dock", 0, true).unwrap();
        state.set_and_save(&path, "right-dock", 1, false).unwrap();
        state.set_and_save(&path, "top-bar", 1, true).unwrap();

        let reloaded = PinState::load(&path).unwrap();
        assert!(reloaded.is_pinned("right-dock", 0));
        assert!(!reloaded.is_pinned("right-dock", 1));
        assert!(reloaded.is_pinned("top-bar", 1));
        assert!(!reloaded.is_pinned("top-bar", 0));

        // Flip an existing key and verify update + no leftover temp files.
        let next = state.toggle("right-dock", 0);
        assert!(!next);
        save_pin(&path, "right-dock", 0, next).unwrap();
        let reloaded = PinState::load(&path).unwrap();
        assert!(!reloaded.is_pinned("right-dock", 0));
        assert!(reloaded.is_pinned("top-bar", 1));

        let files: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files, ["panel-state.conf"], "temp file must be renamed away");
    }

    #[test]
    fn updating_a_pin_preserves_other_groups_keys_and_comments() {
        let dir = TempDir::new("preserve");
        let path = dir.path().join("panel-state.conf");

        let initial = "\
# user state file
[Launchers]
right-dock=firefox.desktop,kitty.desktop

[Pinned]
# keep this comment
right-dock.0 = false

[Tray][Hidden]
items=org.example.App
";
        fs::write(&path, initial).unwrap();

        save_pin(&path, "right-dock", 0, true).unwrap();
        save_pin(&path, "right-dock", 1, false).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("# user state file"));
        assert!(raw.contains("# keep this comment"));

        let parsed = parse_kconfig(&raw);
        assert_eq!(parsed["Launchers"]["right-dock"], "firefox.desktop,kitty.desktop");
        assert_eq!(parsed["Tray][Hidden"]["items"], "org.example.App");
        assert_eq!(parsed["Pinned"]["right-dock.0"], "true");
        assert_eq!(parsed["Pinned"]["right-dock.1"], "false");

        let state = PinState::load(&path).unwrap();
        assert!(state.is_pinned("right-dock", 0));
        assert!(!state.is_pinned("right-dock", 1));
    }

    #[test]
    fn tray_places_round_trip_and_keep_the_rest() {
        let dir = TempDir::new("tray");
        let path = dir.path().join("panel-state.conf");
        fs::write(&path, "[Pinned]\nmain.0=true\n").unwrap();
        save_tray(&path, "Easy Effects", "popup").unwrap(); // a key with a space is fine
        save_tray(&path, "org.kde.plasma.volume", "hidden").unwrap();
        save_tray(&path, "Easy Effects", "bar").unwrap(); // replaces in place
        let tray = load_tray(&path);
        assert_eq!(tray.len(), 2);
        assert_eq!(tray["Easy Effects"], "bar");
        assert_eq!(tray["org.kde.plasma.volume"], "hidden");
        assert!(PinState::load(&path).unwrap().is_pinned("main", 0), "other groups survive");
        assert!(save_tray(&path, "a=b", "bar").is_err(), "a key KConfig cannot hold is refused");
        assert!(save_tray(&path, "[x]", "bar").is_err());
        assert!(load_tray(&dir.path().join("none.conf")).is_empty());
    }

    #[test]
    fn malformed_lines_and_invalid_entries_are_tolerated() {
        let text = "\
garbage line with no equals
[Pinned]
not-a-key-value
missing-screen=true
right-dock.notanumber=true
.0=true
right-dock.0=maybe
right-dock.1=TRUE
right-dock.2=False
[Other]
right-dock.0=true
";
        let state = PinState::parse(text);
        assert!(!state.is_pinned("right-dock", 0), "invalid bool and other-group key ignored");
        assert!(state.is_pinned("right-dock", 1));
        assert!(!state.is_pinned("right-dock", 2));
    }

    #[test]
    fn save_creates_missing_parent_directories() {
        let dir = TempDir::new("nested");
        let path = dir.path().join("normandy-shell").join("panel-state.conf");
        save_pin(&path, "right-dock", 0, true).unwrap();
        let state = PinState::load(&path).unwrap();
        assert!(state.is_pinned("right-dock", 0));
    }

    #[test]
    fn launchers_round_trip_beside_the_pins_and_an_empty_list_is_not_a_missing_one() {
        let dir = TempDir::new("launchers");
        let path = dir.path().join("panel-state.conf");
        save_pin(&path, "right-dock", 0, true).unwrap();
        let list = vec!["preferred://browser".to_string(), "applications:org.kde.konsole.desktop".to_string()];
        save_launchers(&path, "right-dock", &list).unwrap();
        assert_eq!(load_launchers(&path, "right-dock"), Some(list));
        assert_eq!(load_launchers(&path, "top-bar"), None, "no entry: the preset's list applies");
        assert!(PinState::load(&path).unwrap().is_pinned("right-dock", 0), "the pin survived");
        save_launchers(&path, "right-dock", &[]).unwrap();
        assert_eq!(load_launchers(&path, "right-dock"), Some(vec![]), "everything unpinned stays unpinned");
        assert_eq!(load_launchers(&dir.path().join("none.conf"), "right-dock"), None);
    }
}
