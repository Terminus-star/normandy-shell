//! The KDE System Settings choices the panel follows. These files belong to System Settings / KConfig and keep
//! working without plasmashell, so the bar reads them directly and watches them for changes:
//!   * ~/.config/kdeglobals      [General] font            the UI font family and point size (Fonts page)
//!                               [Icons] Theme             the icon theme (Colors & Themes > Icons)
//!                               [KDE] AnimationDurationFactor  animation speed (General Behavior; 0 = no animations)
//!   * ~/.config/plasma-localerc [Formats] LC_TIME / LANG  the time locale (Region & Language), for 12 / 24-hour time
//!
//! The files are watched rather than relying on KConfig's D-Bus change signal (org.kde.kconfig.notify), because only
//! keys written with the Notify flag are announced that way; a file monitor sees every change.

use std::collections::HashMap;
use std::path::PathBuf;

use gtk::gio::{self, prelude::*};
use gtk::glib;

#[derive(Clone, Debug, PartialEq)]
pub struct KdeSettings {
    pub font_family: String,
    pub font_pt: f64,
    /// [General] smallestReadableFont's point size: Kirigami's `Theme.smallFont` (8 pt by default).
    pub small_pt: f64,
    /// ~/.config/kcmfonts [General] forceFontDPI: 0 = not forced (Qt then uses 96 dpi for font sizes).
    pub font_dpi: f64,
    pub icon_theme: String,
    /// 1 = normal speed, 0 = animations off; longer when > 1.
    pub animation_factor: f64,
    pub use_24h: bool,
    /// [KDE] WheelScrollLines (System Settings > Mouse/Touchpad "scrolling speed"): Qt's styleHints().wheelScrollLines,
    /// 3 by default. Kirigami scrolls 20 px per line for each wheel notch.
    pub wheel_scroll_lines: f64,
    /// [KDE] SmoothScroll: Kirigami animates wheel scrolling unless this is false (true by default).
    pub smooth_scroll: bool,
    /// [KDE] SingleClick: one click opens a file (System Settings > Workspace Behavior > General). False by default.
    pub single_click: bool,
    /// [KDE] DoubleClickInterval in ms (Qt's default 400): how close two clicks must be to count as a double click.
    pub double_click_ms: u32,
}

impl Default for KdeSettings {
    /// KDE's own defaults (Noto Sans 10, small font 8 pt, Breeze icons, normal speed); the time format follows the C library's default.
    fn default() -> Self {
        Self {
            font_family: "Noto Sans".into(),
            font_pt: 10.0,
            small_pt: 8.0,
            font_dpi: 0.0,
            icon_theme: "breeze".into(),
            animation_factor: 1.0,
            use_24h: true,
            wheel_scroll_lines: 3.0,
            smooth_scroll: true,
            single_click: false,
            double_click_ms: 400,
        }
    }
}

/// Parses a KConfig (INI-like) file into group -> key -> value. Group headers can be nested (`[A][B]` becomes "A][B");
/// localized and flagged keys (`Name[de]=`, `key[$e]=`) keep their brackets, so plain lookups never pick them up.
pub fn parse_kconfig(text: &str) -> HashMap<String, HashMap<String, String>> {
    let mut groups: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current = String::from("<default>");
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].to_string();
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            groups.entry(current.clone()).or_default().insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    groups
}

/// Undoes KConfig's value escapes: `\\s` space, `\\t` tab, `\\n` newline, `\\r` return, `\\\\` backslash, and `\\;` / `\\,`
/// (list separators written escaped). An unknown escape keeps its backslash; a lone trailing backslash stays.
pub fn unescape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(';') => out.push(';'),
            Some(',') => out.push(','),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// "Slider,10,-1,5,100,..." (Qt's QFont::toString) -> ("Slider", 10.0).
pub fn parse_font(value: &str) -> Option<(String, f64)> {
    let mut fields = value.split(',');
    let family = fields.next()?.trim().to_string();
    let pt = fields.next()?.trim().parse::<f64>().ok().filter(|p| *p > 0.0)?;
    (!family.is_empty()).then_some((family, pt))
}

