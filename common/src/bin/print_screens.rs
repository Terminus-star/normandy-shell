//! Dev tool (plan A3): prints the monitors GDK has, KWin's `kde_output_order_v1` list and the resulting Plasma screen numbers.
//! Read-only towards the compositor: it binds one global on a connection of its own, reads the list and disconnects.
//!
//!     cargo run --release -p normandy-common --bin print_screens

use normandy_common::screens;
use normandy_common::tasks::registry;

fn main() {
    // A dev tool: without a display GDK has no monitors, and the output then lists KWin's order as it is.
    let _ = gtk::init();
    let gdk = screens::gdk_connectors();
    println!("GDK monitors, in GDK's order:      {gdk:?}");
    match registry::output_order() {
        Ok(order) => println!("kde_output_order_v1, Plasma's order: {order:?}"),
        Err(e) => println!("kde_output_order_v1:                 {e}"),
    }
    for (screen, connector) in screens::plasma_order(&gdk).iter().enumerate() {
        println!("screen {screen}: {connector}");
    }
}
