//! Code shared by the Normandy desktop programs (the HUD, the panel and the tab indicator). Each program is its
//! own executable and process; this library is compiled into each of them, so the code exists once in the source.

pub mod activities;
pub mod anim;
pub mod audio;
pub mod clock;
pub mod dnd_menu;
pub mod draw;
pub mod hud_art;
pub mod files;
pub mod icons;
pub mod kde_settings;
pub mod kglobalaccel;
pub mod kwin_report;
pub mod me_art;
pub mod menu_client;
pub mod screens;
pub mod spring;
pub mod tasks;
pub mod text;
pub mod theme;
pub mod tray;

/// Where a file the programs read at run time (assets, KWin scripts) is: `rel` (its path from the repository's top)
/// under `NORMANDY_SHARE_DIR` when that was set at BUILD time (the normandy-shell package sets
/// /usr/share/normandy-shell), else `dev`, its place in the source tree (every `cargo build` in the repository).
pub fn source_path(rel: &str, dev: &str) -> std::path::PathBuf {
    match option_env!("NORMANDY_SHARE_DIR") {
        Some(dir) => std::path::Path::new(dir).join(rel),
        None => std::path::PathBuf::from(dev),
    }
}
