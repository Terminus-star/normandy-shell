//! The system tray's data model: StatusNotifierItem (SNI) addresses and items, built from D-Bus replies. Pure code (no
//! bus), so all of it is unit-tested with hand-built `glib::Variant`s. The live part (registering as a host, following
//! the watcher and the items) is in `host.rs`.
//!
//! The three SNI roles, in one paragraph: an **item** is an app's icon object on the session bus (interface
//! `org.kde.StatusNotifierItem`); the one **watcher** (`org.kde.StatusNotifierWatcher`, a kded6 module on Plasma)
//! keeps the list of registered items; any number of **hosts** (Plasma's tray, us) register with the watcher, read the
//! list, and draw the items. Behaviour follows the freedesktop SNI spec and what Plasma 6.8 does; no KDE code is used.

pub mod applets;
pub mod dbusmenu;
pub mod host;

use std::borrow::Cow;

use gtk::glib::{Variant, VariantTy};

use crate::draw::Rgb;

/// The item interface (Plasma's watcher and the Ayatana library both use the `org.kde` name).
pub const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
/// The object path an item uses when it registers with a bus name only.
pub const DEFAULT_ITEM_PATH: &str = "/StatusNotifierItem";
/// Pixmaps larger than this on either side are rejected (a broken or hostile item could announce any size).
pub const MAX_PIXMAP_SIDE: i32 = 1024;
/// How far (per channel, 0-255) a pixel's RGB may be from the glyph's main colour and still count as the same colour
/// in `Pixmap::tinted_if_monochrome`: absorbs rounding and anti-aliasing noise, far below any two real colours.
pub const MONO_TOLERANCE: u8 = 24;

/// Where an item lives on the bus: a bus name (unique `:1.23` or well-known `org.kde.StatusNotifierItem-PID-N`) and an
/// object path. Ordered and hashable, so the host keys its item map by it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemAddress {
    pub service: String,
    pub path: String,
}

impl ItemAddress {
    /// Parses an address as the watcher lists or announces it. Forms seen on this machine and in the spec:
    /// - `":1.34/org/ayatana/NotificationItem/systray"`: bus name, then the path from the first `/` on;
    /// - `"org.kde.StatusNotifierItem-7323-1/StatusNotifierItem"`: a well-known name with a path;
    /// - `"org.kde.StatusNotifierItem-7323-1"` or `":1.32"`: a bus name alone, path `/StatusNotifierItem`;
    /// - `"/org/ayatana/NotificationItem/x"`: a path alone, as an item may pass to RegisterStatusNotifierItem; the bus
    ///   name is then the caller's (`sender`), and None without one.
    ///
    /// None when the name or the path is not valid D-Bus syntax.
    pub fn parse(text: &str, sender: Option<&str>) -> Option<Self> {
        let (service, path) = match text.find('/') {
            Some(0) => (sender?, text),
            Some(i) => (&text[..i], &text[i..]),
            None => (text, DEFAULT_ITEM_PATH),
        };
        if !gtk::gio::dbus_is_name(service) || !Variant::is_object_path(path) {
            return None;
        }
        Some(Self { service: service.to_string(), path: path.to_string() })
    }
}

impl std::fmt::Display for ItemAddress {
    /// The watcher's own spelling: name and path run together.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", self.service, self.path)
    }
}

/// The item's Status property. Passive = may be hidden (overflow), Active = shown, NeedsAttention = shown and marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    Passive,
    #[default]
    Active,
    NeedsAttention,
}

impl Status {
    /// Unknown or missing values count as Active, so a sloppy item stays visible (a choice, not from the spec).
    pub fn parse(text: &str) -> Self {
        match text {
            "Passive" => Self::Passive,
            "NeedsAttention" => Self::NeedsAttention,
            _ => Self::Active,
        }
    }
}

/// The item's Category property (the spec's four values; anything else is kept as Other).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Category {
    #[default]
    ApplicationStatus,
    Communications,
    SystemServices,
    Hardware,
    Other(String),
}

impl Category {
    pub fn parse(text: &str) -> Self {
        match text {
            "ApplicationStatus" | "" => Self::ApplicationStatus,
            "Communications" => Self::Communications,
            "SystemServices" => Self::SystemServices,
            "Hardware" => Self::Hardware,
            other => Self::Other(other.to_string()),
        }
    }
}

