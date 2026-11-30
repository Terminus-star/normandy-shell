//! Icons from the named icon theme, cut to the pixel size asked for and kept: moved out of `launcher/src/view.rs`
//! (`Icons`, `with_kde_fallbacks`, `icon_device_px`) so the launcher and the desktop layer share them (plan
//! docs/plan-desktop-layer.md D4), plus `Icons::chain` for lists of names (the desktop's file icons).
//!
//! One decoded-icon cache per process (owner, 2026-11-29): every module of a process asks `shared` for the same
//! `Rc<Icons>`. Separate processes still share the icon files and the theme index through the page cache.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gdk_pixbuf::Pixbuf;
use gtk::prelude::*;

/// The device px an icon `logical` px wide is cut at: the size half of the icon cache's key. The drawing and the opening's
/// list of visible icons (`warm::visible_wants` in the launcher) both use it, so they ask for the same cache entries.
pub fn icon_device_px(logical: f64, scale: f64) -> i32 {
    (logical * scale).round() as i32
}

/// Icons from one named icon theme, cut to the pixel size asked for and kept.
pub struct Icons {
    theme: gtk::IconTheme,
    name: RefCell<String>,
    cache: RefCell<HashMap<(String, i32), Option<Pixbuf>>>,
    /// While true, a tile / card / result icon that is not in the cache yet is NOT decoded by the drawing: it is drawn
    /// without its icon and nothing is cached for it (a cached None would mean "this icon does not exist"). The launcher's
    /// opening sets it after `idle = trim` dropped the pixbufs, and decodes the visible icons a few per frame itself
    /// (`warm.rs`). Only `pixbuf_of` honours it; `named` and `chain` always decode.
    defer: Cell<bool>,
}

thread_local! {
    static SHARED: RefCell<Option<Rc<Icons>>> = const { RefCell::new(None) };
}

/// The process's one `Icons` (created on the first call; GTK must be initialised). A later call with another theme name
/// reloads it onto that theme, so every module sees the same theme.
pub fn shared(theme_name: &str) -> Rc<Icons> {
    SHARED.with(|s| {
        let mut slot = s.borrow_mut();
        if let Some(icons) = slot.as_ref() {
            if *icons.name.borrow() != theme_name {
                icons.reload(theme_name);
            }
            return icons.clone();
        }
        let icons = Rc::new(Icons::new(theme_name));
        *slot = Some(icons.clone());
        icons
    })
}

impl Icons {
    pub fn new(theme_name: &str) -> Self {
        // Named right away: asking a new, unnamed IconTheme for its name crashes in the gtk4-rs binding (see
        // panel/src/bar.rs), so the name is only ever set, never read back from the theme.
        let theme = gtk::IconTheme::new();
        theme.set_theme_name(Some(theme_name));
        Self { theme, name: RefCell::new(theme_name.to_string()), cache: RefCell::new(HashMap::new()), defer: Cell::new(false) }
    }

    /// Defers (true) or allows again (false) the decoding of missing tile / card / result icons by the drawing (`defer`).
    pub fn set_defer(&self, on: bool) {
        self.defer.set(on);
    }

    pub fn deferring(&self) -> bool {
        self.defer.get()
    }

    /// Whether the icon cached as `icon_key` at `px` device px has been looked up already (found or not).
    pub fn has(&self, icon_key: &str, px: i32) -> bool {
        self.cache.borrow().contains_key(&(icon_key.to_string(), px))
    }

    /// How many (icon, size) entries the cache holds (the log, the tests).
    pub fn cached(&self) -> usize {
        self.cache.borrow().len()
    }

    /// Starts over with `theme_name` (the same or a switched theme): the pixbufs cut so far are dropped, and the SAME
    /// `gtk::IconTheme` forgets the themes it has read, so the next lookup reads the theme folders again (a changed, new or
    /// removed icon file shows). Not a new `gtk::IconTheme`: GTK 4.24 keeps the index of a theme a finalized IconTheme had
    /// read (about 14 MiB for YAMIS-Citadel + Papirus-Dark, which have no icon-theme.cache), so every reload made that way
    /// leaked it (scratch/launcher-live, 2026-11-21: `reload_parts_growth`). Setting the search path, even to the same
    /// folders, is what makes GTK drop the loaded themes (its `do_theme_change`); that path frees them.
    /// Takes `&self` (it was `&mut self` in the launcher) so the shared `Rc<Icons>` can be reloaded.
    pub fn reload(&self, theme_name: &str) {
        self.cache.borrow_mut().clear();
        *self.name.borrow_mut() = theme_name.to_string();
        self.theme.set_theme_name(Some(theme_name));
        let path = self.theme.search_path();
        let path: Vec<&std::path::Path> = path.iter().map(|p| p.as_path()).collect();
        self.theme.set_search_path(&path);
    }

