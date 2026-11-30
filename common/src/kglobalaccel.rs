//! A small client for KDE's global shortcut service (`org.kde.KGlobalAccel`, inside kwin_wayland), for programs that
//! register actions under ANY component name. The wire calls are the ones a KF6 client makes (read from kglobalacceld's
//! sources: `doRegister`, `setShortcutKeys`, `setInactive`; presses arrive as the signal `globalShortcutPressed` on
//! `/component/<name>`). The HUD's `src/mediakeys.rs` has its own copy for the component `normandy-hud`.
//!
//! Rules of the daemon that matter here: a key is only grabbed while its action is "present" (a client called
//! `setShortcutKeys` with SetPresent and has not called `setInactive`); the daemon does not watch its clients, so a
//! program that dies leaves its keys grabbed; `globalShortcutPressed` is a broadcast signal, so it reaches whoever listens,
//! whichever program registered the action.
//!
//! `register` follows the keys the daemon already stores for an action (the owner's kglobalshortcutsrc) and only uses
//! the given keys for an action the daemon has never seen; it never forces keys (no NoAutoloading) and sends the
//! default only through `keys`, so an action that exists keeps the user's choice.
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

pub const SERVICE: &str = "org.kde.kglobalaccel";
const CALL_TIMEOUT_MS: i32 = 3000;
/// `SetShortcutFlag` of kglobalacceld: SetPresent = 2, IsDefault = 8.
const SET_PRESENT: u32 = 2;
const IS_DEFAULT: u32 = 8;

/// The D-Bus object path of a component: "/component/" plus its unique name with every character that is not
/// A-Z, a-z, 0-9 or _ replaced by _ (kglobalacceld's `dbusPath`).
pub fn component_path(unique: &str) -> String {
    let tail: String = unique.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    format!("/component/{tail}")
}

/// The four strings the daemon wants: component, action, component's friendly name, action's friendly name.
pub fn action_id(component: &str, component_friendly: &str, action: &str, friendly: &str) -> Vec<String> {
    vec![component.into(), action.into(), component_friendly.into(), friendly.into()]
}

/// Key sequences as the daemon wants them: a list of sequences, each four Qt key codes (unused ones 0).
pub fn keys(codes: &[i32]) -> Vec<(Vec<i32>,)> {
    codes.iter().map(|&c| (vec![c, 0, 0, 0],)).collect()
}

fn call(bus: &gio::DBusConnection, method: &str, params: glib::Variant) -> Result<glib::Variant, glib::Error> {
    bus.call_sync(
        Some(SERVICE),
        "/kglobalaccel",
        "org.kde.KGlobalAccel",
        method,
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        CALL_TIMEOUT_MS,
        gio::Cancellable::NONE,
    )
}

/// Registers an action and marks it present, so its keys are grabbed. For an action the daemon stores already, the stored
/// keys stay; for a new one `default_codes` become both its keys and its default.
pub fn register(bus: &gio::DBusConnection, id: &[String], default_codes: &[i32]) -> Result<(), glib::Error> {
    call(bus, "doRegister", (id.to_vec(),).to_variant())?;
    call(bus, "setShortcutKeys", (id.to_vec(), keys(default_codes), SET_PRESENT).to_variant())?;
    // a no-op when the stored default is the same (the daemon only writes on a difference)
    call(bus, "setShortcutKeys", (id.to_vec(), keys(default_codes), IS_DEFAULT).to_variant())?;
    Ok(())
}

/// Gives the action's keys back (waits for the answer, so a quitting program does not lose the call).
pub fn set_inactive(bus: &gio::DBusConnection, id: &[String]) {
    let _ = call(bus, "setInactive", (id.to_vec(),).to_variant());
}

/// Calls `on_press(action)` for every press of an action of `component`. Keep the subscription alive.
pub fn listen(bus: &gio::DBusConnection, component: &str, on_press: impl Fn(&str) + 'static) -> gio::SignalSubscription {
    let component = component.to_string();
    bus.subscribe_to_signal(
        Some(SERVICE),
        Some("org.kde.kglobalaccel.Component"),
        Some("globalShortcutPressed"),
        Some(&component_path(&component)),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some((c, action, _timestamp)) = signal.parameters.get::<(String, String, i64)>() {
                if c == component {
                    on_press(&action);
                }
            }
        },
    )
}

/// True when some program owns the bus name (`org.freedesktop.DBus.NameHasOwner`); false when it cannot be asked.
pub fn name_has_owner(bus: &gio::DBusConnection, name: &str) -> bool {
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(name,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        CALL_TIMEOUT_MS,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|v| v.get::<(bool,)>())
    .is_some_and(|(owned,)| owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_component_path_follows_the_daemons_rule() {
        assert_eq!(component_path("plasmashell"), "/component/plasmashell");
        assert_eq!(component_path("normandy-hud"), "/component/normandy_hud");
        assert_eq!(component_path("a b|c"), "/component/a_b_c");
    }

    #[test]
    fn the_wire_types_match_what_the_daemon_declares() {
        // doRegister(as), setShortcutKeys(asa(ai)u), as the HUD's mediakeys.rs checks against busctl introspect
        let id = action_id("c", "C", "a", "A");
        assert_eq!(id.len(), 4);
        assert_eq!((id.clone(),).to_variant().type_().as_str(), "(as)");
        assert_eq!((id, keys(&[1, 2]), 2u32).to_variant().type_().as_str(), "(asa(ai)u)");
        assert_eq!(keys(&[7]), vec![(vec![7, 0, 0, 0],)]);
        assert!(keys(&[]).is_empty(), "no keys is an empty list: the action is registered without a key");
    }
}