/// One icon image, converted to straight (not premultiplied) RGBA, 4 bytes per pixel, rows top to bottom, no padding.
/// That is what `gdk::MemoryTexture` (format R8G8B8A8) and `gdk_pixbuf` take as-is; cairo's ARGB32 surfaces need
/// premultiplied, native-endian data instead, so a cairo user converts again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Pixmap {
    /// From the spec's ARGB32 data in network byte order: each pixel is the 4 bytes A, R, G, B (so a big-endian u32
    /// 0xAARRGGBB). None for a non-positive or oversized side, or when the byte count is not width * height * 4.
    pub fn from_argb32_be(width: i32, height: i32, data: &[u8]) -> Option<Self> {
        if width <= 0 || height <= 0 || width > MAX_PIXMAP_SIDE || height > MAX_PIXMAP_SIDE {
            return None;
        }
        let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        if data.len() != expected {
            return None;
        }
        let mut rgba = Vec::with_capacity(expected);
        for px in data.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[1], px[2], px[3], px[0]]);
        }
        Some(Self { width: width as u32, height: height as u32, rgba })
    }

    /// The same pixmap with every colour replaced by `ink` and the alpha kept, but only when the glyph is ONE colour:
    /// every pixel with alpha > 0 has (nearly) the same RGB as the most opaque pixel, each channel within
    /// `MONO_TOLERANCE`. None otherwise (a coloured icon is never touched), and None for a fully transparent image or
    /// one that already is `ink`. Pixels with alpha 0 are left as they are. Works on the straight RGBA this struct
    /// holds; a premultiplied source would have darker edge pixels and could fail the tolerance, which only means "left
    /// alone". Black glyphs (Wine's tray icons, drawn for a light Windows tray) are the case this exists for.
    pub fn tinted_if_monochrome(&self, ink: Rgb) -> Option<Self> {
        let px = |i: usize| &self.rgba[i * 4..i * 4 + 4];
        let count = self.rgba.len() / 4;
        let reference = (0..count).map(px).max_by_key(|p| p[3]).filter(|p| p[3] > 0)?;
        let (r, g, b) = (reference[0], reference[1], reference[2]);
        let near = |a: u8, b: u8| a.abs_diff(b) <= MONO_TOLERANCE;
        let mut out = self.rgba.clone();
        let mut changed = false;
        for p in out.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] > 0) {
            if !(near(p[0], r) && near(p[1], g) && near(p[2], b)) {
                return None;
            }
            changed |= (p[0], p[1], p[2]) != (ink.0, ink.1, ink.2);
            p[..3].copy_from_slice(&[ink.0, ink.1, ink.2]);
        }
        changed.then_some(Self { width: self.width, height: self.height, rgba: out })
    }

    /// From one `(iiay)` entry; None for any other type or bad data.
    pub fn from_variant(v: &Variant) -> Option<Self> {
        if !v.is_type(VariantTy::new("(iiay)").ok()?) {
            return None;
        }
        let width = v.child_value(0).get::<i32>()?;
        let height = v.child_value(1).get::<i32>()?;
        let bytes = v.child_value(2);
        Self::from_argb32_be(width, height, bytes.fixed_array::<u8>().ok()?)
    }

    /// From an `a(iiay)` array: the good entries, the malformed ones dropped. Empty for any other type.
    pub fn list_from_variant(v: &Variant) -> Vec<Self> {
        match VariantTy::new("a(iiay)") {
            Ok(ty) if v.is_type(ty) => v.iter().filter_map(|p| Self::from_variant(&p)).collect(),
            _ => Vec::new(),
        }
    }
}

/// An icon as an item gives it: a name (a theme icon name, or an absolute file path, as the Ayatana library sends)
/// and/or a set of pixmaps in several sizes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Icon {
    pub name: String,
    pub pixmaps: Vec<Pixmap>,
}

