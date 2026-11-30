//! The tray widget's model (plan C3, docs/plan-panels-tray.md Part C): which entries the tray has and where each shows.
//! Pure code, no GTK drawing: the bar (`bar.rs`) draws the entries and handles their clicks.
//!
//! **Entries.** Our tray is hybrid: the nine built-in Plasma applets (volume, Bluetooth, ...; their popups come from
//! normandy-menu's applet host; the ninth, the clipboard, only exists while that host runs it, see [`CLIPBOARD`]) and the StatusNotifierItem (SNI) apps from the gio host in `common/src/tray/`.
//! An entry's **key** is the applet's plugin id (`org.kde.plasma.volume`) or the SNI item's `Id` property: the same strings
//! Plasma's tray keeps in its `shownItems` / `hiddenItems` lists, so the lists can seed ours.
//!
//! **Where an entry shows** ([`Place`]): `Bar` (an icon in the panel), `Popup` (in the overflow popup behind the arrow, C6),
//! `Hidden` (nowhere). The default comes from Plasma's own tray settings (read-only, `plasma-org.kde.plasma.desktop-appletsrc`,
//! see [`default_place`]); the owner's choice for one entry is stored in `panel-state.conf` `[Tray]` and wins.

use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use gtk::gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gtk::glib;

use normandy_common::draw::Rgb;
use normandy_common::kde_settings::parse_kconfig;
use normandy_common::tray::{IconSource, ItemAddress, Pixmap, Status, TrayItem};

use crate::icons::IconCache;

/// The built-in applets in the order the main bar shows them (the measured order: volume, Bluetooth, brightness, networks,
/// battery), then the three that Plasma keeps in its overflow popup, then the clipboard.
pub const BUILTINS: [&str; 9] = [
    "org.kde.plasma.volume",
    "org.kde.plasma.bluetooth",
    "org.kde.plasma.brightness",
    "org.kde.plasma.networkmanagement",
    "org.kde.plasma.battery",
    "org.kde.plasma.keyboardlayout",
    "org.kde.plasma.mediacontroller",
    "org.kde.plasma.devicenotifier",
    CLIPBOARD,
];

/// The clipboard applet. Loading it makes normandy-menu the clipboard manager (Klipper), which only happens with
/// `normandy-menu --clipboard`; so the bar offers this entry only while the owner of `org.kde.klipper` is normandy-menu
/// (`PanelBar::tray_entries`). Where it shows follows Plasma's lists like the others (the owner's: the overflow popup).
pub const CLIPBOARD: &str = "org.kde.plasma.clipboard";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Bar,
    Popup,
    Hidden,
}

impl Place {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "bar" => Some(Self::Bar),
            "popup" => Some(Self::Popup),
            "hidden" => Some(Self::Hidden),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Popup => "popup",
            Self::Hidden => "hidden",
        }
    }
}

/// Plasma's tray settings for one panel: which entries it forces into the bar (`shown`), into the overflow popup (`hidden`),
/// and which applets are switched on at all (`extra`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlasmaLists {
    pub shown: Vec<String>,
    pub hidden: Vec<String>,
    pub extra: Vec<String>,
}

impl PlasmaLists {
    /// What the main bar shows when Plasma's settings are not there: the five applets of the measured bar in the bar, the other three
    /// (Plasma keeps them in the overflow popup) behind the arrow.
    pub fn fallback() -> Self {
        Self {
            shown: Vec::new(),
            hidden: BUILTINS[5..].iter().map(|k| (*k).to_string()).collect(),
            extra: BUILTINS.iter().map(|k| (*k).to_string()).collect(),
        }
    }
}

