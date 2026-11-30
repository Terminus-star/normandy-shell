//! A StatusNotifierHost on the session bus, all through gio on the GLib main loop (no extra threads).
//!
//! What it does:
//! - owns `org.kde.StatusNotifierHost-<pid>-<n>` and calls `RegisterStatusNotifierHost` on the watcher
//!   (`org.kde.StatusNotifierWatcher` at `/StatusNotifierWatcher`, kded6 on Plasma) once it has both the name and a
//!   watcher;
//! - reads `RegisteredStatusNotifierItems`, follows `StatusNotifierItemRegistered` / `Unregistered`, and drops an item
//!   when its bus name loses its owner (`NameOwnerChanged`);
//! - follows the watcher's own owner: when kded restarts, it registers again and re-reads the list, diffing it
//!   against the items it already has (a fresh watcher may list nothing until the apps re-register with it, so
//!   items can disappear and come back during a kded restart);
//!
//! Every closure holds a `Weak` to the host's state, so the host can be dropped while calls and timers are still out;
//! they then do nothing.
//! - loads each item with one `GetAll` and, on its `New*` signals, refetches with one more `GetAll` 50 ms after the
//!   first signal (a burst of signals costs one call; at most one call in flight per item);
//! - tells observers `Added` / `Changed` (with the property groups that really differ) / `Removed`.
//!
//! Two hosts at once (R13): Plasma's tray stays registered as well. The watcher interface has only Register methods
//! (no way for one host to remove another), and the spec says every host that wants to show items registers, so
//! several hosts are the normal case. This host never touches Plasma's.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use gtk::gio::{self, prelude::*};
use gtk::glib::{self, Variant};

use super::{Groups, ItemAddress, PropGroup, TrayItem, ITEM_INTERFACE};

pub const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const WATCHER_INTERFACE: &str = "org.kde.StatusNotifierWatcher";
/// How long after an item's first change signal its properties are fetched again.
pub const REFETCH_DELAY: Duration = Duration::from_millis(50);
const CALL_TIMEOUT_MS: i32 = 5000;

/// Numbers the hosts of this process (the `<n>` in the bus name).
static HOST_COUNT: AtomicU32 = AtomicU32::new(0);

/// What observers are told. The item is shared (`Rc`), so many observers cost no copies of its pixmaps.
#[derive(Debug, Clone)]
pub enum TrayEvent {
    Added(ItemAddress, Rc<TrayItem>),
    /// The groups whose fields differ from the previous version (never empty).
    Changed(ItemAddress, Rc<TrayItem>, Groups),
    Removed(ItemAddress),
}

/// The Scroll method's orientation argument (the spec's lowercase strings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Vertical,
    Horizontal,
}

impl Orientation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::Horizontal => "horizontal",
        }
    }
}

/// The watcher's list against the items we have: (to add, to remove). Duplicates and unparsable strings in the list
/// are skipped. Pure, so it is unit-tested.
pub fn diff_registered(known: &BTreeSet<ItemAddress>, listed: &[String]) -> (Vec<ItemAddress>, Vec<ItemAddress>) {
    let listed: BTreeSet<ItemAddress> = listed.iter().filter_map(|s| ItemAddress::parse(s, None)).collect();
    let add = listed.difference(known).cloned().collect();
    let remove = known.difference(&listed).cloned().collect();
    (add, remove)
}

struct Entry {
    /// None while the first GetAll is out.
    item: Option<Rc<TrayItem>>,
    /// A change signal came in since the last fetch started.
    dirty: bool,
    timer_pending: bool,
    in_flight: bool,
    _signals: gio::SignalSubscription,
    _owner: gio::SignalSubscription,
}

type Observer = Rc<dyn Fn(&TrayEvent)>;

struct Inner {
    connection: gio::DBusConnection,
    host_name: String,
    name_acquired: Cell<bool>,
    /// The watcher's current unique name, and the one we last registered with.
    watcher_owner: RefCell<Option<String>>,
    registered_with: RefCell<Option<String>>,
    entries: RefCell<BTreeMap<ItemAddress, Entry>>,
    observers: RefCell<Vec<(u64, Observer)>>,
    next_observer: Cell<u64>,
}

