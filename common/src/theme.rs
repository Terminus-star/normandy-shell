//! The shell's shared colour palette (audit X-6: one theme preset instead of a copy of the game's colours in every
//! crate). The defaults below are the panel's colours as they were drawn before this module existed (ME1 / login
//! screen values, see panel/src/paint.rs for where each one is used); any of them can be overridden by the user in
//! `$XDG_CONFIG_HOME/normandy-shell/theme.conf` (usually ~/.config/normandy-shell/theme.conf), KConfig style:
//!
//! ```text
//! [Colors]
//! accent = #ff9142
//! clock_text = #ffffff
//! ```
//!
//! Values are `#rrggbb`. Opacities stay in the drawing code (they belong to the shape, not the colour). An unknown
//! group or key, or a value that is not `#rrggbb`, is ignored with one log line; a missing file means the defaults.
//! Every key is documented in theme/README.md ("Shell palette: theme.conf"). Only normandy-panel reads it so far, once
//! at start (no live reload yet).

use std::path::PathBuf;

use gtk::glib;

use crate::draw::Rgb;
use crate::kde_settings::parse_kconfig;

/// The one place that lists each colour: its field, its theme.conf key, and its default. The macro (a `macro_rules!`
/// declarative macro) writes the struct, its `Default`, the key list and the key -> field lookup from this one list,
/// so the three can never disagree.
macro_rules! palette {
    ($( $(#[doc = $doc:literal])* $field:ident = $key:literal, $default:literal; )*) => {
        /// The named colours, see the module docs. `Palette::default()` is today's look.
        #[derive(Clone, Copy)]
        pub struct Palette {
            $( $(#[doc = $doc])* pub $field: Rgb, )*
        }

        impl Default for Palette {
            fn default() -> Self {
                Self { $( $field: hex($default), )* }
            }
        }

        impl Palette {
            /// Every key of the `[Colors]` group, in the documented order.
            pub const KEYS: &'static [&'static str] = &[$($key),*];

            /// The colour behind `key`, as the drawing code sees it.
            pub fn get(&self, key: &str) -> Option<Rgb> {
                match key {
                    $( $key => Some(self.$field), )*
                    _ => None,
                }
            }

            fn slot(&mut self, key: &str) -> Option<&mut Rgb> {
                match key {
                    $( $key => Some(&mut self.$field), )*
                    _ => None,
                }
            }
        }
    };
}

palette! {
    /// The orange separator lines (login screen pal.selected / pal.accent).
    accent = "accent", 0xff9142;
    /// The clock's time and the pill's text.
    clock_text = "clock_text", 0xffffff;
    /// The clock's date: the game's label colour (the login screen's pal.help is 1 off: #9acbcb).
    label = "label", 0x99cccc;
    /// The current desktop's number in the pager (ME1 selected text).
    selected_text = "selected_text", 0x99ffff;
    /// The tooltip's text (the tutorial band's $Myriad text).
    tip_text = "tip_text", 0x8cdbdc;
    /// An idle desktop's number: the game's #3199c6 lightened to 4.5:1 on the idle cell.
    pager_text = "pager_text", 0x7bbedb;
    /// A hovered desktop's number: the game's #ff9142 lightened to 4.5:1 on the orange bar.
    pager_hover_text = "pager_hover_text", 0xffb47e;
    /// Symbolic icons (pin, maximize) are filled with this: Citadel's `ink` (theme/gen_theme.py).
    icon_ink = "icon_ink", 0xccffff;
    /// The pill's track (the game's progress / stat bar).
    pill_track = "pill_track", 0x012343;
    /// The pill's outline.
    pill_rim = "pill_rim", 0x818ba4;
    /// The glass floor's dark navy strip (GlassFloor.qml).
    glass_floor = "glass_floor", 0x02081c;
    /// The glass floor's blue glow at the top, the middle and the bottom edge.
    glass_glow_top = "glass_glow_top", 0x508ce1;
    glass_glow_middle = "glass_glow_middle", 0x4691eb;
    glass_glow_bottom = "glass_glow_bottom", 0x3c96ff;
    /// The glass floor's metallic rim along the top edge: both ends, and the bright middle.
    glass_rim_edge = "glass_rim_edge", 0x96b9e6;
    glass_rim_middle = "glass_rim_middle", 0xbed7f5;
    /// The tooltip's band (the game's tutorial / hint band, GUI_SF_Tutorial), its glow and its edge lines.
    tip_band = "tip_band", 0x020d44;
    tip_glow = "tip_glow", 0x6379d6;
    tip_line = "tip_line", 0xa5d7de;
    /// The clock's frame: the Inventory plate's fill and rim.
    clock_frame_fill = "clock_frame_fill", 0x243760;
    clock_frame_rim = "clock_frame_rim", 0x4471b3;
    /// The hover bar (MainMenu shape 41): gradient inside, gradient outside, outline.
    hover_inner = "hover_inner", 0x753002;
    hover_outer = "hover_outer", 0xdc671b;
    hover_outline = "hover_outline", 0xff9c5b;
    /// The selected bar (the loot / codex "selected" card): gradient inside, gradient outside, outline.
    selected_inner = "selected_inner", 0x2c82ba;
    selected_outer = "selected_outer", 0x53afd7;
    selected_outline = "selected_outline", 0x93c4e3;
    /// The pager's idle cell (the game's PCInventory category tab) and its outline.
    idle_cell = "idle_cell", 0x194c65;
    idle_cell_outline = "idle_cell_outline", 0x288dba;
}

/// 0xrrggbb -> Rgb.
const fn hex(v: u32) -> Rgb {
    Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Rgb -> "#rrggbb" (the theme.conf form).
pub fn to_hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

/// "#rrggbb" (upper or lower case) -> Rgb; anything else is None.
pub fn parse_hex(value: &str) -> Option<Rgb> {
    let digits = value.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some(Rgb(byte(0)?, byte(2)?, byte(4)?))
}

/// The defaults with the overrides in `text` (theme.conf's contents) applied, and one message per ignored line,
/// sorted so the log reads the same every time.
pub fn parse(text: &str) -> (Palette, Vec<String>) {
    let mut palette = Palette::default();
    let mut warnings = Vec::new();
    for (group, keys) in parse_kconfig(text) {
        if group != "Colors" {
            warnings.push(format!("unknown group [{group}] ignored"));
            continue;
        }
        for (key, value) in keys {
            match (palette.slot(&key), parse_hex(&value)) {
                (Some(slot), Some(rgb)) => *slot = rgb,
                (Some(_), None) => warnings.push(format!("[Colors] {key} = {value:?} is not #rrggbb, default kept")),
                (None, _) => warnings.push(format!("unknown key [Colors] {key} ignored")),
            }
        }
    }
    warnings.sort();
    (palette, warnings)
}

/// `$XDG_CONFIG_HOME/normandy-shell/theme.conf`.
pub fn config_path() -> PathBuf {
    glib::user_config_dir().join("normandy-shell").join("theme.conf")
}

/// Reads theme.conf (defaults when it is missing) and logs every ignored line, prefixed with `who` (the program).
pub fn load(who: &str) -> Palette {
    let path = config_path();
    let Ok(text) = std::fs::read_to_string(&path) else { return Palette::default() };
    let (palette, warnings) = parse(&text);
    for w in warnings {
        eprintln!("{who}: {}: {w}", path.display());
    }
    palette
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defaults are exactly the colours the panel drew before theme.conf existed (panel/src/bar.rs as backed up
    /// in scratch/panel-backup/a1/): changing one here changes the panel's look.
    #[test]
    fn the_defaults_are_the_panels_colours() {
        let want = [
            ("accent", "#ff9142"),
            ("clock_text", "#ffffff"),
            ("label", "#99cccc"),
            ("selected_text", "#99ffff"),
            ("tip_text", "#8cdbdc"),
            ("pager_text", "#7bbedb"),
            ("pager_hover_text", "#ffb47e"),
            ("icon_ink", "#ccffff"),
            ("pill_track", "#012343"),
            ("pill_rim", "#818ba4"),
            ("glass_floor", "#02081c"),
            ("glass_glow_top", "#508ce1"),
            ("glass_glow_middle", "#4691eb"),
            ("glass_glow_bottom", "#3c96ff"),
            ("glass_rim_edge", "#96b9e6"),
            ("glass_rim_middle", "#bed7f5"),
            ("tip_band", "#020d44"),
            ("tip_glow", "#6379d6"),
            ("tip_line", "#a5d7de"),
            ("clock_frame_fill", "#243760"),
            ("clock_frame_rim", "#4471b3"),
            ("hover_inner", "#753002"),
            ("hover_outer", "#dc671b"),
            ("hover_outline", "#ff9c5b"),
            ("selected_inner", "#2c82ba"),
            ("selected_outer", "#53afd7"),
            ("selected_outline", "#93c4e3"),
            ("idle_cell", "#194c65"),
            ("idle_cell_outline", "#288dba"),
        ];
        let p = Palette::default();
        assert_eq!(Palette::KEYS, want.map(|(k, _)| k), "every key pinned, in the documented order");
        for (key, hex) in want {
            assert_eq!(to_hex(p.get(key).unwrap()), hex, "{key}");
        }
        // the glass floor's stops were written as 80.0 / 255.0 etc.: the same numbers
        assert_eq!((p.glass_glow_top.0, p.glass_glow_top.1, p.glass_glow_top.2), (80, 140, 225));
    }

    #[test]
    fn a_key_overrides_only_its_colour() {
        let (p, warnings) = parse("# my theme\n[Colors]\naccent = #00FF7f\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(to_hex(p.accent), "#00ff7f", "upper case is accepted");
        let d = Palette::default();
        for key in Palette::KEYS.iter().filter(|k| **k != "accent") {
            assert_eq!(to_hex(p.get(key).unwrap()), to_hex(d.get(key).unwrap()), "{key} untouched");
        }
    }

    #[test]
    fn bad_values_unknown_keys_and_groups_are_ignored_with_a_message() {
        let (p, warnings) = parse("[Colors]\naccent = ff9142\nlabel = #12345\nclock_text = #gggggg\nbogus = #000000\n[Fonts]\ntitle = Slider\n");
        let d = Palette::default();
        for key in ["accent", "label", "clock_text"] {
            assert_eq!(to_hex(p.get(key).unwrap()), to_hex(d.get(key).unwrap()), "{key} keeps its default");
        }
        assert_eq!(warnings.len(), 5, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("unknown key [Colors] bogus")));
        assert!(warnings.iter().any(|w| w.contains("unknown group [Fonts]")));
        assert!(warnings.iter().filter(|w| w.contains("is not #rrggbb")).count() == 3);
    }

    #[test]
    fn keys_outside_any_group_are_reported() {
        let (_, warnings) = parse("accent = #000000\n");
        assert_eq!(warnings, vec!["unknown group [<default>] ignored".to_string()]);
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(parse_hex("#0a0B0c").map(to_hex).as_deref(), Some("#0a0b0c"));
        for bad in ["", "#", "#12345", "#1234567", "123456", "#12 456", "#+12345"] {
            assert!(parse_hex(bad).is_none(), "{bad:?}");
        }
    }
}
