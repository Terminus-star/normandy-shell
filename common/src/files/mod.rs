//! The client side of `io.github.terminus_star.NormandyFiles` (plan docs/plan-desktop-layer.md D8): the rows `GetItems` returns, the
//! `OpenFolder` options, and the choice between the KIO helper and the read-only gio listing. Pure data code (no bus calls
//! here), so any frontend can reuse it; the desktop's `source/kio.rs` does the calling.

use gtk::glib;

pub const SERVICE: &str = "io.github.terminus_star.NormandyFiles";
pub const PATH: &str = "/io/github/terminus_star/NormandyFiles";
pub const INTERFACE: &str = "io.github.terminus_star.NormandyFiles";

/// Which listing the desktop uses (`desktop.conf [General] backend`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Auto,
    Kio,
    Gio,
}

/// What to use now: `Auto` takes the helper as soon as it answered `Version`, else gio; `Kio` insists on the helper
/// (gio while it is not there yet, so the desktop is never empty); `Gio` never talks to it.
pub fn select_backend(pref: Backend, helper_answers: bool) -> Backend {
    match pref {
        Backend::Gio => Backend::Gio,
        Backend::Auto | Backend::Kio => {
            if helper_answers {
                Backend::Kio
            } else {
                Backend::Gio
            }
        }
    }
}

/// One row of `GetItems` (research: docs/plan-desktop-layer.md 2.3). Missing or mistyped keys are the type's default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileRow {
    pub name: String,
    pub url: String,
    pub local_url: String,
    pub display: String,
    pub icon: String,
    pub generic_icon: String,
    pub mime: String,
    pub link_target: String,
    pub thumb: String,
    pub overlays: Vec<String>,
    pub is_dir: bool,
    pub is_link: bool,
    pub is_hidden: bool,
    pub is_desktop_file: bool,
    pub can_rename: bool,
    pub can_trash: bool,
    pub can_delete: bool,
    pub mtime: i64,
    pub size: u64,
    pub order: i32,
}

impl FileRow {
    /// From one `a{sv}` dictionary. None when it is not a dictionary or has no `name`.
    pub fn from_dict(v: &glib::Variant) -> Option<Self> {
        if !v.is_type(glib::VariantTy::VARDICT) {
            return None;
        }
        let d = glib::VariantDict::new(Some(v));
        let s = |k: &str| d.lookup::<String>(k).ok().flatten().unwrap_or_default();
        let b = |k: &str| d.lookup::<bool>(k).ok().flatten().unwrap_or(false);
        let row = Self {
            name: s("name"),
            url: s("url"),
            local_url: s("local_url"),
            display: s("display"),
            icon: s("icon"),
            generic_icon: s("generic_icon"),
            mime: s("mime"),
            link_target: s("link_target"),
            thumb: s("thumb"),
            overlays: d.lookup::<Vec<String>>("overlays").ok().flatten().unwrap_or_default(),
            is_dir: b("is_dir"),
            is_link: b("is_link"),
            is_hidden: b("is_hidden"),
            is_desktop_file: b("is_desktop_file"),
            can_rename: b("can_rename"),
            can_trash: b("can_trash"),
            can_delete: b("can_delete"),
            mtime: d.lookup::<i64>("mtime").ok().flatten().unwrap_or(0),
            size: d.lookup::<u64>("size").ok().flatten().unwrap_or(0),
            order: d.lookup::<i32>("order").ok().flatten().unwrap_or(0),
        };
        (!row.name.is_empty()).then_some(row)
    }
}

/// The rows of an `aa{sv}` variant (the reply's first child). Rows without a name are skipped.
pub fn list_from_variant(v: &glib::Variant) -> Vec<FileRow> {
    v.iter().filter_map(|row| FileRow::from_dict(&row)).collect()
}

/// `OpenFolder` options (`a{sv}`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenOptions {
    pub show_hidden: bool,
    pub previews: bool,
    pub preview_plugins: Vec<String>,
    /// Icon px x 2 x the output scale.
    pub thumb_px: i32,
    /// -1 manual, else a KDirModel column.
    pub sort_mode: i32,
    pub sort_desc: bool,
    pub dirs_first: bool,
}

