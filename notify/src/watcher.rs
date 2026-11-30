//! Shadow mode (plan S2): plasmashell stays the notification server; we are one of its **watchers** (research 1.2 #8,
//! 1.8). KDE's watcher API, written from its interface description, not copied:
//!
//! * we call `org.kde.NotificationManager.RegisterWatcher()` on plasmashell's `/org/freedesktop/Notifications`;
//! * plasmashell then calls OUR `/NotificationWatcher` (`org.kde.NotificationWatcher`) for every notification it
//!   accepts: `Notify(u id, s app_name, u replaces_id, s app_icon, s summary, s body, as actions, a{sv} hints,
//!   i timeout)` with the resolved app name and the raw body, and `CloseNotification(u id)` when an app closes one;
//! * closes and actions arrive as plasmashell's broadcast `NotificationClosed(u, u)` / `ActionInvoked(u, s)`;
//! * `UnRegisterWatcher()` when we stop (plasmashell also drops a watcher whose bus name leaves).
//!
//! Safety rules (plan F3): plasmashell is only ever addressed by its **unique** name, found by
//! watching `org.freedesktop.Notifications`, with NO_AUTO_START, so a call can never D-Bus-activate
//! `plasma_waitforname`. Calls and signals from anyone but that owner are ignored. Nothing is sent on the fdo path.
//!
//! IDs: plasmashell's IDs restart at 1 with plasmashell, and restored history entries have none, so we map its IDs to
//! our own (`IdMap`); the map is cleared when the owner changes, and closes of IDs we never saw are ignored.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use glib::{prelude::ToVariant, Variant};

use crate::history;
use crate::model::Event;
use crate::server::{now_ms, wall_ms, Server, FDO_IFACE, FDO_NAME, FDO_PATH, KDE_MANAGER_IFACE};
use crate::spec::{self, NotifyInput};

pub const WATCHER_PATH: &str = "/NotificationWatcher";
pub const WATCHER_IFACE: &str = "org.kde.NotificationWatcher";
/// How long `UnRegisterWatcher` may take at exit before we go anyway.
const UNREGISTER_TIMEOUT_MS: i32 = 1000;

/// research 1.2 #8: the interface plasmashell calls (arguments as in KDE's watcher model; our own XML).
const WATCHER_XML: &str = r#"<node>
  <interface name="org.kde.NotificationWatcher">
    <method name="Notify">
      <arg type="u" name="id" direction="in"/>
      <arg type="s" name="app_name" direction="in"/>
      <arg type="u" name="replaces_id" direction="in"/>
      <arg type="s" name="app_icon" direction="in"/>
      <arg type="s" name="summary" direction="in"/>
      <arg type="s" name="body" direction="in"/>
      <arg type="as" name="actions" direction="in"/>
      <arg type="a{sv}" name="hints" direction="in"/>
      <arg type="i" name="timeout" direction="in"/>
    </method>
    <method name="CloseNotification"><arg type="u" name="id" direction="in"/></method>
  </interface>
</node>"#;

/// One forwarded `Notify`, read off the bus.
#[derive(Debug)]
pub struct WatchedNotify {
    /// plasmashell's ID (equal to `replaces_id` for a replace).
    pub id: u32,
    pub replaces_id: u32,
    pub input: NotifyInput,
}

/// research 1.2 #8: the watcher's `Notify` arguments. None when they do not have that shape.
pub fn parse_watcher_notify(params: &Variant) -> Option<WatchedNotify> {
    type Args = (u32, String, u32, String, String, String, Vec<String>, HashMap<String, Variant>, i32);
    let (id, app_name, replaces_id, app_icon, summary, body, actions, hints, timeout) = params.get::<Args>()?;
    let mut hints: Vec<(String, Variant)> = hints.into_iter().collect();
    // HashMap order is random; keep the model's input stable.
    hints.sort_by(|a, b| a.0.cmp(&b.0));
    Some(WatchedNotify {
        id,
        replaces_id,
        // The sender is plasmashell, not the app (KDE does not forward the app's bus name): left empty.
        input: NotifyInput { sender: String::new(), app_name, replaces_id, app_icon, summary, body, actions, hints, expire_timeout: timeout },
    })
}

/// plasmashell's IDs -> ours, for the current plasmashell only.
#[derive(Debug, Default)]
pub struct IdMap {
    map: HashMap<u32, u32>,
}