/// Where to get an icon's image from, in the order a widget should try (see `Icon::source`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSource<'a> {
    None,
    /// An absolute file path in IconName.
    File(&'a str),
    /// A theme icon name, to be looked up in IconThemePath first when that is set.
    Themed { name: &'a str, theme_path: Option<&'a str> },
    /// No name: draw the pixmap `Icon::best_pixmap` picks.
    Pixmaps(&'a [Pixmap]),
}

impl Icon {
    pub fn is_empty(&self) -> bool {
        self.name.is_empty() && self.pixmaps.is_empty()
    }

    /// The pixmap to draw at `size` device pixels: the smallest one whose larger side is at least `size` (scaling
    /// down looks better than up), else the largest one. Ties keep the first. None without pixmaps.
    pub fn best_pixmap(&self, size: u32) -> Option<&Pixmap> {
        let side = |p: &&Pixmap| p.width.max(p.height);
        let big_enough = self.pixmaps.iter().filter(|p| side(p) >= size).min_by_key(side);
        big_enough.or_else(|| self.pixmaps.iter().rev().max_by_key(side))
    }

    /// `best_pixmap`, recoloured to `ink` when this icon is pixmap-only (no name) and the pixmap is one colour (see
    /// `Pixmap::tinted_if_monochrome`); otherwise the pixmap exactly as the item sent it. This is the call a widget
    /// draws a pixmap-only item with: `ink` is the palette's `icon_ink` (theme.conf).
    pub fn best_pixmap_tinted(&self, size: u32, ink: Rgb) -> Option<Cow<'_, Pixmap>> {
        let best = self.best_pixmap(size)?;
        match self.name.is_empty().then(|| best.tinted_if_monochrome(ink)).flatten() {
            Some(tinted) => Some(Cow::Owned(tinted)),
            None => Some(Cow::Borrowed(best)),
        }
    }

    /// Name first (a file path or a theme name), pixmaps only when there is no name. Falling back to the pixmaps when
    /// a name does not resolve is the widget's job (C3), which can still reach them through `self.pixmaps`. (I believe
    /// Plasma orders it the same way, but have not checked its code.)
    pub fn source<'a>(&'a self, icon_theme_path: &'a str) -> IconSource<'a> {
        if self.name.starts_with('/') {
            IconSource::File(&self.name)
        } else if !self.name.is_empty() {
            IconSource::Themed { name: &self.name, theme_path: (!icon_theme_path.is_empty()).then_some(icon_theme_path) }
        } else if !self.pixmaps.is_empty() {
            IconSource::Pixmaps(&self.pixmaps)
        } else {
            IconSource::None
        }
    }
}

/// The ToolTip property, `(sa(iiay)ss)`: icon name, icon pixmaps, title, text (the text may hold simple HTML).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolTip {
    pub icon: Icon,
    pub title: String,
    pub text: String,
}

impl ToolTip {
    /// None for any type other than `(sa(iiay)ss)`.
    pub fn from_variant(v: &Variant) -> Option<Self> {
        if !v.is_type(VariantTy::new("(sa(iiay)ss)").ok()?) {
            return None;
        }
        let s = |i: usize| v.child_value(i).str().unwrap_or_default().to_string();
        Some(Self { icon: Icon { name: s(0), pixmaps: Pixmap::list_from_variant(&v.child_value(1)) }, title: s(2), text: s(3) })
    }
}

/// The groups of properties that change together; each `New*` signal names one (see `for_signal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropGroup {
    /// Id, Category, WindowId: fixed for the item's life, no signal.
    Identity,
    Title,
    Status,
    Icon,
    AttentionIcon,
    OverlayIcon,
    ToolTip,
    Menu,
}

impl PropGroup {
    pub const ALL: [PropGroup; 8] =
        [Self::Identity, Self::Title, Self::Status, Self::Icon, Self::AttentionIcon, Self::OverlayIcon, Self::ToolTip, Self::Menu];

    /// The group an item signal says has changed; None for signals that are not property changes (or unknown ones,
    /// e.g. Ayatana's `XAyatanaNewLabel`). `NewIconThemePath` is a KDE addition; `NewMenu` is not in the spec text but
    /// is sent by KDE's and Ayatana's libraries.
    pub fn for_signal(member: &str) -> Option<Self> {
        Some(match member {
            "NewTitle" => Self::Title,
            "NewStatus" => Self::Status,
            "NewIcon" | "NewIconThemePath" => Self::Icon,
            "NewAttentionIcon" => Self::AttentionIcon,
            "NewOverlayIcon" => Self::OverlayIcon,
            "NewToolTip" => Self::ToolTip,
            "NewMenu" => Self::Menu,
            _ => return None,
        })
    }

