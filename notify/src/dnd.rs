//! Do not disturb (docs/plan-notifications.md section 7, step S5; research 4.9, 1.7, 5), as Plasma 6.8's
//! notifications applet decides it (`Globals.qml` `checkInhibition` / `revokeInhibitions` / `onInhibitedChanged`,
//! `FullRepresentation.qml`, read from the installed plugin's embedded QML):
//!
//! * **On** when any of these hold, each behind its plasmanotifyrc switch:
//!   - manual: `[DoNotDisturb] Until` in the future. Shared with Plasma (decision N7): we read AND write that key, in
//!     KConfig's DateTime format (local time `Y,M,D,h,m,s[.fff]`, or a 7th field `UTC`; checked with a KConfig probe,
//!     scratch/notify-s5/kconfig-datetime-probe.cpp), and after writing send KConfig's change signal
//!     (`org.kde.kconfig.notify.ConfigChanged` on `/plasmanotifyrc`, captured from `kwriteconfig6 --notify`), which is
//!     what Plasma's `KConfigWatcher` reloads on. The rest of the file is kept byte for byte (`set_key`).
//!   - an app holds an `Inhibit` (research 1.7): cookies tied to the caller's unique bus name, all released when it
//!     leaves the bus (server.rs). Screen sharing arrives the same way: xdg-desktop-portal-kde reads
//!     `[DoNotDisturb] WhenScreenSharing` itself and calls `Inhibit` while a screencast runs (strings of
//!     /usr/lib/xdg-desktop-portal-kde: "Inhibiting notifications for", `NotificationInhibition`). Its inhibitions
//!     are told apart by the caller's process name and reported as `sharing`.
//!   - `WhenFullscreen` (default true) and the **focused** window is fullscreen: global, not per output. Source: the
//!     KWin script's `UpdateFocus(b)` push (tab-indicator/kwin-script/watch.js).
//!   - `WhenScreensMirrored` (default true) and the screens are mirrored: one output's area contains another's (what
//!     libnotificationmanager tests with `QScreen::geometry` and `QRect::contains`, from its imported symbols). Source:
//!     GDK's monitor list (`watch_screens`), so only while GTK runs (not `--headless`).
//! * **Switching it off** is Plasma's `revokeInhibitions`: `Until` removed, every app inhibition dropped (the apps are
//!   not told), and the fullscreen and mirrored triggers count as false until their input next changes.
//! * **While on** (history.rs `shows_popup`): cards only for critical ones (`[Notifications] CriticalInDndMode`, default
//!   true), apps / services with `ShowPopupsInDndMode`, and user-action feedback. Everything still reaches the
//!   history, tagged "added during DND" (model.rs).
//! * **When it ends** (`dnd_ended`): `Inhibited` goes false first, then the tagged entries that are unread, not
//!   expired, at or above the history threshold, not history-blacklisted and not on a card right now (our deviation,
//!   see `end_of_dnd`) are soft-expired (no late popups), and if there
//!   were any, ONE summary notification of Plasma's ("Unread Notifications" / "N notifications were received while Do
//!   Not Disturb was active.", from libnotificationmanager's catalogue and notifyrc: urgency low, app "Notification
//!   Manager", a "Show Notifications" button that opens the history). Opening the history closes it.
//! * **Sounds:** none while on (sound.rs `sound_for`, plan N12): Plasma mutes PulseAudio's notification stream then, and
//!   we simply do not play. `[DoNotDisturb] NotificationSoundsMuted` is only its "I muted it" memory (kcfg name
//!   `notificationSoundsInhibited`), not a user switch, so it is not read here.
//!
//! The pure parts (`parse_until`, `format_until`, `set_key`, `DndSettings`, `evaluate`, `end_of_dnd`, `summary_input`,
//! `screens_mirrored`) are tested below; the rest is glue on `Server`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gio::prelude::*;
use glib::Variant;

use crate::control::{CONTROL_IFACE, CONTROL_PATH};
use crate::history;
use crate::model::{Entry, Event};
use crate::server::{now_ms, wall_ms, Change, Server, FDO_IFACE, FDO_PATH};
use crate::spec::{self, NotifyInput, Urgency};

pub const GROUP: &str = "DoNotDisturb";
pub const UNTIL: &str = "Until";
/// Plasma shows an end time only when it is less than this far away (`FullRepresentation.qml`, `main.qml`: "100 *
/// 24 * 60 * 60 * 1000"); "Until manually disabled" writes a year ahead.
pub const SHOW_END_LIMIT_S: i64 = 100 * 24 * 60 * 60;
/// The process whose inhibitions are screen sharing (xdg-desktop-portal-kde's executable name).
pub const SHARING_PROCESS: &str = "xdg-desktop-portal-kde";
/// While a manual `Until` runs, it is checked at least this often (not one long timer: a suspend would stretch it).
const TICK_S: i64 = 10;

// ---------------------------------------------------------------------------------------------------------------
// KConfig's DateTime
// ---------------------------------------------------------------------------------------------------------------

/// A KConfig DateTime value, as written: local wall-clock fields, or UTC when it carries the `UTC` field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KDateTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: f64,
    pub utc: bool,
}

/// `2026,11,22,20,5,7.25` (local) or `2026,11,22,17,5,7.25,UTC`. An empty or malformed value is None (KConfig reads
/// an invalid QDateTime, which Plasma treats as "no Until").
pub fn parse_until(v: &str) -> Option<KDateTime> {
    let parts: Vec<&str> = v.trim().split(',').map(str::trim).collect();
    let utc = match parts.len() {
        6 => false,
        7 if parts[6].eq_ignore_ascii_case("UTC") => true,
        _ => return None,
    };
    let int = |i: usize| parts[i].parse::<i32>().ok();
    let t = KDateTime { year: int(0)?, month: int(1)?, day: int(2)?, hour: int(3)?, minute: int(4)?, second: parts[5].parse::<f64>().ok()?, utc };
    let valid = (1..=12).contains(&t.month) && (1..=31).contains(&t.day) && (0..24).contains(&t.hour) && (0..60).contains(&t.minute) && (0.0..61.0).contains(&t.second);
    valid.then_some(t)
}

impl KDateTime {
    /// Unix seconds (the fraction dropped), reading local fields in `local` (the system zone in the server, fixed in
    /// tests).
    pub fn to_unix(&self, local: &glib::TimeZone) -> Option<i64> {
        let tz = if self.utc { glib::TimeZone::utc() } else { local.clone() };
        let d = glib::DateTime::new(&tz, self.year, self.month, self.day, self.hour, self.minute, self.second.floor()).ok()?;
        Some(d.to_unix())
    }
}

