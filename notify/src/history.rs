//! The history: which notifications KDE's history shows (the rules), and our own file that keeps them across
//! restarts (plan N4; KDE keeps its history in memory only).
//!
//! * **Rules** (research 3.3, 3.4, 5): KDE's history filter, read from the `plasmanotifyrc` KConfig cascade
//!   (`$XDG_CONFIG_DIRS`, default `/etc/xdg`, then `$XDG_CONFIG_HOME`): `[Applications][<entry>] ShowInHistory`,
//!   `[Services][<notifyrc>] ShowInHistory`, `[Notifications] LowPriorityHistory`. A notification with no resolved
//!   desktop entry that is not configurable is filed under `@other`, which `/etc/xdg` hides. Transient ones are kept;
//!   one that arrived during do-not-disturb bypasses the blacklist and the urgency filter.
//! * **File** (format documented in notify/README.md): one line per entry, tab-separated, each field escaped; written
//!   whole to a temporary file (mode 0600) and renamed over the old one. No images (plan N11). Entries older than
//!   `[History] Days` are dropped; at `MaxEntries` the oldest `DropOldest` go at once (research 3.2).
//!
//! Nothing here logs message text (plan R8).

use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::model::{AppClass, Entry, Expiry, Restored};
use crate::spec::{self, Image, Notification, Urgency};

// ---------------------------------------------------------------------------------------------------------------
// The rules
// ---------------------------------------------------------------------------------------------------------------

/// research 3.3 #2: the fake desktop entry of notifications with no desktop entry that are not configurable.
pub const OTHER: &str = "@other";

/// KDE's history and popup filter settings, after the cascade (research 3.3-3.4, 5).
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// `[Notifications] LowPriorityHistory` (default false, research 5).
    pub low_priority_history: bool,
    /// `[Notifications] LowPriorityPopups` (default true, research 5): low-urgency notifications get a popup.
    pub low_priority_popups: bool,
    /// `[Applications][<entry>] ShowInHistory`: the last value the cascade set for each entry.
    apps: HashMap<String, bool>,
    /// `[Services][<notifyrc name>] ShowInHistory`.
    services: HashMap<String, bool>,
    /// `[Applications][<entry>] ShowPopups` and `[Services][<notifyrc>] ShowPopups` (the popup blacklists).
    popup_apps: HashMap<String, bool>,
    popup_services: HashMap<String, bool>,
    /// `ShowPopupsInDndMode` for apps and services (the popup whitelist while do-not-disturb is on). Read now, used
    /// by step S5 (DND).
    pub(crate) dnd_apps: HashMap<String, bool>,
    pub(crate) dnd_services: HashMap<String, bool>,
}

impl Default for Rules {
    /// The kcfg defaults (research 5), before any file.
    fn default() -> Self {
        Rules {
            low_priority_history: false,
            low_priority_popups: true,
            apps: HashMap::new(),
            services: HashMap::new(),
            popup_apps: HashMap::new(),
            popup_services: HashMap::new(),
            dnd_apps: HashMap::new(),
            dnd_services: HashMap::new(),
        }
    }
}

