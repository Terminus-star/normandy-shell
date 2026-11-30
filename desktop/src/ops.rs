//! File operations and drag-and-drop glue (plan D10, D11). The pure parts are here and unit-tested: the clipboard formats
//! Dolphin and KIO use (and their decoding), the map that puts newly created items at the drop cell, and what a drop
//! means. `FilesClient` is the thin D-Bus caller of `io.github.terminus_star.NormandyFiles` (the helper does the real work; in gio
//! mode there is no client and every operation says "file service not running", D19).

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::gio::{self, prelude::*};
use gtk::glib;
use normandy_common::files;

use crate::store::Pos;

pub const MIME_URI_LIST: &str = "text/uri-list";
pub const MIME_KDE_URILIST: &str = "application/x-kde4-urilist";
pub const MIME_CUT: &str = "application/x-kde-cutselection";
pub const MIME_GNOME: &str = "x-special/gnome-copied-files";
pub const MIME_PLAIN: &str = "text/plain";
/// The task manager's drag of a window's launcher (a URL).
pub const MIME_TASK_URL: &str = "text/x-orgkdeplasmataskmanager_taskurl";

/// The clipboard content for `local` (most-local `file://` URLs, for GTK file managers and plain consumers) and `kde`
/// (the `desktop:/` URLs, for KIO): every format, as (mime type, bytes). With `cut` the KDE cut marker is `1`; with
/// `gnome` (D15) also `x-special/gnome-copied-files` (`cut` or `copy`, then the URLs, newline separated).
pub fn clipboard_formats(local: &[String], kde: &[String], cut: bool, gnome: bool) -> Vec<(String, Vec<u8>)> {
    let list = |urls: &[String]| urls.iter().map(|u| format!("{u}\r\n")).collect::<String>().into_bytes();
    let mut out = vec![
        (MIME_URI_LIST.to_string(), list(local)),
        (MIME_KDE_URILIST.to_string(), list(kde)),
        (MIME_PLAIN.to_string(), local.join("\n").into_bytes()),
    ];
    if cut {
        out.push((MIME_CUT.to_string(), b"1".to_vec()));
    }
    if gnome {
        let verb = if cut { "cut" } else { "copy" };
        out.push((MIME_GNOME.to_string(), format!("{verb}\n{}", local.join("\n")).into_bytes()));
    }
    out
}

/// What a paste finds: the URLs and whether it is a cut. Prefers `text/uri-list`, then the gnome format; comments and
/// blank lines of a uri-list are skipped. None when no usable URL is there.
pub fn parse_clipboard(get: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<(Vec<String>, bool)> {
    let text = |mime: &str| get(mime).map(|b| String::from_utf8_lossy(&b).into_owned());
    let urls = |t: &str| -> Vec<String> { t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect() };
    if let Some(list) = text(MIME_URI_LIST).map(|t| urls(&t)).filter(|l| !l.is_empty()) {
        let cut = get(MIME_CUT).is_some_and(|b| b.first() == Some(&b'1')) || text(MIME_GNOME).is_some_and(|t| t.starts_with("cut\n"));
        return Some((list, cut));
    }
    let gnome = text(MIME_GNOME)?;
    let (verb, rest) = gnome.split_once('\n')?;
    let list = urls(rest);
    (!list.is_empty() && (verb == "cut" || verb == "copy")).then_some((list, verb == "cut"))
}

/// Places for items a job is about to create: the cell of the paste or drop, kept by job id until `ItemsCreated` arrives
/// (Plasma's `m_dropTargetPositions`). Several items fan out to the following cells in reading order of `cols` columns.
#[derive(Default)]
pub struct Pending {
    map: RefCell<HashMap<String, Pos>>,
}

impl Pending {
    pub fn expect(&self, job: &str, at: Pos) {
        self.map.borrow_mut().insert(job.to_string(), at);
    }

    /// The places for `count` created items of `job` (None when this job was not ours or already answered).
    pub fn take(&self, job: &str, count: usize, cols: i32) -> Option<Vec<Pos>> {
        let (c, r) = self.map.borrow_mut().remove(job)?;
        let cols = cols.max(1);
        Some((0..count as i32).map(|i| ((c + (i % cols) as f64).min((cols - 1) as f64), r + (i / cols) as f64)).collect())
    }
}

/// What dropping something means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropMeaning {
    /// Our own icons dropped on empty space or their own cell: move them (positions).
    MovePosition,
    /// Files dropped onto a folder (or the trash) icon: KIO's drop menu with that folder as the destination.
    IntoFolder,
    /// Files dropped on the desktop itself: KIO's drop menu with the desktop folder.
    OntoDesktop,
    /// Files dropped on a launcher (`.desktop`): open them with it.
    OpenWith,
    /// A drop that does nothing (onto a plain file).
    Ignore,
}