/// What KConfig writes for a local QDateTime at `unix` (whole seconds, so no fraction): `Y,M,D,h,m,s`.
pub fn format_until(unix: i64, local: &glib::TimeZone) -> Option<String> {
    let d = glib::DateTime::from_unix_utc(unix).ok()?.to_timezone(local).ok()?;
    Some(format!("{},{},{},{},{},{}", d.year(), d.month(), d.day_of_month(), d.hour(), d.minute(), d.second()))
}

// ---------------------------------------------------------------------------------------------------------------
// A careful KConfig writer: one key, everything else byte for byte
// ---------------------------------------------------------------------------------------------------------------

/// Why `set_key` did not write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteRefused {
    /// The group or the key is marked immutable (`[$i]`): KConfig would not write it either.
    Immutable,
}

/// The header of a line, if it is a group header: `[A]` -> "A", `[A][B]` -> "A][B" (as `parse_kconfig` keys them).
fn header_of(line: &str) -> Option<&str> {
    let t = line.trim();
    t.strip_prefix('[')?.strip_suffix(']')
}

/// Is `line` an entry of `key`: `key=…`, `key =…`, or with flags `key[$e]=…` (a locale suffix such as `key[de]` is
/// another key). Some(true) when it carries the immutable flag `$i`.
fn key_line(line: &str, key: &str) -> Option<bool> {
    let rest = line.trim_start().strip_prefix(key)?;
    let rest = rest.trim_start();
    if rest.starts_with('=') {
        return Some(false);
    }
    let flags = rest.strip_prefix("[$")?;
    let (flags, after) = flags.split_once(']')?;
    after.trim_start().starts_with('=').then_some(flags.contains('i'))
}

/// `text` with `[group] key` set to `value` (None: removed), every other byte kept.
///
/// * Every existing entry of the key in the group (a group header may appear more than once) is replaced in place,
///   keeping its line ending; or removed.
/// * A key that is not there is put after the group's last entry; a group that is not there is appended at the end,
///   after a blank line (as KConfig separates groups).
/// * Removing the last entry of a group leaves out its header too (KConfig drops empty groups), with the one blank
///   line before it, so appending and removing gives the original text back.
/// * Comments and unknown lines are never touched. A group or key marked `[$i]` (immutable) is refused.
pub fn set_key(text: &str, group: &str, key: &str, value: Option<&str>) -> Result<String, WriteRefused> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    // Which group each line belongs to (None: before any header), and the header lines of our group.
    let mut owner: Vec<Option<&str>> = Vec::with_capacity(lines.len());
    let mut current: Option<&str> = None;
    for line in &lines {
        if let Some(h) = header_of(line) {
            current = Some(h);
        }
        owner.push(current);
    }
    let immutable_group = format!("{group}][$i");
    if owner.iter().flatten().any(|h| *h == immutable_group) {
        return Err(WriteRefused::Immutable);
    }
    let in_group = |i: usize| owner[i] == Some(group) && header_of(lines[i]).is_none();
    let hits: Vec<usize> = (0..lines.len()).filter(|&i| in_group(i) && key_line(lines[i], key).is_some()).collect();
    if hits.iter().any(|&i| key_line(lines[i], key) == Some(true)) {
        return Err(WriteRefused::Immutable);
    }
    let ending = |line: &str| if line.ends_with("\r\n") { "\r\n" } else if line.ends_with('\n') { "\n" } else { "" };
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    match value {
        Some(v) if !hits.is_empty() => {
            for &i in &hits {
                out[i] = format!("{key}={v}{}", ending(lines[i]));
            }
        }
        Some(v) => {
            // After the last entry of the group's last appearance, else append the group.
            let last_entry = (0..lines.len()).rev().find(|&i| in_group(i) && !lines[i].trim().is_empty() && !lines[i].trim_start().starts_with('#'));
            let last_header = (0..lines.len()).rev().find(|&i| owner[i] == Some(group) && header_of(lines[i]).is_some());
            match last_entry.or(last_header) {
                Some(i) => {
                    if !out[i].ends_with('\n') {
                        out[i].push('\n');
                    }
                    out.insert(i + 1, format!("{key}={v}\n"));
                }
                None => {
                    let mut tail = String::new();
                    if !text.is_empty() {
                        if !text.ends_with('\n') {
                            tail.push('\n');
                        }
                        tail.push('\n');
                    }
                    tail.push_str(&format!("[{group}]\n{key}={v}\n"));
                    out.push(tail);
                }
            }
        }
        None => {
            for &i in &hits {
                out[i].clear();
            }
            // Each appearance of the group left with nothing but blank lines goes, header and all, with one blank
            // line before it.
            let mut i = 0;
            while i < lines.len() {
                if owner[i] == Some(group) && header_of(lines[i]).is_some() {
                    let end = (i + 1..lines.len()).find(|&j| header_of(lines[j]).is_some()).unwrap_or(lines.len());
                    if !hits.is_empty() && (i + 1..end).all(|j| out[j].trim().is_empty()) {
                        let trailing_blank_kept = end < lines.len();
                        for line in out.iter_mut().take(end).skip(i) {
                            line.clear();
                        }
                        // the separator before it (when the group was not the first thing in the file)
                        if i > 0 && lines[i - 1].trim().is_empty() && out[i - 1] == lines[i - 1] {
                            out[i - 1].clear();
                        } else if trailing_blank_kept {
                            // the group sat at the top: drop the blank line that separated it from the next one
                            if let Some(j) = (i + 1..end).find(|&j| lines[j].trim().is_empty()) {
                                out[j].clear();
                            }
                        }
                    }
                    i = end;
                } else {
                    i += 1;
                }
            }
        }
    }
    Ok(out.concat())
}

/// Writes `[DoNotDisturb] Until` (None: removes it) into `path`, keeping the rest of the file as it is. Written to a
/// temporary file beside it and renamed over it (as KConfig's QSaveFile does), with the old file's mode (0600 for a
/// new one); a symbolic link is written through. Returns whether the file changed.
pub fn write_until(path: &Path, value: Option<&str>) -> Result<bool, String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let target: PathBuf = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let old = match std::fs::read_to_string(&target) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", target.display())),
    };
    let new = set_key(&old, GROUP, UNTIL, value).map_err(|_| format!("{} marks [{GROUP}] {UNTIL} immutable", target.display()))?;
    if new == old {
        return Ok(false);
    }
    let dir = target.parent().ok_or("no parent directory")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mode = std::fs::metadata(&target).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o600);
    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("plasmanotifyrc");
    let tmp = dir.join(format!(".{name}.normandy-{}", std::process::id()));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(&tmp)?;
        f.write_all(new.as_bytes())?;
        f.sync_all()?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
        std::fs::rename(&tmp, &target)
    })();
    if let Err(e) = result {
        // Our own half-written temporary file (never the user's file) is not left behind.
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {e}", target.display()));
    }
    Ok(true)
}