impl IdMap {
    /// Our ID of plasmashell's `plasma_id`, if we saw it.
    pub fn ours(&self, plasma_id: u32) -> Option<u32> {
        self.map.get(&plasma_id).copied()
    }
    /// What to pass as `replaces_id` to `Store::observe`: our ID of the replaced one, or 0 = a new entry (also when
    /// plasmashell replaces one we never saw, e.g. sent before we started).
    pub fn replaces(&self, plasma_replaces_id: u32) -> u32 {
        if plasma_replaces_id == 0 {
            0
        } else {
            self.ours(plasma_replaces_id).unwrap_or(0)
        }
    }
    pub fn insert(&mut self, plasma_id: u32, ours: u32) {
        self.map.insert(plasma_id, ours);
    }
    pub fn remove(&mut self, plasma_id: u32) {
        self.map.remove(&plasma_id);
    }
    pub fn clear(&mut self) {
        self.map.clear();
    }
}

/// Handles one forwarded `Notify`: parse as KDE's watcher model does (the raw body sanitised, no duplicate refusal,
/// no process-name fallback: the sender is plasmashell), classify for the history rules, store, report. Returns our ID.
pub fn handle_notify(server: &Rc<Server>, ids: &mut IdMap, w: WatchedNotify) -> u32 {
    let entry = w.input.hints.iter().find(|(k, _)| k == "desktop-entry").and_then(|(_, v)| v.str().map(str::to_string));
    let desktop_name = entry.as_deref().and_then(crate::server::desktop_entry_name);
    let n = spec::parse(&w.input, desktop_name.as_deref(), None, &spec::local_image_ok);
    let class = history::classify(&n, &history::desktop_service, &history::notifyrc_has_events);
    let replaces = ids.replaces(w.replaces_id);
    let event = server.store.borrow_mut().observe(n, replaces, now_ms(), wall_ms(), server.inhibited());
    let ours = match event {
        Event::Added(id) | Event::Replaced(id) => id,
        _ => unreachable!("observe returns Added or Replaced"),
    };
    ids.insert(w.id, ours);
    server.store.borrow_mut().set_class(ours, class);
    server.send(vec![event]);
    ours
}

/// Handles plasmashell's `NotificationClosed(plasma_id, reason)` (or, as reason 3, the forwarded `CloseNotification`).
pub fn handle_closed(server: &Rc<Server>, ids: &mut IdMap, plasma_id: u32, reason: u32) {
    let Some(ours) = ids.ours(plasma_id) else { return };
    let event = server.store.borrow_mut().observed_closed(ours, reason);
    if reason == 3 {
        ids.remove(plasma_id);
    }
    if let Some(event) = event {
        server.send(vec![event]);
    }
}

/// Handles plasmashell's `ActionInvoked(plasma_id, key)`: the user clicked it, so it was seen (research 4.6: hovering
/// marks read). A non-resident one is then closed with reason 3, which arrives as its own signal.
pub fn handle_action(server: &Rc<Server>, ids: &IdMap, plasma_id: u32, key: &str) {
    let Some(ours) = ids.ours(plasma_id) else { return };
    server.store.borrow_mut().mark_read(ours);
    server.send(vec![Event::ActionInvoked { id: ours, key: key.to_string() }]);
    server.control_signal("NotificationUpdated", (ours,).to_variant());
}