impl OpenOptions {
    pub fn to_variant(&self) -> glib::Variant {
        let d = glib::VariantDict::new(None);
        d.insert("show_hidden", self.show_hidden);
        d.insert("previews", self.previews);
        d.insert("preview_plugins", self.preview_plugins.clone());
        d.insert("thumb_px", self.thumb_px);
        d.insert("sort_mode", self.sort_mode);
        d.insert("sort_desc", self.sort_desc);
        d.insert("dirs_first", self.dirs_first);
        d.end()
    }
}

/// The `Renamed` signal's flat list (`old1, new1, old2, new2 ...`) as pairs; a dangling last name is dropped.
pub fn rename_pairs(flat: &[String]) -> Vec<(String, String)> {
    flat.as_chunks::<2>().0.iter().map(|[old, new]| (old.clone(), new.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glib::prelude::*;

    fn dict(entries: &[(&str, glib::Variant)]) -> glib::Variant {
        let d = glib::VariantDict::new(None);
        for (k, v) in entries {
            d.insert_value(k, v);
        }
        d.end()
    }

    #[test]
    fn a_full_row_parses() {
        let v = dict(&[
            ("name", "a.txt".to_variant()),
            ("display", "A".to_variant()),
            ("icon", "text-plain".to_variant()),
            ("overlays", vec!["emblem-symbolic-link".to_string()].to_variant()),
            ("is_dir", false.to_variant()),
            ("mtime", 1700000000i64.to_variant()),
            ("size", 12u64.to_variant()),
            ("order", 3i32.to_variant()),
        ]);
        let r = FileRow::from_dict(&v).unwrap();
        assert_eq!((r.name.as_str(), r.display.as_str(), r.icon.as_str()), ("a.txt", "A", "text-plain"));
        assert_eq!(r.overlays, ["emblem-symbolic-link"]);
        assert_eq!((r.mtime, r.size, r.order), (1700000000, 12, 3));
    }

    #[test]
    fn missing_and_mistyped_keys_are_defaults() {
        // `size` sent as a string, `is_dir` as an int: both fall back, the name still counts
        let v = dict(&[("name", "x".to_variant()), ("size", "big".to_variant()), ("is_dir", 1i32.to_variant())]);
        let r = FileRow::from_dict(&v).unwrap();
        assert_eq!((r.size, r.is_dir, r.display.as_str()), (0, false, ""));
        // no name: no row; not a dictionary: no row
        assert!(FileRow::from_dict(&dict(&[("display", "x".to_variant())])).is_none());
        assert!(FileRow::from_dict(&"x".to_variant()).is_none());
    }

    #[test]
    fn a_list_skips_bad_rows() {
        let rows = glib::Variant::array_from_iter_with_type(
            glib::VariantTy::VARDICT,
            [dict(&[("name", "a".to_variant())]), dict(&[("display", "nameless".to_variant())]), dict(&[("name", "b".to_variant())])],
        );
        let list = list_from_variant(&rows);
        assert_eq!(list.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn backend_selection_table() {
        use Backend::*;
        for (pref, answers, want) in [(Auto, true, Kio), (Auto, false, Gio), (Kio, true, Kio), (Kio, false, Gio), (Gio, true, Gio), (Gio, false, Gio)] {
            assert_eq!(select_backend(pref, answers), want, "{pref:?} {answers}");
        }
    }

    #[test]
    fn renames_come_as_pairs() {
        let flat: Vec<String> = ["a", "b", "c", "d", "dangling"].iter().map(|s| s.to_string()).collect();
        assert_eq!(rename_pairs(&flat), [("a".to_string(), "b".to_string()), ("c".to_string(), "d".to_string())]);
    }

    #[test]
    fn options_round_trip_through_a_dict() {
        let o = OpenOptions { show_hidden: true, previews: true, thumb_px: 128, sort_mode: 2, dirs_first: true, ..Default::default() };
        let d = glib::VariantDict::new(Some(&o.to_variant()));
        assert_eq!(d.lookup::<i32>("thumb_px").unwrap(), Some(128));
        assert_eq!(d.lookup::<bool>("show_hidden").unwrap(), Some(true));
        assert_eq!(d.lookup::<i32>("sort_mode").unwrap(), Some(2));
    }
}