/// The host. Dropping it releases the bus name (the watcher then forgets this host) and stops all following.
pub struct Host {
    inner: Rc<Inner>,
    owner_id: Option<gio::OwnerId>,
    /// Ends the watch on the watcher's name. A closure, because gio 0.22 exports two types named `WatcherId` and the
    /// one `bus_watch_name_on_connection` returns cannot be named from outside gio.
    unwatch_watcher: Option<Box<dyn FnOnce()>>,
    _subs: Vec<gio::SignalSubscription>,
}

impl Inner {
    fn emit(&self, event: TrayEvent) {
        // callbacks run with no borrow held: they may call back into the host
        let observers: Vec<Observer> = self.observers.borrow().iter().map(|(_, o)| Rc::clone(o)).collect();
        for o in observers {
            o(&event);
        }
    }

    fn register_if_ready(self: &Rc<Self>) {
        let Some(owner) = self.watcher_owner.borrow().clone() else { return };
        if !self.name_acquired.get() || self.registered_with.borrow().as_deref() == Some(owner.as_str()) {
            return;
        }
        *self.registered_with.borrow_mut() = Some(owner);
        let weak = Rc::downgrade(self);
        self.connection.call(
            Some(WATCHER_NAME),
            WATCHER_PATH,
            WATCHER_INTERFACE,
            "RegisterStatusNotifierHost",
            Some(&(self.host_name.as_str(),).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
            move |result| {
                if let Err(e) = result {
                    eprintln!("tray: RegisterStatusNotifierHost failed ({e})");
                    // allow a retry on the next watcher appearance
                    if let Some(inner) = weak.upgrade() {
                        *inner.registered_with.borrow_mut() = None;
                    }
                }
            },
        );
    }

    /// Reads the watcher's item list and reconciles it with ours.
    fn read_registered(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.connection.call(
            Some(WATCHER_NAME),
            WATCHER_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(WATCHER_INTERFACE, "RegisteredStatusNotifierItems").to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
            move |result| {
                let Some(inner) = weak.upgrade() else { return };
                let listed = match result {
                    Ok(reply) => reply.child_value(0).as_variant().and_then(|v| v.get::<Vec<String>>()),
                    Err(e) => {
                        eprintln!("tray: reading RegisteredStatusNotifierItems failed ({e})");
                        None
                    }
                };
                let Some(listed) = listed else { return };
                let known: BTreeSet<ItemAddress> = inner.entries.borrow().keys().cloned().collect();
                let (add, remove) = diff_registered(&known, &listed);
                for address in remove {
                    inner.remove(&address);
                }
                for address in add {
                    inner.add(address);
                }
            },
        );
    }

    fn add(self: &Rc<Self>, address: ItemAddress) {
        if self.entries.borrow().contains_key(&address) {
            return;
        }
        // every signal of the item's interface on its path; unknown members are ignored in `on_item_signal`
        let weak = Rc::downgrade(self);
        let key = address.clone();
        let signals = self.connection.subscribe_to_signal(
            Some(&address.service),
            Some(ITEM_INTERFACE),
            None,
            Some(&address.path),
            None,
            gio::DBusSignalFlags::NONE,
            move |s| {
                // any known change signal refetches everything with one GetAll; the diff finds what changed
                if let (Some(inner), true) = (weak.upgrade(), PropGroup::for_signal(s.signal_name).is_some()) {
                    inner.mark_dirty(&key);
                }
            },
        );
        // the item's bus name lost its owner (the app quit or crashed): the watcher says so too, but may be late or gone
        let weak = Rc::downgrade(self);
        let key = address.clone();
        let owner = self.connection.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(&address.service),
            gio::DBusSignalFlags::NONE,
            move |s| {
                let (Some(inner), Some((_, _, new_owner))) = (weak.upgrade(), s.parameters.get::<(String, String, String)>()) else { return };
                if new_owner.is_empty() {
                    inner.remove(&key);
                }
            },
        );
        self.entries.borrow_mut().insert(
            address.clone(),
            Entry { item: None, dirty: false, timer_pending: false, in_flight: false, _signals: signals, _owner: owner },
        );
        self.fetch(&address);
    }

