//! `panels.conf` (plan A4, decision D4): the code presets in `defs.rs` with the owner's overrides on top. A bad value
//! keeps the preset and gives one warning line; an unknown group or key is a warning too, never an error.
//!
//! ```text
//!     # ~/.config/normandy-shell/panels.conf
//!     # comments are whole lines (a value is everything after the `=`)
//!     [main]
//!     # enabled: off | compare | on;  screens: all | 0 | 0,1 (Plasma screen numbers)
//!     enabled = compare
//!     screens = 0
//!     [right-dock]
//!     enabled = on
//!     # edge: top | bottom | left | right
//!     edge = right
//!     thickness = 36
//!     # length: fill | fit | <min>-<max>;  align: start | center | end
//!     length = 226-339
//!     align = start
//!     offset = 127
//!     floating = true
//!     # visibility / pinned_visibility: normal | autohide | dodge | below
//!     visibility = dodge
//!     pinned_visibility = below
//! ```
//!
//! The main bar's window is still drawn by `bar.rs` (fixed 40 px, bottom, full width): for `main` only `enabled`, `screens`, `visibility`
//! and `pinned_visibility` take effect (A10: its pin and auto-hide are live); the geometry keys do not.

use std::path::PathBuf;

use gtk::glib;
use normandy_common::kde_settings::parse_kconfig;

use crate::defs::{presets, Align, Enabled, Length, PanelDef, PanelEdge, Screens, Visibility};

/// `$XDG_CONFIG_HOME/normandy-shell/panels.conf`.
pub fn config_path() -> PathBuf {
    glib::user_config_dir().join("normandy-shell").join("panels.conf")
}