/// The `plasmanotifyrc` files of the KConfig cascade, lowest priority first: `$XDG_CONFIG_DIRS` (default `/etc/xdg`;
/// earlier entries win over later ones, so they are read last), then `$XDG_CONFIG_HOME` (default `~/.config`).
/// (lib.rs `popup_timeout_ms` reads the same cascade for one key.)
pub fn plasmanotifyrc_files() -> Vec<PathBuf> {
    let dirs = std::env::var("XDG_CONFIG_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    let mut files: Vec<PathBuf> = dirs.split(':').rev().map(|d| PathBuf::from(d).join("plasmanotifyrc")).collect();
    files.extend(crate::settings::config_home().map(|h| h.join("plasmanotifyrc")));
    files
}

pub(crate) fn kconfig_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl Rules {
    /// The cascade's texts, lowest priority first. Merged per key: a later file overrides only the keys it sets.
    pub fn from_texts(texts: &[String]) -> Self {
        let mut r = Rules::default();
        for text in texts {
            // parse_kconfig keys a nested group `[Applications][vlc]` as "Applications][vlc".
            for (group, keys) in normandy_common::kde_settings::parse_kconfig(text) {
                let key = |k: &str| keys.get(k).and_then(|v| kconfig_bool(v));
                let (app, service) = (group.strip_prefix("Applications]["), group.strip_prefix("Services]["));
                // Each key on its own: a group that sets only ShowPopups leaves ShowInHistory as it was.
                for (name, maps) in [
                    (app, [&mut r.apps, &mut r.popup_apps, &mut r.dnd_apps]),
                    (service, [&mut r.services, &mut r.popup_services, &mut r.dnd_services]),
                ] {
                    let Some(name) = name else { continue };
                    for (k, map) in ["ShowInHistory", "ShowPopups", "ShowPopupsInDndMode"].into_iter().zip(maps) {
                        if let Some(v) = key(k) {
                            map.insert(name.to_string(), v);
                        }
                    }
                }
                if group == "Notifications" {
                    if let Some(v) = key("LowPriorityHistory") {
                        r.low_priority_history = v;
                    }
                    if let Some(v) = key("LowPriorityPopups") {
                        r.low_priority_popups = v;
                    }
                }
            }
        }
        r
    }

    /// The cascade from disk (a missing file is skipped).
    pub fn load() -> Self {
        let texts: Vec<String> = plasmanotifyrc_files().iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        Self::from_texts(&texts)
    }

    /// research 3.3 (filter order) for KDE's history instance (research 3.4): does the history show it?
    pub fn shows(&self, n: &Notification, class: &AppClass, added_during_dnd: bool) -> bool {
        // 2. no resolved desktop entry and not configurable -> `@other`.
        let entry = if class.resolved_entry.is_empty() && !class.configurable { OTHER } else { class.resolved_entry.as_str() };
        // 3. blacklists win; skipped for a row that arrived during DND (ignoreBlacklistDuringInhibition).
        if !added_during_dnd {
            let hidden_app = !entry.is_empty() && self.apps.get(entry) == Some(&false);
            let hidden_service = !n.notifyrc_name.is_empty() && self.services.get(&n.notifyrc_name) == Some(&false);
            if hidden_app || hidden_service {
                return false;
            }
        }
        // 5. user-action feedback is shown.
        if n.user_action_feedback {
            return true;
        }
        // 6. urgencies Critical + Normal, Low only with LowPriorityHistory; skipped for rows that arrived during DND.
        added_during_dnd || n.urgency != Urgency::Low || self.low_priority_history
    }

    /// `shows` for a stored entry.
    pub fn shows_entry(&self, e: &Entry) -> bool {
        self.shows(&e.n, &e.class, e.added_during_dnd)
    }

    /// Is the notification's own desktop entry or notifyrc service on a history black list (`ShowInHistory=false`)?
    /// Plasma's end-of-DND summary (dnd.rs `end_of_dnd`) skips those: it compares the row's desktop entry and notifyrc
    /// name with the lists, so the `@other` filing (the history filter's own) does not apply, and a bare notify-send
    /// (no desktop entry) still counts.
    pub fn history_blacklisted(&self, n: &Notification, class: &AppClass) -> bool {
        let entry = class.resolved_entry.as_str();
        (!entry.is_empty() && self.apps.get(entry) == Some(&false)) || (!n.notifyrc_name.is_empty() && self.services.get(&n.notifyrc_name) == Some(&false))
    }

    /// `shows_popup_in` outside do-not-disturb, for a notification that did not arrive during it.
    pub fn shows_popup(&self, n: &Notification, class: &AppClass) -> bool {
        self.shows_popup_in(n, class, PopupTag::default(), PopupDnd::default())
    }

    /// research 3.3 (filter order) for KDE's POPUP instance (research 3.4): may this notification get a popup card?
    /// A notification an app has silenced (`ShowPopups=false`) gets none, but still goes to the history when `shows`
    /// lets it (the two lists are separate in KDE), and its safety timer runs, as for any notification no popup shows
    /// (research 3.2).
    ///
    /// Do not disturb (S5, research 4.9, `Globals.qml` popup model): while on, only apps / services with
    /// `ShowPopupsInDndMode`, user-action feedback, and critical ones when `CriticalInDndMode`. Two deviations from
    /// KDE's filter, both so nothing pops up late: a row tagged "added during DND" gets no card once DND is off unless
    /// a card already shows it (KDE lets read or low ones pop up then, its quirk); and the popup black list also holds
    /// for tagged rows (KDE skips it for them, research 3.3 #3).
    pub fn shows_popup_in(&self, n: &Notification, class: &AppClass, tag: PopupTag, dnd: PopupDnd) -> bool {
        // 2. no resolved desktop entry and not configurable -> `@other`.
        let entry = if class.resolved_entry.is_empty() && !class.configurable { OTHER } else { class.resolved_entry.as_str() };
        // 3. the popup blacklists win.
        let hidden_app = !entry.is_empty() && self.popup_apps.get(entry) == Some(&false);
        let hidden_service = !n.notifyrc_name.is_empty() && self.popup_services.get(&n.notifyrc_name) == Some(&false);
        if hidden_app || hidden_service {
            return false;
        }
        if !dnd.on && tag.added_during_dnd && !tag.on_card {
            return false;
        }
        // 4. the DND whitelists, only while DND is on.
        if dnd.on {
            let white_app = !entry.is_empty() && self.dnd_apps.get(entry) == Some(&true);
            let white_service = !n.notifyrc_name.is_empty() && self.dnd_services.get(&n.notifyrc_name) == Some(&true);
            if white_app || white_service {
                return true;
            }
        }
        // 5. user-action feedback is shown.
        if n.user_action_feedback {
            return true;
        }
        // 6. in DND: Critical only (with CriticalInDndMode); outside: Critical and Normal, Low with LowPriorityPopups.
        if dnd.on {
            return n.urgency == Urgency::Critical && dnd.critical_in_dnd;
        }
        n.urgency != Urgency::Low || self.low_priority_popups
    }

    /// `shows_popup_in` for a stored entry.
    pub fn shows_popup_entry(&self, e: &Entry, dnd: PopupDnd) -> bool {
        self.shows_popup_in(&e.n, &e.class, PopupTag { added_during_dnd: e.added_during_dnd, on_card: e.on_card }, dnd)
    }
}

/// The entry's own state that the popup rule reads (`Rules::shows_popup_in`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PopupTag {
    /// It arrived while DND was on (model.rs, re-read on a replace).
    pub added_during_dnd: bool,
    /// A card shows it now.
    pub on_card: bool,
}

