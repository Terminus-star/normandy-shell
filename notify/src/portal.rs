//! S7, decision N9 (docs/plan-notifications.md): the Flatpak notification route. A sandboxed app notifies through
//! `org.freedesktop.portal.Notification`; `xdg-desktop-portal` hands the notification to the "backend" it is configured to use
//! for `org.freedesktop.impl.portal.Notification`. Plasma's backend is plasmashell's (`plasmanotify.portal`), so those
//! notifications stop whenever plasmashell's notification part is not the server. This is OUR backend: it turns the portal's
//! notification into an ordinary `org.freedesktop.Notifications.Notify` call (the engine of normandy-menu serves it like any
//! other: popup, history, do-not-disturb) and turns the engine's `ActionInvoked` back into the portal's `ActionInvoked`.
//!
//! Part of `normandy-notify --backend plasma`: it owns `org.freedesktop.impl.portal.desktop.normandy` and the object
//! `/org/freedesktop/portal/desktop`. Nothing routes to it until the portal is told to (the switch-over, not this code, installs
//! the user override; see `normandy notify on` and systemd/README.md): `~/.local/share/xdg-desktop-portal/portals/normandy.portal`
//! (this name, `Interfaces=org.freedesktop.impl.portal.Notification;`, `UseIn=kde`) and `~/.config/xdg-desktop-portal/kde-portals.conf`
//! (`[preferred]` `org.freedesktop.impl.portal.Notification=normandy`).
//!
//! How a portal notification maps (`convert`, pure): `title` -> summary; `markup-body` (else `body`) -> body; `priority`
//! low / normal / high / urgent -> urgency 0 / 1 / 1 / 2; `icon` (`("themed", [names])` -> its first name, `("file", path)` -> the
//! path; `bytes` icons are not drawn); `default-action` -> the "default" action; each of `buttons` (`label`, `action`, optional
//! `target`) -> an action `btn-<n>`; the app's id is the `desktop-entry` hint and the app name, so Plasma finds the app. The same
//! `(app_id, id)` replaces the notification it made before. An invoked action goes back as `ActionInvoked(app_id, id, action,
//! [target])`; a closed notification is forgotten. Version 1 of the backend interface (no `SupportedOptions`), which every frontend
//! understands.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use glib::prelude::ToVariant;
use glib::Variant;

pub const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.normandy";
pub const PATH: &str = "/org/freedesktop/portal/desktop";
pub const IFACE: &str = "org.freedesktop.impl.portal.Notification";

const FDO: &str = "org.freedesktop.Notifications";
const FDO_PATH: &str = "/org/freedesktop/Notifications";

const XML: &str = r#"<node><interface name="org.freedesktop.impl.portal.Notification">
  <method name="AddNotification">
    <arg type="s" name="app_id" direction="in"/><arg type="s" name="id" direction="in"/><arg type="a{sv}" name="notification" direction="in"/>
  </method>
  <method name="RemoveNotification"><arg type="s" name="app_id" direction="in"/><arg type="s" name="id" direction="in"/></method>
  <signal name="ActionInvoked">
    <arg type="s" name="app_id"/><arg type="s" name="id"/><arg type="s" name="action"/><arg type="av" name="parameter"/>
  </signal>
  <property name="version" type="u" access="read"/>
</interface></node>"#;

/// What to do with the portal's action `key` of the Notify call: the portal's action name and its target (if any).
type ActionMap = HashMap<String, (String, Option<Variant>)>;

/// A portal notification as a `Notify` call.
#[derive(Debug, PartialEq)]
pub struct Converted {
    pub summary: String,
    pub body: String,
    pub icon: String,
    pub urgency: u8,
    /// The flat key, label list `Notify` takes.
    pub actions: Vec<String>,
    /// Key of an action as sent -> (the portal's action, its target).
    pub map: Vec<(String, String, Option<Variant>)>,
}

fn text(d: &HashMap<String, Variant>, k: &str) -> String {
    d.get(k).and_then(|v| v.get::<String>()).unwrap_or_default()
}

/// The portal's value is a variant in a variant at times (`a{sv}` of `v`): unwrap one level.
fn inner(v: &Variant) -> Variant {
    if v.is_type(glib::VariantTy::VARIANT) {
        v.as_variant().unwrap_or_else(|| v.clone())
    } else {
        v.clone()
    }
}