/// The user's plasmanotifyrc (`$XDG_CONFIG_HOME/plasmanotifyrc`), the one file of the cascade we write.
pub fn user_file() -> Option<PathBuf> {
    crate::settings::config_home().map(|h| h.join("plasmanotifyrc"))
}

/// KConfig's change signal for `[DoNotDisturb] Until` (what `kwriteconfig6 --notify` sends and Plasma's
/// KConfigWatcher reloads on): `org.kde.kconfig.notify.ConfigChanged(a{saay})` on `/plasmanotifyrc`.
pub fn announce_change(conn: &gio::DBusConnection) {
    let changed: HashMap<String, Vec<Vec<u8>>> = [(GROUP.to_string(), vec![UNTIL.as_bytes().to_vec()])].into_iter().collect();
    if let Err(e) = conn.emit_signal(None, "/plasmanotifyrc", "org.kde.kconfig.notify", "ConfigChanged", Some(&(changed,).to_variant())) {
        eprintln!("normandy-notify: could not announce the plasmanotifyrc change: {e}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The settings and the truth table
// ---------------------------------------------------------------------------------------------------------------

/// The plasmanotifyrc keys DND reads, after the cascade (kcfg defaults: research 5).
#[derive(Clone, Debug, PartialEq)]
pub struct DndSettings {
    pub until: Option<KDateTime>,
    /// `[DoNotDisturb] WhenFullscreen` (true).
    pub when_fullscreen: bool,
    /// `[DoNotDisturb] WhenScreensMirrored` (true).
    pub when_mirrored: bool,
    /// `[Notifications] CriticalInDndMode` (true).
    pub critical_in_dnd: bool,
}

impl Default for DndSettings {
    fn default() -> Self {
        DndSettings { until: None, when_fullscreen: true, when_mirrored: true, critical_in_dnd: true }
    }
}

impl DndSettings {
    /// The cascade's texts, lowest priority first (history.rs `plasmanotifyrc_files`).
    pub fn from_texts(texts: &[String]) -> Self {
        let mut s = DndSettings::default();
        for text in texts {
            let groups = normandy_common::kde_settings::parse_kconfig(text);
            let get = |g: &str, k: &str| groups.get(g).and_then(|keys| keys.get(k)).cloned();
            let flag = |g: &str, k: &str| get(g, k).and_then(|v| history::kconfig_bool(&v));
            if let Some(v) = get(GROUP, UNTIL) {
                // An empty value (Plasma's "cleared") is no Until; a later file overrides an earlier one.
                s.until = parse_until(&v);
            }
            if let Some(v) = flag(GROUP, "WhenFullscreen") {
                s.when_fullscreen = v;
            }
            if let Some(v) = flag(GROUP, "WhenScreensMirrored") {
                s.when_mirrored = v;
            }
            if let Some(v) = flag("Notifications", "CriticalInDndMode") {
                s.critical_in_dnd = v;
            }
        }
        s
    }

    pub fn load() -> Self {
        let texts: Vec<String> = history::plasmanotifyrc_files().iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        Self::from_texts(&texts)
    }
}

/// Why DND is on (the `DndReason` property lists them in this order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reason {
    Manual,
    App,
    Sharing,
    Fullscreen,
    Mirrored,
}

impl Reason {
    pub fn name(self) -> &'static str {
        match self {
            Reason::Manual => "manual",
            Reason::App => "app",
            Reason::Sharing => "sharing",
            Reason::Fullscreen => "fullscreen",
            Reason::Mirrored => "mirrored",
        }
    }
}

/// What the triggers see now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inputs {
    /// `Until` as Unix seconds (None: not set).
    pub until_unix: Option<i64>,
    /// App inhibitions other than screen sharing, and the screen-sharing ones.
    pub apps: usize,
    pub sharing: usize,
    pub focused_fullscreen: bool,
    pub mirrored: bool,
    /// Switched off by the user while the trigger held (Plasma's `revokeInhibitions`): false until the input changes.
    pub fullscreen_revoked: bool,
    pub mirrored_revoked: bool,
}

/// The overall state (the `Dnd`, `DndReason`, `DndUntil` properties; `Inhibited` mirrors `on`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub on: bool,
    pub reasons: Vec<Reason>,
    /// The manual end, Unix seconds, when one runs and is less than `SHOW_END_LIMIT_S` away; else 0.
    pub until_unix: i64,
}

impl Status {
    /// `DndReason`: the reasons' names, comma-separated ("" when off).
    pub fn reason_text(&self) -> String {
        self.reasons.iter().map(|r| r.name()).collect::<Vec<_>>().join(",")
    }
}

/// research 4.9 (`Globals.qml` `checkInhibition`): any trigger, each behind its switch.
pub fn evaluate(s: &DndSettings, i: &Inputs, now_unix: i64) -> Status {
    let mut reasons = Vec::new();
    let manual = i.until_unix.filter(|u| *u > now_unix);
    if manual.is_some() {
        reasons.push(Reason::Manual);
    }
    if i.apps > 0 {
        reasons.push(Reason::App);
    }
    if i.sharing > 0 {
        reasons.push(Reason::Sharing);
    }
    if s.when_fullscreen && i.focused_fullscreen && !i.fullscreen_revoked {
        reasons.push(Reason::Fullscreen);
    }
    if s.when_mirrored && i.mirrored && !i.mirrored_revoked {
        reasons.push(Reason::Mirrored);
    }
    let until_unix = manual.filter(|u| u - now_unix < SHOW_END_LIMIT_S).unwrap_or(0);
    Status { on: !reasons.is_empty(), reasons, until_unix }
}

/// Shadow mode: plasmashell decides (`on` = its `Inhibited`); the reasons are what we can see ourselves, else "app"
/// (an inhibition we cannot see: it went to plasmashell).
pub fn shadow_status(plasma_on: bool, ours: Status) -> Status {
    if !plasma_on {
        return Status::default();
    }
    let reasons = if ours.reasons.is_empty() { vec![Reason::App] } else { ours.reasons };
    Status { on: true, reasons, until_unix: ours.until_unix }
}

