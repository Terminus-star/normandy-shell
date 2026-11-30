//! Plasma's desktop configuration, READ ONLY (plan D5; docs/research-desktop-icons.md sections 1.1 to 1.3). Pure
//! parsing of `~/.config/plasma-org.kde.plasma.desktop-appletsrc`: which folder containments exist (by screen and
//! activity), their `[General]` keys, and the icon positions Plasma stored. The only file access is `read_appletsrc`,
//! which reads. There is no function here that saves anything (a guard test checks this source file for it), and the
//! owner's position lists are never logged: callers print counts only.

use std::collections::{HashMap, HashSet};

use normandy_common::kde_settings::{parse_kconfig, unescape_value};

use crate::grid::Arrangement;
use crate::store::{decode, Positions};

/// One `org.kde.plasma.folder` containment.
#[derive(Clone, Debug, PartialEq)]
pub struct FolderContainment {
    pub id: u32,
    /// `lastScreen`: Plasma's screen number (0 = the primary screen).
    pub screen: i32,
    /// The activity UUID (`activityId`; empty when the key is missing).
    pub activity: String,
    /// The `[General]` group (empty for a containment without one: it runs on the defaults).
    pub general: HashMap<String, String>,
}

/// The appletsrc text, or None when the file is missing or unreadable.
pub fn read_appletsrc() -> Option<String> {
    std::fs::read_to_string(gtk::glib::user_config_dir().join("plasma-org.kde.plasma.desktop-appletsrc")).ok()
}

/// The folder containments of an appletsrc text, in id order. Containments of other plugins (panels, widgets) are skipped.
pub fn containments(text: &str) -> Vec<FolderContainment> {
    let groups = parse_kconfig(text);
    let mut out: Vec<FolderContainment> = groups
        .iter()
        .filter_map(|(group, keys)| {
            // top-level group header "[Containments][358]" arrives as "Containments][358"
            let id = group.strip_prefix("Containments][")?.parse::<u32>().ok()?;
            (keys.get("plugin").map(String::as_str) == Some("org.kde.plasma.folder")).then(|| FolderContainment {
                id,
                screen: keys.get("lastScreen").and_then(|v| v.parse().ok()).unwrap_or(0),
                activity: keys.get("activityId").cloned().unwrap_or_default(),
                general: groups.get(&format!("Containments][{id}][General")).cloned().unwrap_or_default(),
            })
        })
        .collect();
    out.sort_by_key(|c| c.id);
    out
}

/// The containment for (screen, activity): the exact match; with no activity known (`""`), the first on that screen.
pub fn containment_for<'a>(all: &'a [FolderContainment], screen: i32, activity: &str) -> Option<&'a FolderContainment> {
    all.iter()
        .find(|c| c.screen == screen && c.activity == activity)
        .or_else(|| if activity.is_empty() { all.iter().find(|c| c.screen == screen) } else { None })
}

/// One resolution's grid of positions: `numStripes`, `perStripe` and the triples (file name, stripe, pos).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlasmaGrid {
    pub stripes: i32,
    pub per_stripe: i32,
    pub items: Vec<(String, i32, i32)>,
}

/// Parses the `positions` value (after KConfig's unescape): `{"WxH": ["stripes", "perStripe", "name", "stripe", "pos", ...], ...}`.
/// A hand-written reader for exactly that shape (an object of string arrays), so no JSON crate is needed; anything else
/// stops the parse and what was read so far is kept (a broken value never loses the earlier resolutions).
pub fn parse_positions(raw: &str) -> HashMap<String, PlasmaGrid> {
    let text = unescape_value(raw);
    let mut p = Reader { s: text.as_bytes(), i: 0 };
    let mut out = HashMap::new();
    if !p.eat(b'{') {
        return out;
    }
    loop {
        p.ws();
        if p.peek() == Some(b'}') || p.peek().is_none() {
            break;
        }
        let Some(key) = p.string() else { break };
        if !p.eat(b':') {
            break;
        }
        let Some(list) = p.string_array() else { break };
        out.insert(key, grid_of(&list));
        p.ws();
        if !p.eat(b',') {
            break;
        }
    }
    out
}

