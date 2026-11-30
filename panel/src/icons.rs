//! The bar's icons: KDE's icon theme (System Settings > Icons) in the bar's own `gtk::IconTheme` object, so the HUD's
//! other windows are not affected, and a cache of the rendered pixbufs by name and pixel size.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::gdk_pixbuf::Pixbuf;
use gtk::prelude::*;

pub struct IconCache {
    /// The bar's own icon theme object, set to KDE's icon theme.
    theme: gtk::IconTheme,
    /// Icon name + pixel size -> the icon from the current icon theme (None: the theme has no such icon).
    icons: RefCell<HashMap<(String, i32), Option<Pixbuf>>>,
}

impl IconCache {
    pub fn new(theme_name: &str) -> Self {
        // Named right away: asking a new, unnamed IconTheme for its name crashes in the gtk4-rs binding (GTK returns
        // NULL where the binding expects a string), so the name is never read back; the caller compares names itself.
        let theme = gtk::IconTheme::new();
        theme.set_theme_name(Some(theme_name));
        Self { theme, icons: RefCell::new(HashMap::new()) }
    }

    /// Switches to another icon theme and forgets every cached icon.
    pub fn set_theme(&self, theme_name: &str) {
        self.theme.set_theme_name(Some(theme_name));
        self.icons.borrow_mut().clear();
    }

    /// `name` from KDE's icon theme (System Settings > Icons; YAMIS-Citadel here, inherited themes included, the same
    /// lookup Plasma's tray does), rendered at `px` device pixels. Cached.
    pub fn get(&self, name: &str, px: i32) -> Option<Pixbuf> {
        let key = (name.to_string(), px);
        if let Some(hit) = self.icons.borrow().get(&key) {
            return hit.clone();
        }
        let theme = &self.theme;
        let loaded = (|| {
            if !theme.has_icon(name) {
                return None;
            }
            let paintable = theme.lookup_icon(name, &[], px, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty());
            let path = paintable.file()?.path()?;
            Pixbuf::from_file_at_size(path, px, px).ok()
        })();
        self.icons.borrow_mut().insert(key, loaded.clone());
        loaded
    }

    /// An icon file (a window's own pixmap, `Task::icon_path`) rendered at `px` device pixels. Cached.
    pub fn get_file(&self, path: &str, px: i32) -> Option<Pixbuf> {
        let key = (format!("file:{path}"), px);
        if let Some(hit) = self.icons.borrow().get(&key) {
            return hit.clone();
        }
        let loaded = Pixbuf::from_file_at_size(path, px, px).ok();
        self.icons.borrow_mut().insert(key, loaded.clone());
        loaded
    }
}
