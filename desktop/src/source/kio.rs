//! The KIO backend (plan D8): a client of `io.github.terminus_star.NormandyFiles`, the helper that lists the folder with KDE's own
//! `KCoreDirLister` (so `desktop:/` rules, icon names, overlays and previews are exactly Plasma's). The pattern of
//! `common/src/tasks/kde.rs`: `OpenFolder`, then a data-less `ItemsChanged` -> `GetItems` (one call in flight, a dirty
//! flag for signals that arrive meanwhile). When the helper leaves the bus and comes back (`NameOwnerChanged`) the view
//! is opened again; while it is away the last list stays on screen (the gio backend takes over at start-up only).

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::{Rc, Weak};

use gtk::gio::{self, prelude::*};
use gtk::glib;
use normandy_common::files::{self, FileRow, OpenOptions};

use crate::model::{Item, OnChange, Source};

const CALL_TIMEOUT_MS: i32 = 5000;

/// Does the helper answer `Version` right now? (one blocking call, 700 ms at most; D-Bus activation starts it if its
/// service file is installed.)
pub fn helper_answers() -> bool {
    let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return false };
    conn.call_sync(Some(files::SERVICE), files::PATH, files::INTERFACE, "Version", None, None, gio::DBusCallFlags::NONE, 700, gio::Cancellable::NONE).is_ok()
}

/// The row -> the desktop's `Item`. The icon chain is the item's own name, the MIME generic one, then `unknown`.
pub fn item_of(row: &FileRow) -> Item {
    let mut icons: Vec<String> = Vec::new();
    for name in [&row.icon, &row.generic_icon] {
        if !name.is_empty() && !icons.contains(name) {
            icons.push(name.clone());
        }
    }
    icons.push("unknown".to_string());
    let path = if row.local_url.is_empty() { String::new() } else { gio::File::for_uri(&row.local_url).path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default() };
    Item {
        name: if row.display.is_empty() { row.name.clone() } else { row.display.clone() },
        file_name: row.name.clone(),
        path,
        icons,
        thumb: (!row.thumb.is_empty()).then(|| row.thumb.clone()),
        is_dir: row.is_dir,
        is_link: row.is_link,
        is_hidden: row.is_hidden,
        size: row.size,
        mtime: row.mtime.max(0) as u64,
        overlays: row.overlays.clone(),
    }
}

/// The KIO source. `url` is what the helper lists (`desktop:/` or a `file://` URL); the options go with `OpenFolder`.
pub struct KioSource {
    pub url: String,
    pub options: OpenOptions,
}

struct Inner {
    conn: gio::DBusConnection,
    view: String,
    url: String,
    options: OpenOptions,
    on_change: OnChange,
    in_flight: Cell<bool>,
    dirty: Cell<bool>,
    renames: RefCell<Vec<(String, String)>>,
    closed: Cell<bool>,
}

/// Keeps the view open and the signal subscriptions alive; dropping it closes the view.
struct Handle {
    inner: Rc<Inner>,
    _subs: Vec<gio::SignalSubscription>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.inner.closed.set(true);
        let args = (self.inner.view.as_str(),).to_variant();
        self.inner.conn.call(Some(files::SERVICE), files::PATH, files::INTERFACE, "CloseFolder", Some(&args), None, gio::DBusCallFlags::NO_AUTO_START, CALL_TIMEOUT_MS, gio::Cancellable::NONE, |_| {});
    }
}

impl Inner {
    fn open_view(self: &Rc<Self>) {
        let args = glib::Variant::tuple_from_iter([self.view.to_variant(), self.url.to_variant(), self.options.to_variant()]);
        let me = Rc::clone(self);
        self.conn.call(Some(files::SERVICE), files::PATH, files::INTERFACE, "OpenFolder", Some(&args), None, gio::DBusCallFlags::NONE, CALL_TIMEOUT_MS, gio::Cancellable::NONE, move |r| match r {
            Ok(_) => Inner::refresh(&me),
            Err(e) => eprintln!("normandy-desktop: files helper: OpenFolder failed: {e}"),
        });
    }

