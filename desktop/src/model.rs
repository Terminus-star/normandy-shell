//! What every backend hands to the rest of the desktop: the item, the change callback and the `Source` trait. Icons are
//! NAMES only (no GTK here, so the headless mode needs no display); the drawing code resolves them.

use std::any::Any;
use std::path::Path;

/// One icon on the desktop.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// What the label says (`Name=` for launchers, else the file's display name).
    pub name: String,
    /// The file's name inside the folder: the key the position store uses.
    pub file_name: String,
    /// Absolute path.
    pub path: String,
    /// Icon names to try in order (theme names, or an absolute image path first, from `Icon=/x/y.png`): the most specific
    /// first, then the generic ones gio knows (`text-x-generic`), always ending in `unknown`, so there is never no icon.
    pub icons: Vec<String>,
    /// A valid cached thumbnail, if any.
    pub thumb: Option<String>,
    /// A folder (sorts first with `sortDirsFirst`, takes drops in D11).
    pub is_dir: bool,
    /// A symbolic link (drawn in italics, gets the link overlay).
    pub is_link: bool,
    /// Shown dimmed (a hidden file, with `showHiddenFiles` on).
    pub is_hidden: bool,
    /// Size in bytes and modification time (seconds), for the Size and Modified sort modes.
    pub size: u64,
    pub mtime: u64,
    /// Overlay icon names for the corners (`KFileItem::overlays()` with the KIO backend, D8; the gio backend fills the link one).
    pub overlays: Vec<String>,
}

impl Item {
    /// The most specific icon name: the one the headless JSON prints (the contract of `icon` is one string).
    pub fn icon(&self) -> &str {
        self.icons.first().map(String::as_str).unwrap_or("unknown")
    }
}

/// What a change hands out: the new list and the renames (old file name, new file name) seen since the last change.
pub type OnChange = Box<dyn Fn(&[Item], &[(String, String)])>;

/// Where the items come from. `open` calls `on_change` with the first list at once and after every change; the returned
/// handle keeps the updates alive (drop it to stop). Today only the gio backend exists (source/gio.rs); the KIO helper
/// of the plan (D8) will be a second implementation.
pub trait Source {
    fn open(&self, folder: &Path, on_change: OnChange) -> Box<dyn Any>;
}

// KDE's icon-name fallback (jetbrains-clion-6a56 -> jetbrains-clion -> jetbrains) now lives in `common::icons` (D4).
pub use normandy_common::icons::kde_fallback_names;

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gio;

    #[test]
    fn kde_fallbacks_cut_dash_parts() {
        assert_eq!(kde_fallback_names("jetbrains-clion-6a56"), ["jetbrains-clion-6a56", "jetbrains-clion", "jetbrains"]);
        assert_eq!(kde_fallback_names("steam"), ["steam"]);
        assert_eq!(kde_fallback_names("-x"), ["-x"]);
        // the same non-symbolic names GIO's "default fallbacks" make (the launcher's with_kde_fallbacks uses those)
        let gio_names: Vec<String> = gio::ThemedIcon::with_default_fallbacks("text-x-python")
            .names()
            .iter()
            .map(|n| n.to_string())
            .filter(|n| !n.ends_with("-symbolic"))
            .collect();
        assert_eq!(kde_fallback_names("text-x-python"), gio_names);
    }
}
