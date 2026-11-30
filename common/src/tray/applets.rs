//! Client of the applet popup host in normandy-menu (`menu/dbus/io.github.terminus_star.NormandyApplets.xml`): "open Plasma's own popup for
//! this applet next to this icon". Any GTK panel can use it; it needs only the point the popup should touch.
//!
//! Bus: `io.github.terminus_star.NormandyMenu`, object `/io/github/terminus_star/NormandyApplets`. [`show`] is fire and forget (the host toggles: a second
//! request for the open applet closes it); the host's `AppletPopupOpened` / `AppletPopupClosed` signals feed [`is_open`], which
//! a panel uses to keep an auto-hiding bar on screen while a popup hangs off it.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::menu_client::LayerSurface;

const SERVICE: &str = "io.github.terminus_star.NormandyMenu";
const PATH: &str = "/io/github/terminus_star/NormandyApplets";
const INTERFACE: &str = "io.github.terminus_star.NormandyApplets";

/// The panel edge a layer surface sits on, in the words of the host's `anchor` argument. A surface anchored to one edge, or to
/// that edge plus both neighbours (a bar), is on that edge; the bottom wins for anything else.
pub fn anchor_name(s: &LayerSurface) -> &'static str {
    match (s.anchor_top, s.anchor_bottom, s.anchor_left, s.anchor_right) {
        (true, false, _, _) => "top",
        (false, true, _, _) => "bottom",
        (false, false, true, false) => "left",
        (false, false, false, true) => "right",
        _ => "bottom",
    }
}

/// The point to give `show` for a panel icon: where the popup should touch the panel, in output-logical pixels, and the anchor.
/// `size` is the panel window's size, `slot` the icon's centre in the window's own coordinates. The popup touches the panel's
/// inner edge: the top edge of a bottom bar, the bottom edge of a top bar, the left edge of a right dock, the right edge of a left
/// dock, centred on the icon along the panel.
pub fn popup_point(surface: &LayerSurface, size: (f64, f64), slot: (f64, f64)) -> (i32, i32, &'static str) {
    let (ox, oy) = surface.origin(size);
    let anchor = anchor_name(surface);
    let (x, y) = match anchor {
        "top" => (ox + slot.0, oy + size.1),
        "left" => (ox + size.0, oy + slot.1),
        "right" => (ox, oy + slot.1),
        _ => (ox + slot.0, oy),
    };
    (x.round() as i32, y.round() as i32, anchor)
}

/// Which applet popup is open, from the host's two signals. Pure, so the order rules are tested.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OpenState(Option<String>);

impl OpenState {
    pub fn opened(&mut self, applet: &str) {
        self.0 = Some(applet.to_string());
    }
    /// A close for an applet that is no longer the open one (a late signal after another opened) changes nothing.
    pub fn closed(&mut self, applet: &str) {
        if self.0.as_deref() == Some(applet) {
            self.0 = None;
        }
    }
    pub fn current(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

struct Client {
    connection: gio::DBusConnection,
    open: Rc<RefCell<OpenState>>,
    warned: std::cell::Cell<bool>,
    _subs: Vec<gio::SignalSubscription>,
}

thread_local! {
    static CLIENT: RefCell<Option<Rc<Client>>> = const { RefCell::new(None) };
}

fn client() -> Option<Rc<Client>> {
    CLIENT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
            let open: Rc<RefCell<OpenState>> = Rc::default();
            let subscribe = |signal: &'static str, f: fn(&mut OpenState, &str)| {
                let open = Rc::clone(&open);
                connection.subscribe_to_signal(Some(SERVICE), Some(INTERFACE), Some(signal), Some(PATH), None, gio::DBusSignalFlags::NONE, move |s| {
                    if let Some((applet,)) = s.parameters.get::<(String,)>() {
                        f(&mut open.borrow_mut(), &applet);
                    }
                })
            };
            let subs = vec![subscribe("AppletPopupOpened", OpenState::opened), subscribe("AppletPopupClosed", OpenState::closed)];
            *slot = Some(Rc::new(Client { connection, open, warned: std::cell::Cell::new(false), _subs: subs }));
        }
        slot.clone()
    })
}