/// The watcher: our `/NotificationWatcher`, the watch on plasmashell's name, and the subscriptions to its signals.
pub struct Watcher {
    server: Rc<Server>,
    /// plasmashell's unique name while it owns org.freedesktop.Notifications.
    owner: RefCell<Option<String>>,
    ids: RefCell<IdMap>,
    subs: RefCell<Vec<gio::SignalSubscription>>,
    registration: RefCell<Option<gio::RegistrationId>>,
    unwatch: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Watcher {
    /// Exports `/NotificationWatcher` and starts watching plasmashell's name; registration follows when it appears.
    pub fn start(server: &Rc<Server>) -> Result<Rc<Self>, glib::Error> {
        let w = Rc::new(Self {
            server: Rc::clone(server),
            owner: RefCell::new(None),
            ids: RefCell::new(IdMap::default()),
            subs: RefCell::new(Vec::new()),
            registration: RefCell::new(None),
            unwatch: RefCell::new(None),
        });
        let node = gio::DBusNodeInfo::for_xml(WATCHER_XML)?;
        let info = node.lookup_interface(WATCHER_IFACE).expect("interface in WATCHER_XML");
        let weak = Rc::downgrade(&w);
        let id = server
            .conn
            .register_object(WATCHER_PATH, &info)
            .method_call(move |_c, sender, _path, _iface, method, params, inv| {
                let Some(w) = weak.upgrade() else { return };
                // Only plasmashell may feed us.
                if sender.is_none() || sender != w.owner.borrow().as_deref() {
                    inv.return_dbus_error("org.freedesktop.DBus.Error.AccessDenied", "only the notification server may call this");
                    return;
                }
                inv.return_value(None);
                match method {
                    "Notify" => {
                        if let Some(n) = parse_watcher_notify(&params) {
                            handle_notify(&w.server, &mut w.ids.borrow_mut(), n);
                        }
                    }
                    "CloseNotification" => {
                        // research 1.3: plasmashell forwards the app's close, then broadcasts reason 3 itself.
                        let id = params.child_value(0).get::<u32>().unwrap_or(0);
                        handle_closed(&w.server, &mut w.ids.borrow_mut(), id, 3);
                    }
                    _ => {}
                }
            })
            .build()?;
        *w.registration.borrow_mut() = Some(id);

        let (appeared, vanished) = (Rc::downgrade(&w), Rc::downgrade(&w));
        let watch = gio::bus_watch_name_on_connection(
            &server.conn,
            FDO_NAME,
            gio::BusNameWatcherFlags::NONE,
            move |_c, _name, owner| {
                if let Some(w) = appeared.upgrade() {
                    w.on_owner(Some(owner.to_string()));
                }
            },
            move |_c, _name| {
                if let Some(w) = vanished.upgrade() {
                    w.on_owner(None);
                }
            },
        );
        *w.unwatch.borrow_mut() = Some(Box::new(move || gio::bus_unwatch_name(watch)));
        Ok(w)
    }

    /// The owner of org.freedesktop.Notifications changed (None = nobody owns it).
    fn on_owner(self: &Rc<Self>, owner: Option<String>) {
        if *self.owner.borrow() == owner {
            return;
        }
        // The old server's notifications are gone with it (research 3.2: losing the name expires them locally).
        if self.owner.borrow_mut().take().is_some() {
            self.subs.borrow_mut().clear();
            self.ids.borrow_mut().clear();
            let ids = self.server.store.borrow_mut().expire_all_locally();
            for id in &ids {
                self.server.control_signal("NotificationUpdated", (*id,).to_variant());
            }
            self.server.touch();
            eprintln!("normandy-notify: the notification server left the bus; waiting for the next one");
        }
        let Some(owner) = owner else { return };
        *self.owner.borrow_mut() = Some(owner.clone());
        self.subscribe(&owner);
        self.read_inhibited(&owner);
        let logged = owner.clone();
        self.call_owner(&owner, "RegisterWatcher", move |result| match result {
            Ok(_) => eprintln!("normandy-notify: registered as a watcher of the notification server ({logged})"),
            Err(e) => eprintln!("normandy-notify: RegisterWatcher failed: {e}"),
        });
    }

    fn subscribe(self: &Rc<Self>, owner: &str) {
        let conn = &self.server.conn;
        let mut subs = Vec::new();
        let weak = Rc::downgrade(self);
        subs.push(conn.subscribe_to_signal(Some(owner), Some(FDO_IFACE), Some("NotificationClosed"), Some(FDO_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
            let (Some(w), Some((id, reason))) = (weak.upgrade(), s.parameters.get::<(u32, u32)>()) else { return };
            handle_closed(&w.server, &mut w.ids.borrow_mut(), id, reason);
        }));
        let weak = Rc::downgrade(self);
        subs.push(conn.subscribe_to_signal(Some(owner), Some(FDO_IFACE), Some("ActionInvoked"), Some(FDO_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
            let (Some(w), Some((id, key))) = (weak.upgrade(), s.parameters.get::<(u32, String)>()) else { return };
            handle_action(&w.server, &w.ids.borrow(), id, &key);
        }));
        // research 1.7: plasmashell's `Inhibited` mirrors its overall do-not-disturb flag; it decides "added during DND".
        let weak = Rc::downgrade(self);
        subs.push(conn.subscribe_to_signal(
            Some(owner),
            Some("org.freedesktop.DBus.Properties"),
            Some("PropertiesChanged"),
            Some(FDO_PATH),
            Some(FDO_IFACE),
            gio::DBusSignalFlags::NONE,
            move |s| {
                let Some(w) = weak.upgrade() else { return };
                let changed = glib::VariantDict::new(Some(&s.parameters.child_value(1)));
                if let Some(b) = changed.lookup_value("Inhibited", None).and_then(|v| v.get::<bool>()) {
                    w.server.shadow_inhibited.set(b);
                    // S5: our Dnd properties follow plasmashell's (the bell's look), and its end of DND
                    // soft-expires our tagged entries as plasmashell does its own (dnd.rs).
                    w.server.dnd_refresh();
                }
            },
        ));
        *self.subs.borrow_mut() = subs;
    }

    fn read_inhibited(self: &Rc<Self>, owner: &str) {
        let weak: Weak<Self> = Rc::downgrade(self);
        self.server.conn.call(
            Some(owner),
            FDO_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&(FDO_IFACE, "Inhibited").to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            2000,
            gio::Cancellable::NONE,
            move |result| {
                let (Some(w), Ok(reply)) = (weak.upgrade(), result) else { return };
                if let Some(b) = reply.child_value(0).as_variant().and_then(|v| v.get::<bool>()) {
                    w.server.shadow_inhibited.set(b);
                    w.server.dnd_refresh();
                }
            },
        );
    }

    /// A call to plasmashell's org.kde.NotificationManager, by its unique name, never auto-starting anything.
    fn call_owner(&self, owner: &str, method: &str, done: impl FnOnce(Result<Variant, glib::Error>) + 'static) {
        self.server.conn.call(
            Some(owner),
            FDO_PATH,
            KDE_MANAGER_IFACE,
            method,
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            5000,
            gio::Cancellable::NONE,
            done,
        );
    }

    /// `UnRegisterWatcher` (a blocking call, at most `UNREGISTER_TIMEOUT_MS`), then everything we hold is released.
    /// Called on SIGTERM / SIGINT by main.rs and again (doing nothing) when dropped.
    pub fn stop(&self) {
        if let Some(unwatch) = self.unwatch.borrow_mut().take() {
            unwatch();
        }
        self.subs.borrow_mut().clear();
        if let Some(owner) = self.owner.borrow_mut().take() {
            let result = self.server.conn.call_sync(
                Some(&owner),
                FDO_PATH,
                KDE_MANAGER_IFACE,
                "UnRegisterWatcher",
                None,
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                UNREGISTER_TIMEOUT_MS,
                gio::Cancellable::NONE,
            );
            match result {
                Ok(_) => eprintln!("normandy-notify: UnRegisterWatcher done ({owner})"),
                Err(e) => eprintln!("normandy-notify: UnRegisterWatcher failed: {e}"),
            }
        }
        if let Some(id) = self.registration.borrow_mut().take() {
            let _ = self.server.conn.unregister_object(id);
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(id: u32, replaces: u32, hints: Vec<(&str, Variant)>) -> Variant {
        let hints: HashMap<String, Variant> = hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let actions = vec!["default".to_string(), "Open".to_string()];
        (id, "Konsole", replaces, "utilities-terminal", "Summary", "line one\nline two", actions, hints, -1i32).to_variant()
    }

    // research 1.2 #8: the forwarded arguments -> the model's input.
    #[test]
    fn watcher_arguments_become_a_notify_input() {
        let v = args(7, 0, vec![("desktop-entry", "org.kde.konsole".to_variant()), ("urgency", 2u8.to_variant())]);
        let w = parse_watcher_notify(&v).expect("the watcher's signature");
        assert_eq!((w.id, w.replaces_id), (7, 0));
        assert_eq!(w.input.app_name, "Konsole");
        assert_eq!(w.input.sender, "", "the sender is plasmashell, not the app");
        assert_eq!(w.input.hints.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["desktop-entry", "urgency"]);
        let n = spec::parse(&w.input, None, None, &|_| false);
        assert_eq!(n.desktop_entry, "org.kde.konsole");
        assert_eq!(n.urgency, spec::Urgency::Critical);
        assert_eq!(n.expire_timeout, 0, "critical forces 0, as KDE's watcher model also does");
        assert_eq!(n.raw_body, "line one\nline two");
        assert!(n.body.contains("<br/>"), "the raw body is sanitised here, as the watcher model does");
        assert_eq!(n.actions.default.as_deref(), Some("Open"));
        assert!(parse_watcher_notify(&(1u32, "x").to_variant()).is_none(), "another shape is ignored");
    }

    #[test]
    fn plasma_ids_map_to_ours() {
        let mut ids = IdMap::default();
        assert_eq!(ids.replaces(0), 0);
        assert_eq!(ids.replaces(5), 0, "a replace of an ID we never saw is a new entry");
        ids.insert(5, 12);
        assert_eq!(ids.replaces(5), 12);
        assert_eq!(ids.ours(5), Some(12));
        ids.clear();
        assert_eq!(ids.ours(5), None, "cleared when plasmashell restarts (its IDs start again at 1)");
    }
}