    /// GetItems, with at most one call in flight.
    fn refresh(self: &Rc<Self>) {
        if self.closed.get() {
            return;
        }
        if self.in_flight.replace(true) {
            self.dirty.set(true);
            return;
        }
        self.dirty.set(false);
        let me = Rc::clone(self);
        let args = (self.view.as_str(),).to_variant();
        self.conn.call(Some(files::SERVICE), files::PATH, files::INTERFACE, "GetItems", Some(&args), None, gio::DBusCallFlags::NONE, CALL_TIMEOUT_MS, gio::Cancellable::NONE, move |r| {
            me.in_flight.set(false);
            if let Ok(reply) = r {
                let items: Vec<Item> = files::list_from_variant(&reply.child_value(0)).iter().map(item_of).collect();
                let renames = std::mem::take(&mut *me.renames.borrow_mut());
                (me.on_change)(&items, &renames);
            }
            if me.dirty.get() {
                Inner::refresh(&me);
            }
        });
    }
}

impl Source for KioSource {
    fn open(&self, _folder: &Path, on_change: OnChange) -> Box<dyn Any> {
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).expect("session bus");
        let view = format!("desktop-{}", std::process::id());
        let inner = Rc::new(Inner {
            conn: conn.clone(),
            view: view.clone(),
            url: self.url.clone(),
            options: self.options.clone(),
            on_change,
            in_flight: Cell::new(false),
            dirty: Cell::new(false),
            renames: RefCell::new(Vec::new()),
            closed: Cell::new(false),
        });
        let sub = |member: &str, weak: Weak<Inner>, handle: fn(&Rc<Inner>, &glib::Variant)| {
            conn.subscribe_to_signal(Some(files::SERVICE), Some(files::INTERFACE), Some(member), Some(files::PATH), None, gio::DBusSignalFlags::NONE, move |s| {
                if let Some(inner) = weak.upgrade() {
                    handle(&inner, s.parameters);
                }
            })
        };
        let changed = sub("ItemsChanged", Rc::downgrade(&inner), |inner, p| {
            if p.get::<(String,)>().is_some_and(|(v,)| v == inner.view) {
                Inner::refresh(inner);
            }
        });
        // before the ItemsChanged that shows the result, so the store moves the cell along
        let renamed = sub("Renamed", Rc::downgrade(&inner), |inner, p| {
            if let Some((v, flat)) = p.get::<(String, Vec<String>)>() {
                if v == inner.view {
                    inner.renames.borrow_mut().extend(files::rename_pairs(&flat));
                }
            }
        });
        let error = sub("FolderError", Rc::downgrade(&inner), |inner, p| {
            if let Some((v, msg)) = p.get::<(String, String)>() {
                if v == inner.view {
                    eprintln!("normandy-desktop: files helper: cannot list {}: {msg}", inner.url);
                }
            }
        });
        // the helper (re)started: its views are gone, open ours again
        let weak = Rc::downgrade(&inner);
        let owner = conn.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(files::SERVICE),
            gio::DBusSignalFlags::NONE,
            move |s| {
                let (Some(inner), Some((_, _, new_owner))) = (weak.upgrade(), s.parameters.get::<(String, String, String)>()) else { return };
                if !new_owner.is_empty() {
                    Inner::open_view(&inner);
                }
            },
        );
        inner.open_view();
        Box::new(Handle { inner, _subs: vec![changed, renamed, error, owner] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_becomes_an_item_with_a_full_icon_chain() {
        let row = FileRow {
            name: "a.desktop".into(),
            display: "App".into(),
            local_url: "file:///home/u/Desktop/a.desktop".into(),
            icon: "steam".into(),
            generic_icon: "application-x-desktop".into(),
            thumb: String::new(),
            overlays: vec!["emblem-symbolic-link".into()],
            is_link: true,
            mtime: -5,
            ..FileRow::default()
        };
        let it = item_of(&row);
        assert_eq!((it.name.as_str(), it.file_name.as_str(), it.path.as_str()), ("App", "a.desktop", "/home/u/Desktop/a.desktop"));
        assert_eq!(it.icons, ["steam", "application-x-desktop", "unknown"]);
        assert!(it.thumb.is_none() && it.is_link);
        assert_eq!(it.mtime, 0, "a negative time is clamped");
        assert_eq!(it.overlays, ["emblem-symbolic-link"]);
        // no display name: the file name; the same icon twice is listed once; a thumbnail is kept
        let it = item_of(&FileRow { name: "n".into(), icon: "x".into(), generic_icon: "x".into(), thumb: "/t.png".into(), ..FileRow::default() });
        assert_eq!((it.name.as_str(), it.icons.len(), it.thumb.as_deref()), ("n", 2, Some("/t.png")));
    }
}