    fn remove(&self, address: &ItemAddress) {
        let removed = self.entries.borrow_mut().remove(address);
        if let Some(entry) = removed {
            let was_loaded = entry.item.is_some();
            // this may run inside one of the entry's own signal callbacks: drop its subscriptions on the next idle
            // turn instead of from within the callback
            glib::idle_add_local_once(move || drop(entry));
            if was_loaded {
                self.emit(TrayEvent::Removed(address.clone()));
            }
        }
    }

    fn mark_dirty(self: &Rc<Self>, address: &ItemAddress) {
        let schedule = {
            let mut entries = self.entries.borrow_mut();
            let Some(entry) = entries.get_mut(address) else { return };
            entry.dirty = true;
            let go = entry.item.is_some() && !entry.timer_pending && !entry.in_flight;
            if go {
                entry.timer_pending = true;
            }
            go
        };
        if schedule {
            self.schedule(address);
        }
    }

    /// One timer per item; the source is never removed by id (it just finds nothing to do if the item is gone).
    fn schedule(self: &Rc<Self>, address: &ItemAddress) {
        let weak = Rc::downgrade(self);
        let key = address.clone();
        let _ = glib::timeout_add_local_once(REFETCH_DELAY, move || {
            let Some(inner) = weak.upgrade() else { return };
            if let Some(entry) = inner.entries.borrow_mut().get_mut(&key) {
                entry.timer_pending = false;
            }
            inner.fetch(&key);
        });
    }