/// `icon`: a serialized GIcon, `(sv)`: ("themed", [names]) or ("file", path / uri) (bytes icons are not drawn).
fn icon_of(v: &Variant) -> String {
    let v = inner(v);
    let (kind, value) = (v.child_value(0).get::<String>().unwrap_or_default(), inner(&v.child_value(1)));
    match kind.as_str() {
        "themed" => value.get::<Vec<String>>().and_then(|n| n.into_iter().next()).unwrap_or_default(),
        "file" => value.get::<String>().unwrap_or_default().trim_start_matches("file://").to_string(),
        _ => String::new(),
    }
}

/// The pure part: the portal's `notification` dictionary as a `Notify` call.
pub fn convert(n: &HashMap<String, Variant>) -> Converted {
    let body = {
        let markup = text(n, "markup-body");
        if markup.is_empty() { text(n, "body") } else { markup }
    };
    let urgency = match text(n, "priority").as_str() {
        "low" => 0,
        "urgent" => 2,
        _ => 1,
    };
    let mut actions = Vec::new();
    let mut map = Vec::new();
    let default = text(n, "default-action");
    if !default.is_empty() {
        actions.extend(["default".to_string(), String::new()]);
        map.push(("default".to_string(), default, n.get("default-action-target").map(inner)));
    }
    if let Some(buttons) = n.get("buttons").map(inner) {
        for i in 0..buttons.n_children() {
            let b = buttons.child_value(i).get::<HashMap<String, Variant>>().unwrap_or_default();
            let (label, action) = (text(&b, "label"), text(&b, "action"));
            if label.is_empty() || action.is_empty() {
                continue;
            }
            let key = format!("btn-{i}");
            actions.extend([key.clone(), label]);
            map.push((key, action, b.get("target").map(inner)));
        }
    }
    Converted { summary: text(n, "title"), body, icon: n.get("icon").map(icon_of).unwrap_or_default(), urgency, actions, map }
}

/// The notifications made so far, by the engine's ID.
struct Made {
    app_id: String,
    id: String,
    actions: ActionMap,
}

#[derive(Default)]
struct State {
    by_fdo: HashMap<u32, Made>,
    by_portal: HashMap<(String, String), u32>,
}

pub struct Portal {
    conn: gio::DBusConnection,
    object: Option<gio::RegistrationId>,
    /// Held so the engine's signals keep arriving (dropping them unsubscribes).
    _subs: Vec<gio::SignalSubscription>,
}

impl Drop for Portal {
    fn drop(&mut self) {
        if let Some(id) = self.object.take() {
            let _ = self.conn.unregister_object(id);
        }
    }
}

/// Registers the object (the NAME is the caller's to own afterwards) and listens for the engine's action and close signals.
pub fn register(conn: &gio::DBusConnection) -> Result<Portal, glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let info = node.lookup_interface(IFACE).expect("interface in its XML");
    let state: Rc<RefCell<State>> = Rc::default();
    let call_state = state.clone();
    let call_conn = conn.clone();
    let object = conn
        .register_object(PATH, &info)
        .method_call(move |_c, _sender, _path, _iface, method, params, inv| {
            let (app_id, id) = (params.child_value(0).get::<String>().unwrap_or_default(), params.child_value(1).get::<String>().unwrap_or_default());
            match method {
                "AddNotification" => {
                    let n = params.child_value(2).get::<HashMap<String, Variant>>().unwrap_or_default();
                    add(&call_conn, &call_state, app_id, id, convert(&n));
                    inv.return_value(None);
                }
                "RemoveNotification" => {
                    let fdo = call_state.borrow().by_portal.get(&(app_id, id)).copied();
                    if let Some(fdo) = fdo {
                        call_conn.call(Some(FDO), FDO_PATH, FDO, "CloseNotification", Some(&(fdo,).to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, 2000, gio::Cancellable::NONE, |_| {});
                    }
                    inv.return_value(None);
                }
                _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method"),
            }
        })
        .property(|_c, _sender, _path, _iface, name| if name == "version" { 1u32.to_variant() } else { 0u32.to_variant() })
        .build()?;

    let mut subs = Vec::new();
    let (s1, c1) = (state.clone(), conn.clone());
    subs.push(conn.subscribe_to_signal(Some(FDO), Some(FDO), Some("ActionInvoked"), Some(FDO_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
        let (fdo, key) = (s.parameters.child_value(0).get::<u32>().unwrap_or(0), s.parameters.child_value(1).get::<String>().unwrap_or_default());
        let st = s1.borrow();
        let Some(made) = st.by_fdo.get(&fdo) else { return };
        let Some((action, target)) = made.actions.get(&key) else { return };
        let parameter: Vec<Variant> = target.iter().cloned().collect();
        let args = (made.app_id.as_str(), made.id.as_str(), action.as_str(), parameter).to_variant();
        if let Err(e) = c1.emit_signal(None, PATH, IFACE, "ActionInvoked", Some(&args)) {
            eprintln!("normandy-notify: portal ActionInvoked not sent: {e}");
        }
    }));
    let s2 = state;
    subs.push(conn.subscribe_to_signal(Some(FDO), Some(FDO), Some("NotificationClosed"), Some(FDO_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
        let fdo = s.parameters.child_value(0).get::<u32>().unwrap_or(0);
        let mut st = s2.borrow_mut();
        if let Some(made) = st.by_fdo.remove(&fdo) {
            st.by_portal.remove(&(made.app_id, made.id));
        }
    }));
    Ok(Portal { conn: conn.clone(), object: Some(object), _subs: subs })
}