    /// The properties that belong to this group (what `changed_groups` compares). The host itself refetches all
    /// properties with one GetAll, whatever the group.
    pub fn properties(self) -> &'static [&'static str] {
        match self {
            Self::Identity => &["Id", "Category", "WindowId"],
            Self::Title => &["Title"],
            Self::Status => &["Status"],
            Self::Icon => &["IconName", "IconPixmap", "IconThemePath"],
            Self::AttentionIcon => &["AttentionIconName", "AttentionIconPixmap", "AttentionMovieName"],
            Self::OverlayIcon => &["OverlayIconName", "OverlayIconPixmap"],
            Self::ToolTip => &["ToolTip"],
            Self::Menu => &["Menu", "ItemIsMenu"],
        }
    }

    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// A set of property groups (one bit each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Groups(u8);

impl Groups {
    pub fn insert(&mut self, group: PropGroup) {
        self.0 |= group.bit();
    }
    pub fn contains(self, group: PropGroup) -> bool {
        self.0 & group.bit() != 0
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn iter(self) -> impl Iterator<Item = PropGroup> {
        PropGroup::ALL.into_iter().filter(move |g| self.contains(*g))
    }
}

/// One tray item as read from its `org.freedesktop.DBus.Properties.GetAll("org.kde.StatusNotifierItem")` reply.
/// Every field has a default, because items leave many properties out (the Ayatana ones send no IconPixmap,
/// ItemIsMenu or WindowId).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayItem {
    pub id: String,
    pub category: Category,
    pub status: Status,
    pub title: String,
    pub icon: Icon,
    /// An extra folder to look up `icon.name` (and the attention/overlay names) in before the theme.
    pub icon_theme_path: String,
    pub overlay: Icon,
    pub attention: Icon,
    /// An animation to play while NeedsAttention (a theme name or path); rare.
    pub attention_movie: String,
    pub tooltip: ToolTip,
    /// True: the item only has a menu, so a left click opens the menu instead of Activate.
    pub item_is_menu: bool,
    /// The item's `com.canonical.dbusmenu` object path on the same bus name; None without a menu.
    pub menu: Option<String>,
    /// X11 window id of the app's main window (0 = none); unused on Wayland.
    pub window_id: i32,
}

impl TrayItem {
    /// From a GetAll reply: the method's `(a{sv})` tuple or the bare `a{sv}`. None for any other type; properties
    /// with the wrong type are left at their defaults instead of failing the whole item.
    pub fn from_properties(reply: &Variant) -> Option<Self> {
        let dict = if reply.is_type(VariantTy::new("(a{sv})").ok()?) { reply.child_value(0) } else { reply.clone() };
        if !dict.is_type(VariantTy::VARDICT) {
            return None;
        }
        let mut item = Self::default();
        for entry in dict.iter() {
            let (Some(name), Some(value)) = (entry.child_value(0).str().map(str::to_string), entry.child_value(1).as_variant()) else { continue };
            item.apply_property(&name, Some(&value));
        }
        Some(item)
    }

    /// Sets one property from its value (already unwrapped from the `v`); None or a wrong type resets it to the
    /// default. Unknown names (e.g. `XAyatanaLabel`) are ignored.
    pub fn apply_property(&mut self, name: &str, value: Option<&Variant>) {
        let text = || value.and_then(|v| v.str()).unwrap_or_default().to_string();
        let pixmaps = || value.map(Pixmap::list_from_variant).unwrap_or_default();
        match name {
            "Id" => self.id = text(),
            "Category" => self.category = Category::parse(&text()),
            "Status" => self.status = Status::parse(&text()),
            "Title" => self.title = text(),
            "IconName" => self.icon.name = text(),
            "IconPixmap" => self.icon.pixmaps = pixmaps(),
            "IconThemePath" => self.icon_theme_path = text(),
            "OverlayIconName" => self.overlay.name = text(),
            "OverlayIconPixmap" => self.overlay.pixmaps = pixmaps(),
            "AttentionIconName" => self.attention.name = text(),
            "AttentionIconPixmap" => self.attention.pixmaps = pixmaps(),
            "AttentionMovieName" => self.attention_movie = text(),
            "ToolTip" => self.tooltip = value.and_then(ToolTip::from_variant).unwrap_or_default(),
            "ItemIsMenu" => self.item_is_menu = value.and_then(|v| v.get::<bool>()).unwrap_or(false),
            // type `o`; `.str()` reads o as well as s. "/" or "" means no menu; "/NO_DBUSMENU" is treated the same
            // (a placeholder I recall some libraries using; not seen on this machine, unverified).
            "Menu" => {
                let path = text();
                self.menu = (Variant::is_object_path(&path) && path != "/" && path != "/NO_DBUSMENU").then_some(path);
            }
            // the spec says INT32; accept an unsigned one too
            "WindowId" => self.window_id = value.and_then(|v| v.get::<i32>().or_else(|| v.get::<u32>().map(|u| u as i32))).unwrap_or(0),
            _ => {}
        }
    }

