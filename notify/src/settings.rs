//! Our own settings (plan N16): every default in one place, each overridable in
//! `$XDG_CONFIG_HOME/normandy-shell/notify.conf` (default `~/.config/normandy-shell/notify.conf`), a KConfig-style
//! file (`[Group]` lines, `Key=Value` lines, `#` comments). The format and every key are documented in
//! notify/README.md. Plasma's own settings (`plasmanotifyrc`) are read separately, as KDE reads them (history.rs).
//!
//! Example:
//! ```text
//! [Service]
//! Name=io.github.terminus_star.NormandyNotify
//!
//! [History]
//! Enabled=true
//! File=/home/me/.local/state/normandy-shell/notifications.hist
//! MaxEntries=1000
//! DropOldest=500
//! Days=30
//!
//! [Cards]
//! Output=
//! PanelHeight=40
//! PanelGap=12
//! RightMargin=0
//! Spacing=8
//! MaxCards=3
//! Width=kde
//! MaxBodyLines=8
//! Opacity=1.0
//! Timeout=
//! Namespace=notification
//!
//! [HistoryPanel]
//! Namespace=normandy-notification-history
//! ```

use std::path::PathBuf;

use crate::model::{STORE_CAP, STORE_DROP};

/// The control interface's well-known bus name in shadow mode (and later the real service), `[Service] Name`.
pub const DEFAULT_SERVICE_NAME: &str = "io.github.terminus_star.NormandyNotify";
/// `[History] Days`: entries older than this are dropped from the file (plan N4).
pub const DEFAULT_HISTORY_DAYS: u32 = 30;
/// `[History] File`, relative to `$XDG_STATE_HOME` (default `~/.local/state`).
pub const DEFAULT_HISTORY_FILE: &str = "normandy-shell/notifications.hist";
/// The config file, relative to `$XDG_CONFIG_HOME` (default `~/.config`).
pub const CONFIG_FILE: &str = "normandy-shell/notify.conf";

/// `[Cards] Width`: KDE's notification popup width, or a fixed logical-pixel width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardWidth {
    /// `kde`: Kirigami's `gridUnit * 18` (the corner popup's `popupWidth`), computed from the KDE font.
    Kde,
    /// A fixed width in logical pixels.
    Px(i32),
}

impl Default for CardWidth {
    fn default() -> Self {
        Self::Kde
    }
}

/// `[Cards]`: where the popup cards sit (plan section 6, M2, M3). All in logical pixels of the output.
#[derive(Clone, Debug, PartialEq)]
pub struct CardSettings {
    /// `Output`: the connector name (e.g. "eDP-1") of the output the cards go on; empty = the first output GDK lists.
    pub output: String,
    /// `PanelHeight` (40, the Normandy panel's height) + `PanelGap` (12): the bottom card's distance from the
    /// screen's bottom edge, so it sits just above the panel, near the bell.
    pub panel_height: i32,
    pub panel_gap: i32,
    /// `RightMargin`: distance from the right edge (0 = flush, like the HUD's bottom-right windows).
    pub right_margin: i32,
    /// `Spacing`: the gap between stacked cards.
    pub spacing: i32,
    /// `MaxCards`: how many cards show at once (M3: 3); the rest wait unseen, counted as "+N" (M11).
    pub max_cards: usize,
    /// `Width`: `kde` (the default) or a fixed logical-pixel width.
    pub width: CardWidth,
    /// `MaxBodyLines`: the body's line cap, KDE's `maximumLineCount` (8).
    pub max_body_lines: usize,
    /// `Timeout`: the default card timeout in ms for apps that send -1; None = plasmanotifyrc's `PopupTimeout`.
    pub timeout_ms: Option<u32>,
    /// `Namespace`: the layer-shell namespace of the card windows. KWin turns it into the window type once, at
    /// creation: "notification" makes them notification windows (KWin's own "Sliding notifications" effect may then
    /// also act on them; unverified), anything else a normal window (KWin's open / close effects may then play).
    pub namespace: String,
    /// `Opacity` (0.0 - 1.0): multiplies every background fill of a card (never its text). 1.0 = opaque.
    pub opacity: f64,
}

pub const DEFAULT_PANEL_HEIGHT: i32 = 40;
pub const DEFAULT_PANEL_GAP: i32 = 12;
pub const DEFAULT_SPACING: i32 = 8;
pub const DEFAULT_MAX_CARDS: usize = 3;
pub const DEFAULT_MAX_BODY_LINES: usize = 8;
/// `[Cards] Opacity`: the card backgrounds at full strength (opaque; owner, 2026-11-24).
pub const DEFAULT_CARD_OPACITY: f64 = 1.0;
/// As the HUD's media pop-up (src/lib.rs, the owner's choice there): a notification window, so KWin's open / close
/// effects for normal windows do not play over our own motion.
pub const DEFAULT_NAMESPACE: &str = "notification";