fn list(value: Option<&String>) -> Vec<String> {
    value.map(|v| v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

/// The system tray settings of panel containment `containment` (359 = the main bar, 473 = the top bar) from the text of
/// `plasma-org.kde.plasma.desktop-appletsrc`: the `[Containments][<id>][Applets][<n>][General]` group that has these keys.
/// None when the panel has no such group.
pub fn plasma_lists(text: &str, containment: u32) -> Option<PlasmaLists> {
    let prefix = format!("Containments][{containment}][Applets][");
    let groups = parse_kconfig(text);
    // (the group's name sorts the same way every run, so a panel with two trays gets a stable answer)
    let mut names: Vec<&String> = groups.keys().filter(|g| g.starts_with(&prefix) && g.ends_with("][General")).collect();
    names.sort();
    names.into_iter().find_map(|g| {
        let group = &groups[g];
        (group.contains_key("shownItems") || group.contains_key("hiddenItems") || group.contains_key("extraItems")).then(|| PlasmaLists {
            shown: list(group.get("shownItems")),
            hidden: list(group.get("hiddenItems")),
            extra: list(group.get("extraItems")),
        })
    })
}

/// `plasma_lists` on the file at `path` (None for a missing file, an unreadable one, or no tray settings).
pub fn load_plasma_lists(path: &Path, containment: u32) -> Option<PlasmaLists> {
    plasma_lists(&std::fs::read_to_string(path).ok()?, containment)
}

/// Where an entry shows when the owner has not chosen. Plasma's rules, as far as its settings say:
/// 1. in `hiddenItems`: the overflow popup; 2. in `shownItems`: the bar;
/// 3. a built-in applet that is not in `extraItems` is switched off: hidden (only when the lists exist);
/// 4. otherwise automatic: an SNI item shows while Active or NeedsAttention and goes to the popup while Passive; a built-in applet
///    shows in the bar.
///
/// `status` is None for a built-in applet. Without Plasma's lists (`None`) rules 1-3 do not apply.
pub fn default_place(key: &str, status: Option<Status>, lists: Option<&PlasmaLists>) -> Place {
    if let Some(l) = lists {
        if l.hidden.iter().any(|k| k == key) {
            return Place::Popup;
        }
        if l.shown.iter().any(|k| k == key) {
            return Place::Bar;
        }
        if status.is_none() && !l.extra.is_empty() && !l.extra.iter().any(|k| k == key) {
            return Place::Hidden;
        }
    }
    match status {
        Some(Status::Passive) => Place::Popup,
        _ => Place::Bar,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// One of Plasma's applets, opened through the applet host.
    Builtin,
    /// An app's SNI item.
    Sni(ItemAddress),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub kind: Kind,
    pub place: Place,
}

/// An SNI item's key: its `Id` (what Plasma's lists use), else its bus address.
pub fn item_key(address: &ItemAddress, item: &TrayItem) -> String {
    if item.id.is_empty() { address.to_string() } else { item.id.clone() }
}

/// Every entry with the place it shows at: the SNI apps first (sorted by key; two items with one key both stay), then the
/// built-in applets in `BUILTINS` order. `overrides` is the `[Tray]` group of panel-state.conf: a value that is not a `Place` is ignored.
/// An item that NeedsAttention is never left in the popup: it is promoted to the bar (not out of `Hidden`, the owner's choice).
pub fn entries(items: &[(ItemAddress, Rc<TrayItem>)], lists: Option<&PlasmaLists>, overrides: &BTreeMap<String, String>) -> Vec<Entry> {
    let chosen = |key: &str| overrides.get(key).and_then(|v| Place::parse(v));
    let mut sni: Vec<Entry> = items
        .iter()
        .map(|(address, item)| {
            let key = item_key(address, item);
            let mut place = chosen(&key).unwrap_or_else(|| default_place(&key, Some(item.status), lists));
            if place == Place::Popup && item.status == Status::NeedsAttention {
                place = Place::Bar;
            }
            Entry { key, kind: Kind::Sni(address.clone()), place }
        })
        .collect();
    sni.sort_by(|a, b| a.key.cmp(&b.key));
    let builtin = BUILTINS.iter().map(|k| Entry { key: (*k).to_string(), kind: Kind::Builtin, place: chosen(k).unwrap_or_else(|| default_place(k, None, lists)) });
    sni.into_iter().chain(builtin).collect()
}

// --- the overflow popup's grid (C6, D17): pure geometry, in logical pixels --------------------------------------------------------

/// One cell of the overflow grid (square) and the air around the grid.
pub const GRID_CELL: f64 = 36.0;
pub const GRID_PAD: f64 = 6.0;
/// The most cells in a row; more entries wrap to the next row.
pub const GRID_MAX_COLS: usize = 5;

/// Columns and rows for `n` entries (at least 1 x 1, so an empty popup still has a size).
pub fn grid_dims(n: usize) -> (usize, usize) {
    let cols = n.clamp(1, GRID_MAX_COLS);
    (cols, n.div_ceil(cols).max(1))
}

/// The window's size for `n` entries.
pub fn grid_size(n: usize) -> (f64, f64) {
    let (cols, rows) = grid_dims(n);
    (cols as f64 * GRID_CELL + 2.0 * GRID_PAD, rows as f64 * GRID_CELL + 2.0 * GRID_PAD)
}

/// Cell `i`'s rectangle (x, y, w, h) in the window.
pub fn grid_cell(n: usize, i: usize) -> (f64, f64, f64, f64) {
    let (cols, _) = grid_dims(n);
    (GRID_PAD + (i % cols) as f64 * GRID_CELL, GRID_PAD + (i / cols) as f64 * GRID_CELL, GRID_CELL, GRID_CELL)
}

/// The entry under the point (x, y) of the window, if any (the air and the empty cells of the last row hit nothing).
pub fn grid_hit(n: usize, x: f64, y: f64) -> Option<usize> {
    let (cols, rows) = grid_dims(n);
    let (gx, gy) = (x - GRID_PAD, y - GRID_PAD);
    if gx < 0.0 || gy < 0.0 {
        return None;
    }
    let (c, r) = ((gx / GRID_CELL) as usize, (gy / GRID_CELL) as usize);
    let i = r * cols + c;
    (c < cols && r < rows && i < n).then_some(i)
}

/// A file of the item's own `IconThemePath` folder for the icon `name` (the name itself, or with .png / .svg / .xpm). Only files
/// directly in that folder are found, not the `hicolor/<size>/apps/` tree some items ship (the item then falls back to the theme).
fn in_theme_path(dir: &str, name: &str) -> Option<std::path::PathBuf> {
    if name.contains('/') {
        return None;
    }
    ["", ".png", ".svg", ".xpm"].iter().map(|ext| Path::new(dir).join(format!("{name}{ext}"))).find(|p| p.is_file())
}

fn pixmap_pixbuf(p: &Pixmap, px: i32) -> Option<Pixbuf> {
    let bytes = glib::Bytes::from(p.rgba.as_slice());
    let raw = Pixbuf::from_bytes(&bytes, Colorspace::Rgb, true, 8, p.width as i32, p.height as i32, p.width as i32 * 4);
    if raw.width() == px && raw.height() == px { Some(raw) } else { raw.scale_simple(px, px, InterpType::Bilinear) }
}

/// The image of an item's current icon at `px` device pixels: its name (a file, a file in its `IconThemePath`, or the icon theme),
/// else its best pixmap (recoloured to `ink` when it is one flat colour, so a monochrome glyph matches the bar's other icons).
/// None when the item gives nothing drawable.
pub fn item_pixbuf(icons: &IconCache, item: &TrayItem, px: i32, ink: Rgb) -> Option<Pixbuf> {
    let icon = item.current_icon();
    let named = match icon.source(&item.icon_theme_path) {
        IconSource::File(path) => icons.get_file(path, px),
        IconSource::Themed { name, theme_path } => theme_path
            .and_then(|dir| in_theme_path(dir, name))
            .and_then(|f| icons.get_file(&f.to_string_lossy(), px))
            .or_else(|| icons.get(name, px)),
        IconSource::Pixmaps(_) | IconSource::None => None,
    };
    named.or_else(|| {
        let pixmap = icon.best_pixmap_tinted(px as u32, ink)?;
        pixmap_pixbuf(&pixmap, px)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPLETSRC: &str = "\
[Containments][359][Applets][372]
plugin=org.kde.plasma.systemtray

[Containments][359][Applets][372][General]
extraItems=org.kde.plasma.brightness,org.kde.plasma.volume,org.kde.plasma.battery,org.kde.plasma.bluetooth,org.kde.plasma.networkmanagement,org.kde.plasma.mediacontroller
hiddenItems=Easy Effects,org.kde.plasma.mediacontroller,org.kde.plasma.devicenotifier
shownItems=org.kde.plasma.battery

[Containments][473][Applets][486][General]
extraItems=org.kde.plasma.volume
hiddenItems=org.kde.plasma.volume
shownItems=
";

    fn item(id: &str, status: Status) -> (ItemAddress, Rc<TrayItem>) {
        let address = ItemAddress::parse(&format!(":1.{}", id.len()), None).unwrap();
        (address, Rc::new(TrayItem { id: id.to_string(), status, ..Default::default() }))
    }

    #[test]
    fn plasma_lists_come_from_the_panels_own_tray() {
        let main = plasma_lists(APPLETSRC, 359).unwrap();
        assert_eq!(main.shown, ["org.kde.plasma.battery"]);
        assert_eq!(main.hidden, ["Easy Effects", "org.kde.plasma.mediacontroller", "org.kde.plasma.devicenotifier"], "a name with a space is one key");
        assert_eq!(main.extra.len(), 6);
        assert_eq!(plasma_lists(APPLETSRC, 473).unwrap().hidden, ["org.kde.plasma.volume"]);
        assert_eq!(plasma_lists(APPLETSRC, 421), None);
        assert_eq!(plasma_lists("", 359), None);
    }

    #[test]
    fn defaults_follow_plasma() {
        let l = plasma_lists(APPLETSRC, 359).unwrap();
        assert_eq!(default_place("Easy Effects", Some(Status::Active), Some(&l)), Place::Popup, "hiddenItems wins even while active");
        assert_eq!(default_place("org.kde.plasma.battery", None, Some(&l)), Place::Bar);
        assert_eq!(default_place("org.kde.plasma.volume", None, Some(&l)), Place::Bar, "enabled, in neither list: automatic = shown");
        assert_eq!(default_place("org.kde.plasma.keyboardlayout", None, Some(&l)), Place::Hidden, "not in extraItems: switched off");
        assert_eq!(default_place("org.kde.plasma.devicenotifier", None, Some(&l)), Place::Popup);
        assert_eq!(default_place("nm-applet", Some(Status::Active), Some(&l)), Place::Bar, "an SNI app is never 'switched off'");
        assert_eq!(default_place("nm-applet", Some(Status::Passive), Some(&l)), Place::Popup);
        assert_eq!(default_place("org.kde.plasma.keyboardlayout", None, None), Place::Bar, "no lists: everything automatic");
    }

    #[test]
    fn entries_put_apps_first_then_the_applets_in_bar_order() {
        let l = plasma_lists(APPLETSRC, 359).unwrap();
        let items = vec![item("zapfast", Status::Active), item("Easy Effects", Status::Active), item("steam", Status::Passive)];
        let e = entries(&items, Some(&l), &BTreeMap::new());
        let keys: Vec<&str> = e.iter().map(|x| x.key.as_str()).collect();
        assert_eq!(&keys[..3], ["Easy Effects", "steam", "zapfast"], "sorted");
        assert_eq!(&keys[3..], BUILTINS);
        let place = |k: &str| e.iter().find(|x| x.key == k).unwrap().place;
        assert_eq!(place("Easy Effects"), Place::Popup);
        assert_eq!(place("steam"), Place::Popup);
        assert_eq!(place("zapfast"), Place::Bar);
        assert_eq!(place("org.kde.plasma.networkmanagement"), Place::Bar);
        assert_eq!(place("org.kde.plasma.mediacontroller"), Place::Popup);
        assert_eq!(place("org.kde.plasma.keyboardlayout"), Place::Hidden);
    }

    #[test]
    fn the_owners_choice_wins_and_attention_leaves_the_popup() {
        let l = plasma_lists(APPLETSRC, 359).unwrap();
        let mut overrides = BTreeMap::new();
        overrides.insert("org.kde.plasma.volume".to_string(), "hidden".to_string());
        overrides.insert("zapfast".to_string(), "Popup".to_string());
        overrides.insert("steam".to_string(), "sideways".to_string()); // not a place: ignored
        let items = vec![item("zapfast", Status::Active), item("steam", Status::Passive), item("Easy Effects", Status::NeedsAttention)];
        let e = entries(&items, Some(&l), &overrides);
        let place = |k: &str| e.iter().find(|x| x.key == k).unwrap().place;
        assert_eq!(place("org.kde.plasma.volume"), Place::Hidden);
        assert_eq!(place("zapfast"), Place::Popup, "values are case-insensitive");
        assert_eq!(place("steam"), Place::Popup, "bad value: the default");
        assert_eq!(place("Easy Effects"), Place::Bar, "needs attention: out of the popup");
    }

    #[test]
    fn the_fallback_matches_the_measured_bar() {
        let e = entries(&[], Some(&PlasmaLists::fallback()), &BTreeMap::new());
        let bar: Vec<&str> = e.iter().filter(|x| x.place == Place::Bar).map(|x| x.key.as_str()).collect();
        assert_eq!(bar, &BUILTINS[..5]);
        assert!(e[5..].iter().all(|x| x.place == Place::Popup));
    }

    #[test]
    fn the_clipboard_is_the_last_builtin_and_follows_the_owners_hidden_list() {
        assert_eq!(BUILTINS[8], CLIPBOARD);
        let owners = PlasmaLists { shown: vec![], hidden: vec![CLIPBOARD.to_string()], extra: vec![CLIPBOARD.to_string()] };
        assert_eq!(default_place(CLIPBOARD, None, Some(&owners)), Place::Popup, "appletsrc hiddenItems: the overflow popup");
        assert_eq!(entries(&[], Some(&owners), &BTreeMap::new()).last().map(|e| e.key.as_str()), Some(CLIPBOARD));
    }

    #[test]
    fn the_icon_theme_path_is_searched_for_the_name() {
        // (never /tmp: the workspace's target/tmp, like state.rs's tests)
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/tmp/tray-themepath-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("myapp.svg"), "<svg/>").unwrap();
        let d = dir.to_string_lossy().to_string();
        assert_eq!(in_theme_path(&d, "myapp"), Some(dir.join("myapp.svg")));
        assert_eq!(in_theme_path(&d, "missing"), None);
        assert_eq!(in_theme_path(&d, "../etc/passwd"), None, "a name with a slash never leaves the folder");
    }

    #[test]
    fn a_pixmap_becomes_a_pixbuf_of_the_asked_size() {
        let p = Pixmap { width: 2, height: 2, rgba: [255, 0, 0, 255].repeat(4) };
        let b = pixmap_pixbuf(&p, 8).unwrap();
        assert_eq!((b.width(), b.height()), (8, 8));
        assert!(b.has_alpha());
    }

    #[test]
    fn the_grid_wraps_at_five_and_hits_its_cells() {
        assert_eq!(grid_dims(0), (1, 1));
        assert_eq!(grid_dims(3), (3, 1));
        assert_eq!(grid_dims(5), (5, 1));
        assert_eq!(grid_dims(6), (5, 2));
        assert_eq!(grid_size(3), (3.0 * 36.0 + 12.0, 36.0 + 12.0));
        assert_eq!(grid_cell(6, 5), (6.0, 42.0, 36.0, 36.0), "the sixth entry opens the second row");
        assert_eq!(grid_hit(6, 7.0, 7.0), Some(0));
        assert_eq!(grid_hit(6, 7.0 + 36.0 * 4.0, 7.0), Some(4));
        assert_eq!(grid_hit(6, 7.0, 7.0 + 36.0), Some(5));
        assert_eq!(grid_hit(6, 7.0 + 36.0, 7.0 + 36.0), None, "an empty cell of the last row");
        assert_eq!(grid_hit(6, 2.0, 2.0), None, "the air around the grid");
        assert_eq!(grid_hit(6, 7.0 + 36.0 * 5.0, 7.0), None, "past the last column");
        assert_eq!(grid_hit(0, 10.0, 10.0), None);
    }

    #[test]
    fn an_item_without_an_id_is_keyed_by_its_address() {
        let (address, it) = item("", Status::Active);
        assert_eq!(item_key(&address, &it), address.to_string());
    }

    #[test]
    fn place_words_round_trip() {
        for p in [Place::Bar, Place::Popup, Place::Hidden] {
            assert_eq!(Place::parse(p.as_str()), Some(p));
        }
    }
}
