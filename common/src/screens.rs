//! Plasma's screen numbers (plan A3, docs/plan-panels-tray.md).
//!
//! "Screen 0" in Plasma is the output KWin puts first in its `kde_output_order_v1` list, not the first monitor GDK happens to
//! list. The plan's panels name their screen by that number (the main bar on screen 0, the top bar on screen 1), so a panel
//! finds its output by index into this list instead of by connector name, which changes with the monitors plugged in.
//!
//! * `plasma_order`: the connectors in Plasma's order, screen 0 first. KWin's list (`registry::output_order`) limited to the
//!   monitors GDK has, then any monitor only GDK has (appended in GDK's order, so every monitor gets a number); KWin not
//!   answering (another compositor, an error) gives GDK's own order.
//! * `screen_index`: the number of a connector in an order.
//! * `gdk_connectors`: the monitors GDK has, by connector, in GDK's order (needs a display).
//!
//! The pure parts (`reconcile`, `screen_index`) are tested; the Wayland read is tested in `tasks/registry.rs` and checked live
//! with `cargo run --release -p normandy-common --bin print_screens`.

use gtk::gdk;
use gtk::prelude::*;

use crate::tasks::registry;

/// The connectors in Plasma's order (see the module comment). `gdk` is `gdk_connectors()`, passed in so the choice stays pure.
pub fn plasma_order(gdk: &[String]) -> Vec<String> {
    reconcile(registry::output_order().ok(), gdk)
}

/// KWin's `wayland` order (None: it gave none) joined with GDK's monitors `gdk`: KWin's order for the monitors GDK has, then the
/// ones only GDK has. Without any GDK monitor (no display) KWin's list is trusted as it is.
pub fn reconcile(wayland: Option<Vec<String>>, gdk: &[String]) -> Vec<String> {
    let wayland = wayland.unwrap_or_default();
    if gdk.is_empty() {
        return wayland;
    }
    let mut order: Vec<String> = Vec::new();
    for name in wayland.iter().filter(|n| gdk.contains(n)) {
        if !order.contains(name) {
            order.push(name.clone());
        }
    }
    for name in gdk {
        if !order.contains(name) {
            order.push(name.clone());
        }
    }
    order
}

/// The screen number of `connector` in `order`, if it is there.
pub fn screen_index(order: &[String], connector: &str) -> Option<usize> {
    order.iter().position(|c| c == connector)
}

/// The connectors of GDK's monitors, in GDK's order; empty without a display.
pub fn gdk_connectors() -> Vec<String> {
    let Some(display) = gdk::Display::default() else { return Vec::new() };
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>())
        .filter_map(|m| m.connector().map(|c| c.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn kwins_order_wins_over_gdks() {
        // Plasma puts the external monitor first; GDK lists the laptop panel first
        assert_eq!(reconcile(Some(v(&["DP-2", "eDP-1"])), &v(&["eDP-1", "DP-2"])), v(&["DP-2", "eDP-1"]));
    }

    #[test]
    fn a_monitor_gdk_does_not_have_is_dropped_and_one_kwin_does_not_list_is_appended() {
        assert_eq!(reconcile(Some(v(&["HDMI-A-1", "DP-2", "eDP-1"])), &v(&["eDP-1", "DP-2"])), v(&["DP-2", "eDP-1"]), "HDMI-A-1 is not a monitor GDK has");
        assert_eq!(reconcile(Some(v(&["DP-2"])), &v(&["eDP-1", "DP-2"])), v(&["DP-2", "eDP-1"]), "every GDK monitor gets a number");
    }

    #[test]
    fn without_kwins_list_gdks_order_is_used_and_without_gdk_kwins() {
        assert_eq!(reconcile(None, &v(&["eDP-1", "DP-2"])), v(&["eDP-1", "DP-2"]));
        assert_eq!(reconcile(Some(v(&["DP-2", "eDP-1"])), &[]), v(&["DP-2", "eDP-1"]));
        assert!(reconcile(None, &[]).is_empty());
    }

    #[test]
    fn a_name_listed_twice_counts_once() {
        assert_eq!(reconcile(Some(v(&["DP-2", "DP-2", "eDP-1"])), &v(&["eDP-1", "DP-2", "DP-2"])), v(&["DP-2", "eDP-1"]));
    }

    #[test]
    fn a_connector_is_found_by_its_place_in_the_order() {
        let order = v(&["DP-2", "eDP-1"]);
        assert_eq!(screen_index(&order, "DP-2"), Some(0));
        assert_eq!(screen_index(&order, "eDP-1"), Some(1));
        assert_eq!(screen_index(&order, "HDMI-A-1"), None);
    }
}
