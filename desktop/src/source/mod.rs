//! The places the items come from (the `Source` trait is in model.rs). Only the gio backend so far: read-only, needs
//! nothing but GLib, and is what `--headless` uses. The plan's KIO helper client (D8) will sit next to it.

pub mod gio;
pub mod kio;
