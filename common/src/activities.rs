//! KDE Activities: which one is current (plan D12). `org.kde.ActivityManager` (kactivitymanagerd) answers
//! `CurrentActivity` on `/ActivityManager/Activities` and announces `CurrentActivityChanged(s)`. Plasma keeps a desktop
//! containment per (screen, activity), so the desktop layer follows the current one. Without the service (no activities,
//! another desktop) `current` is None and callers use the empty id.

use gtk::gio;
use gtk::glib;

pub const SERVICE: &str = "org.kde.ActivityManager";
pub const PATH: &str = "/ActivityManager/Activities";
pub const INTERFACE: &str = "org.kde.ActivityManager.Activities";

/// The current activity's UUID: one blocking call (1.5 s at most). None when the service is not on the bus.
pub fn current() -> Option<String> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let reply = conn
        .call_sync(Some(SERVICE), PATH, INTERFACE, "CurrentActivity", None, None, gio::DBusCallFlags::NONE, 1500, gio::Cancellable::NONE)
        .ok()?;
    reply.get::<(String,)>().map(|(id,)| id).filter(|id| !id.is_empty())
}

/// What `CurrentActivityChanged` carries: the new id.
pub fn parse_changed(parameters: &glib::Variant) -> Option<String> {
    parameters.get::<(String,)>().map(|(id,)| id)
}

/// A live subscription to `CurrentActivityChanged`; dropping it stops the callbacks.
pub struct Watch {
    _subscription: gio::SignalSubscription,
}

/// Calls `on_change(new id)` on the main loop whenever the current activity changes. None without a session bus.
pub fn watch(on_change: impl Fn(String) + 'static) -> Option<Watch> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let subscription = conn.subscribe_to_signal(Some(SERVICE), Some(INTERFACE), Some("CurrentActivityChanged"), Some(PATH), None, gio::DBusSignalFlags::NONE, move |s| {
        if let Some(id) = parse_changed(s.parameters) {
            on_change(id);
        }
    });
    Some(Watch { _subscription: subscription })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::glib::prelude::*;

    #[test]
    fn the_changed_signal_carries_the_new_id() {
        assert_eq!(parse_changed(&("2976b928-test",).to_variant()), Some("2976b928-test".to_string()));
        assert_eq!(parse_changed(&(1u32,).to_variant()), None, "a wrong shape is ignored");
    }
}
