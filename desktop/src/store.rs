//! Where the icons were left: the position store, ours (`~/.config/normandy-shell/desktop-state.conf`; Plasma's files
//! are only ever read). KConfig style, so `kde_settings::parse_kconfig` reads it:
//!
//!   [Positions][<activity>][<screen index>]
//!   <percent-encoded file name>=<column>,<row>
//!
//! A position is (column, row) in CELL units, so it survives a resolution change; with snap off it may be fractional.
//! Each (activity, screen) pair is a profile of its own. Only places the owner chose are stored; where an unplaced icon
//! lands is computed by grid.rs every time and never written (otherwise a changed sort or a new screen could not move it).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use normandy_common::kde_settings::parse_kconfig;

pub type Pos = (f64, f64);

/// Which set of positions: Plasma keeps one per (activity, screen). Until D12 there is the single profile `("", 0)`.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProfileKey {
    /// The activity's UUID; empty = "no activity" (the only one for now).
    pub activity: String,
    /// Plasma's screen index (0 = the primary screen).
    pub screen: u32,
}

/// The positions of one profile, by file name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Positions {
    map: BTreeMap<String, Pos>,
}

impl Positions {
    pub fn get(&self, name: &str) -> Option<Pos> {
        self.map.get(name).copied()
    }

    pub fn set(&mut self, name: &str, pos: Pos) {
        self.map.insert(name.to_string(), pos);
    }

