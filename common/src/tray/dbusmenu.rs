//! Client of normandy-menu's dbusmenu popup (`menu/dbus/io.github.terminus_star.NormandyDBusMenu.xml`): "show this app's tray menu at this
//! point, in the shell's menu style". The menu is built in normandy-menu by libdbusmenu-lxqt from the item's own menu object;
//! choosing an entry sends the click to the app, so all that comes back is that the menu is gone ([`is_open`]).
//!
//! Bus: `io.github.terminus_star.NormandyMenu`, object `/io/github/terminus_star/NormandyDBusMenu`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gio;
use gtk::prelude::*;

const SERVICE: &str = "io.github.terminus_star.NormandyMenu";
const PATH: &str = "/io/github/terminus_star/NormandyDBusMenu";
const INTERFACE: &str = "io.github.terminus_star.NormandyDBusMenu";

struct Client {
    connection: gio::DBusConnection,
    /// A menu was asked for and its DBusMenuClosed has not come yet.
    open: Rc<Cell<bool>>,
    warned: Cell<bool>,
    _sub: gio::SignalSubscription,
}

thread_local! {
    static CLIENT: RefCell<Option<Rc<Client>>> = const { RefCell::new(None) };
}

fn client() -> Option<Rc<Client>> {
    CLIENT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let connection = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
            let open = Rc::new(Cell::new(false));
            let flag = Rc::clone(&open);
            let sub = connection.subscribe_to_signal(Some(SERVICE), Some(INTERFACE), Some("DBusMenuClosed"), Some(PATH), None, gio::DBusSignalFlags::NONE, move |_| {
                flag.set(false);
            });
            *slot = Some(Rc::new(Client { connection, open, warned: Cell::new(false), _sub: sub }));
        }
        slot.clone()
    })
}

/// Shows the dbusmenu `path` of the bus name `service` with its top-left corner at (x, y) of `output` (output-logical pixels;
/// Qt moves it inside the output, and above the point when there is no room below, as for any menu). `icon_theme_path` is the
/// item's `IconThemePath` ("" if none). Returns false when there is no session bus; a missing normandy-menu is logged once.
pub fn show(service: &str, path: &str, output: &str, x: i32, y: i32, icon_theme_path: &str) -> bool {
    let Some(c) = client() else { return false };
    c.open.set(true);
    let args = (service.to_string(), path.to_string(), output.to_string(), x, y, icon_theme_path.to_string()).to_variant();
    let keep = Rc::clone(&c);
    c.connection.call(Some(SERVICE), PATH, INTERFACE, "ShowDBusMenu", Some(&args), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE, move |r| {
        if let Err(e) = r {
            keep.open.set(false);
            if !keep.warned.replace(true) {
                eprintln!("tray: normandy-menu cannot show the item's menu ({e}); is it built with NORMANDY_DBUSMENU?");
            }
        }
    });
    true
}

/// True from a `show` until the host says the menu is gone.
pub fn is_open() -> bool {
    client().is_some_and(|c| c.open.get())
}