/// Do not disturb as the popup rule needs it (dnd.rs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PopupDnd {
    pub on: bool,
    /// `[Notifications] CriticalInDndMode` (default true).
    pub critical_in_dnd: bool,
}

// ---------------------------------------------------------------------------------------------------------------
// The app class (research 2.2, 2.4), looked up once per notification
// ---------------------------------------------------------------------------------------------------------------

/// research 2.2 / 2.4 (`setDesktopEntry`): the desktop entry is kept only when it resolves to an installed service
/// (exact name, then lower case; Flatpak renames and Snap instance names are not looked up here), and the
/// notification is configurable when it has a `settings` action, its notifyrc has `Event/*` groups, or the service is
/// visible (not `NoDisplay`). `service(entry)` returns (canonical name, visible); `notifyrc_events(name)` whether that
/// notifyrc has events. Both are passed in so the rule is testable without files.
pub fn classify(n: &Notification, service: &dyn Fn(&str) -> Option<(String, bool)>, notifyrc_events: &dyn Fn(&str) -> bool) -> AppClass {
    let (resolved_entry, visible) = if n.desktop_entry.is_empty() { (String::new(), false) } else { service(&n.desktop_entry).unwrap_or_default() };
    let configurable = n.actions.settings.is_some() || visible || (!n.notifyrc_name.is_empty() && notifyrc_events(&n.notifyrc_name));
    AppClass { resolved_entry, configurable }
}

fn data_dirs() -> Vec<PathBuf> {
    let home = match std::env::var("XDG_DATA_HOME") {
        Ok(v) if v.starts_with('/') => Some(PathBuf::from(v)),
        _ => std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".local/share")),
    };
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter().chain(dirs.split(':').map(PathBuf::from)).collect()
}

/// The real `service` lookup for `classify`: `<entry>.desktop` (or an absolute path to one), then the lower-case
/// name, in the XDG data dirs' `applications/`. Canonical name = the file name without `.desktop`.
pub fn desktop_service(entry: &str) -> Option<(String, bool)> {
    let read = |path: &Path| -> Option<(String, bool)> {
        let text = std::fs::read_to_string(path).ok()?;
        let groups = normandy_common::kde_settings::parse_kconfig(&text);
        let no_display = groups.get("Desktop Entry").and_then(|g| g.get("NoDisplay")).and_then(|v| kconfig_bool(v)).unwrap_or(false);
        let name = path.file_name()?.to_str()?.strip_suffix(".desktop")?.to_string();
        Some((name, !no_display))
    };
    if entry.starts_with('/') {
        return read(Path::new(entry));
    }
    if entry.contains('/') {
        return None;
    }
    let dirs = data_dirs();
    for name in [entry.to_string(), entry.to_lowercase()] {
        for dir in &dirs {
            if let Some(found) = read(&dir.join("applications").join(format!("{name}.desktop"))) {
                return Some(found);
            }
        }
    }
    None
}

/// The real `notifyrc_events` lookup for `classify`: `knotifications6/<name>.notifyrc` in the XDG data dirs (the
/// first found), with at least one `[Event/<id>]` group. (KDE's own locator may also search other places;
/// unverified.)
pub fn notifyrc_has_events(name: &str) -> bool {
    if name.is_empty() || name.contains('/') {
        return false;
    }
    for dir in data_dirs() {
        if let Ok(text) = std::fs::read_to_string(dir.join("knotifications6").join(format!("{name}.notifyrc"))) {
            return normandy_common::kde_settings::parse_kconfig(&text)
                .keys()
                .any(|g| g.strip_prefix("Event/").is_some_and(|rest| !rest.is_empty() && !rest.contains('/')));
        }
    }
    false
}

// ---------------------------------------------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------------------------------------------

/// The file's first line. A file that starts otherwise is not read (and not overwritten until the next save).
pub const HEADER: &str = "# normandy-shell notification history v1";
/// The number of fields after the leading `n` of a notification line, in format v1. Lines with fewer are skipped;
/// fields beyond these are ignored (room for later versions).
pub const FIELDS: usize = 21;