/// research 4.9 (`showInhibitionSummary`, `lnm/notifications.cpp:958-975`): the entries to soft-expire when DND ends:
/// added during DND, not read, not expired, not dismissed, at or above the history threshold (Low with
/// `LowPriorityHistory`, else Normal), and not on a history blacklist (`history_blacklisted`; Plasma passes the
/// history black lists to this call).
///
/// One deviation: an entry a card shows right now (a critical or whitelisted one that came during DND) is left
/// alone, so the card stays up when DND ends (the plan's "a critical card survives DND"; KDE would expire an unhovered
/// one, and only a hovered, read one would stay). It is not counted in the summary either: it is on screen.
pub fn end_of_dnd(entries: &[Entry], low_priority_history: bool, history_blacklisted: &dyn Fn(&Entry) -> bool) -> Vec<u32> {
    let threshold = if low_priority_history { Urgency::Low } else { Urgency::Normal };
    entries
        .iter()
        .filter(|e| e.added_during_dnd && !e.read && e.expired.is_none() && !e.dismissed_by_user && !e.on_card)
        .filter(|e| e.n.urgency >= threshold && !history_blacklisted(e))
        .map(|e| e.id)
        .collect()
}

/// The summary's button key.
pub const SUMMARY_ACTION: &str = "show";

/// Plasma's summary notification (libnotificationmanager: `KNotification::event("inhibitionSummary", …)`; its texts from
/// the installed catalogue, its notifyrc `[Event/inhibitionSummary] Urgency=Low`, `[Global] Name=Notification Manager`,
/// `IconName=preferences-desktop-notification-bell`), as one `Notify` call of ours. `/etc/xdg/plasmanotifyrc` hides
/// the `libnotificationmanager` service from the history, so it is a card only.
pub fn summary_input(count: usize) -> NotifyInput {
    let (title, body) = if count == 1 {
        ("Unread Notification".to_string(), "1 notification was received while Do Not Disturb was active.".to_string())
    } else {
        ("Unread Notifications".to_string(), format!("{count} notifications were received while Do Not Disturb was active."))
    };
    NotifyInput {
        sender: String::new(),
        app_name: "libnotificationmanager".into(),
        replaces_id: 0,
        app_icon: "preferences-desktop-notification-bell".into(),
        summary: title,
        body,
        actions: vec![SUMMARY_ACTION.into(), "Show Notifications".into()],
        hints: vec![
            ("x-kde-appname".into(), "libnotificationmanager".to_variant()),
            ("x-kde-display-appname".into(), "Notification Manager".to_variant()),
            ("x-kde-eventId".into(), "inhibitionSummary".to_variant()),
            ("urgency".into(), 0u8.to_variant()),
            // research 4.9: "one transient summary notification".
            ("transient".into(), true.to_variant()),
        ],
        expire_timeout: -1,
    }
}

/// libnotificationmanager's rule: some output's area contains another's (`QRect::contains`).
pub fn screens_mirrored(rects: &[(i32, i32, i32, i32)]) -> bool {
    let contains = |a: &(i32, i32, i32, i32), b: &(i32, i32, i32, i32)| a.0 <= b.0 && a.1 <= b.1 && a.0 + a.2 >= b.0 + b.2 && a.1 + a.3 >= b.1 + b.3;
    rects.iter().enumerate().any(|(i, a)| rects.iter().enumerate().any(|(j, b)| i != j && b.2 > 0 && b.3 > 0 && contains(a, b)))
}

// ---------------------------------------------------------------------------------------------------------------
// The live state, on the server
// ---------------------------------------------------------------------------------------------------------------

/// What the server keeps for DND.
#[derive(Default)]
pub struct Tracker {
    pub settings: DndSettings,
    /// `settings.until` in Unix seconds, converted when read.
    pub until_unix: Option<i64>,
    pub focused_fullscreen: bool,
    pub fullscreen_revoked: bool,
    pub mirrored: bool,
    pub mirrored_revoked: bool,
    /// The state last announced.
    pub status: Status,
    /// Our summary notification while it is in the store.
    pub summary_id: Option<u32>,
    tick: Option<glib::SourceId>,
    monitors: Vec<gio::FileMonitor>,
    reload_queued: bool,
}

/// The state a frontend shows (`Backend::dnd`; the D-Bus properties `Dnd`, `DndReason`, `DndUntil`, `DndApps`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DndInfo {
    pub status: Status,
    /// The apps inhibiting now: (name, reason as sent), oldest first.
    pub apps: Vec<(String, String)>,
}

fn local_zone() -> glib::TimeZone {
    glib::TimeZone::local()
}

fn now_unix() -> i64 {
    (wall_ms() / 1000) as i64
}