fn parse_edge(s: &str) -> Option<PanelEdge> {
    match s.trim().to_ascii_lowercase().as_str() {
        "top" => Some(PanelEdge::Top),
        "bottom" => Some(PanelEdge::Bottom),
        "left" => Some(PanelEdge::Left),
        "right" => Some(PanelEdge::Right),
        _ => None,
    }
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// A number of pixels, 0 or more.
fn parse_px(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

/// The presets with `text` (panels.conf's contents) applied, and one sorted warning per ignored line.
pub fn apply(text: &str) -> (Vec<PanelDef>, Vec<String>) {
    let mut defs = presets();
    let mut warnings = Vec::new();
    for (group, keys) in parse_kconfig(text) {
        let Some(def) = defs.iter_mut().find(|d| d.id == group) else {
            warnings.push(format!("unknown panel [{group}] ignored"));
            continue;
        };
        for (key, value) in keys {
            let ok = match key.as_str() {
                "enabled" => Enabled::parse(&value).map(|v| def.enabled = v).is_some(),
                "screens" => Screens::parse(&value).map(|v| def.screens = v).is_some(),
                "edge" => parse_edge(&value).map(|v| def.edge = v).is_some(),
                "thickness" => parse_px(&value).filter(|v| *v > 0.0).map(|v| def.thickness = v).is_some(),
                "length" => Length::parse(&value).map(|v| def.length = v).is_some(),
                "align" => Align::parse(&value).map(|v| def.align = v).is_some(),
                "offset" => parse_px(&value).map(|v| def.offset = v).is_some(),
                "floating" => parse_bool(&value).map(|v| def.floating = v).is_some(),
                "visibility" => Visibility::parse(&value).map(|v| def.visibility = v).is_some(),
                "pinned_visibility" => Visibility::parse(&value).map(|v| def.pinned_visibility = Some(v)).is_some(),
                _ => {
                    warnings.push(format!("unknown key [{group}] {key} ignored"));
                    continue;
                }
            };
            if !ok {
                warnings.push(format!("[{group}] {key} = {value:?} is not valid, the preset is kept"));
            }
        }
    }
    warnings.sort();
    (defs, warnings)
}

static SHELL_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `normandy-panel --shell` (the shell-mode unit, plasmashell stopped): see `for_shell_mode`. Set before the module starts.
pub fn set_shell_mode(on: bool) {
    SHELL_MODE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// `Compare` (an overlay over plasmashell's own panel, never hiding, reserving nothing) only makes sense beside that panel;
/// with plasmashell stopped there is none, so a `Compare` panel becomes the real (`On`) one. `Off` stays off.
pub fn for_shell_mode(mut defs: Vec<PanelDef>) -> Vec<PanelDef> {
    for d in &mut defs {
        if d.enabled == Enabled::Compare {
            d.enabled = Enabled::On;
        }
    }
    defs
}

/// Reads panels.conf (the presets when it is missing) and logs every ignored line; in shell mode, `for_shell_mode` on top.
pub fn load() -> Vec<PanelDef> {
    let path = config_path();
    let defs = match std::fs::read_to_string(&path) {
        Ok(text) => {
            let (defs, warnings) = apply(&text);
            for w in warnings {
                eprintln!("normandy-panel: {}: {w}", path.display());
            }
            defs
        }
        Err(_) => presets(),
    };
    if SHELL_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        for_shell_mode(defs)
    } else {
        defs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(defs: &'a [PanelDef], id: &str) -> &'a PanelDef {
        defs.iter().find(|d| d.id == id).unwrap()
    }

    #[test]
    fn shell_mode_makes_the_compare_overlay_the_real_panel_and_leaves_off_panels_off() {
        let defs = for_shell_mode(presets());
        assert_eq!(get(&defs, crate::defs::MAIN).enabled, Enabled::On, "the main bar's Compare default");
        assert_eq!(get(&defs, "right-dock").enabled, Enabled::Off);
        // panels.conf still decides: an explicit `off` stays off
        let (defs, _) = apply("[main]\nenabled = off\n");
        assert_eq!(get(&for_shell_mode(defs), crate::defs::MAIN).enabled, Enabled::Off);
    }

    #[test]
    fn no_file_text_gives_the_presets() {
        let (defs, warnings) = apply("");
        assert_eq!(defs, presets());
        assert!(warnings.is_empty());
    }

    #[test]
    fn every_key_overrides_its_field() {
        let (defs, warnings) = apply(
            "[right-dock]\nenabled = on\nscreens = 0,1\nedge = left\nthickness = 40\nlength = 226-339\nalign = start\noffset = 127\nfloating = false\nvisibility = below\npinned_visibility = normal\n",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let d = get(&defs, "right-dock");
        assert_eq!((d.enabled, d.edge, d.align), (Enabled::On, PanelEdge::Left, Align::Start));
        assert_eq!((d.thickness, d.offset, d.floating, d.visibility), (40.0, 127.0, false, Visibility::Below));
        assert_eq!(d.pinned_visibility, Some(Visibility::Normal));
        assert_eq!(d.screens, Screens::Only(vec![0, 1]));
        assert_eq!(d.length, Length::Content { min: 226.0, max: 339.0 });
        assert_eq!(get(&defs, "top-bar"), get(&presets(), "top-bar"), "other panels are untouched");
    }

    #[test]
    fn pinned_visibility_overrides_none_preset_and_rejects_invalid_values() {
        let (defs, warnings) = apply("[top-bar]\npinned_visibility = AutoHide\n[right-dock]\npinned_visibility = sticky\n");
        assert_eq!(get(&defs, "top-bar").pinned_visibility, Some(Visibility::AutoHide));
        assert_eq!(
            get(&defs, "right-dock").pinned_visibility,
            Some(Visibility::Below),
            "invalid value keeps the preset"
        );
        assert_eq!(
            warnings,
            ["[right-dock] pinned_visibility = \"sticky\" is not valid, the preset is kept"]
        );
    }

    #[test]
    fn bad_values_and_unknown_names_keep_the_preset_and_warn() {
        let (defs, warnings) = apply("[top-bar]\nenabled = maybe\nthickness = 0\nwidth = 9\n[nope]\nenabled = on\n");
        assert_eq!(defs, presets());
        assert_eq!(
            warnings,
            [
                "[top-bar] enabled = \"maybe\" is not valid, the preset is kept",
                "[top-bar] thickness = \"0\" is not valid, the preset is kept",
                "unknown key [top-bar] width ignored",
                "unknown panel [nope] ignored",
            ]
        );
    }
}