/// Asks the host to open (or, when it is the open one, close) the popup of `applet` ("volume" or the plugin id
/// "org.kde.plasma.volume") against the point (x, y) of `output` (output-logical pixels; see the XML for what the point
/// means for each `anchor`). `token` is an xdg-activation token for this click, or "".
pub fn show(applet: &str, output: &str, x: i32, y: i32, anchor: &str, token: &str) {
    let Some(c) = client() else { return };
    let args = (applet.to_string(), output.to_string(), x, y, anchor.to_string(), token.to_string()).to_variant();
    let keep = Rc::clone(&c);
    c.connection.call(Some(SERVICE), PATH, INTERFACE, "ShowAppletPopup", Some(&args), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE, move |r| {
        if let Err(e) = r {
            if !keep.warned.replace(true) {
                eprintln!("tray: normandy-menu cannot show the applet popup ({e}); is it built with NORMANDY_APPLET_POPUPS?");
            }
        }
    });
}

/// Closes the open applet popup, if any.
pub fn close() {
    let Some(c) = client() else { return };
    c.connection.call(Some(SERVICE), PATH, INTERFACE, "CloseAppletPopup", None, None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE, |_: Result<glib::Variant, glib::Error>| {});
}

/// True while a popup of this host is open (as far as the signals told). False until the first call to [`show`] or [`is_open`]
/// has set the subscription up.
pub fn is_open() -> bool {
    client().is_some_and(|c| c.open.borrow().current().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface(top: bool, bottom: bool, left: bool, right: bool) -> LayerSurface {
        LayerSurface { anchor_left: left, anchor_right: right, anchor_top: top, anchor_bottom: bottom, margin_left: 0, margin_right: 0, margin_top: 0, margin_bottom: 0, output_name: String::new(), output_size: (1280.0, 800.0) }
    }

    #[test]
    fn the_anchor_is_the_edge_of_the_panel() {
        assert_eq!(anchor_name(&surface(false, true, true, true)), "bottom", "the main bar");
        assert_eq!(anchor_name(&surface(true, false, true, true)), "top", "the top bar");
        assert_eq!(anchor_name(&surface(false, false, false, true)), "right", "a dock on the right edge");
        assert_eq!(anchor_name(&surface(false, false, true, false)), "left");
        assert_eq!(anchor_name(&surface(true, false, false, true)), "top", "a floating bar anchored top + right");
        assert_eq!(anchor_name(&surface(false, false, false, false)), "bottom", "unanchored: the default");
    }

    #[test]
    fn the_popup_touches_the_inner_edge_of_the_panel() {
        // the main bar: 1280 x 40, anchored bottom + left + right, margin 0, on a 1280 x 800 output
        let bar = surface(false, true, true, true);
        assert_eq!(popup_point(&bar, (1280.0, 40.0), (1108.75, 20.0)), (1109, 760, "bottom"), "top edge of the bar, centred on the icon");
        // a top bar 30 px high
        let top = surface(true, false, true, true);
        assert_eq!(popup_point(&top, (1280.0, 30.0), (1000.0, 15.0)), (1000, 30, "top"));
        // a right dock 36 wide, 322 high, margin top 127 (421)
        let mut dock = surface(false, false, false, true);
        dock.margin_top = 127;
        dock.anchor_top = false;
        assert_eq!(popup_point(&dock, (36.0, 322.0), (18.0, 50.0)).2, "right");
        assert_eq!(popup_point(&dock, (36.0, 322.0), (18.0, 50.0)).0, 1244, "its left edge: 1280 - 36");
    }

    #[test]
    fn open_state_ignores_a_late_close() {
        let mut s = OpenState::default();
        s.opened("volume");
        s.opened("battery"); // the host closed volume (signal in flight) and opened battery
        s.closed("volume");
        assert_eq!(s.current(), Some("battery"));
        s.closed("battery");
        assert_eq!(s.current(), None);
    }
}