/// `\` -> `\\`, tab -> `\t`, newline -> `\n`, carriage return -> `\r`. So a field never holds a tab or a line break.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// The inverse of `escape`. An unknown escape `\x` gives `x`; a lone trailing `\` is dropped.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// One saved notification (the file's `n` line).
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub created_ms: u64,
    pub updated_ms: Option<u64>,
    pub urgency: Urgency,
    pub expired: Option<Expiry>,
    pub read: bool,
    pub dismissed: bool,
    pub added_during_dnd: bool,
    pub resident: bool,
    pub transient: bool,
    pub configurable: bool,
    pub app_name: String,
    /// The `desktop-entry` hint as sent.
    pub desktop_entry: String,
    /// The resolved desktop entry (empty: none), see `classify`.
    pub resolved_entry: String,
    pub origin_name: String,
    pub notifyrc_name: String,
    pub event_id: String,
    pub app_icon: String,
    pub category: String,
    pub summary: String,
    /// The body as sent (research 1.2 #2); sanitised again when read back.
    pub body: String,
    pub urls: Vec<String>,
}

/// The whole file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryFile {
    /// Wall-clock "last read" (research 4.10, 4.12), Unix ms; 0 = never.
    pub last_read_ms: u64,
    /// Oldest first.
    pub records: Vec<Record>,
}

fn flag(b: bool) -> &'static str {
    if b {
        "1"
    } else {
        "0"
    }
}

impl Record {
    /// What the store holds about `e`, for the file.
    pub fn of(e: &Entry) -> Self {
        let n = &e.n;
        Record {
            created_ms: e.wall_ms,
            updated_ms: e.updated_wall_ms,
            urgency: n.urgency,
            expired: e.expired,
            read: e.read,
            dismissed: e.dismissed_by_user,
            added_during_dnd: e.added_during_dnd,
            resident: n.resident,
            transient: n.transient,
            configurable: e.class.configurable,
            app_name: n.app_name.clone(),
            desktop_entry: n.desktop_entry.clone(),
            resolved_entry: e.class.resolved_entry.clone(),
            origin_name: n.origin_name.clone(),
            notifyrc_name: n.notifyrc_name.clone(),
            event_id: n.event_id.clone(),
            app_icon: n.app_icon.clone(),
            category: n.category.clone(),
            summary: n.summary.clone(),
            body: n.raw_body.clone(),
            urls: n.urls.clone(),
        }
    }

    /// Back into the store's terms. `is_local_image` is the `<img src>` check of the body sanitiser (research 2.5).
    pub fn restored(&self, is_local_image: &dyn Fn(&str) -> bool) -> Restored {
        let n = Notification {
            sender: String::new(),
            app_name: self.app_name.clone(),
            raw_app_name: self.app_name.clone(),
            desktop_entry: self.desktop_entry.clone(),
            notifyrc_name: self.notifyrc_name.clone(),
            origin_name: self.origin_name.clone(),
            event_id: self.event_id.clone(),
            summary: self.summary.clone(),
            body: spec::sanitize_body(&self.body, is_local_image),
            raw_body: self.body.clone(),
            app_icon: self.app_icon.clone(),
            // plan N11: no images in the file.
            image: Image::None,
            // Actions are not saved: a restored entry has no live sender to receive them (research 3.2).
            actions: spec::Actions::default(),
            expire_timeout: -1,
            urgency: self.urgency,
            resident: self.resident,
            transient: self.transient,
            user_action_feedback: false,
            urls: self.urls.clone(),
            category: self.category.clone(),
            reply_placeholder: String::new(),
            reply_submit_text: String::new(),
            reply_submit_icon: String::new(),
            sound_file: String::new(),
            sound_name: String::new(),
            suppress_sound: false,
        };
        Restored {
            n,
            class: AppClass { resolved_entry: self.resolved_entry.clone(), configurable: self.configurable },
            wall_ms: self.created_ms,
            updated_wall_ms: self.updated_ms,
            expired: self.expired,
            dismissed_by_user: self.dismissed,
            read: self.read,
            added_during_dnd: self.added_during_dnd,
        }
    }

    fn encode(&self) -> String {
        let urgency = match self.urgency {
            Urgency::Low => "0",
            Urgency::Normal => "1",
            Urgency::Critical => "2",
        };
        let expired = match self.expired {
            None => "-",
            Some(Expiry::Soft) => "soft",
            Some(Expiry::Hard) => "hard",
        };
        let fields: [String; FIELDS] = [
            self.created_ms.to_string(),
            self.updated_ms.map(|m| m.to_string()).unwrap_or_default(),
            urgency.into(),
            expired.into(),
            flag(self.read).into(),
            flag(self.dismissed).into(),
            flag(self.added_during_dnd).into(),
            flag(self.resident).into(),
            flag(self.transient).into(),
            flag(self.configurable).into(),
            escape(&self.app_name),
            escape(&self.desktop_entry),
            escape(&self.resolved_entry),
            escape(&self.origin_name),
            escape(&self.notifyrc_name),
            escape(&self.event_id),
            escape(&self.app_icon),
            escape(&self.category),
            escape(&self.summary),
            escape(&self.body),
            // A list: the items joined by a newline, then escaped (so the newline is written as `\n`).
            escape(&self.urls.join("\n")),
        ];
        format!("n\t{}", fields.join("\t"))
    }

