//! Code shared by the Normandy desktop programs (the HUD, the panel and the tab indicator). Each program is its
//! own executable and process; this library is compiled into each of them, so the code exists once in the source.

pub mod anim;
pub mod audio;
pub mod draw;
pub mod kde_settings;
pub mod kwin_report;
pub mod menu_client;
pub mod tasks;