    /// The groups whose fields differ between `self` and `other` (what a widget has to redraw after a refetch).
    pub fn changed_groups(&self, other: &Self) -> Groups {
        let mut out = Groups::default();
        let mut mark = |group, changed: bool| {
            if changed {
                out.insert(group);
            }
        };
        mark(PropGroup::Identity, self.id != other.id || self.category != other.category || self.window_id != other.window_id);
        mark(PropGroup::Title, self.title != other.title);
        mark(PropGroup::Status, self.status != other.status);
        mark(PropGroup::Icon, self.icon != other.icon || self.icon_theme_path != other.icon_theme_path);
        mark(PropGroup::AttentionIcon, self.attention != other.attention || self.attention_movie != other.attention_movie);
        mark(PropGroup::OverlayIcon, self.overlay != other.overlay);
        mark(PropGroup::ToolTip, self.tooltip != other.tooltip);
        mark(PropGroup::Menu, self.menu != other.menu || self.item_is_menu != other.item_is_menu);
        out
    }

    /// The icon to show now: the attention icon while NeedsAttention (when the item has one), else the normal one.
    pub fn current_icon(&self) -> &Icon {
        if self.status == Status::NeedsAttention && !self.attention.is_empty() {
            &self.attention
        } else {
            &self.icon
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::glib::prelude::*;
    use gtk::glib::VariantDict;

    fn addr(s: &str, p: &str) -> ItemAddress {
        ItemAddress { service: s.into(), path: p.into() }
    }

    #[test]
    fn address_forms() {
        assert_eq!(ItemAddress::parse(":1.34/org/ayatana/NotificationItem/systray", None), Some(addr(":1.34", "/org/ayatana/NotificationItem/systray")));
        assert_eq!(ItemAddress::parse("org.kde.StatusNotifierItem-7323-1/StatusNotifierItem", None), Some(addr("org.kde.StatusNotifierItem-7323-1", "/StatusNotifierItem")));
        assert_eq!(ItemAddress::parse("org.kde.StatusNotifierItem-7323-1", None), Some(addr("org.kde.StatusNotifierItem-7323-1", DEFAULT_ITEM_PATH)));
        assert_eq!(ItemAddress::parse(":1.32", None), Some(addr(":1.32", DEFAULT_ITEM_PATH)));
        assert_eq!(ItemAddress::parse("/org/ayatana/NotificationItem/x", Some(":1.9")), Some(addr(":1.9", "/org/ayatana/NotificationItem/x")));
        // display gives the watcher's spelling back
        assert_eq!(addr(":1.34", "/a/b").to_string(), ":1.34/a/b");
    }

    #[test]
    fn bad_addresses_rejected() {
        assert_eq!(ItemAddress::parse("/only/a/path", None), None);
        assert_eq!(ItemAddress::parse("", None), None);
        assert_eq!(ItemAddress::parse("nodots", None), None);
        assert_eq!(ItemAddress::parse(":1.5/bad//path", None), None);
        assert_eq!(ItemAddress::parse(":1.5/trailing/", None), None);
        assert_eq!(ItemAddress::parse("bad name/StatusNotifierItem", None), None);
    }

    #[test]
    fn pixmap_network_byte_order_becomes_rgba() {
        // 2x1: opaque red (A=ff R=ff G=00 B=00), half-transparent blue (A=80 R=00 G=00 B=ff)
        let p = Pixmap::from_argb32_be(2, 1, &[0xff, 0xff, 0x00, 0x00, 0x80, 0x00, 0x00, 0xff]).unwrap();
        assert_eq!((p.width, p.height), (2, 1));
        assert_eq!(p.rgba, vec![0xff, 0x00, 0x00, 0xff, 0x00, 0x00, 0xff, 0x80]);
        // the same through a Variant
        let v = (2i32, 1i32, vec![0xffu8, 0xff, 0, 0, 0x80, 0, 0, 0xff]).to_variant();
        assert_eq!(Pixmap::from_variant(&v), Some(p));
    }

    #[test]
    fn malformed_pixmaps_rejected() {
        assert_eq!(Pixmap::from_argb32_be(0, 1, &[]), None);
        assert_eq!(Pixmap::from_argb32_be(-2, -2, &[0; 16]), None);
        assert_eq!(Pixmap::from_argb32_be(2, 2, &[0; 15]), None);
        assert_eq!(Pixmap::from_argb32_be(2, 2, &[0; 17]), None);
        assert_eq!(Pixmap::from_argb32_be(MAX_PIXMAP_SIDE + 1, 1, &vec![0; (MAX_PIXMAP_SIDE as usize + 1) * 4]), None);
        assert_eq!(Pixmap::from_argb32_be(i32::MAX, i32::MAX, &[]), None);
        // wrong variant types
        assert_eq!(Pixmap::from_variant(&(1i32, 1i32).to_variant()), None);
        assert_eq!(Pixmap::from_variant(&"x".to_variant()), None);
        // an array keeps the good entries only
        let list = vec![(1i32, 1i32, vec![1u8, 2, 3, 4]), (2, 2, vec![0u8; 3]), (1, 1, vec![5u8, 6, 7, 8])].to_variant();
        let got = Pixmap::list_from_variant(&list);
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].rgba, vec![6, 7, 8, 5]);
        assert!(Pixmap::list_from_variant(&"x".to_variant()).is_empty());
    }