    /// A file was renamed: its icon keeps its place.
    pub fn rename(&mut self, old: &str, new: &str) {
        if let Some(p) = self.map.remove(old) {
            self.map.insert(new.to_string(), p);
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// All profiles, as in the file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    profiles: BTreeMap<ProfileKey, Positions>,
    /// Plasma containment ids whose positions were imported once (`[Import] done=`): the import never runs twice.
    imported: BTreeSet<u32>,
}

const HEADER: &str = "# normandy-desktop icon positions (written by the program): [Positions][activity][screen], file name (percent-encoded) = column,row in cell units\n";

impl Store {
    /// The positions of `key` (none stored: an empty set).
    pub fn profile(&self, key: &ProfileKey) -> Positions {
        self.profiles.get(key).cloned().unwrap_or_default()
    }

    /// Replaces the positions of `key` (an empty set removes the profile, so the file never carries empty groups).
    pub fn set_profile(&mut self, key: &ProfileKey, positions: Positions) {
        if positions.is_empty() {
            self.profiles.remove(key);
        } else {
            self.profiles.insert(key.clone(), positions);
        }
    }

    /// Whether Plasma containment `id`'s positions were imported already.
    pub fn is_imported(&self, id: u32) -> bool {
        self.imported.contains(&id)
    }

    /// Records that containment `id` was imported (saved with the next `save`).
    pub fn mark_imported(&mut self, id: u32) {
        self.imported.insert(id);
    }

    /// Reads the file text. Broken lines and groups are skipped (a bad line never loses the others).
    pub fn parse(text: &str) -> Self {
        let mut profiles: BTreeMap<ProfileKey, Positions> = BTreeMap::new();
        let mut imported = BTreeSet::new();
        for (group, keys) in parse_kconfig(text) {
            if group == "Import" {
                imported = keys.get("done").map(|v| v.split(',').filter_map(|id| id.trim().parse().ok()).collect()).unwrap_or_default();
                continue;
            }
            // parse_kconfig turns the nested header [Positions][a][0] into "Positions][a][0"
            let mut parts = group.split("][");
            let (Some("Positions"), Some(activity), Some(screen), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { continue };
            let Ok(screen) = screen.parse::<u32>() else { continue };
            let positions = profiles.entry(ProfileKey { activity: decode(activity), screen }).or_default();
            for (name, value) in keys {
                let Some((c, r)) = value.split_once(',') else { continue };
                if let (Ok(c), Ok(r)) = (c.trim().parse::<f64>(), r.trim().parse::<f64>()) {
                    let name = decode(&name);
                    if !name.is_empty() && c.is_finite() && r.is_finite() {
                        positions.map.insert(name, (c, r));
                    }
                }
            }
        }
        profiles.retain(|_, p| !p.is_empty());
        Self { profiles, imported }
    }

    /// The file text, in a stable order (so a save with nothing new is byte-identical).
    pub fn serialize(&self) -> String {
        let mut s = String::from(HEADER);
        if !self.imported.is_empty() {
            let ids: Vec<String> = self.imported.iter().map(u32::to_string).collect();
            s.push_str(&format!("\n[Import]\ndone={}\n", ids.join(",")));
        }
        for (key, positions) in &self.profiles {
            s.push_str(&format!("\n[Positions][{}][{}]\n", encode(&key.activity), key.screen));
            for (name, (c, r)) in &positions.map {
                s.push_str(&format!("{}={c},{r}\n", encode(name)));
            }
        }
        s
    }

    /// A missing or unreadable file is an empty store.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    /// Written to `<path>.tmp` and renamed over `path`: a crash mid-write never leaves half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        std::fs::write(&tmp, self.serialize())?;
        std::fs::rename(&tmp, path)
    }
}

/// Makes a file name safe as a KConfig key (and as a group-header segment): `%`, `=`, `[`, `]`, `#`, every control
/// character (tab, newline ...) and a space at either end become `%XX` (UTF-8 bytes). Everything else stays readable,
/// including non-ASCII names and inner spaces.
pub fn encode(name: &str) -> String {
    let last = name.len().saturating_sub(1);
    let mut out = String::with_capacity(name.len());
    for (i, ch) in name.char_indices() {
        // parse_kconfig trims keys with str::trim, which strips every Unicode space, so any edge whitespace is encoded
        let edge_space = ch.is_whitespace() && (i == 0 || i + ch.len_utf8() > last);
        if matches!(ch, '%' | '=' | '[' | ']' | '#') || ch.is_control() || edge_space {
            let mut buf = [0u8; 4];
            for b in ch.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// The reverse of `encode`. A broken `%` sequence stays as it is.
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        let pair = if bytes[i] == b'%' && i + 2 < bytes.len() { hex(bytes[i + 1]).zip(hex(bytes[i + 2])) } else { None };
        if let Some((h, l)) = pair {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encoded_names_round_trip() {
        let names = [
            "tab\there",
            "line\nbreak",
            "a=b",
            "100%",
            "100%41",
            "[group]",
            "#not-a-comment",
            " leading",
            "trailing ",
            "\u{a0}nbsp edge\u{a0}",
            "in ner  space",
            "ünï cödé 日本.txt",
            "mix=[#]%\t\n",
        ];
        let key = ProfileKey::default();
        let mut p = Positions::default();
        for (i, n) in names.iter().enumerate() {
            p.set(n, (i as f64, 0.5));
        }
        let mut store = Store::default();
        store.set_profile(&key, p.clone());
        let text = store.serialize();
        // nothing that would end a KConfig line, start a group or comment, or split a key survives in a key
        for line in text.lines().filter(|l| !l.starts_with('[') && !l.starts_with('#') && !l.is_empty()) {
            assert!(line.contains('='), "{line:?}");
        }
        let back = Store::parse(&text);
        assert_eq!(back.profile(&key), p);
        for (i, n) in names.iter().enumerate() {
            assert_eq!(back.profile(&key).get(n), Some((i as f64, 0.5)), "{n:?}");
        }
        // encode/decode on their own, including a broken % sequence
        for n in names {
            assert_eq!(decode(&encode(n)), n);
        }
        assert_eq!(decode("50%"), "50%");
        assert_eq!(decode("%zz"), "%zz");
    }

    #[test]
    fn profiles_are_kept_apart() {
        let a = ProfileKey { activity: "uuid-1".into(), screen: 0 };
        let b = ProfileKey { activity: "uuid-1".into(), screen: 1 };
        let mut store = Store::default();
        let mut pa = Positions::default();
        pa.set("x", (1.0, 2.0));
        let mut pb = Positions::default();
        pb.set("x", (5.0, 6.0));
        store.set_profile(&a, pa);
        store.set_profile(&b, pb);
        let back = Store::parse(&store.serialize());
        assert_eq!(back.profile(&a).get("x"), Some((1.0, 2.0)));
        assert_eq!(back.profile(&b).get("x"), Some((5.0, 6.0)));
        assert_eq!(back.profile(&ProfileKey::default()).get("x"), None);
    }

    #[test]
    fn store_survives_junk() {
        let text = "garbage\n[Positions][][0]\nok=1,2\nnocomma=3\nnan=NaN,1\n=1,1\nbad=x,y\n[Positions][][zero]\nq=1,1\n[Other]\nz=1,1\n";
        let store = Store::parse(text);
        let p = store.profile(&ProfileKey::default());
        assert_eq!(p.get("ok"), Some((1.0, 2.0)));
        assert_eq!(p.len(), 1);
        assert!(store.profiles.len() == 1);
    }

    #[test]
    fn saves_atomically_and_loads_back() {
        let dir = crate::test_dir("store");
        let path = dir.join("sub/desktop-state.conf");
        let mut p = Positions::default();
        p.set("a b.txt", (1.0, 2.5));
        p.set("bad\tname", (0.0, 3.0));
        let mut store = Store::default();
        store.set_profile(&ProfileKey::default(), p);
        store.save(&path).unwrap();
        // the temp file was renamed away
        assert!(!dir.join("sub/desktop-state.conf.tmp").exists());
        assert_eq!(Store::load(&path), store);
        assert_eq!(Store::load(&dir.join("missing.conf")), Store::default());
    }

    #[test]
    fn rename_keeps_the_place() {
        let mut s = Positions::default();
        s.set("old", (2.0, 1.0));
        s.rename("old", "new");
        assert_eq!(s.get("old"), None);
        assert_eq!(s.get("new"), Some((2.0, 1.0)));
    }

    #[test]
    fn the_import_marker_survives_a_save() {
        let mut store = Store::default();
        assert!(!store.is_imported(358));
        store.mark_imported(358);
        store.mark_imported(447);
        let again = Store::parse(&store.serialize());
        assert!(again.is_imported(358) && again.is_imported(447) && !again.is_imported(1));
        // the marker alone makes no empty profile
        assert_eq!(again, store);
    }
}