    /// GetAll on the item, at most one in flight.
    fn fetch(self: &Rc<Self>, address: &ItemAddress) {
        {
            let mut entries = self.entries.borrow_mut();
            let Some(entry) = entries.get_mut(address) else { return };
            if entry.in_flight {
                return;
            }
            entry.in_flight = true;
            entry.dirty = false;
        }
        let weak = Rc::downgrade(self);
        let key = address.clone();
        self.connection.call(
            Some(&address.service),
            &address.path,
            "org.freedesktop.DBus.Properties",
            "GetAll",
            Some(&(ITEM_INTERFACE,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
            move |result| {
                let Some(inner) = weak.upgrade() else { return };
                let parsed = match &result {
                    Ok(reply) => TrayItem::from_properties(reply),
                    Err(_) => None,
                };
                inner.fetched(&key, parsed, result.err());
            },
        );
    }

    fn fetched(self: &Rc<Self>, address: &ItemAddress, parsed: Option<TrayItem>, error: Option<glib::Error>) {
        enum Next {
            Nothing,
            Drop,
            Emit(TrayEvent),
        }
        let (next, again) = {
            let mut entries = self.entries.borrow_mut();
            // removed while the call was out: drop the reply
            let Some(entry) = entries.get_mut(address) else { return };
            entry.in_flight = false;
            let next = match (parsed, entry.item.as_ref()) {
                (Some(new), None) => {
                    let new = Rc::new(new);
                    entry.item = Some(Rc::clone(&new));
                    Next::Emit(TrayEvent::Added(address.clone(), new))
                }
                (Some(new), Some(old)) => {
                    let groups = old.changed_groups(&new);
                    if groups.is_empty() {
                        Next::Nothing
                    } else {
                        let new = Rc::new(new);
                        entry.item = Some(Rc::clone(&new));
                        Next::Emit(TrayEvent::Changed(address.clone(), new, groups))
                    }
                }
                // the first load failed: the item is not usable (often already gone)
                (None, None) => Next::Drop,
                // a refetch failed: keep the old state; a vanished owner is handled by NameOwnerChanged
                (None, Some(_)) => Next::Nothing,
            };
            let again = entry.dirty && entry.item.is_some() && !entry.timer_pending;
            if again {
                entry.timer_pending = true;
            }
            (next, again)
        };
        match next {
            Next::Nothing => {}
            Next::Drop => {
                let why = error.map(|e| e.to_string()).unwrap_or_else(|| "not an a{sv} reply".into());
                eprintln!("tray: skipping item {address} ({why})");
                self.entries.borrow_mut().remove(address);
            }
            Next::Emit(event) => self.emit(event),
        }
        if again {
            self.schedule(address);
        }
    }

    fn call_item(&self, address: &ItemAddress, method: &str, args: Variant, done: impl FnOnce(Result<(), glib::Error>) + 'static) {
        self.connection.call(
            Some(&address.service),
            &address.path,
            ITEM_INTERFACE,
            method,
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
            move |result| done(result.map(|_| ())),
        );
    }
}

impl Host {
    /// Starts the host on the session bus. None without a session bus. Items arrive asynchronously as `Added`
    /// events once the watcher answers; with no watcher running, the host waits for one.
    pub fn new() -> Option<Self> {
        let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let n = HOST_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
        let inner = Rc::new(Inner {
            connection: connection.clone(),
            host_name: format!("org.kde.StatusNotifierHost-{}-{n}", std::process::id()),
            name_acquired: Cell::new(false),
            watcher_owner: RefCell::new(None),
            registered_with: RefCell::new(None),
            entries: RefCell::new(BTreeMap::new()),
            observers: RefCell::new(Vec::new()),
            next_observer: Cell::new(0),
        });

        // the watcher's signals first, so nothing announced between our read and our subscription is missed
        let watcher_signal = |member: &str, handle: fn(&Rc<Inner>, ItemAddress)| {
            let weak = Rc::downgrade(&inner);
            connection.subscribe_to_signal(Some(WATCHER_NAME), Some(WATCHER_INTERFACE), Some(member), Some(WATCHER_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
                let Some(inner) = weak.upgrade() else { return };
                if let Some(address) = s.parameters.get::<(String,)>().and_then(|(text,)| ItemAddress::parse(&text, None)) {
                    handle(&inner, address);
                }
            })
        };
        let subs = vec![
            watcher_signal("StatusNotifierItemRegistered", |inner, address| inner.add(address)),
            watcher_signal("StatusNotifierItemUnregistered", |inner, address| inner.remove(&address)),
        ];

        let (weak_acquired, weak_lost) = (Rc::downgrade(&inner), Rc::downgrade(&inner));
        let owner_id = gio::bus_own_name_on_connection(
            &connection,
            &inner.host_name,
            gio::BusNameOwnerFlags::DO_NOT_QUEUE,
            move |_, _| {
                if let Some(inner) = weak_acquired.upgrade() {
                    inner.name_acquired.set(true);
                    inner.register_if_ready();
                }
            },
            move |_, name| {
                if let Some(inner) = weak_lost.upgrade() {
                    inner.name_acquired.set(false);
                    eprintln!("tray: could not own {name}; items are still read, but the watcher does not count this host");
                }
            },
        );

        // the watcher appearing (first time, or kded restarted): register again and reconcile the item list
        let (weak_appeared, weak_vanished) = (Rc::downgrade(&inner), Rc::downgrade(&inner));
        let watcher_watch = gio::bus_watch_name_on_connection(
            &connection,
            WATCHER_NAME,
            gio::BusNameWatcherFlags::NONE,
            move |_, _, owner| {
                let Some(inner) = weak_appeared.upgrade() else { return };
                *inner.watcher_owner.borrow_mut() = Some(owner.to_string());
                inner.register_if_ready();
                inner.read_registered();
            },
            move |_, _| {
                // items stay: they live on their own bus names, and each one's NameOwnerChanged still removes it
                if let Some(inner) = weak_vanished.upgrade() {
                    *inner.watcher_owner.borrow_mut() = None;
                    *inner.registered_with.borrow_mut() = None;
                }
            },
        );

        let unwatch_watcher: Box<dyn FnOnce()> = Box::new(move || gio::bus_unwatch_name(watcher_watch));
        Some(Self { inner, owner_id: Some(owner_id), unwatch_watcher: Some(unwatch_watcher), _subs: subs })
    }

    /// The bus name this host owns (`org.kde.StatusNotifierHost-<pid>-<n>`).
    pub fn host_name(&self) -> &str {
        &self.inner.host_name
    }

    /// Is a watcher on the bus right now?
    pub fn has_watcher(&self) -> bool {
        self.inner.watcher_owner.borrow().is_some()
    }

    /// Calls `observer` for every later event; returns an id for `disconnect`. Items already loaded are not
    /// replayed: read them with `items()` first.
    pub fn connect(&self, observer: impl Fn(&TrayEvent) + 'static) -> u64 {
        let id = self.inner.next_observer.get();
        self.inner.next_observer.set(id + 1);
        self.inner.observers.borrow_mut().push((id, Rc::new(observer)));
        id
    }

    pub fn disconnect(&self, id: u64) {
        self.inner.observers.borrow_mut().retain(|(i, _)| *i != id);
    }

    /// The loaded items, ordered by address.
    pub fn items(&self) -> Vec<(ItemAddress, Rc<TrayItem>)> {
        self.inner.entries.borrow().iter().filter_map(|(a, e)| e.item.as_ref().map(|i| (a.clone(), Rc::clone(i)))).collect()
    }

    pub fn item(&self, address: &ItemAddress) -> Option<Rc<TrayItem>> {
        self.inner.entries.borrow().get(address).and_then(|e| e.item.clone())
    }

    /// Left click. `x`, `y` are screen coordinates (Wayland gives a client no global pointer position; what to pass
    /// is decided in C3). `done` gets the call's result: an item that does not implement Activate answers with an
    /// error, and the caller can open the menu instead (which items do this is unverified).
    pub fn activate(&self, address: &ItemAddress, x: i32, y: i32, done: impl FnOnce(Result<(), glib::Error>) + 'static) {
        self.inner.call_item(address, "Activate", (x, y).to_variant(), done);
    }

    /// C5 (D16): hands the item an xdg-activation token for the click that follows (`org.kde.StatusNotifierItem.
    /// ProvideXdgActivationToken`, the KDE method Plasma's tray calls before Activate), so a window the item opens may take focus.
    /// Send it first: calls on one connection to one item arrive in order. Items without the method answer with an error, which is
    /// dropped; an empty token sends nothing.
    pub fn provide_activation_token(&self, address: &ItemAddress, token: &str) {
        if !token.is_empty() {
            self.inner.call_item(address, "ProvideXdgActivationToken", (token.to_string(),).to_variant(), |_| {});
        }
    }

    /// Middle click.
    pub fn secondary_activate(&self, address: &ItemAddress, x: i32, y: i32, done: impl FnOnce(Result<(), glib::Error>) + 'static) {
        self.inner.call_item(address, "SecondaryActivate", (x, y).to_variant(), done);
    }

    /// Mouse wheel. The spec does not define `delta`'s unit; what Plasma sends is unverified (open question, plan C2).
    pub fn scroll(&self, address: &ItemAddress, delta: i32, orientation: Orientation, done: impl FnOnce(Result<(), glib::Error>) + 'static) {
        self.inner.call_item(address, "Scroll", (delta, orientation.as_str()).to_variant(), done);
    }

    /// The item draws its own context menu (the fallback when it has no dbusmenu).
    pub fn context_menu(&self, address: &ItemAddress, x: i32, y: i32, done: impl FnOnce(Result<(), glib::Error>) + 'static) {
        self.inner.call_item(address, "ContextMenu", (x, y).to_variant(), done);
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // OwnerId and WatcherId are plain ids, not guards: release them by hand
        if let Some(id) = self.owner_id.take() {
            gio::bus_unown_name(id);
        }
        if let Some(unwatch) = self.unwatch_watcher.take() {
            unwatch();
        }
        let entries = std::mem::take(&mut *self.inner.entries.borrow_mut());
        drop(entries);
        self.inner.observers.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(text: &str) -> ItemAddress {
        ItemAddress::parse(text, None).unwrap()
    }

    #[test]
    fn diff_against_watcher_list() {
        let known: BTreeSet<ItemAddress> = [a(":1.32/StatusNotifierItem"), a(":1.54/StatusNotifierItem")].into_iter().collect();
        let listed = vec![
            ":1.54/StatusNotifierItem".to_string(),
            ":1.54/StatusNotifierItem".to_string(), // duplicate
            "org.kde.StatusNotifierItem-7323-1/StatusNotifierItem".to_string(),
            "not a name".to_string(), // unparsable
        ];
        let (add, remove) = diff_registered(&known, &listed);
        assert_eq!(add, vec![a("org.kde.StatusNotifierItem-7323-1")]);
        assert_eq!(remove, vec![a(":1.32")]);
        // an empty list (new watcher with no items yet) removes everything
        let (add, remove) = diff_registered(&known, &[]);
        assert!(add.is_empty());
        assert_eq!(remove.len(), 2);
    }

    #[test]
    fn scroll_orientation_strings() {
        assert_eq!(Orientation::Vertical.as_str(), "vertical");
        assert_eq!(Orientation::Horizontal.as_str(), "horizontal");
    }
}