    fn decode(fields: &[&str]) -> Option<Self> {
        if fields.len() < FIELDS {
            return None;
        }
        let b = |i: usize| fields[i] == "1";
        let s = |i: usize| unescape(fields[i]);
        Some(Record {
            created_ms: fields[0].parse().ok()?,
            updated_ms: if fields[1].is_empty() { None } else { Some(fields[1].parse().ok()?) },
            urgency: match fields[2] {
                "0" => Urgency::Low,
                "2" => Urgency::Critical,
                _ => Urgency::Normal,
            },
            expired: match fields[3] {
                "soft" => Some(Expiry::Soft),
                "hard" => Some(Expiry::Hard),
                _ => None,
            },
            read: b(4),
            dismissed: b(5),
            added_during_dnd: b(6),
            resident: b(7),
            transient: b(8),
            configurable: b(9),
            app_name: s(10),
            desktop_entry: s(11),
            resolved_entry: s(12),
            origin_name: s(13),
            notifyrc_name: s(14),
            event_id: s(15),
            app_icon: s(16),
            category: s(17),
            summary: s(18),
            body: s(19),
            urls: {
                let joined = s(20);
                if joined.is_empty() {
                    Vec::new()
                } else {
                    joined.split('\n').map(str::to_string).collect()
                }
            },
        })
    }
}

impl HistoryFile {
    pub fn encode(&self) -> String {
        let mut out = format!("{HEADER}\nlast_read\t{}\n", self.last_read_ms);
        for r in &self.records {
            out.push_str(&r.encode());
            out.push('\n');
        }
        out
    }

    /// None when the text does not start with `HEADER`. Lines it does not understand are skipped.
    pub fn decode(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let mut file = HistoryFile::default();
        for line in lines {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.first().copied() {
                Some("last_read") => file.last_read_ms = fields.get(1).and_then(|v| v.parse().ok()).unwrap_or(0),
                Some("n") => file.records.extend(Record::decode(&fields[1..])),
                _ => {}
            }
        }
        Some(file)
    }

    /// Plan N4 + research 3.2: drops entries created before `now_ms - days`, sorts oldest first, then, while more
    /// than `max` remain, drops the oldest `drop` at once.
    pub fn compact(&mut self, now_ms: u64, days: u32, max: usize, drop: usize) {
        let cutoff = now_ms.saturating_sub(days as u64 * 86_400_000);
        self.records.retain(|r| r.updated_ms.unwrap_or(r.created_ms) >= cutoff);
        self.records.sort_by_key(|r| r.created_ms);
        let (max, drop) = (max.max(1), drop.max(1));
        while self.records.len() > max {
            let n = drop.min(self.records.len());
            self.records.drain(..n);
        }
    }