impl Server {
    /// Reads the DND settings at start and starts the plasmanotifyrc watch.
    pub(crate) fn dnd_start(self: &Rc<Self>) {
        self.dnd_load();
        let weak = Rc::downgrade(self);
        let mut monitors = Vec::new();
        for path in history::plasmanotifyrc_files() {
            let file = gio::File::for_path(&path);
            // A file monitor follows the name, so a rename over it (KConfig's and our own way of writing) is seen.
            match file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
                Ok(m) => {
                    let weak = weak.clone();
                    m.connect_changed(move |_, _, _, event| {
                        if matches!(event, gio::FileMonitorEvent::ChangesDoneHint | gio::FileMonitorEvent::Created | gio::FileMonitorEvent::Deleted | gio::FileMonitorEvent::Changed) {
                            if let Some(s) = weak.upgrade() {
                                s.queue_config_reload();
                            }
                        }
                    });
                    monitors.push(m);
                }
                Err(e) => eprintln!("normandy-notify: not watching {}: {e}", path.display()),
            }
        }
        self.dnd.borrow_mut().monitors = monitors;
        self.dnd_refresh();
    }

    fn dnd_load(&self) {
        let settings = DndSettings::load();
        let mut t = self.dnd.borrow_mut();
        t.until_unix = settings.until.and_then(|u| u.to_unix(&local_zone()));
        t.settings = settings;
    }

    /// Several change events of one write are read once, a moment later.
    fn queue_config_reload(self: &Rc<Self>) {
        if std::mem::replace(&mut self.dnd.borrow_mut().reload_queued, true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(50), move || {
            let Some(s) = weak.upgrade() else { return };
            s.dnd.borrow_mut().reload_queued = false;
            s.config_reload();
        });
    }

    /// plasmanotifyrc changed (Plasma's bell, System Settings, or us): the history rules and the DND settings again.
    pub(crate) fn config_reload(self: &Rc<Self>) {
        let rules = history::Rules::load();
        let rules_changed = *self.rules.borrow() != rules;
        if rules_changed {
            *self.rules.borrow_mut() = rules;
        }
        self.dnd_load();
        self.dnd_refresh();
        // S6: plasmanotifyrc's [Jobs] group (InNotifications, PermanentPopups).
        self.jobs_config_reload();
        if rules_changed {
            self.touch();
            self.tell(Change::Dnd);
        }
    }

    /// The inputs as they are now.
    fn dnd_inputs(&self) -> Inputs {
        let t = self.dnd.borrow();
        let inh = self.inhibitions.borrow();
        let sharing = inh.values().filter(|i| i.sharing).count();
        Inputs {
            until_unix: t.until_unix,
            apps: inh.len() - sharing,
            sharing,
            focused_fullscreen: t.focused_fullscreen,
            mirrored: t.mirrored,
            fullscreen_revoked: t.fullscreen_revoked,
            mirrored_revoked: t.mirrored_revoked,
        }
    }

    /// The overall state (announced, so it only changes in `dnd_refresh`).
    pub fn dnd_status(&self) -> Status {
        self.dnd.borrow().status.clone()
    }

    /// `[Notifications] CriticalInDndMode`.
    pub fn critical_in_dnd(&self) -> bool {
        self.dnd.borrow().settings.critical_in_dnd
    }

    /// `[DoNotDisturb] WhenFullscreen`: with it off, Plasma's popups go above fullscreen windows, so the cards'
    /// per-output fullscreen hide is off too (frontend.rs `fullscreen_outputs`).
    pub fn when_fullscreen(&self) -> bool {
        self.dnd.borrow().settings.when_fullscreen
    }

    pub fn dnd_info(&self) -> DndInfo {
        let apps = self.inhibitions.borrow().values().map(|i| (i.name.clone(), i.reason.clone())).collect();
        DndInfo { status: self.dnd_status(), apps }
    }

    /// Recomputes the state; on a change announces it (`Inhibited` on the fdo object first, research 4.9, then our
    /// properties and the frontends), and runs the end of DND when it went off.
    pub(crate) fn dnd_refresh(self: &Rc<Self>) {
        let now = now_unix();
        let ours = evaluate(&self.dnd.borrow().settings, &self.dnd_inputs(), now);
        let status = if self.cfg.shadow { shadow_status(self.shadow_inhibited.get(), ours) } else { ours };
        self.schedule_tick(&status, now);
        let was = std::mem::replace(&mut self.dnd.borrow_mut().status, status.clone());
        if was == status {
            return;
        }
        if was.on != status.on && !self.cfg.shadow {
            let changed: HashMap<String, Variant> = [("Inhibited".to_string(), status.on.to_variant())].into_iter().collect();
            let args = (FDO_IFACE, changed, Vec::<String>::new()).to_variant();
            let _ = self.conn.emit_signal(None, FDO_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
        }
        let mut changed: HashMap<String, Variant> = HashMap::new();
        if was.on != status.on {
            changed.insert("Dnd".into(), status.on.to_variant());
        }
        if was.reasons != status.reasons {
            changed.insert("DndReason".into(), status.reason_text().to_variant());
        }
        if was.until_unix != status.until_unix {
            changed.insert("DndUntil".into(), status.until_unix.to_variant());
        }
        changed.insert("DndApps".into(), crate::control::dnd_apps(self));
        let args = (CONTROL_IFACE, changed, Vec::<String>::new()).to_variant();
        let _ = self.conn.emit_signal(None, CONTROL_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
        if self.cfg.headless {
            let reasons = if status.on { format!(" {}", status.reason_text()) } else { String::new() };
            println!("DND {}{reasons}", if status.on { "on" } else { "off" });
        }
        self.tell(Change::Dnd);
        if was.on && !status.on {
            self.dnd_ended();
        }
    }

    /// The app inhibitions changed (Inhibit, UnInhibit, a caller left): `DndApps` is announced even when the overall
    /// state stays the same.
    pub(crate) fn inhibitions_changed(self: &Rc<Self>) {
        let before = self.dnd_status();
        self.dnd_refresh();
        if self.dnd_status() == before {
            let changed: HashMap<String, Variant> = [("DndApps".to_string(), crate::control::dnd_apps(self))].into_iter().collect();
            let args = (CONTROL_IFACE, changed, Vec::<String>::new()).to_variant();
            let _ = self.conn.emit_signal(None, CONTROL_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
            self.tell(Change::Dnd);
        }
    }

    /// While a manual Until runs: wake at its end, or within `TICK_S`, whichever is first.
    fn schedule_tick(self: &Rc<Self>, status: &Status, now: i64) {
        if let Some(old) = self.dnd.borrow_mut().tick.take() {
            old.remove();
        }
        let Some(until) = self.dnd.borrow().until_unix.filter(|u| *u > now && status.reasons.contains(&Reason::Manual)) else { return };
        let wait = (until - now).clamp(1, TICK_S) as u64;
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_secs(wait), move || {
            let Some(s) = weak.upgrade() else { return };
            // This source is done: forget it without removing it again.
            s.dnd.borrow_mut().tick = None;
            s.dnd_refresh();
        });
        self.dnd.borrow_mut().tick = Some(id);
    }

    /// research 4.9, when DND ends: the tagged entries soft-expired (`end_of_dnd`), then one summary (server mode;
    /// in shadow mode plasmashell sends its own, which we observe).
    fn dnd_ended(self: &Rc<Self>) {
        let ids = {
            let rules = self.rules.borrow();
            end_of_dnd(self.store.borrow().entries(), rules.low_priority_history, &|e| rules.history_blacklisted(&e.n, &e.class))
        };
        for id in &ids {
            if self.store.borrow_mut().soft_expire(*id) {
                self.control_signal("NotificationUpdated", (*id,).to_variant());
                self.reschedule(*id);
            }
        }
        if !ids.is_empty() && !self.cfg.shadow {
            self.post_summary(ids.len());
        }
        self.touch();
    }

    fn post_summary(self: &Rc<Self>, count: usize) {
        let n = spec::parse(&summary_input(count), None, None, &spec::local_image_ok);
        let class = history::classify(&n, &history::desktop_service, &history::notifyrc_has_events);
        // An earlier summary still up is replaced by the new count.
        let replaces = self.dnd.borrow().summary_id.filter(|id| self.store.borrow().get(*id).is_some()).unwrap_or(0);
        let Ok(event) = self.store.borrow_mut().notify_at(n, replaces, now_ms(), wall_ms(), false) else { return };
        let id = match event {
            Event::Added(id) | Event::Replaced(id) => id,
            _ => return,
        };
        self.store.borrow_mut().set_class(id, class);
        self.dnd.borrow_mut().summary_id = Some(id);
        self.send(vec![event]);
        self.reschedule(id);
    }

    /// Is `id` our summary notification?
    pub(crate) fn is_summary(&self, id: u32) -> bool {
        self.dnd.borrow().summary_id == Some(id)
    }

    /// Removes our summary without any fdo signal (no app owns it). Used by its button and when the history opens
    /// (research 4.10).
    pub(crate) fn drop_summary(self: &Rc<Self>) {
        let Some(id) = self.dnd.borrow_mut().summary_id.take() else { return };
        if self.store.borrow().get(id).is_none() {
            return;
        }
        let _ = self.store.borrow_mut().clear(id);
        self.control_signal("NotificationRemoved", (id, 0u32).to_variant());
        self.reschedule(id);
        self.touch();
    }

    /// `SetDnd(on, until_unix)`. On: `Until` = until_unix, or one year ahead for 0 (Plasma's "Until manually
    /// disabled"); refused when it is not in the future. Off: Plasma's `revokeInhibitions`. `Until` is written into
    /// the user's plasmanotifyrc and announced, so Plasma's bell follows.
    pub fn set_dnd(self: &Rc<Self>, on: bool, until_unix: i64) -> Result<(), String> {
        let now = now_unix();
        let path = user_file().ok_or("no config directory (HOME and XDG_CONFIG_HOME unset)")?;
        if on {
            let until = if until_unix == 0 {
                glib::DateTime::now_local().and_then(|d| d.add_years(1)).map(|d| d.to_unix()).map_err(|e| e.to_string())?
            } else {
                until_unix
            };
            if until <= now {
                return Err("the end time is not in the future".into());
            }
            let value = format_until(until, &local_zone()).ok_or("the end time cannot be written")?;
            if write_until(&path, Some(&value))? {
                announce_change(&self.conn);
            }
            self.dnd.borrow_mut().until_unix = Some(until);
        } else {
            if write_until(&path, None)? {
                announce_change(&self.conn);
            }
            {
                let mut t = self.dnd.borrow_mut();
                t.until_unix = None;
                t.settings.until = None;
                t.fullscreen_revoked = t.focused_fullscreen;
                t.mirrored_revoked = t.mirrored;
            }
            // Plasma's revokeApplicationInhibitions: the cookies go; the apps are not told.
            let had_apps = !self.inhibitions.borrow().is_empty();
            self.inhibitions.borrow_mut().clear();
            if had_apps {
                self.inhibitions_changed();
            }
        }
        self.dnd_refresh();
        Ok(())
    }

    /// `UpdateFocus(fullscreen)`: is the focused window fullscreen (the KWin script's report)?
    pub fn update_focus(self: &Rc<Self>, fullscreen: bool) {
        {
            let mut t = self.dnd.borrow_mut();
            if t.focused_fullscreen == fullscreen {
                return;
            }
            t.focused_fullscreen = fullscreen;
            t.fullscreen_revoked = false;
        }
        self.dnd_refresh();
    }

    /// The screens became mirrored or stopped being so (`watch_screens`).
    pub fn set_screens_mirrored(self: &Rc<Self>, mirrored: bool) {
        {
            let mut t = self.dnd.borrow_mut();
            if t.mirrored == mirrored {
                return;
            }
            t.mirrored = mirrored;
            t.mirrored_revoked = false;
        }
        self.dnd_refresh();
    }
}

/// The mirrored-screens source: GDK's monitors, checked when the list or a monitor's geometry changes. Keep the
/// returned value; dropping it stops the watch.
pub struct ScreensWatch {
    list: gio::ListModel,
    handler: Option<glib::SignalHandlerId>,
}

impl Drop for ScreensWatch {
    fn drop(&mut self) {
        if let Some(h) = self.handler.take() {
            self.list.disconnect(h);
        }
    }
}

pub fn watch_screens(server: &Rc<Server>) -> Option<ScreensWatch> {
    let weak = Rc::downgrade(server);
    watch_screens_with(move |mirrored| {
        if let Some(s) = weak.upgrade() {
            s.set_screens_mirrored(mirrored);
        }
    })
}

/// `watch_screens` for any consumer: `report` gets the current answer now and after every change of the monitors (the plasma
/// backend hands it to the engine, which tracks nothing itself).
pub fn watch_screens_with(report: impl Fn(bool) + 'static) -> Option<ScreensWatch> {
    use gtk::prelude::*;
    let list = gtk::gdk::Display::default()?.monitors();
    let hooked: Rc<std::cell::RefCell<HashSet<usize>>> = Rc::default();
    let check: Rc<dyn Fn(&gio::ListModel)> = {
        Rc::new(move |list: &gio::ListModel| {
            let rects: Vec<(i32, i32, i32, i32)> = (0..list.n_items())
                .filter_map(|i| list.item(i).and_then(|o| o.downcast::<gtk::gdk::Monitor>().ok()))
                .map(|m| {
                    let g = m.geometry();
                    (g.x(), g.y(), g.width(), g.height())
                })
                .collect();
            report(screens_mirrored(&rects));
        })
    };
    let hook = {
        let check = check.clone();
        move |list: &gio::ListModel| {
            for i in 0..list.n_items() {
                let Some(m) = list.item(i).and_then(|o| o.downcast::<gtk::gdk::Monitor>().ok()) else { continue };
                if !hooked.borrow_mut().insert(m.as_ptr() as usize) {
                    continue;
                }
                let (check, list) = (check.clone(), list.clone());
                m.connect_geometry_notify(move |_| check(&list));
            }
            check(list);
        }
    };
    hook(&list);
    let handler = list.connect_items_changed(move |l, _, _, _| hook(l));
    Some(ScreensWatch { list, handler: Some(handler) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Store;
    use crate::spec::{parse, NotifyInput};

    fn utc() -> glib::TimeZone {
        glib::TimeZone::utc()
    }

    #[test]
    fn kconfig_datetime_both_ways() {
        // what KConfig wrote in scratch/notify-s5/kconfig-datetime-probe.cpp
        let t = parse_until("2026,11,22,20,5,7.25").unwrap();
        assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second, t.utc), (2026, 11, 22, 20, 5, 7.25, false));
        let u = parse_until("2026,11,22,17,5,7.25,UTC").unwrap();
        assert!(u.utc);
        // a zone three hours east: local 20:05:07 is 17:05:07 UTC
        let east = glib::TimeZone::from_offset(3 * 3600);
        assert_eq!(t.to_unix(&east), u.to_unix(&east), "the same instant, local and UTC");
        assert_eq!(parse_until("2026,11,22,20,5,7").unwrap().to_unix(&east), t.to_unix(&east), "the fraction is dropped");
        for bad in ["", "2026,11,22", "2026,13,1,0,0,0", "a,b,c,d,e,f", "2026,11,22,20,5,7,CET"] {
            assert_eq!(parse_until(bad), None, "{bad:?}");
        }
        let unix = t.to_unix(&east).unwrap();
        assert_eq!(format_until(unix, &east).as_deref(), Some("2026,11,22,20,5,7"));
        assert_eq!(parse_until(&format_until(unix, &utc()).unwrap()).unwrap().to_unix(&utc()), Some(unix), "round trip");
    }

    #[test]
    fn the_until_writer_keeps_everything_else() {
        // the owner's file shape: nested groups, blank lines, a comment and odd spacing
        let original = "# my comment\n[Applications][org.kde.discover]\nShowInHistory=false\n ShowPopups = false\n\n[Notifications]\nLowPriorityHistory=true\n";
        let set = set_key(original, GROUP, UNTIL, Some("2026,11,22,20,0,0")).unwrap();
        assert_eq!(set, format!("{original}\n[DoNotDisturb]\nUntil=2026,11,22,20,0,0\n"), "appended as a new group");
        let again = set_key(&set, GROUP, UNTIL, Some("2027,1,1,6,0,0")).unwrap();
        assert_eq!(again, format!("{original}\n[DoNotDisturb]\nUntil=2027,1,1,6,0,0\n"), "replaced in place");
        assert_eq!(set_key(&again, GROUP, UNTIL, None).unwrap(), original, "removed: the original back");
        // an existing group with other keys: only the Until line changes, the rest keeps its bytes
        let with = "[DoNotDisturb]\nWhenFullscreen=false\nUntil = 2026,1,1,0,0,0\nWhenScreensMirrored=true\n\n[Notifications]\nCriticalInDndMode=false\n";
        assert_eq!(
            set_key(with, GROUP, UNTIL, Some("2026,11,22,20,0,0")).unwrap(),
            "[DoNotDisturb]\nWhenFullscreen=false\nUntil=2026,11,22,20,0,0\nWhenScreensMirrored=true\n\n[Notifications]\nCriticalInDndMode=false\n"
        );
        assert_eq!(
            set_key(with, GROUP, UNTIL, None).unwrap(),
            "[DoNotDisturb]\nWhenFullscreen=false\nWhenScreensMirrored=true\n\n[Notifications]\nCriticalInDndMode=false\n",
            "the group keeps its other keys"
        );
        // a group without Until: the key goes after its last entry
        let no_key = "[DoNotDisturb]\nWhenFullscreen=false\n\n[X]\na=1\n";
        assert_eq!(set_key(no_key, GROUP, UNTIL, Some("v")).unwrap(), "[DoNotDisturb]\nWhenFullscreen=false\nUntil=v\n\n[X]\na=1\n");
        // a group of its own at the top is removed with its separator
        assert_eq!(set_key("[DoNotDisturb]\nUntil=v\n\n[X]\na=1\n", GROUP, UNTIL, None).unwrap(), "[X]\na=1\n");
        // other keys that only start alike, a locale variant, and the same key in another group are left alone
        let alike = "[DoNotDisturb]\nUntilX=1\nUntil[de]=2\n[Other]\nUntil=3\n";
        assert_eq!(set_key(alike, GROUP, UNTIL, Some("v")).unwrap(), "[DoNotDisturb]\nUntilX=1\nUntil[de]=2\nUntil=v\n[Other]\nUntil=3\n");
        // an empty file, a file without a final newline, and removing what is not there
        assert_eq!(set_key("", GROUP, UNTIL, Some("v")).unwrap(), "[DoNotDisturb]\nUntil=v\n");
        assert_eq!(set_key("[A]\nb=1", GROUP, UNTIL, Some("v")).unwrap(), "[A]\nb=1\n\n[DoNotDisturb]\nUntil=v\n");
        assert_eq!(set_key(original, GROUP, UNTIL, None).unwrap(), original);
        // immutable: refused
        assert_eq!(set_key("[DoNotDisturb][$i]\nUntil=1\n", GROUP, UNTIL, Some("v")), Err(WriteRefused::Immutable));
        assert_eq!(set_key("[DoNotDisturb]\nUntil[$i]=1\n", GROUP, UNTIL, None), Err(WriteRefused::Immutable));
        // CRLF line endings are kept
        assert_eq!(set_key("[DoNotDisturb]\r\nUntil=1\r\n", GROUP, UNTIL, Some("2")).unwrap(), "[DoNotDisturb]\r\nUntil=2\r\n");
    }

    #[test]
    fn the_writer_on_a_copy_of_a_file() {
        // a scratch copy inside target/ (unit tests have no CARGO_TARGET_TMPDIR), never ~/.config or /tmp
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tmp-notify-unit")).join(format!("dnd-writer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plasmanotifyrc");
        let original = "[Applications][vlc]\nShowPopups=false\n\n[Notifications]\nLowPriorityHistory=true\n";
        std::fs::write(&path, original).unwrap();
        assert_eq!(write_until(&path, Some("2026,11,22,20,0,0")), Ok(true));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(original) && text.ends_with("[DoNotDisturb]\nUntil=2026,11,22,20,0,0\n"), "{text:?}");
        assert_eq!(write_until(&path, Some("2026,11,22,20,0,0")), Ok(false), "nothing to change, nothing written");
        assert_eq!(write_until(&path, None), Ok(true));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        // no temporary file left behind
        let names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["plasmanotifyrc"]);
        // a missing file is created with the group only
        let fresh = dir.join("fresh").join("plasmanotifyrc");
        assert_eq!(write_until(&fresh, Some("v")), Ok(true));
        assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "[DoNotDisturb]\nUntil=v\n");
    }

    #[test]
    fn settings_from_the_cascade() {
        let system = "[DoNotDisturb]\nWhenFullscreen=false\n".to_string();
        let user = "[DoNotDisturb]\nUntil=2026,11,22,20,0,0\n[Notifications]\nCriticalInDndMode=false\n".to_string();
        let s = DndSettings::from_texts(&[system, user]);
        assert!(!s.when_fullscreen && s.when_mirrored && !s.critical_in_dnd);
        assert_eq!(s.until.map(|u| (u.hour, u.minute)), Some((20, 0)));
        assert_eq!(DndSettings::from_texts(&[]), DndSettings::default());
        assert_eq!(DndSettings::from_texts(&["[DoNotDisturb]\nUntil=\n".to_string()]).until, None, "empty = cleared");
    }

    // research 4.9: each trigger x its switch (and the revoke override)
    #[test]
    fn the_truth_table_of_the_triggers() {
        let now = 1_000_000;
        let on = DndSettings::default();
        let off = DndSettings { when_fullscreen: false, when_mirrored: false, ..DndSettings::default() };
        let base = Inputs::default();
        let st = |s: &DndSettings, i: Inputs| evaluate(s, &i, now);
        assert_eq!(st(&on, base.clone()), Status::default(), "nothing holds: off");
        // manual
        let manual = Inputs { until_unix: Some(now + 3600), ..base.clone() };
        assert_eq!(st(&on, manual.clone()), Status { on: true, reasons: vec![Reason::Manual], until_unix: now + 3600 });
        assert!(!st(&on, Inputs { until_unix: Some(now), ..base.clone() }).on, "an Until that has come is over");
        assert!(!st(&on, Inputs { until_unix: Some(now - 5), ..base.clone() }).on);
        let year = st(&on, Inputs { until_unix: Some(now + 365 * 86400), ..base.clone() });
        assert_eq!((year.on, year.until_unix), (true, 0), "far ahead = until manually off: no end shown");
        // apps and sharing: no switch of ours (the portal reads WhenScreenSharing)
        assert_eq!(st(&off, Inputs { apps: 1, ..base.clone() }).reasons, [Reason::App]);
        assert_eq!(st(&off, Inputs { sharing: 1, ..base.clone() }).reasons, [Reason::Sharing]);
        // fullscreen and mirrored, each behind its switch
        let fs = Inputs { focused_fullscreen: true, ..base.clone() };
        assert_eq!(st(&on, fs.clone()).reasons, [Reason::Fullscreen]);
        assert!(!st(&off, fs.clone()).on, "WhenFullscreen=false");
        assert!(!st(&on, Inputs { fullscreen_revoked: true, ..fs.clone() }).on, "switched off by the user");
        let mirrored = Inputs { mirrored: true, ..base.clone() };
        assert_eq!(st(&on, mirrored.clone()).reasons, [Reason::Mirrored]);
        assert!(!st(&off, mirrored.clone()).on, "WhenScreensMirrored=false");
        assert!(!st(&on, Inputs { mirrored_revoked: true, ..mirrored }).on);
        // several at once, in order
        let all = Inputs { until_unix: Some(now + 60), apps: 2, sharing: 1, focused_fullscreen: true, mirrored: true, ..base };
        let s = st(&on, all);
        assert_eq!(s.reason_text(), "manual,app,sharing,fullscreen,mirrored");
        // shadow mode: plasmashell decides; unseen reasons are "app"
        assert_eq!(shadow_status(true, Status::default()).reasons, [Reason::App]);
        assert_eq!(shadow_status(false, s.clone()), Status::default());
        assert_eq!(shadow_status(true, s.clone()), s);
    }

    fn entry_store() -> Store {
        let mut st = Store::new();
        let mk = |summary: &str, urgency: u8| {
            let input = NotifyInput {
                sender: ":1.7".into(),
                app_name: "App".into(),
                summary: summary.into(),
                hints: vec![("urgency".into(), urgency.to_variant())],
                expire_timeout: -1,
                ..Default::default()
            };
            parse(&input, None, None, &|_| false)
        };
        st.notify(mk("before", 1), 0, 0, false).unwrap(); // 1: not during DND
        st.notify(mk("normal", 1), 0, 2000, true).unwrap(); // 2
        st.notify(mk("low", 0), 0, 4000, true).unwrap(); // 3
        st.notify(mk("critical", 2), 0, 6000, true).unwrap(); // 4
        st.notify(mk("read", 1), 0, 8000, true).unwrap(); // 5
        st.mark_read(5);
        st.notify(mk("expired", 1), 0, 10_000, true).unwrap(); // 6
        st.card_shown(6).unwrap();
        st.card_timeout(6).unwrap();
        st.notify(mk("dismissed", 1), 0, 12_000, true).unwrap(); // 7
        st.user_close(7).unwrap();
        st.notify(mk("blacklisted", 1), 0, 14_000, true).unwrap(); // 8
        st.notify(mk("critical on a card", 2), 0, 16_000, true).unwrap(); // 9
        st.card_shown(9).unwrap();
        st
    }

    // research 4.9: the end-of-DND soft expiry and the summary count
    #[test]
    fn the_end_of_dnd_rule() {
        let st = entry_store();
        let none = |_: &Entry| false;
        let black = |e: &Entry| e.id == 8;
        assert_eq!(end_of_dnd(st.entries(), false, &none), [2, 4, 8], "unread, live, tagged, Normal and up; 9 is on a card and stays");
        assert_eq!(end_of_dnd(st.entries(), true, &none), [2, 3, 4, 8], "LowPriorityHistory lowers the threshold");
        assert_eq!(end_of_dnd(st.entries(), false, &black), [2, 4], "history-blacklisted ones are skipped");
        // the summary as one notification: low, transient, hidden from the history by the libnotificationmanager rule
        let n = parse(&summary_input(3), None, None, &|_| false);
        assert_eq!((n.urgency, n.transient, n.notifyrc_name.as_str(), n.app_name.as_str()), (Urgency::Low, true, "libnotificationmanager", "Notification Manager"));
        assert_eq!(n.summary, "Unread Notifications");
        assert_eq!(n.body, "3 notifications were received while Do Not Disturb was active.");
        assert_eq!(n.actions.buttons, [(SUMMARY_ACTION.to_string(), "Show Notifications".to_string())]);
        assert_eq!(parse(&summary_input(1), None, None, &|_| false).summary, "Unread Notification");
        let rules = history::Rules::from_texts(&["[Services][libnotificationmanager]\nShowInHistory=false\n".to_string()]);
        assert!(!rules.shows(&n, &crate::model::AppClass::default(), false), "the summary stays out of the history");
    }

    #[test]
    fn mirrored_screens_by_area() {
        assert!(!screens_mirrored(&[]));
        assert!(!screens_mirrored(&[(0, 0, 1920, 1080)]));
        assert!(!screens_mirrored(&[(0, 0, 1920, 1080), (1920, 0, 1280, 800)]), "side by side");
        assert!(screens_mirrored(&[(0, 0, 1920, 1080), (0, 0, 1920, 1080)]), "replicated");
        assert!(screens_mirrored(&[(0, 0, 1920, 1080), (0, 0, 1280, 800)]), "a smaller one inside a larger one");
        assert!(!screens_mirrored(&[(0, 0, 1920, 1080), (1000, 500, 1920, 1080)]), "overlapping only");
    }
}