/// One `Notify` call for a portal notification; the engine's ID comes back asynchronously and is remembered (the same
/// `(app_id, id)` later replaces it).
fn add(conn: &gio::DBusConnection, state: &Rc<RefCell<State>>, app_id: String, id: String, c: Converted) {
    let replaces = state.borrow().by_portal.get(&(app_id.clone(), id.clone())).copied().unwrap_or(0);
    let hints: HashMap<String, Variant> = [("desktop-entry".to_string(), app_id.to_variant()), ("urgency".to_string(), c.urgency.to_variant())].into_iter().collect();
    let args = (app_id.as_str(), replaces, c.icon.as_str(), c.summary.as_str(), c.body.as_str(), c.actions.clone(), hints, -1i32).to_variant();
    let actions: ActionMap = c.map.into_iter().map(|(k, a, t)| (k, (a, t))).collect();
    let state = state.clone();
    conn.call(Some(FDO), FDO_PATH, FDO, "Notify", Some(&args), None, gio::DBusCallFlags::NO_AUTO_START, 2000, gio::Cancellable::NONE, move |r| match r {
        Ok(reply) => {
            let fdo = reply.child_value(0).get::<u32>().unwrap_or(0);
            let mut st = state.borrow_mut();
            st.by_portal.insert((app_id.clone(), id.clone()), fdo);
            st.by_fdo.insert(fdo, Made { app_id, id, actions });
        }
        Err(e) => eprintln!("normandy-notify: portal notification not shown (the notification server did not answer): {e}"),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(items: Vec<(&str, Variant)>) -> HashMap<String, Variant> {
        items.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    #[test]
    fn a_portal_notification_becomes_a_notify_call() {
        let button: HashMap<String, Variant> = dict(vec![("label", "Reply".to_variant()), ("action", "app.reply".to_variant()), ("target", 7i32.to_variant())]);
        let n = dict(vec![
            ("title", "New message".to_variant()),
            ("body", "plain".to_variant()),
            ("markup-body", "<b>rich</b>".to_variant()),
            ("priority", "urgent".to_variant()),
            ("icon", ("themed", vec!["mail-unread".to_string()].to_variant()).to_variant()),
            ("default-action", "app.open".to_variant()),
            ("buttons", vec![button].to_variant()),
        ]);
        let c = convert(&n);
        assert_eq!((c.summary.as_str(), c.body.as_str(), c.icon.as_str(), c.urgency), ("New message", "<b>rich</b>", "mail-unread", 2));
        assert_eq!(c.actions, ["default", "", "btn-0", "Reply"]);
        assert_eq!(c.map.iter().map(|(k, a, _)| (k.as_str(), a.as_str())).collect::<Vec<_>>(), [("default", "app.open"), ("btn-0", "app.reply")]);
        assert_eq!(c.map[1].2.as_ref().and_then(|t| t.get::<i32>()), Some(7));
    }

    #[test]
    fn missing_pieces_are_plain_defaults() {
        let c = convert(&dict(vec![("title", "Only a title".to_variant()), ("body", "b".to_variant())]));
        assert_eq!((c.body.as_str(), c.icon.as_str(), c.urgency, c.actions.len()), ("b", "", 1, 0));
        // a button without a label or action is skipped; a file icon is its path
        let bad: HashMap<String, Variant> = dict(vec![("label", "".to_variant()), ("action", "x".to_variant())]);
        let c = convert(&dict(vec![("buttons", vec![bad].to_variant()), ("icon", ("file", "file:///tmp/a.png").to_variant())]));
        assert!(c.actions.is_empty());
        assert_eq!(c.icon, "/tmp/a.png");
        assert_eq!(convert(&dict(vec![("priority", "low".to_variant())])).urgency, 0);
        assert_eq!(convert(&dict(vec![("priority", "high".to_variant())])).urgency, 1);
    }
}