    /// Reads `path`. A missing file is an empty history; an unreadable or foreign one is an error.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::decode(&text).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "not a normandy-shell history file")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Writes `path` whole: the parent directories are created (mode 0700), the text goes to `<path>.tmp` (mode 0600,
    /// flushed to disk), which is then renamed over `path`. A crash leaves either the old file or the new one.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        // `mode` only applies when the file is created; a stale .tmp keeps its own, so set it again.
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(self.encode().as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{parse, NotifyInput};

    fn n(app: &str, entry: &str, urgency: u8) -> Notification {
        let mut hints = vec![("urgency".to_string(), glib::prelude::ToVariant::to_variant(&urgency))];
        if !entry.is_empty() {
            hints.push(("desktop-entry".to_string(), glib::prelude::ToVariant::to_variant(entry)));
        }
        parse(&NotifyInput { app_name: app.into(), summary: "s".into(), hints, expire_timeout: -1, ..Default::default() }, None, None, &|_| false)
    }

    /// The real /etc/xdg/plasmanotifyrc lines that matter here (research 5), and the owner's own file.
    fn rules() -> Rules {
        let system = "[Applications][vlc]\nShowInHistory=false\n[Applications][org.kde.klipper]\nShowInHistory=false\n\
                      [Applications][@other]\nShowInHistory=false\nShowBadges=false\n[Services][libnotificationmanager]\nShowInHistory=false\n";
        let user = "[Applications][org.kde.discover]\nShowInHistory=false\nShowPopups=false\n[Notifications]\nLowPriorityHistory=true\n";
        Rules::from_texts(&[system.to_string(), user.to_string()])
    }

    fn class(entry: &str, configurable: bool) -> AppClass {
        AppClass { resolved_entry: entry.into(), configurable }
    }

    // research 3.3, 3.4, 5: each input -> in the history or not.
    #[test]
    fn the_rules_table() {
        let r = rules();
        let konsole = class("org.kde.konsole", true);
        assert!(r.shows(&n("Konsole", "org.kde.konsole", 1), &konsole, false), "a normal app");
        assert!(!r.shows(&n("x", "", 1), &class("", false), false), "bare notify-send = @other, hidden by /etc/xdg");
        assert!(r.shows(&n("x", "", 1), &class("", false), true), "@other that arrived during DND bypasses the blacklist");
        assert!(r.shows(&n("x", "", 1), &class("", true), false), "no entry but configurable: not @other");
        assert!(!r.shows(&n("VLC", "vlc", 1), &class("vlc", true), false), "vlc hidden by /etc/xdg");
        assert!(!r.shows(&n("Discover", "org.kde.discover", 1), &class("org.kde.discover", true), false), "the user's file adds Discover");
        let mut dnd_summary = n("Plasma", "", 1);
        dnd_summary.notifyrc_name = "libnotificationmanager".into();
        assert!(!r.shows(&dnd_summary, &class("", true), false), "[Services] blacklist");
        assert!(r.shows(&n("Konsole", "org.kde.konsole", 0), &konsole, false), "low kept: LowPriorityHistory=true");
        let kde_default = Rules::from_texts(&["[Applications][@other]\nShowInHistory=false\n".to_string()]);
        assert!(!kde_default.shows(&n("Konsole", "", 0), &konsole, false), "low dropped by default");
        assert!(kde_default.shows(&n("Konsole", "", 0), &konsole, true), "...unless it arrived during DND");
        assert!(kde_default.shows(&n("Konsole", "", 2), &konsole, false), "critical kept");
        let mut feedback = n("Konsole", "", 0);
        feedback.user_action_feedback = true;
        assert!(kde_default.shows(&feedback, &konsole, false), "user-action feedback passes the urgency filter");
        let mut transient = n("Konsole", "org.kde.konsole", 1);
        transient.transient = true;
        assert!(r.shows(&transient, &konsole, false), "research 8.3 #10: transient ones are kept");
        // The cascade merges per key: a later file can show what an earlier one hid.
        let back = Rules::from_texts(&["[Applications][vlc]\nShowInHistory=false\n".into(), "[Applications][vlc]\nShowInHistory=true\n".into()]);
        assert!(back.shows(&n("VLC", "vlc", 1), &class("vlc", true), false));
    }

    // research 3.3, 3.4 (popup instance), 5: ShowPopups and LowPriorityPopups; a silenced app still reaches the
    // history (KDE's popup and history lists are separate).
    #[test]
    fn the_popup_rules_table() {
        let r = rules();
        let konsole = class("org.kde.konsole", true);
        assert!(r.shows_popup(&n("Konsole", "org.kde.konsole", 1), &konsole), "a normal app");
        let discover = class("org.kde.discover", true);
        assert!(!r.shows_popup(&n("Discover", "org.kde.discover", 1), &discover), "the user's ShowPopups=false: no card");
        assert!(r.shows_popup(&n("x", "", 1), &class("", false)), "@other: /etc/xdg hides it from the history only");
        assert!(!r.shows(&n("x", "", 1), &class("", false), false), "... and the history does hide it");
        // A silenced app with history on: no card, but in the history.
        let quiet = Rules::from_texts(&["[Applications][org.kde.konsole]\nShowPopups=false\n".to_string()]);
        assert!(!quiet.shows_popup(&n("Konsole", "org.kde.konsole", 1), &konsole));
        assert!(quiet.shows(&n("Konsole", "org.kde.konsole", 1), &konsole, false), "silenced popups, kept history");
        let critical = n("Konsole", "org.kde.konsole", 2);
        assert!(!quiet.shows_popup(&critical, &konsole), "the blacklist wins over urgency");
        // The service list too.
        let svc = Rules::from_texts(&["[Services][konsole]\nShowPopups=false\n".to_string()]);
        let mut rc = n("Konsole", "", 1);
        rc.notifyrc_name = "konsole".into();
        assert!(!svc.shows_popup(&rc, &class("", true)));
        // Low: shown by default (LowPriorityPopups=true), not when switched off.
        assert!(Rules::default().shows_popup(&n("K", "", 0), &konsole), "kcfg default: low gets a card");
        let no_low = Rules::from_texts(&["[Notifications]\nLowPriorityPopups=false\n".to_string()]);
        assert!(!no_low.shows_popup(&n("K", "", 0), &konsole));
        let mut feedback = n("K", "", 0);
        feedback.user_action_feedback = true;
        assert!(no_low.shows_popup(&feedback, &konsole), "user-action feedback passes the urgency filter");
        // Keys are merged one by one: a later file that sets only ShowPopups keeps the earlier ShowInHistory.
        let merged = Rules::from_texts(&["[Applications][vlc]\nShowInHistory=false\n".into(), "[Applications][vlc]\nShowPopups=false\n".into()]);
        let vlc = class("vlc", true);
        assert!(!merged.shows(&n("VLC", "vlc", 1), &vlc, false) && !merged.shows_popup(&n("VLC", "vlc", 1), &vlc));
        // ShowPopupsInDndMode is read for S5.
        let dnd = Rules::from_texts(&["[Applications][org.kde.spectacle]\nShowPopupsInDndMode=true\n".to_string()]);
        assert_eq!(dnd.dnd_apps.get("org.kde.spectacle"), Some(&true));
    }

    // S5, research 4.9 / 3.3: the popup rule while DND is on, x urgency x CriticalInDndMode x ShowPopupsInDndMode,
    // and the "added during DND" tag once it is off.
    #[test]
    fn the_popup_rules_in_do_not_disturb() {
        let system = "[Applications][org.kde.spectacle]\nShowPopupsInDndMode=true\n[Services][powerdevil]\nShowPopupsInDndMode=true\n";
        let user = "[Applications][org.kde.discover]\nShowPopups=false\nShowPopupsInDndMode=true\n";
        let r = Rules::from_texts(&[system.to_string(), user.to_string()]);
        let on = PopupDnd { on: true, critical_in_dnd: true };
        let on_no_critical = PopupDnd { on: true, critical_in_dnd: false };
        let off = PopupDnd { on: false, critical_in_dnd: true };
        let tagged = PopupTag { added_during_dnd: true, on_card: false };
        let konsole = class("org.kde.konsole", true);
        let spectacle = class("org.kde.spectacle", true);
        // (app, class, urgency) x (dnd) -> card?
        for (urgency, want_on, want_no_critical) in [(0u8, false, false), (1, false, false), (2, true, false)] {
            let k = n("Konsole", "org.kde.konsole", urgency);
            assert_eq!(r.shows_popup_in(&k, &konsole, tagged, on), want_on, "an ordinary app, urgency {urgency}, DND on");
            assert_eq!(r.shows_popup_in(&k, &konsole, tagged, on_no_critical), want_no_critical, "CriticalInDndMode=false, urgency {urgency}");
            // the whitelist wins over the urgency rule while DND is on, whatever CriticalInDndMode says
            let s = n("Spectacle", "org.kde.spectacle", urgency);
            assert!(r.shows_popup_in(&s, &spectacle, tagged, on), "ShowPopupsInDndMode app, urgency {urgency}");
            assert!(r.shows_popup_in(&s, &spectacle, tagged, on_no_critical));
        }
        let mut svc = n("PowerDevil", "", 1);
        svc.notifyrc_name = "powerdevil".into();
        assert!(r.shows_popup_in(&svc, &class("", true), tagged, on), "the service whitelist");
        // the black list still beats the whitelist (KDE: blacklists win)
        let discover = class("org.kde.discover", true);
        assert!(!r.shows_popup_in(&n("Discover", "org.kde.discover", 2), &discover, tagged, on));
        // user-action feedback passes in DND
        let mut feedback = n("Konsole", "org.kde.konsole", 1);
        feedback.user_action_feedback = true;
        assert!(r.shows_popup_in(&feedback, &konsole, tagged, on));
        // after DND: a tagged row gets no late card, unless a card already shows it; an untagged one is as before
        let normal = n("Konsole", "org.kde.konsole", 1);
        assert!(!r.shows_popup_in(&normal, &konsole, tagged, off), "no late popup");
        assert!(r.shows_popup_in(&normal, &konsole, PopupTag { added_during_dnd: true, on_card: true }, off), "a showing card stays");
        assert!(r.shows_popup_in(&normal, &konsole, PopupTag::default(), off));
        // a notification from before DND loses its card when DND starts (KDE's popup model filters it out)
        assert!(!r.shows_popup_in(&normal, &konsole, PopupTag { added_during_dnd: false, on_card: true }, on));
        // the history black list for the end-of-DND summary
        let h = rules();
        assert!(h.history_blacklisted(&n("VLC", "vlc", 1), &class("vlc", true)));
        assert!(!h.history_blacklisted(&n("x", "", 1), &class("", false)), "no desktop entry: not @other here, it counts");
        let mut summary = n("Plasma", "", 0);
        summary.notifyrc_name = "libnotificationmanager".into();
        assert!(h.history_blacklisted(&summary, &class("", true)), "a blacklisted service");
        assert!(!h.history_blacklisted(&n("Konsole", "org.kde.konsole", 1), &konsole));
    }

    // research 2.2, 2.4: an unresolved desktop-entry hint is dropped, which makes a plain notification @other.
    #[test]
    fn classify_follows_kdes_desktop_entry_rule() {
        let service = |e: &str| match e {
            "org.kde.konsole" => Some(("org.kde.konsole".to_string(), true)),
            "hidden" => Some(("hidden".to_string(), false)),
            _ => None,
        };
        let events = |name: &str| name == "konsole";
        assert_eq!(classify(&n("K", "org.kde.konsole", 1), &service, &events), class("org.kde.konsole", true));
        assert_eq!(classify(&n("K", "no.such.app", 1), &service, &events), class("", false), "unresolved = no entry");
        assert_eq!(classify(&n("K", "hidden", 1), &service, &events), class("hidden", false), "NoDisplay: not configurable");
        let mut rc = n("K", "", 1);
        rc.notifyrc_name = "konsole".into();
        assert_eq!(classify(&rc, &service, &events), class("", true), "a notifyrc with events");
        let mut settings = n("K", "", 1);
        settings.actions = spec::split_actions(&["settings".into(), "Configure".into()]);
        assert!(classify(&settings, &service, &events).configurable, "a settings action");
    }

    #[test]
    fn escaping_round_trips_every_special_character() {
        for s in ["", "plain", "tab\there", "line\nbreak", "cr\r", "back\\slash", "\\t literally", "trailing\\", "ünïcødé ✓"] {
            assert_eq!(unescape(&escape(s)), s, "{s:?}");
            assert!(!escape(s).contains(['\t', '\n', '\r']), "{s:?}");
        }
        assert_eq!(escape("a\tb\\n"), "a\\tb\\\\n");
        assert_eq!(unescape("\\q"), "q", "unknown escape");
    }

    fn record(created: u64, summary: &str) -> Record {
        Record {
            created_ms: created,
            updated_ms: None,
            urgency: Urgency::Normal,
            expired: Some(Expiry::Hard),
            read: false,
            dismissed: false,
            added_during_dnd: false,
            resident: false,
            transient: false,
            configurable: true,
            app_name: "Konsole".into(),
            desktop_entry: "org.kde.konsole".into(),
            resolved_entry: "org.kde.konsole".into(),
            origin_name: String::new(),
            notifyrc_name: String::new(),
            event_id: String::new(),
            app_icon: "utilities-terminal".into(),
            category: String::new(),
            summary: summary.into(),
            body: String::new(),
            urls: Vec::new(),
        }
    }

    #[test]
    fn the_file_round_trips() {
        let mut odd = record(2000, "tab\tand\nnewline \\ backslash");
        odd.updated_ms = Some(2500);
        odd.urgency = Urgency::Critical;
        odd.expired = Some(Expiry::Soft);
        odd.read = true;
        odd.dismissed = true;
        odd.added_during_dnd = true;
        odd.resident = true;
        odd.transient = true;
        odd.body = "<b>bold</b>\nnext".into();
        odd.urls = vec!["file:///a b".into(), "file:///c".into()];
        let low = Record { urgency: Urgency::Low, expired: None, ..record(1000, "") };
        let file = HistoryFile { last_read_ms: 1500, records: vec![low, odd] };
        let text = file.encode();
        assert!(text.starts_with(HEADER));
        assert_eq!(text.lines().count(), 4, "header, last_read, one line per entry");
        assert_eq!(HistoryFile::decode(&text), Some(file));
        assert_eq!(HistoryFile::decode("something else\n"), None);
        // A later version's extra fields are ignored; a short line is skipped.
        let extra = text.replace("\n", "\textra\n").replacen(&format!("{HEADER}\textra"), HEADER, 1);
        assert_eq!(HistoryFile::decode(&extra).unwrap().records.len(), 2);
        assert_eq!(HistoryFile::decode(&format!("{HEADER}\nn\t1\t2\n")).unwrap().records.len(), 0);
    }

    // research 3.2 (1000 / oldest 500 at once) + plan N4 (30 days)
    #[test]
    fn compaction_drops_old_days_and_the_oldest_half_at_the_cap() {
        let day = 86_400_000u64;
        let now = 100 * day;
        let mut f = HistoryFile { last_read_ms: 0, records: (0..1001).map(|i| record(now - 1001 + i, "")).collect() };
        f.records.push(record(now - 31 * day, "too old"));
        f.records.reverse();
        f.compact(now, 30, 1000, 500);
        assert_eq!(f.records.len(), 501, "1001 recent ones: over the cap, the oldest 500 go at once");
        assert_eq!(f.records[0].created_ms, now - 1001 + 500, "oldest first, the 500 oldest gone");
        let mut small = HistoryFile { last_read_ms: 0, records: vec![record(now, ""), record(now - 29 * day, "")] };
        small.compact(now, 30, 1000, 500);
        assert_eq!(small.records.len(), 2);
    }

    #[test]
    fn a_record_restores_to_what_was_saved() {
        let r = Record { body: "a & b".into(), ..record(5, "sum") };
        let back = r.restored(&|_| false);
        assert_eq!(back.n.summary, "sum");
        assert_eq!(back.n.raw_body, "a & b");
        assert_eq!(back.n.body, spec::sanitize_body("a & b", &|_| false), "sanitised again on the way in");
        assert_eq!(back.class, class("org.kde.konsole", true));
        assert_eq!((back.wall_ms, back.expired), (5, Some(Expiry::Hard)));
        assert!(!back.n.actions.any(), "no live actions after a restart");
    }
}