/// Whether `locale` ("en_US.UTF-8", "de_DE.UTF-8"...) writes times on a 24-hour clock, from the C library's locale data
/// (`T_FMT` of that locale: "%r" / "%I" / "%p" mean 12-hour). None when the locale is not installed.
pub fn locale_uses_24h(locale: &str) -> Option<bool> {
    let c_locale = std::ffi::CString::new(locale).ok()?;
    // SAFETY: newlocale/nl_langinfo_l/freelocale are used as documented; the returned string is copied before the
    // locale object is freed.
    unsafe {
        let loc = libc::newlocale(libc::LC_TIME_MASK, c_locale.as_ptr(), std::ptr::null_mut());
        if loc.is_null() {
            return None;
        }
        let fmt = libc::nl_langinfo_l(libc::T_FMT, loc);
        let text = if fmt.is_null() { String::new() } else { std::ffi::CStr::from_ptr(fmt).to_string_lossy().into_owned() };
        libc::freelocale(loc);
        Some(!(text.contains("%r") || text.contains("%I") || text.contains("%l") || text.contains("%p")))
    }
}

fn config_path(name: &str) -> PathBuf {
    glib::user_config_dir().join(name)
}

/// Reads the current settings (missing files or keys fall back to KDE's defaults).
pub fn load() -> KdeSettings {
    let mut s = KdeSettings::default();
    if let Ok(text) = std::fs::read_to_string(config_path("kdeglobals")) {
        let g = parse_kconfig(&text);
        if let Some((family, pt)) = g.get("General").and_then(|k| k.get("font")).and_then(|v| parse_font(v)) {
            s.font_family = family;
            s.font_pt = pt;
        }
        if let Some((_family, pt)) = g.get("General").and_then(|k| k.get("smallestReadableFont")).and_then(|v| parse_font(v)) {
            s.small_pt = pt;
        }
        if let Some(theme) = g.get("Icons").and_then(|k| k.get("Theme")).filter(|t| !t.is_empty()) {
            s.icon_theme = theme.clone();
        }
        if let Some(f) = g.get("KDE").and_then(|k| k.get("AnimationDurationFactor")).and_then(|v| v.parse::<f64>().ok()) {
            s.animation_factor = f.max(0.0);
        }
        if let Some(n) = g.get("KDE").and_then(|k| k.get("WheelScrollLines")).and_then(|v| v.parse::<f64>().ok()).filter(|n| *n > 0.0) {
            s.wheel_scroll_lines = n;
        }
        if let Some(smooth) = g.get("KDE").and_then(|k| k.get("SmoothScroll")) {
            s.smooth_scroll = smooth != "false";
        }
        if let Some(single) = g.get("KDE").and_then(|k| k.get("SingleClick")) {
            s.single_click = single == "true";
        }
        if let Some(ms) = g.get("KDE").and_then(|k| k.get("DoubleClickInterval")).and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 0) {
            s.double_click_ms = ms;
        }
    }
    if let Some(dpi) = std::fs::read_to_string(config_path("kcmfonts"))
        .ok()
        .and_then(|t| parse_kconfig(&t).get("General").and_then(|k| k.get("forceFontDPI")).and_then(|v| v.parse::<f64>().ok()))
    {
        s.font_dpi = dpi.max(0.0);
    }
    let locale = std::fs::read_to_string(config_path("plasma-localerc"))
        .ok()
        .map(|t| parse_kconfig(&t))
        .and_then(|g| g.get("Formats").and_then(|k| k.get("LC_TIME").or_else(|| k.get("LANG"))).cloned())
        .or_else(|| std::env::var("LC_TIME").ok())
        .or_else(|| std::env::var("LANG").ok());
    if let Some(use_24h) = locale.as_deref().and_then(locale_uses_24h) {
        s.use_24h = use_24h;
    }
    s
}