/// What kind of item is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Empty,
    Folder,
    Launcher,
    File,
}

/// `source_inside`: the drag started on this desktop. Inside: empty space moves; a folder or launcher still takes the
/// drop (dragging a file onto a folder moves it into it). Outside: every target as above.
pub fn drop_meaning(source_inside: bool, target: Target) -> DropMeaning {
    match (source_inside, target) {
        (true, Target::Empty) => DropMeaning::MovePosition,
        (false, Target::Empty) => DropMeaning::OntoDesktop,
        (_, Target::Folder) => DropMeaning::IntoFolder,
        (_, Target::Launcher) => DropMeaning::OpenWith,
        (true, Target::File) => DropMeaning::MovePosition,
        (false, Target::File) => DropMeaning::Ignore,
    }
}

/// The D-Bus caller of the files helper. Every call is asynchronous and its failure only logged.
pub struct FilesClient {
    conn: gio::DBusConnection,
}

impl FilesClient {
    pub fn new() -> Option<Self> {
        Some(Self { conn: gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()? })
    }

    /// Calls `method` with `args` (a tuple variant); `done` gets the reply or None.
    pub fn call(&self, method: &str, args: glib::Variant, done: impl FnOnce(Option<glib::Variant>) + 'static) {
        let name = method.to_string();
        self.conn.call(Some(files::SERVICE), files::PATH, files::INTERFACE, method, Some(&args), None, gio::DBusCallFlags::NONE, 30_000, gio::Cancellable::NONE, move |r| match r {
            Ok(v) => done(Some(v)),
            Err(e) => {
                eprintln!("normandy-desktop: files helper: {name} failed: {e}");
                done(None);
            }
        });
    }

    pub fn open(&self, urls: &[String], token: &str) {
        self.call("Open", glib::Variant::tuple_from_iter(["desktop".to_variant(), urls.to_variant(), token.to_variant()]), |_| {});
    }

    pub fn simple(&self, method: &str, urls: &[String]) {
        self.call(method, glib::Variant::tuple_from_iter(["desktop".to_variant(), urls.to_variant()]), |_| {});
    }

    pub fn paste(&self, urls: &[String], cut: bool, dest: &str, done: impl FnOnce(Option<String>) + 'static) {
        let args = glib::Variant::tuple_from_iter(["desktop".to_variant(), urls.to_variant(), cut.to_variant(), dest.to_variant()]);
        self.call("Paste", args, move |r| done(r.and_then(|v| v.get::<(String,)>()).map(|(id,)| id)));
    }

    pub fn rename(&self, url: &str, new_name: &str) {
        self.call("Rename", glib::Variant::tuple_from_iter(["desktop".to_variant(), url.to_variant(), new_name.to_variant()]), |_| {});
    }

    pub fn undo(&self) {
        self.call("Undo", glib::Variant::tuple_from_iter(Vec::<glib::Variant>::new()), |_| {});
    }