fn grid_of(list: &[String]) -> PlasmaGrid {
    let num = |i: usize| list.get(i).and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(0);
    let mut grid = PlasmaGrid { stripes: num(0), per_stripe: num(1), items: Vec::new() };
    for triple in list.get(2..).unwrap_or(&[]).as_chunks::<3>().0 {
        if let (Ok(stripe), Ok(pos)) = (triple[1].trim().parse::<i32>(), triple[2].trim().parse::<i32>()) {
            grid.items.push((triple[0].clone(), stripe, pos));
        }
    }
    grid
}

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|b| b.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, b: u8) -> bool {
        self.ws();
        if self.peek() == Some(b) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    /// A JSON string with the common escapes (`\"`, `\\`, `\/`, `\n`, `\t`, `\uXXXX`).
    fn string(&mut self) -> Option<String> {
        self.ws();
        if self.peek() != Some(b'"') {
            return None;
        }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let b = self.peek()?;
            self.i += 1;
            match b {
                b'"' => return Some(String::from_utf8_lossy(&out).into_owned()),
                b'\\' => {
                    let e = self.peek()?;
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'u' => {
                            let hex = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
                            let ch = char::from_u32(u32::from_str_radix(hex, 16).ok()?).unwrap_or('\u{fffd}');
                            self.i += 4;
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
    }

    fn string_array(&mut self) -> Option<Vec<String>> {
        if !self.eat(b'[') {
            return None;
        }
        let mut list = Vec::new();
        loop {
            self.ws();
            if self.peek() == Some(b']') {
                self.i += 1;
                return Some(list);
            }
            list.push(self.string()?);
            self.ws();
            if self.peek() == Some(b',') {
                self.i += 1;
            }
        }
    }
}

/// The grid cells of one resolution's entry: (file name, column, row). With Rows the stripe is the row and `pos` the
/// column; with Columns the other way round (plan F6). The `desktop:/` prefix is stripped and the name percent-decoded;
/// a negative index is dropped.
pub fn to_cells(grid: &PlasmaGrid, arrangement: Arrangement) -> Vec<(String, i32, i32)> {
    grid.items
        .iter()
        .filter(|(_, stripe, pos)| *stripe >= 0 && *pos >= 0)
        .map(|(url, stripe, pos)| {
            let name = decode(url.strip_prefix("desktop:/").unwrap_or(url));
            match arrangement {
                Arrangement::Rows => (name, *pos, *stripe),
                Arrangement::Columns => (name, *stripe, *pos),
            }
        })
        .collect()
}

/// Which resolution's entry to import: the one for the screen's current `WxH`, else `lastResolution`, else the entry whose
/// `perStripe` is nearest to `want_per_stripe` (the number of columns or rows we have now; the smaller resolution on a tie).
pub fn pick_grid<'a>(grids: &'a HashMap<String, PlasmaGrid>, current: &str, last: Option<&str>, want_per_stripe: i32) -> Option<&'a PlasmaGrid> {
    if let Some(g) = grids.get(current) {
        return Some(g);
    }
    if let Some(g) = last.and_then(|l| grids.get(l)) {
        return Some(g);
    }
    grids.iter().min_by_key(|(res, g)| ((g.per_stripe - want_per_stripe).abs(), (*res).clone())).map(|(_, g)| g)
}

/// The positions to import: the picked grid's cells for files that exist now (`existing` = the folder's file names);
/// Plasma keeps stale entries for files long gone (research doc 1.3), and those are dropped.
pub fn import(grid: &PlasmaGrid, arrangement: Arrangement, existing: &HashSet<String>) -> Positions {
    let mut positions = Positions::default();
    for (name, col, row) in to_cells(grid, arrangement) {
        if existing.contains(&name) {
            positions.set(&name, (col as f64, row as f64));
        }
    }
    positions
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Invented names only (the owner's file is never used in tests): four containments, one with a `[General]` group,
    /// a panel, positions for two resolutions with a stale name and an escaped one.
    const FIXTURE: &str = "\
[Containments][1]
plugin=org.kde.panel
lastScreen=0

[Containments][10]
activityId=aaaa-default
lastScreen=0
plugin=org.kde.plasma.folder

[Containments][10][General]
iconSize=1
sortMode=-1
lastResolution=1280x800
positions={\"1280x800\":[\"1\",\"13\",\"desktop:/notes.txt\",\"0\",\"5\",\"desktop:/gone.txt\",\"0\",\"1\",\"desktop:/my%20file.txt\",\"1\",\"2\"],\"1920x1080\":[\"2\",\"20\",\"desktop:/notes.txt\",\"1\",\"7\"]}

[Containments][11]
activityId=bbbb-study
lastScreen=0
plugin=org.kde.plasma.folder

[Containments][12]
activityId=aaaa-default
lastScreen=1
plugin=org.kde.plasma.folder

[Containments][13]
activityId=bbbb-study
lastScreen=1
plugin=org.kde.plasma.folder

[Containments][13][General]
iconSize=2
";

    #[test]
    fn four_folder_containments_are_found_and_the_panel_is_not() {
        let all = containments(FIXTURE);
        assert_eq!(all.iter().map(|c| c.id).collect::<Vec<_>>(), [10, 11, 12, 13]);
        assert_eq!(all[0].general["iconSize"], "1");
        assert!(all[1].general.is_empty(), "no [General] group: runs on the defaults");
        assert_eq!(all[3].screen, 1);
        assert_eq!(containment_for(&all, 1, "bbbb-study").map(|c| c.id), Some(13));
        assert_eq!(containment_for(&all, 0, "aaaa-default").map(|c| c.id), Some(10));
        assert_eq!(containment_for(&all, 1, "").map(|c| c.id), Some(12), "no activity known: the first on the screen");
        assert_eq!(containment_for(&all, 2, "aaaa-default"), None);
    }

    #[test]
    fn positions_parse_per_resolution() {
        let general = &containments(FIXTURE)[0].general;
        let grids = parse_positions(&general["positions"]);
        assert_eq!(grids.len(), 2);
        let g = &grids["1280x800"];
        assert_eq!((g.stripes, g.per_stripe), (1, 13));
        assert_eq!(g.items.len(), 3);
        assert_eq!(g.items[0], ("desktop:/notes.txt".to_string(), 0, 5));
    }

    #[test]
    fn junk_positions_keep_what_was_read() {
        assert!(parse_positions("").is_empty());
        assert!(parse_positions("not json").is_empty());
        let g = parse_positions(r#"{"a":["1","2","x","0","1"],"b":["1","#);
        assert_eq!(g["a"].items.len(), 1, "{g:?}");
        assert!(!g.contains_key("b"));
        // escaped commas as old KConfig files have them, and a triple cut short
        let g = parse_positions(r#"{"a":["1"\,"2"\,"x"\,"0"]}"#);
        assert!(g["a"].items.is_empty());
    }

    #[test]
    fn cells_follow_the_arrangement() {
        let g = PlasmaGrid { stripes: 2, per_stripe: 13, items: vec![("desktop:/a%20b".into(), 1, 5), ("c".into(), -1, 0)] };
        assert_eq!(to_cells(&g, Arrangement::Rows), [("a b".to_string(), 5, 1)]);
        assert_eq!(to_cells(&g, Arrangement::Columns), [("a b".to_string(), 1, 5)]);
    }

    #[test]
    fn the_right_resolution_is_picked() {
        let grids = parse_positions(&containments(FIXTURE)[0].general["positions"]);
        assert_eq!(pick_grid(&grids, "1920x1080", None, 13).map(|g| g.per_stripe), Some(20), "the current one");
        assert_eq!(pick_grid(&grids, "800x600", Some("1280x800"), 99).map(|g| g.per_stripe), Some(13), "lastResolution");
        assert_eq!(pick_grid(&grids, "800x600", None, 18).map(|g| g.per_stripe), Some(20), "the nearest perStripe");
        assert_eq!(pick_grid(&HashMap::new(), "1x1", None, 1), None);
    }

    #[test]
    fn import_drops_stale_names_and_is_idempotent() {
        let grids = parse_positions(&containments(FIXTURE)[0].general["positions"]);
        let existing: HashSet<String> = ["notes.txt", "my file.txt"].iter().map(|s| s.to_string()).collect();
        let p = import(&grids["1280x800"], Arrangement::Rows, &existing);
        assert_eq!(p.len(), 2, "gone.txt has no file");
        assert_eq!(p.get("notes.txt"), Some((5.0, 0.0)));
        assert_eq!(p.get("my file.txt"), Some((2.0, 1.0)));
        assert_eq!(import(&grids["1280x800"], Arrangement::Rows, &existing), p);
    }

    /// The appletsrc is only ever read: this source file (the part before its tests) names no way to change a file.
    #[test]
    fn plasma_rs_has_no_write_path() {
        let source = include_str!("plasma.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        for word in [["wri", "te"].concat(), ["Open", "Options"].concat(), ["ren", "ame"].concat(), ["rem", "ove_file"].concat(), ["cre", "ate"].concat()] {
            assert!(!production.contains(&word), "plasma.rs mentions {word:?}");
        }
    }
}