impl Default for CardSettings {
    fn default() -> Self {
        Self {
            output: String::new(),
            panel_height: DEFAULT_PANEL_HEIGHT,
            panel_gap: DEFAULT_PANEL_GAP,
            right_margin: 0,
            spacing: DEFAULT_SPACING,
            max_cards: DEFAULT_MAX_CARDS,
            width: CardWidth::Kde,
            max_body_lines: DEFAULT_MAX_BODY_LINES,
            timeout_ms: None,
            namespace: DEFAULT_NAMESPACE.to_string(),
            opacity: DEFAULT_CARD_OPACITY,
        }
    }
}

/// `[HistoryPanel]`: the history panel the bell opens (plan section 7, step S4).
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryPanelSettings {
    /// `Namespace`: the panel window's layer-shell namespace. KWin makes it the window type: the default is a normal
    /// window (not "notification": KWin's notification effects are for popups).
    pub namespace: String,
}

pub const DEFAULT_HISTORY_NAMESPACE: &str = "normandy-notification-history";

impl Default for HistoryPanelSettings {
    fn default() -> Self {
        Self { namespace: DEFAULT_HISTORY_NAMESPACE.to_string() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// `[Service] Name`.
    pub service_name: String,
    /// `[History] File`; None when `[History] Enabled=false` or no state directory can be found (no file is written).
    pub history_file: Option<PathBuf>,
    /// `[History] MaxEntries` (research 3.2: 1000): the store's size cap, and so the file's.
    pub max_entries: usize,
    /// `[History] DropOldest` (research 3.2: 500): how many of the oldest go at once when the cap is reached.
    pub drop_oldest: usize,
    /// `[History] Days`.
    pub history_days: u32,
    /// `[Cards]`.
    pub cards: CardSettings,
    /// `[HistoryPanel]`.
    pub history_panel: HistoryPanelSettings,
}

/// `$XDG_STATE_HOME`, else `~/.local/state` (XDG Base Directory spec).
pub fn state_home() -> Option<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state")
}

/// `$XDG_CONFIG_HOME`, else `~/.config`.
pub fn config_home() -> Option<PathBuf> {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

fn xdg_dir(var: &str, below_home: &str) -> Option<PathBuf> {
    match std::env::var(var) {
        // The spec: a relative path in these variables is invalid and is ignored.
        Ok(v) if v.starts_with('/') => Some(PathBuf::from(v)),
        _ => std::env::var("HOME").ok().filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(below_home)),
    }
}

impl Settings {
    /// The defaults, with the history file under `state_home` (None: no history file).
    pub fn defaults(state_home: Option<PathBuf>) -> Self {
        Self {
            service_name: DEFAULT_SERVICE_NAME.to_string(),
            history_file: state_home.map(|d| d.join(DEFAULT_HISTORY_FILE)),
            max_entries: STORE_CAP,
            drop_oldest: STORE_DROP,
            history_days: DEFAULT_HISTORY_DAYS,
            cards: CardSettings::default(),
            history_panel: HistoryPanelSettings::default(),
        }
    }