    fn square(side: u32) -> Pixmap {
        Pixmap { width: side, height: side, rgba: vec![0; (side * side * 4) as usize] }
    }

    #[test]
    fn best_pixmap_by_size() {
        let icon = Icon { name: String::new(), pixmaps: vec![square(16), square(48), square(22), square(32)] };
        assert_eq!(icon.best_pixmap(22).unwrap().width, 22);
        assert_eq!(icon.best_pixmap(24).unwrap().width, 32);
        assert_eq!(icon.best_pixmap(1).unwrap().width, 16);
        // nothing big enough: the largest
        assert_eq!(icon.best_pixmap(64).unwrap().width, 48);
        // non-square: the longer side counts
        let wide = Icon { name: String::new(), pixmaps: vec![Pixmap { width: 40, height: 20, rgba: vec![0; 40 * 20 * 4] }, square(24)] };
        assert_eq!(wide.best_pixmap(30).unwrap().width, 40);
        assert_eq!(Icon::default().best_pixmap(16), None);
    }

    const INK: Rgb = Rgb(0xcc, 0xff, 0xff);

    fn px(p: &Pixmap) -> Vec<[u8; 4]> {
        p.rgba.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
    }

    #[test]
    fn a_black_glyph_is_tinted_and_keeps_its_alpha() {
        // as SNI sends it: ARGB32 network byte order, so the pixels are A,R,G,B = (0,0,0,0) (255,0,0,0) (13,0,0,0)
        let p = Pixmap::from_argb32_be(3, 1, &[0, 0, 0, 0, 255, 0, 0, 0, 13, 0, 0, 0]).unwrap();
        let t = p.tinted_if_monochrome(INK).unwrap();
        assert_eq!(px(&t), vec![[0, 0, 0, 0], [0xcc, 0xff, 0xff, 255], [0xcc, 0xff, 0xff, 13]]);
        assert_eq!((t.width, t.height), (3, 1));
    }