/// Watches the files `load` reads and calls `on_change` after any of them changes. Keep the returned monitors alive.
pub fn watch(on_change: impl Fn() + 'static) -> Vec<gio::FileMonitor> {
    let on_change = std::rc::Rc::new(on_change);
    ["kdeglobals", "plasma-localerc", "kcmfonts"]
        .into_iter()
        .filter_map(|name| {
            // KConfig saves by writing a new file and renaming it over the old one, so watch moves as well.
            let monitor = gio::File::for_path(config_path(name))
                .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
                .ok()?;
            let on_change = on_change.clone();
            monitor.connect_changed(move |_m, _file, _other, event| {
                if matches!(
                    event,
                    gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Created | gio::FileMonitorEvent::MovedIn | gio::FileMonitorEvent::Renamed
                ) {
                    on_change();
                }
            });
            Some(monitor)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kconfig_groups_keys_and_flagged_keys_are_kept_apart() {
        let g = parse_kconfig("[General]\nfont=Slider,10,-1,5\nName[de]=x\n\n[Containments][3]\nplugin=org.kde.panel\n");
        assert_eq!(g["General"]["font"], "Slider,10,-1,5");
        assert!(!g["General"].contains_key("Name"), "a localized key is not the plain key");
        assert_eq!(g["Containments][3"]["plugin"], "org.kde.panel");
    }

    #[test]
    fn qt_font_strings_give_family_and_size() {
        assert_eq!(parse_font("Slider,10,-1,5,100,0,0,0,0,0,0,0,0,0,0,1,Regular,0,0"), Some(("Slider".into(), 10.0)));
        assert_eq!(parse_font("Noto Sans,11.5,-1,5,400"), Some(("Noto Sans".into(), 11.5)));
        assert_eq!(parse_font(",10"), None);
        assert_eq!(parse_font("Slider,-1,12,5"), None, "a pixel-sized font has no point size");
    }

    #[test]
    fn the_small_font_and_forced_dpi_are_read_like_the_main_font() {
        let g = parse_kconfig("[General]\nsmallestReadableFont=JetBrains Mono Medium,8,-1,5,500,0,0,0,0,0,0,0,0,0,0,1,Regular,0,0\n");
        assert_eq!(parse_font(&g["General"]["smallestReadableFont"]), Some(("JetBrains Mono Medium".into(), 8.0)));
        let k = parse_kconfig("[General]\nforceFontDPI=120\n");
        assert_eq!(k["General"]["forceFontDPI"].parse::<f64>().ok(), Some(120.0));
        assert_eq!(KdeSettings::default().small_pt, 8.0);
        assert_eq!(KdeSettings::default().font_dpi, 0.0);
    }

    #[test]
    fn the_time_locale_decides_12_or_24_hours() {
        // only the locales installed on this machine can be checked; skip the ones that are missing
        if let Some(us) = locale_uses_24h("en_US.UTF-8") {
            assert!(!us, "en_US writes 1:24 PM");
        }
        if let Some(c) = locale_uses_24h("C") {
            assert!(c, "the C locale writes 13:24:00");
        }
    }

    #[test]
    fn single_click_and_double_click_interval_have_kde_defaults() {
        let d = KdeSettings::default();
        assert!(!d.single_click);
        assert_eq!(d.double_click_ms, 400);
    }

    #[test]
    fn kconfig_escapes_are_undone() {
        // a space, a tab, a newline, a backslash and two list separators
        assert_eq!(unescape_value(r"a\sb\tc\nd\\e\;f\,g"), "a b\tc\nd\\e;f,g");
        assert_eq!(unescape_value(r"x\sy"), "x y");
        // an unknown escape keeps its backslash; a lone trailing backslash stays
        assert_eq!(unescape_value(r"\q"), r"\q");
        assert_eq!(unescape_value("trailing\\"), "trailing\\");
        assert_eq!(unescape_value("plain"), "plain");
    }
}