    /// The defaults overridden by the text of a notify.conf. Unknown keys and unreadable values are ignored (the
    /// default stays). Pure: tests give the text directly.
    pub fn from_text(text: &str, state_home: Option<PathBuf>) -> Self {
        let mut s = Self::defaults(state_home);
        let groups = normandy_common::kde_settings::parse_kconfig(text);
        let get = |group: &str, key: &str| groups.get(group).and_then(|g| g.get(key)).map(|v| v.trim().to_string());
        if let Some(name) = get("Service", "Name").filter(|n| !n.is_empty()) {
            s.service_name = name;
        }
        if let Some(path) = get("History", "File").filter(|p| p.starts_with('/')) {
            s.history_file = Some(PathBuf::from(path));
        }
        if get("History", "Enabled").is_some_and(|v| v.eq_ignore_ascii_case("false")) {
            s.history_file = None;
        }
        if let Some(n) = get("History", "MaxEntries").and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0) {
            s.max_entries = n;
        }
        if let Some(n) = get("History", "DropOldest").and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0) {
            s.drop_oldest = n;
        }
        s.drop_oldest = s.drop_oldest.min(s.max_entries);
        if let Some(n) = get("History", "Days").and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 0) {
            s.history_days = n;
        }
        let c = &mut s.cards;
        if let Some(o) = get("Cards", "Output") {
            c.output = o;
        }
        let px = |key: &str| get("Cards", key).and_then(|v| v.parse::<i32>().ok()).filter(|n| (0..=10_000).contains(n));
        if let Some(n) = px("PanelHeight") {
            c.panel_height = n;
        }
        if let Some(n) = px("PanelGap") {
            c.panel_gap = n;
        }
        if let Some(n) = px("RightMargin") {
            c.right_margin = n;
        }
        if let Some(n) = px("Spacing") {
            c.spacing = n;
        }
        if let Some(n) = get("Cards", "MaxCards").and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=20).contains(n)) {
            c.max_cards = n;
        }
        if let Some(w) = get("Cards", "Width") {
            if w.eq_ignore_ascii_case("kde") {
                c.width = CardWidth::Kde;
            } else if let Some(n) = w.parse::<i32>().ok().filter(|n| (1..=10_000).contains(n)) {
                c.width = CardWidth::Px(n);
            }
        }
        if let Some(n) = get("Cards", "MaxBodyLines").and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=100).contains(n)) {
            c.max_body_lines = n;
        }
        if let Some(n) = get("Cards", "Opacity").and_then(|v| v.parse::<f64>().ok()).filter(|n| (0.0..=1.0).contains(n)) {
            c.opacity = n;
        }
        if let Some(n) = get("Cards", "Timeout").and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 0) {
            c.timeout_ms = Some(n);
        }
        if let Some(ns) = get("Cards", "Namespace").filter(|n| !n.is_empty()) {
            c.namespace = ns;
        }
        if let Some(ns) = get("HistoryPanel", "Namespace").filter(|n| !n.is_empty()) {
            s.history_panel.namespace = ns;
        }
        s
    }

    /// notify.conf from `$XDG_CONFIG_HOME` (a missing file = the defaults).
    pub fn load() -> Self {
        let text = config_home().and_then(|d| std::fs::read_to_string(d.join(CONFIG_FILE)).ok()).unwrap_or_default();
        Self::from_text(&text, state_home())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_overrides() {
        let d = Settings::from_text("", Some(PathBuf::from("/s")));
        assert_eq!(d.history_file, Some(PathBuf::from("/s/normandy-shell/notifications.hist")));
        assert_eq!((d.max_entries, d.drop_oldest, d.history_days), (1000, 500, 30), "research 3.2's cap, plan N4's 30 days");
        assert_eq!(d.service_name, "io.github.terminus_star.NormandyNotify");
        let o = Settings::from_text(
            "[Service]\nName=org.example.N\n[History]\nFile=/x/h.hist\nMaxEntries=10\nDropOldest=50\nDays=7\n",
            Some(PathBuf::from("/s")),
        );
        assert_eq!(o.service_name, "org.example.N");
        assert_eq!(o.history_file, Some(PathBuf::from("/x/h.hist")));
        assert_eq!((o.max_entries, o.drop_oldest, o.history_days), (10, 10, 7), "DropOldest is capped at MaxEntries");
        let off = Settings::from_text("[History]\nEnabled=false\n", Some(PathBuf::from("/s")));
        assert_eq!(off.history_file, None);
        let bad = Settings::from_text("[History]\nFile=relative\nMaxEntries=0\nDays=x\n", None);
        assert_eq!((bad.history_file, bad.max_entries, bad.history_days), (None, 1000, 30), "bad values keep the defaults");
    }

    #[test]
    fn card_keys() {
        let d = Settings::from_text("", None).cards;
        assert_eq!((d.panel_height, d.panel_gap, d.right_margin, d.spacing, d.max_cards), (40, 12, 0, 8, 3), "plan M2, M3");
        assert_eq!((d.output.as_str(), d.timeout_ms, d.namespace.as_str()), ("", None, "notification"));
        assert_eq!((d.width, d.max_body_lines), (CardWidth::Kde, 8), "KDE's popup width and body line cap");
        assert_eq!(d.opacity, 1.0, "cards are opaque by default");
        let o = Settings::from_text(
            "[Cards]\nOutput=DP-2\nPanelHeight=48\nPanelGap=4\nRightMargin=10\nSpacing=2\nMaxCards=5\nWidth=320\nMaxBodyLines=5\nOpacity=0.5\nTimeout=8000\nNamespace=normandy-notification\n",
            None,
        )
        .cards;
        assert_eq!((o.output.as_str(), o.panel_height, o.panel_gap, o.right_margin, o.spacing, o.max_cards), ("DP-2", 48, 4, 10, 2, 5));
        assert_eq!((o.width, o.max_body_lines), (CardWidth::Px(320), 5));
        assert_eq!((o.timeout_ms, o.namespace.as_str()), (Some(8000), "normandy-notification"));
        assert_eq!(o.opacity, 0.5, "[Cards] Opacity is a 0..1 factor");
        let kde = Settings::from_text("[Cards]\nWidth=KDE\n", None).cards;
        assert_eq!(kde.width, CardWidth::Kde, "case-insensitive");
        let bad = Settings::from_text("[Cards]\nPanelHeight=-3\nMaxCards=0\nWidth=0\nMaxBodyLines=0\nOpacity=1.5\nTimeout=0\nNamespace=\n", None).cards;
        assert_eq!(bad, CardSettings::default(), "bad values keep the defaults");
        assert_eq!(Settings::from_text("[Cards]\nOpacity=0\n", None).cards.opacity, 0.0, "0 is a valid opacity");
        assert_eq!(Settings::from_text("[Cards]\nOpacity=1\n", None).cards.opacity, 1.0);
    }

    #[test]
    fn history_panel_keys() {
        assert_eq!(Settings::from_text("", None).history_panel.namespace, "normandy-notification-history");
        assert_eq!(Settings::from_text("[HistoryPanel]\nNamespace=my-history\n", None).history_panel.namespace, "my-history");
        assert_eq!(Settings::from_text("[HistoryPanel]\nNamespace=\n", None).history_panel, HistoryPanelSettings::default());
    }
}