    #[test]
    fn a_coloured_pixmap_is_never_touched() {
        let p = Pixmap { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255] };
        assert_eq!(p.tinted_if_monochrome(INK), None);
        // black glyph with one coloured badge pixel
        let q = Pixmap { width: 2, height: 1, rgba: vec![0, 0, 0, 255, 0, 200, 0, 255] };
        assert_eq!(q.tinted_if_monochrome(INK), None);
    }

    #[test]
    fn the_tolerance_edge() {
        let at = |v: u8| Pixmap { width: 2, height: 1, rgba: vec![0, 0, 0, 255, v, 0, 0, 255] };
        assert!(at(MONO_TOLERANCE).tinted_if_monochrome(INK).is_some(), "exactly the tolerance still counts as one colour");
        assert_eq!(at(MONO_TOLERANCE + 1).tinted_if_monochrome(INK), None, "one more does not");
        // a faint pixel's colour counts too (alpha > 0), even at alpha 1
        let faint = Pixmap { width: 2, height: 1, rgba: vec![0, 0, 0, 255, 200, 200, 200, 1] };
        assert_eq!(faint.tinted_if_monochrome(INK), None);
    }

    #[test]
    fn transparent_or_already_ink_pixmaps_are_left_alone() {
        assert_eq!(square(4).tinted_if_monochrome(INK), None, "all alpha 0: nothing to tint");
        let already = Pixmap { width: 1, height: 1, rgba: vec![0xcc, 0xff, 0xff, 200] };
        assert_eq!(already.tinted_if_monochrome(INK), None, "no change, so None");
    }

    #[test]
    fn only_pixmap_only_icons_are_tinted_by_the_icon() {
        let black = Pixmap { width: 1, height: 1, rgba: vec![0, 0, 0, 255] };
        let mut icon = Icon { name: String::new(), pixmaps: vec![black.clone()] };
        let got = icon.best_pixmap_tinted(16, INK).unwrap();
        assert!(matches!(got, Cow::Owned(_)));
        assert_eq!(px(&got), vec![[0xcc, 0xff, 0xff, 255]]);
        // an item with a name is a themed icon: the pixmap stays as sent
        icon.name = "some-icon".into();
        let got = icon.best_pixmap_tinted(16, INK).unwrap();
        assert!(matches!(got, Cow::Borrowed(_)));
        assert_eq!(*got, black);
        assert_eq!(Icon::default().best_pixmap_tinted(16, INK), None);
    }

    #[test]
    fn icon_sources() {
        let mut icon = Icon { name: "/tmp/systray_x".into(), pixmaps: vec![square(16)] };
        assert_eq!(icon.source(""), IconSource::File("/tmp/systray_x"));
        icon.name = "steam_tray_mono".into();
        assert_eq!(icon.source("/opt/icons"), IconSource::Themed { name: "steam_tray_mono", theme_path: Some("/opt/icons") });
        assert_eq!(icon.source(""), IconSource::Themed { name: "steam_tray_mono", theme_path: None });
        icon.name.clear();
        assert!(matches!(icon.source(""), IconSource::Pixmaps(p) if p.len() == 1));
        assert_eq!(Icon::default().source(""), IconSource::None);
    }

    fn get_all_reply(fill: impl FnOnce(&VariantDict)) -> Variant {
        let dict = VariantDict::new(None);
        fill(&dict);
        // `(a{sv})` as the GetAll method returns it (a Variant inside a Rust tuple would be boxed as `(v)`)
        Variant::tuple_from_iter([dict.end()])
    }

    #[test]
    fn item_from_get_all() {
        let path = Variant::parse(Some(VariantTy::OBJECT_PATH), "'/MenuBar'").unwrap();
        let tooltip = ("tip-icon", vec![(1i32, 1i32, vec![9u8, 1, 2, 3])], "Title", "<b>text</b>").to_variant();
        let reply = get_all_reply(|d| {
            d.insert_value("Id", &"vesktop".to_variant());
            d.insert_value("Category", &"Communications".to_variant());
            d.insert_value("Status", &"NeedsAttention".to_variant());
            d.insert_value("Title", &"Vesktop".to_variant());
            d.insert_value("IconName", &"".to_variant());
            d.insert_value("IconPixmap", &vec![(1i32, 1i32, vec![0xffu8, 1, 2, 3])].to_variant());
            d.insert_value("AttentionIconName", &"mail-unread".to_variant());
            d.insert_value("OverlayIconName", &"emblem".to_variant());
            d.insert_value("ToolTip", &tooltip);
            d.insert_value("ItemIsMenu", &true.to_variant());
            d.insert_value("Menu", &path);
            d.insert_value("WindowId", &7u32.to_variant());
            d.insert_value("XAyatanaLabel", &"ignored".to_variant());
        });
        let item = TrayItem::from_properties(&reply).unwrap();
        assert_eq!(item.id, "vesktop");
        assert_eq!(item.category, Category::Communications);
        assert_eq!(item.status, Status::NeedsAttention);
        assert_eq!(item.title, "Vesktop");
        assert_eq!(item.icon.pixmaps[0].rgba, vec![1, 2, 3, 0xff]);
        assert_eq!(item.attention.name, "mail-unread");
        assert_eq!(item.overlay.name, "emblem");
        assert_eq!(item.tooltip.title, "Title");
        assert_eq!(item.tooltip.text, "<b>text</b>");
        assert_eq!(item.tooltip.icon.name, "tip-icon");
        assert_eq!(item.tooltip.icon.pixmaps[0].rgba, vec![1, 2, 3, 9]);
        assert!(item.item_is_menu);
        assert_eq!(item.menu.as_deref(), Some("/MenuBar"));
        assert_eq!(item.window_id, 7);
        assert_eq!(item.current_icon().name, "mail-unread");
    }

    #[test]
    fn sparse_and_mistyped_items_use_defaults() {
        // like the tailscale (Ayatana) item on this machine: a file path as IconName, no pixmaps, no ItemIsMenu
        let reply = get_all_reply(|d| {
            d.insert_value("Id", &"systray".to_variant());
            d.insert_value("IconName", &"/tmp/systray_lkUVuf".to_variant());
            d.insert_value("Status", &42i32.to_variant()); // wrong type
            d.insert_value("ToolTip", &"not a struct".to_variant()); // wrong type
            d.insert_value("IconPixmap", &"nope".to_variant()); // wrong type
            d.insert_value("Menu", &Variant::parse(Some(VariantTy::OBJECT_PATH), "'/'").unwrap());
        });
        let item = TrayItem::from_properties(&reply).unwrap();
        assert_eq!(item.id, "systray");
        assert_eq!(item.status, Status::Active);
        assert_eq!(item.tooltip, ToolTip::default());
        assert!(item.icon.pixmaps.is_empty());
        assert_eq!(item.icon.source(&item.icon_theme_path), IconSource::File("/tmp/systray_lkUVuf"));
        assert_eq!(item.menu, None);
        assert!(!item.item_is_menu);
        // the bare a{sv} works too; anything else is no item
        assert!(TrayItem::from_properties(&reply.child_value(0)).is_some());
        assert_eq!(TrayItem::from_properties(&"x".to_variant()), None);
        assert_eq!(TrayItem::from_properties(&(1i32,).to_variant()), None);
    }

    #[test]
    fn signals_map_to_groups_and_changes_are_found() {
        assert_eq!(PropGroup::for_signal("NewIcon"), Some(PropGroup::Icon));
        assert_eq!(PropGroup::for_signal("NewIconThemePath"), Some(PropGroup::Icon));
        assert_eq!(PropGroup::for_signal("NewStatus"), Some(PropGroup::Status));
        assert_eq!(PropGroup::for_signal("NewToolTip"), Some(PropGroup::ToolTip));
        assert_eq!(PropGroup::for_signal("NewMenu"), Some(PropGroup::Menu));
        assert_eq!(PropGroup::for_signal("XAyatanaNewLabel"), None);
        assert!(PropGroup::Icon.properties().contains(&"IconPixmap"));

        let a = TrayItem { title: "a".into(), ..Default::default() };
        let mut b = a.clone();
        assert!(a.changed_groups(&b).is_empty());
        b.title = "b".into();
        b.status = Status::Passive;
        b.icon.name = "x".into();
        let changed = a.changed_groups(&b);
        assert_eq!(changed.iter().collect::<Vec<_>>(), vec![PropGroup::Title, PropGroup::Status, PropGroup::Icon]);
        assert!(!changed.contains(PropGroup::Menu));
        // apply_property(None) resets
        b.apply_property("Title", None);
        assert_eq!(b.title, "");
    }
}