    /// Drops the decoded pixbufs only (`idle = trim`): the `gtk::IconTheme` keeps the theme index it has read, so the
    /// next lookup does not read the theme folders again (with no icon-theme.cache, as here, that is one 150 - 230 ms step,
    /// measured by the launcher's `warm_costs`). `reload` drops both.
    pub fn drop_pixels(&self) {
        self.cache.borrow_mut().clear();
    }

    /// `named` for the tests (the reload test looks one icon up).
    pub fn named_for_test(&self, name: &str, px: i32) -> Option<Pixbuf> {
        self.named(&[name], px)
    }

    /// The icon theme and the pixbufs cut so far (for the tests that check a dropped `Icons` frees them).
    pub fn parts_for_test(&self) -> (gtk::IconTheme, Vec<Pixbuf>) {
        (self.theme.clone(), self.cache.borrow().values().flatten().cloned().collect())
    }

    /// The file `icon` resolves to at 48 px, with or without KDE's dash fallbacks (for the check that lists what they change).
    pub fn resolved_path(&self, icon: &gtk::gio::Icon, kde_fallbacks: bool) -> Option<std::path::PathBuf> {
        let icon = if kde_fallbacks { with_kde_fallbacks(icon) } else { icon.clone() };
        let paintable = self.theme.lookup_by_gicon(&icon, 48, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
        paintable.file().and_then(|f| f.path())
    }

    /// The first of `names` the theme has, cut to `px` x `px` device pixels (None when the theme has none of them).
    /// `has_icon` is checked first because `lookup_icon` hands back the "image-missing" fallback for an unknown name.
    pub fn named(&self, names: &[&str], px: i32) -> Option<Pixbuf> {
        let key = (names.join("|"), px);
        if let Some(hit) = self.cache.borrow().get(&key) {
            return hit.clone();
        }
        let loaded = names.iter().find(|n| self.theme.has_icon(n)).and_then(|n| {
            let paintable = self.theme.lookup_icon(n, &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
            paintable.file().and_then(|f| f.path()).and_then(|p| Pixbuf::from_file_at_size(p, px, px).ok())
        });
        self.cache.borrow_mut().insert(key, loaded.clone());
        loaded
    }

    /// The icon `icon` (serialised as `icon_key`, the cache key) cut to `px` device pixels; the generic executable icon
    /// when there is none. Honours `defer`.
    pub fn pixbuf_of(&self, icon: &Option<gtk::gio::Icon>, icon_key: &str, px: i32) -> Option<Pixbuf> {
        let key = (icon_key.to_string(), px);
        if let Some(hit) = self.cache.borrow().get(&key) {
            return hit.clone();
        }
        if self.defer.get() {
            return None;
        }
        self.load(icon, icon_key, px)
    }

    /// Looks `icon` up in the theme, decodes it at `px` and caches the result (None too: the theme has no such icon).
    pub fn load(&self, icon: &Option<gtk::gio::Icon>, icon_key: &str, px: i32) -> Option<Pixbuf> {
        let key = (icon_key.to_string(), px);
        let paintable = match icon {
            Some(icon) => self.theme.lookup_by_gicon(&with_kde_fallbacks(icon), px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty()),
            None => self.theme.lookup_icon("application-x-executable", &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty()),
        };
        let loaded = paintable.file().and_then(|f| f.path()).and_then(|p| Pixbuf::from_file_at_size(p, px, px).ok());
        self.cache.borrow_mut().insert(key, loaded.clone());
        loaded
    }

    /// The icon for a list of names, most specific first (what the desktop gets from a file: its own icon, then the MIME
    /// type's generic one). Each name is tried with KDE's dash fallback (`jetbrains-clion-6a56` then `jetbrains-clion`),
    /// all of them within one theme before the next inherited theme (GTK's `lookup_by_gicon` order, which is KIconLoader's);
    /// `unknown` is always the last resort. A name that is an absolute path is loaded as an image file (an `Icon=/x/y.png`),
    /// and tried in its place in the list. Cached by the whole list and `px`; None only when even `unknown` is missing.
    pub fn chain(&self, names: &[String], px: i32) -> Option<Pixbuf> {
        let key = (format!("chain:{}", names.join("|")), px);
        if let Some(hit) = self.cache.borrow().get(&key) {
            return hit.clone();
        }
        let mut loaded = None;
        let mut run: Vec<&str> = Vec::new();
        let candidates = chain_candidates(names);
        // a file path ends the themed run before it: the names before it get their theme lookup first
        for n in &candidates {
            if n.starts_with('/') {
                loaded = self.lookup_names(&run, px).or_else(|| Pixbuf::from_file_at_size(n, px, px).ok());
                run.clear();
                if loaded.is_some() {
                    break;
                }
            } else {
                run.push(n);
            }
        }
        if loaded.is_none() {
            loaded = self.lookup_names(&run, px);
        }
        self.cache.borrow_mut().insert(key, loaded.clone());
        loaded
    }

    /// `names` (already expanded) as one themed icon: GTK tries every name in a theme before the next theme.
    fn lookup_names(&self, names: &[&str], px: i32) -> Option<Pixbuf> {
        if names.is_empty() {
            return None;
        }
        let icon = gtk::gio::ThemedIcon::from_names(names);
        let paintable = self.theme.lookup_by_gicon(&icon, px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
        paintable.file().and_then(|f| f.path()).and_then(|p| Pixbuf::from_file_at_size(p, px, px).ok())
    }
}

/// KDE's icon-name fallback (KIconLoader, and `with_kde_fallbacks`): the name, then the name with its last `-part` cut
/// off, again and again: `jetbrains-clion-6a56` -> `jetbrains-clion` -> `jetbrains`.
pub fn kde_fallback_names(name: &str) -> Vec<String> {
    let mut names = vec![name.to_string()];
    let mut rest = name;
    while let Some(cut) = rest.rfind('-') {
        rest = &rest[..cut];
        if rest.is_empty() {
            break;
        }
        names.push(rest.to_string());
    }
    names
}

/// The flat list `Icons::chain` looks up: for each given name its KDE dash cuts (absolute paths as they are), the
/// whole list de-duplicated in order, and `unknown` last. Pure, so it is unit-tested without a display.
pub fn chain_candidates(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |n: String| {
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    };
    for name in names {
        if name.starts_with('/') {
            add(name.clone());
        } else {
            kde_fallback_names(name).into_iter().filter(|n| n != "unknown").for_each(&mut add);
        }
    }
    add("unknown".to_string());
    out
}

/// A themed icon looked up the way KDE's KIconLoader does it (what Kickoff and KMenuEdit show): within EACH theme of the
/// chain, the name and then the name with its last `-part` cut off, again and again (`jetbrains-clion-6a56…-07fa` …
/// `jetbrains-clion` … `jetbrains`), before the next inherited theme and hicolor last. GTK does the same with a ThemedIcon
/// "with default fallbacks" (GTK 4 tries every name of the icon in a theme before going to the next theme). Without it,
/// JetBrains Toolbox's `Icon=jetbrains-clion-<uuid>` fell through to its own hicolor SVG while KDE showed the theme's
/// jetbrains-clion (owner, 2026-11-21). Not a guess of ours: KDE's rule, so the launcher shows what Kickoff shows.
/// Icons that are not themed names (a file, bytes) are returned as they are.
pub fn with_kde_fallbacks(icon: &gtk::gio::Icon) -> gtk::gio::Icon {
    let Some(themed) = icon.downcast_ref::<gtk::gio::ThemedIcon>() else { return icon.clone() };
    let names: Vec<String> = themed.names().iter().map(|n| n.to_string()).collect();
    let Some(first) = names.first() else { return icon.clone() };
    let expanded = gtk::gio::ThemedIcon::with_default_fallbacks(first);
    // any further names the icon already had stay after the first name's fallbacks
    for name in names.iter().skip(1) {
        expanded.append_name(name);
    }
    expanded.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn kde_fallbacks_cut_dash_parts() {
        assert_eq!(kde_fallback_names("jetbrains-clion-6a56"), ["jetbrains-clion-6a56", "jetbrains-clion", "jetbrains"]);
        assert_eq!(kde_fallback_names("steam"), ["steam"]);
        assert_eq!(kde_fallback_names("-x"), ["-x"]);
    }

    #[test]
    fn icons_chain_order() {
        // the specific name's KDE cuts come before the generic one, `unknown` is last, nothing twice
        let c = chain_candidates(&v(&["application-x-foo-bar", "application-x-generic", "unknown"]));
        assert_eq!(c, ["application-x-foo-bar", "application-x-foo", "application-x", "application", "application-x-generic", "unknown"]);
        // `unknown` is added when the list lacks it
        assert_eq!(chain_candidates(&v(&["folder"])), ["folder", "unknown"]);
        assert_eq!(chain_candidates(&[]), ["unknown"]);
        // an absolute path keeps its place and is not cut
        let c = chain_candidates(&v(&["/home/u/my-pic.png", "text-x-generic"]));
        assert_eq!(c, ["/home/u/my-pic.png", "text-x-generic", "text-x", "text", "unknown"]);
    }
}