    pub fn properties(&self, urls: &[String]) {
        self.call("Properties", glib::Variant::tuple_from_iter([urls.to_variant()]), |_| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn getter(formats: Vec<(String, Vec<u8>)>) -> impl Fn(&str) -> Option<Vec<u8>> {
        move |m: &str| formats.iter().find(|(k, _)| k == m).map(|(_, v)| v.clone())
    }

    #[test]
    fn copy_and_cut_round_trip_through_every_format() {
        let local = vec!["file:///home/u/Desktop/a%20b.txt".to_string(), "file:///home/u/Desktop/c.txt".to_string()];
        let kde = vec!["desktop:/a%20b.txt".to_string(), "desktop:/c.txt".to_string()];
        for gnome in [false, true] {
            let copy = clipboard_formats(&local, &kde, false, gnome);
            assert_eq!(parse_clipboard(&getter(copy.clone())), Some((local.clone(), false)));
            assert!(!copy.iter().any(|(m, _)| m == MIME_CUT), "a copy has no cut marker");
            let cut = clipboard_formats(&local, &kde, true, gnome);
            assert_eq!(parse_clipboard(&getter(cut.clone())), Some((local.clone(), true)));
            assert!(cut.iter().any(|(m, b)| m == MIME_CUT && b == b"1"));
            assert_eq!(cut.iter().any(|(m, _)| m == MIME_GNOME), gnome);
        }
        // the KDE list carries the desktop:/ URLs, the uri-list the local ones
        let f = clipboard_formats(&local, &kde, false, false);
        let kde_list = String::from_utf8(f.iter().find(|(m, _)| m == MIME_KDE_URILIST).unwrap().1.clone()).unwrap();
        assert!(kde_list.starts_with("desktop:/a%20b.txt\r\n"));
    }

    #[test]
    fn foreign_clipboards_are_read() {
        // a GTK file manager: only x-special/gnome-copied-files
        let g = vec![(MIME_GNOME.to_string(), b"cut\nfile:///x/a\nfile:///x/b".to_vec())];
        assert_eq!(parse_clipboard(&getter(g)), Some((vec!["file:///x/a".into(), "file:///x/b".into()], true)));
        // a uri-list with a comment and blank lines
        let u = vec![(MIME_URI_LIST.to_string(), b"# a comment\r\nfile:///x/a\r\n\r\n".to_vec())];
        assert_eq!(parse_clipboard(&getter(u)), Some((vec!["file:///x/a".into()], false)));
        // nothing usable
        assert_eq!(parse_clipboard(&getter(vec![])), None);
        assert_eq!(parse_clipboard(&getter(vec![(MIME_GNOME.to_string(), b"paste\nfile:///x".to_vec())])), None);
        assert_eq!(parse_clipboard(&getter(vec![(MIME_URI_LIST.to_string(), b"\r\n".to_vec())])), None);
    }

    #[test]
    fn created_items_go_to_the_drop_cell_and_fan_out() {
        let p = Pending::default();
        p.expect("job1", (3.0, 1.0));
        assert_eq!(p.take("job1", 3, 4), Some(vec![(3.0, 1.0), (3.0, 1.0), (3.0, 1.0)].into_iter().enumerate().map(|(i, (c, r))| ((c + i as f64).min(3.0), r)).collect()));
        assert_eq!(p.take("job1", 1, 4), None, "answered once");
        assert_eq!(p.take("other", 1, 4), None, "a job that was not ours");
        p.expect("job2", (0.0, 0.0));
        assert_eq!(p.take("job2", 5, 2), Some(vec![(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.0, 2.0)]));
    }

    #[test]
    fn drop_meaning_table() {
        use DropMeaning::*;
        use Target::*;
        for (inside, target, want) in [
            (true, Empty, MovePosition),
            (false, Empty, OntoDesktop),
            (true, Folder, IntoFolder),
            (false, Folder, IntoFolder),
            (true, Launcher, OpenWith),
            (false, Launcher, OpenWith),
            (true, File, MovePosition),
            (false, File, Ignore),
        ] {
            assert_eq!(drop_meaning(inside, target), want, "{inside} {target:?}");
        }
    }
}
