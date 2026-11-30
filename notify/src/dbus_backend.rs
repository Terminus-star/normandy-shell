//! E2 (docs/plan-notify-engine.md): a `Backend` over D-Bus, for the notification engine of normandy-menu
//! (`io.github.terminus_star.NormandyNotifications`, menu/dbus/io.github.terminus_star.NormandyNotifications.xml, E1). The popup cards and the
//! history panel run on it exactly as on the in-process `Rc<Server>`, but the model (Plasma's own
//! libnotificationmanager) lives in another process. Chosen only by `--backend plasma` (main.rs); the Rust engine
//! stays the default.
//!
//! How it works:
//! * Reads come from a cache and return at once. The cache is filled by two calls (`GetLive`, `GetHistory`), the
//!   properties (`GetAll`) and `GetDnd`, and refreshed whenever the engine's signals say something changed. A refresh
//!   asks the engine for the whole lists (the interface has no "one item" call); the engine already coalesces its
//!   signals, so a burst costs a few refreshes.
//! * Nothing here blocks the GLib main loop (2026-11-30), except the first read inside `connect`, which runs before the loop
//!   does (`MainContext::block_on`; a dead engine costs one 2 s timeout at start). Every later read is a `call_future` on the
//!   main context, and reads are coalesced (`request_refresh`: one list read at a time; a signal that arrives meanwhile marks
//!   it dirty and one more read follows; a `Change` is announced only after a read that STARTED after its signal was stored,
//!   so a frontend that re-reads `live()` in its callback never sees older data). A read that started before the engine left or
//!   came back stores nothing (`epoch`), and an entry removed while a read was in flight is not mirrored back into the history
//!   file (`removed`).
//! * Writes are one asynchronous call each with a 2 s timeout (`NO_AUTO_START`: we never start the engine); the `Backend`
//!   method returns `Ok` at once (`ShadowMode` only when the engine is not on the bus). The engine's refusal (an expired id, an
//!   action it does not have, a DND end in the past) arrives later: it is logged, kept in `errors()` as a `WriteError`, and
//!   followed by a re-read. The answer to a write comes back as a signal, like in the Rust engine; the cache changes then, not
//!   at the call.
//! * Subscribers (`Backend::subscribe`) hear a `Change` after the cache was updated. Signals map as: Added / Updated /
//!   Removed -> the same `Change`; `DndChanged` -> `Dnd`; `HistoryToggleRequested` -> `ToggleHistory` (output ""
//!   because the engine has no output to name); `HistoryPanelChanged` -> `HistoryPanel`; `FullscreenChanged` ->
//!   `Windows`; `LastReadChanged` and `JobProgressChanged` only update the cache (no `Change` carries them).
//! * The engine's name vanishing (it quit or crashed): `outcomes_allowed()` turns false, the live list empties
//!   (`Removed` for each), the history stays (as the entries read from disk, below). When the name comes back the
//!   whole state is read again and every item is announced as `Added`.
//! * Errors: the engine's `io.github.terminus_star.NormandyNotifications.Error.X` -> `Refusal` in `refusal` (NotFound and Expired ->
//!   UnknownId, InvalidAction -> UnknownAction, NotAllowed and Unsupported -> NotNow); no answer at all (engine gone,
//!   timeout) -> `ShadowMode`, the Rust engine's "outcomes are not ours to carry out". `set_dnd`'s refusal text is the
//!   `WriteError::message` (`set_dnd_then` hands it to a callback; the control interface uses that for `InvalidArgs`).
//! * Time: the engine sends wall-clock times only. `Live::created_ms` / `updated_ms` are our own monotonic clock
//!   (`server::now_ms`), derived from the wall-clock times so they are monotonic and comparable with the frontends'.
//! * Images: `has_image` items get their pixels with `GetImage` (once per id and (created, updated) stamp, kept in
//!   the cache) as `Image::Raw` RGBA.
//!
//! N4 (the owner's "history on disk, 0600, 30 days, no images"): the engine's history lives in its memory only, so
//! this backend keeps the file (history.rs's `HistoryFile`, the same file format and path as the Rust engine's,
//! `[History] File` in notify.conf). Every entry the engine lists is mirrored into it (as history-only, no actions,
//! no image); entries from earlier runs are read at start and shown with IDs from `LOCAL_ID_BASE` up, which collide
//! with neither the engine's notification IDs (small counters) nor its jobs (0x80000000 | job id). An entry that
//! is still in the engine's history after a restart of this frontend is recognised (same creation time and summary) and
//! not shown twice. Entries leave the file by `clear`, `clear_all`, the engine's `NotificationRemoved` (any reason: it
//! means the entry left the engine's history; the plan said only 3 and 4, but E1 also removes entries closed by an action
//! and a finished job's entry, which must not come back at the next start), and the 30-day / size compaction. Jobs are not saved.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use glib::prelude::ToVariant;
use glib::Variant;

use crate::dnd::{DndInfo, Reason, Status};
use crate::frontend::{Backend, HistoryItem, Live};
use crate::history::{HistoryFile, Record};
use crate::jobs::{self, Amounts, Job, JobData, JobInfo, JobState};
use crate::model::{Expiry, Refusal};
use crate::server::{now_ms, wall_ms, Change};
use crate::settings::Settings;
use crate::spec::{self, Actions, Image, Notification, Urgency};

pub const BUS_NAME: &str = "io.github.terminus_star.NormandyNotifications";
pub const PATH: &str = "/io/github/terminus_star/NormandyNotifications";
pub const IFACE: &str = BUS_NAME;
pub const ERROR_PREFIX: &str = "io.github.terminus_star.NormandyNotifications.Error.";
/// The first ID of the entries that come from the history file (the engine's jobs start at 0x80000000).
pub const LOCAL_ID_BASE: u32 = 0x4000_0000;
const JOB_FLAG: u32 = 0x8000_0000;
/// How long a call waits for the engine.
const CALL_TIMEOUT_MS: i32 = 2000;

/// An item dictionary (`a{sv}`) of the engine.
type Dict = HashMap<String, Variant>;

/// An ID of an entry that only exists in our history file.
fn is_local(id: u32) -> bool {
    (LOCAL_ID_BASE..JOB_FLAG).contains(&id)
}

// ---------------------------------------------------------------------------------------------------------------
// Reading the engine's dictionaries (pure)
// ---------------------------------------------------------------------------------------------------------------

fn dicts(reply: &Variant) -> Vec<Dict> {
    let list = reply.child_value(0);
    (0..list.n_children()).filter_map(|i| list.child_value(i).get::<Dict>()).collect()
}

fn st(d: &Dict, k: &str) -> String {
    d.get(k).and_then(|v| v.get::<String>()).unwrap_or_default()
}

fn bo(d: &Dict, k: &str) -> bool {
    d.get(k).and_then(|v| v.get::<bool>()).unwrap_or(false)
}

/// Any of the integer types the engine may use for a key (`y`, `i`, `u`, `x`, `t`).
fn int(d: &Dict, k: &str) -> Option<i64> {
    let v = d.get(k)?;
    v.get::<i32>()
        .map(i64::from)
        .or_else(|| v.get::<u32>().map(i64::from))
        .or_else(|| v.get::<i64>())
        .or_else(|| v.get::<u64>().map(|n| n as i64))
        .or_else(|| v.get::<u8>().map(i64::from))
}

fn uint(d: &Dict, k: &str) -> u64 {
    int(d, k).unwrap_or(0).max(0) as u64
}

fn strings(d: &Dict, k: &str) -> Vec<String> {
    d.get(k).and_then(|v| v.get::<Vec<String>>()).unwrap_or_default()
}

fn id_of(d: &Dict) -> Option<u32> {
    int(d, "id").map(|n| n as u32)
}

/// The item as a `Notification` (without its picture: `image` is filled in by the caller). Jobs get the buttons and
/// timeout of jobs.rs's rules, from the state the engine reports.
fn notification_from(d: &Dict, job: Option<&Job>) -> Notification {
    let urgency = match int(d, "urgency") {
        Some(0) => Urgency::Low,
        Some(2) => Urgency::Critical,
        _ => Urgency::Normal,
    };
    let icon = st(d, "icon");
    let app_icon = st(d, "app_icon");
    let actions = Actions {
        default: bo(d, "has_default_action").then(|| st(d, "default_action_label")),
        // E1's dictionary has no "this notification sent a settings action": the history's own Configure button
        // (`HistoryItem::configurable`) covers it.
        settings: None,
        reply: bo(d, "has_reply").then(|| st(d, "reply_label")),
        buttons: d.get("actions").and_then(|v| v.get::<Vec<(String, String)>>()).unwrap_or_default(),
    };
    let mut n = Notification {
        sender: String::new(),
        app_name: st(d, "app_name"),
        raw_app_name: st(d, "app_name"),
        desktop_entry: st(d, "desktop_entry"),
        notifyrc_name: String::new(),
        origin_name: String::new(),
        event_id: String::new(),
        summary: st(d, "summary"),
        body: st(d, "body"),
        raw_body: st(d, "body"),
        // spec.rs: `app_icon` is the argument as sent; the engine splits it from the notification's own icon.
        app_icon: if app_icon.is_empty() { icon.clone() } else { app_icon },
        image: Image::None,
        actions,
        expire_timeout: int(d, "timeout").unwrap_or(-1) as i32,
        urgency,
        resident: bo(d, "resident"),
        transient: bo(d, "transient"),
        user_action_feedback: bo(d, "user_action_feedback"),
        urls: strings(d, "urls"),
        category: st(d, "category"),
        reply_placeholder: st(d, "reply_placeholder"),
        reply_submit_text: st(d, "reply_submit_text"),
        reply_submit_icon: st(d, "reply_submit_icon"),
        // N12: the hints as sent (the engine passes them on; the card plays them, sound.rs)
        sound_file: st(d, "sound_file"),
        sound_name: st(d, "sound_name"),
        suppress_sound: bo(d, "suppress_sound"),
    };
    // A picture that is not pixels: a file or a theme icon different from the app's own icon.
    if !bo(d, "has_image") && !icon.is_empty() && icon != n.app_icon {
        n.image = spec::classify_image_path(&icon);
    }
    if let Some(j) = job {
        n.actions = Actions { buttons: jobs::buttons(j), ..Actions::default() };
        n.expire_timeout = if j.state == JobState::Stopped && j.error == 0 { -1 } else { 0 };
        n.urgency = Urgency::Normal;
    }
    n
}

/// A job's state as jobs.rs models it (the engine's `job_*` keys).
fn job_from(d: &Dict, id: u32) -> Job {
    let amounts = |bytes: &str, files: &str| Amounts { bytes: uint(d, bytes), files: uint(d, files), dirs: 0, items: 0 };
    Job {
        id,
        sender: String::new(),
        desktop_entry: st(d, "desktop_entry"),
        app_name: st(d, "app_name"),
        app_icon: st(d, "app_icon"),
        killable: bo(d, "job_killable"),
        suspendable: bo(d, "job_suspendable"),
        transient: bo(d, "transient"),
        immediate: false,
        state: match int(d, "job_state") {
            Some(1) => JobState::Running,
            Some(2) => JobState::Suspended,
            _ => JobState::Stopped,
        },
        error: uint(d, "job_error") as u32,
        error_text: st(d, "job_error_text"),
        data: JobData {
            title: st(d, "summary"),
            info_message: String::new(),
            percent: uint(d, "job_percent") as u32,
            dest_url: st(d, "job_dest_url"),
            speed: uint(d, "job_speed"),
            elapsed_ms: int(d, "job_elapsed_ms").unwrap_or(0),
            processed: amounts("job_processed_bytes", "job_processed_files"),
            total: amounts("job_total_bytes", "job_total_files"),
            label1: st(d, "job_label1"),
            value1: st(d, "job_value1"),
            label2: st(d, "job_label2"),
            value2: st(d, "job_value2"),
        },
        created_ms: 0,
        wall_ms: uint(d, "wall_ms"),
        finished_ms: None,
        finished_wall_ms: None,
        show_at_ms: 0,
        shown: true,
        on_card: false,
        minimised: false,
        expired: false,
        dismissed: false,
        kill_deadline_ms: None,
    }
}

fn job_info(d: &Dict, j: &Job) -> JobInfo {
    let effective = st(d, "job_effective_dest_url");
    JobInfo {
        state: j.state,
        error: j.error,
        percent: j.data.percent,
        fraction: j.running().then(|| j.data.percent.min(100) as f64 / 100.0),
        label: jobs::bar_label(j),
        minimised: bo(d, "dismissed"),
        effective_dest_url: (!effective.is_empty()).then_some(effective),
    }
}

/// `card_timeout_ms` as `Live` wants it: the engine's -1 is "no timer".
fn card_timeout(d: &Dict) -> Option<u32> {
    int(d, "card_timeout_ms").filter(|n| *n >= 0).map(|n| n as u32)
}

/// `GetDnd`'s reply `(b s x as as)`.
fn dnd_from(reply: &Variant) -> DndInfo {
    let on = reply.child_value(0).get::<bool>().unwrap_or(false);
    let reason = reply.child_value(1).get::<String>().unwrap_or_default();
    let until = reply.child_value(2).get::<i64>().unwrap_or(0);
    let apps = reply.child_value(3).get::<Vec<String>>().unwrap_or_default();
    let why = reply.child_value(4).get::<Vec<String>>().unwrap_or_default();
    let reasons = reason
        .split(',')
        .filter_map(|r| match r.trim() {
            "manual" => Some(Reason::Manual),
            "app" => Some(Reason::App),
            "sharing" => Some(Reason::Sharing),
            "fullscreen" => Some(Reason::Fullscreen),
            "mirrored" => Some(Reason::Mirrored),
            _ => None,
        })
        .collect();
    DndInfo {
        status: Status { on, reasons, until_unix: if on { until } else { 0 } },
        apps: apps.into_iter().zip(why.into_iter().chain(std::iter::repeat(String::new()))).collect(),
    }
}

/// The engine's error -> our `Refusal` (see the module comment).
pub fn refusal(e: &glib::Error) -> Refusal {
    let remote = gio::DBusError::remote_error(e);
    match remote.as_deref().and_then(|n| n.strip_prefix(ERROR_PREFIX)) {
        Some("NotFound" | "Expired") => Refusal::UnknownId,
        Some("InvalidAction") => Refusal::UnknownAction,
        Some("NotAllowed" | "Unsupported") => Refusal::NotNow,
        // Another error name, or no answer (the engine is gone, the call timed out).
        _ => {
            eprintln!("normandy-notify: {BUS_NAME} did not answer: {}", e.message());
            Refusal::ShadowMode
        }
    }
}

/// The text of the engine's error (without gio's "GDBus.Error:name:" prefix).
fn remote_message(e: &glib::Error) -> String {
    let mut e = e.clone();
    gio::DBusError::strip_remote_error(&mut e);
    e.message().to_string()
}

// ---------------------------------------------------------------------------------------------------------------
// The history file (N4)
// ---------------------------------------------------------------------------------------------------------------

/// Where the history file is and how long it keeps things (`Settings`' `[History]`).
#[derive(Clone, Debug)]
pub struct HistoryStore {
    /// None: no file is read or written.
    pub file: Option<PathBuf>,
    pub days: u32,
    pub max_entries: usize,
    pub drop_oldest: usize,
}

impl HistoryStore {
    pub fn from_settings(s: &Settings) -> Self {
        Self { file: s.history_file.clone(), days: s.history_days, max_entries: s.max_entries, drop_oldest: s.drop_oldest }
    }
    pub fn none() -> Self {
        Self { file: None, days: 30, max_entries: 1000, drop_oldest: 500 }
    }
}

/// One saved entry, with the ID of the engine's item it mirrors (None: the engine does not have it any more, or never
/// did in this run) and the ID it has when shown from the file alone.
#[derive(Clone, Debug)]
struct DiskEntry {
    engine_id: Option<u32>,
    local_id: u32,
    rec: Record,
}

#[derive(Default)]
struct Disk {
    entries: Vec<DiskEntry>,
    last_read_ms: u64,
    next_local: u32,
}

impl Disk {
    fn new_local_id(&mut self) -> u32 {
        let id = LOCAL_ID_BASE + self.next_local;
        self.next_local += 1;
        id
    }
}

/// What the file keeps of an engine item (history-only: expired, no actions, no image).
fn record_of(h: &HistoryItem) -> Record {
    let n = &h.n;
    Record {
        created_ms: h.wall_ms,
        updated_ms: h.updated_wall_ms,
        urgency: n.urgency,
        expired: Some(Expiry::Hard),
        read: h.read,
        dismissed: h.dismissed,
        added_during_dnd: false,
        resident: n.resident,
        transient: n.transient,
        configurable: h.configurable,
        app_name: n.app_name.clone(),
        desktop_entry: n.desktop_entry.clone(),
        resolved_entry: h.resolved_entry.clone(),
        origin_name: String::new(),
        notifyrc_name: String::new(),
        event_id: String::new(),
        app_icon: n.app_icon.clone(),
        category: n.category.clone(),
        summary: n.summary.clone(),
        body: n.raw_body.clone(),
        urls: n.urls.clone(),
    }
}

/// A saved entry as the history lists it: expired, no actions. (The body was saved as the engine sent it, already
/// sanitised, so it is not sanitised again, unlike history.rs's `Record::restored`.)
fn item_of(e: &DiskEntry) -> HistoryItem {
    let r = &e.rec;
    HistoryItem {
        id: e.local_id,
        n: Notification {
            sender: String::new(),
            app_name: r.app_name.clone(),
            raw_app_name: r.app_name.clone(),
            desktop_entry: r.desktop_entry.clone(),
            notifyrc_name: r.notifyrc_name.clone(),
            origin_name: r.origin_name.clone(),
            event_id: r.event_id.clone(),
            summary: r.summary.clone(),
            body: r.body.clone(),
            raw_body: r.body.clone(),
            app_icon: r.app_icon.clone(),
            image: Image::None,
            actions: Actions::default(),
            expire_timeout: -1,
            urgency: r.urgency,
            resident: r.resident,
            transient: r.transient,
            user_action_feedback: false,
            urls: r.urls.clone(),
            category: r.category.clone(),
            reply_placeholder: String::new(),
            reply_submit_text: String::new(),
            reply_submit_icon: String::new(),
            sound_file: String::new(),
            sound_name: String::new(),
            suppress_sound: false,
        },
        wall_ms: r.created_ms,
        updated_wall_ms: r.updated_ms,
        expired: true,
        dismissed: r.dismissed,
        read: r.read,
        resolved_entry: r.resolved_entry.clone(),
        configurable: r.configurable,
        job_running: false,
        job: None,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The backend
// ---------------------------------------------------------------------------------------------------------------

/// The monotonic times we hand out for one item, remembered per id.
struct Clock {
    wall: u64,
    updated_wall: u64,
    created: u64,
    updated: Option<u64>,
}

#[derive(Default)]
struct Cache {
    /// The engine is on the bus and answered the last full read.
    available: bool,
    live: Vec<Live>,
    /// The engine's history (the file's entries are added by `history()`).
    history: Vec<HistoryItem>,
    clocks: HashMap<u32, Clock>,
    /// Pixels by id, valid for the (created, updated) wall-clock stamp they were fetched at.
    images: HashMap<u32, ((u64, u64), Image)>,
    last_read_ms: u64,
    outcomes: bool,
    panel: Option<(String, i32)>,
    fullscreen: Vec<String>,
    dnd: DndInfo,
    jobs: (u32, u32),
}

impl Cache {
    /// Every ID the engine lists, live ones first, each once.
    fn all_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.live.iter().map(|l| l.id).collect();
        let live = ids.len();
        for h in &self.history {
            if !ids[..live].contains(&h.id) {
                ids.push(h.id);
            }
        }
        ids
    }
}

struct Inner {
    conn: gio::DBusConnection,
    /// The main context the backend was created on (the thread default): where its own later work runs.
    ctx: glib::MainContext,
    store: HistoryStore,
    cache: RefCell<Cache>,
    disk: RefCell<Disk>,
    subs: RefCell<Vec<Rc<dyn Fn(Change)>>>,
    links: RefCell<Vec<gio::SignalSubscription>>,
    save_queued: Cell<bool>,
    /// The file exists but is not ours (or unreadable): never overwrite it.
    blocked: Cell<bool>,
    /// A list read is in flight / another signal came in meanwhile (so one more read follows): the coalescing of `refresh`.
    refreshing: Cell<bool>,
    dirty: Cell<bool>,
    /// Changes whose signal arrived, to be announced once a read that started after the signal has been stored.
    pending: RefCell<Vec<Change>>,
    /// Counts the engine's arrivals and departures: a read that started before one must not store its answer.
    epoch: Cell<u32>,
    /// The IDs the engine announced as removed since the last time no read was in flight: a read that started before the
    /// removal must not mirror them back into the history file (`store_lists`).
    removed: RefCell<Vec<u32>>,
    /// What the window and monitor watchers last told the engine (re-sent when the engine comes back: it starts knowing nothing).
    fed: RefCell<Fed>,
    /// The writes the engine refused or never answered (the call returned long before): newest last, at most `MAX_ERRORS`.
    errors: RefCell<Vec<WriteError>>,
}

/// A write (`dismiss`, `invoke_action`, `set_dnd`, ...) the engine refused, or never answered. The `Backend` methods return
/// at once (nothing here blocks the GTK main loop), so this is where the engine's answer to a refused write ends up
/// (`DbusBackend::errors`); the log also carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteError {
    pub method: String,
    pub refusal: Refusal,
    /// The engine's own text (`set_dnd`'s "not in the future", ...).
    pub message: String,
}

const MAX_ERRORS: usize = 64;

/// The feeders' last values (`set_fullscreen_outputs`, `set_fullscreen_focused`, `set_screens_mirrored`).
#[derive(Default)]
struct Fed {
    outputs: Option<Vec<String>>,
    focused: Option<bool>,
    mirrored: Option<bool>,
}

/// `Backend` over `io.github.terminus_star.NormandyNotifications`. Needs a running GLib main loop (or someone iterating the thread's
/// main context) for the engine's signals; create it on the thread that runs that context.
#[derive(Clone)]
pub struct DbusBackend {
    inner: Rc<Inner>,
}

impl DbusBackend {
    /// Connects over `conn` (the caller's bus: a private one in tests, never opened here). The engine does not have to
    /// be up yet: `outcomes_allowed()` is false and the lists are empty until its name appears.
    pub fn connect(conn: gio::DBusConnection, store: HistoryStore) -> DbusBackend {
        let inner = Rc::new(Inner {
            conn,
            ctx: glib::MainContext::ref_thread_default(),
            store,
            cache: RefCell::new(Cache::default()),
            disk: RefCell::new(Disk::default()),
            subs: RefCell::new(Vec::new()),
            links: RefCell::new(Vec::new()),
            save_queued: Cell::new(false),
            blocked: Cell::new(false),
            refreshing: Cell::new(false),
            dirty: Cell::new(false),
            pending: RefCell::new(Vec::new()),
            epoch: Cell::new(0),
            errors: RefCell::new(Vec::new()),
            removed: RefCell::new(Vec::new()),
            fed: RefCell::new(Fed::default()),
        });
        inner.load_disk();
        // Subscribe first: a change between the first read and the subscription would be lost.
        inner.link();
        // shortcut: the one blocking read, here before the main loop runs, so the lists are there when `connect` returns
        // (callers and the private-bus test rely on that); every later read and write is asynchronous (no stall of the
        // GTK main loop). Upgrade: none needed; a dead engine costs one 2 s timeout at start.
        let reading = inner.clone();
        inner.ctx.block_on(async move {
            reading.read_all().await;
        });
        DbusBackend { inner }
    }

    /// Is the engine on the bus (as of the last read)?
    pub fn engine_present(&self) -> bool {
        self.inner.cache.borrow().available
    }

    /// The writes the engine refused or never answered, oldest first (see `WriteError`).
    pub fn errors(&self) -> Vec<WriteError> {
        self.inner.errors.borrow().clone()
    }

    /// The bell's / panel's own request to open the history panel: announced to our subscribers directly (the engine's
    /// `HistoryToggleRequested` carries no output; the bell does, and the panel opens on it).
    pub fn announce_toggle_history(&self, output: &str, token: &str) {
        self.inner.dispatch(Change::ToggleHistory { output: output.to_string(), token: token.to_string() });
    }

    /// What the window watchers know: the outputs with a fullscreen window, whether the focused window is fullscreen, and
    /// whether the screens are mirrored (do-not-disturb's triggers; the engine has no eyes of its own).
    pub fn set_fullscreen_outputs(&self, outputs: &[String]) {
        self.inner.fed.borrow_mut().outputs = Some(outputs.to_vec());
        self.inner.write("SetFullscreenOutputs", Some((outputs.to_vec(),).to_variant()));
    }

    pub fn set_fullscreen_focused(&self, fullscreen: bool) {
        self.inner.fed.borrow_mut().focused = Some(fullscreen);
        self.inner.write("SetFullscreenFocused", Some((fullscreen,).to_variant()));
    }

    pub fn set_screens_mirrored(&self, mirrored: bool) {
        self.inner.fed.borrow_mut().mirrored = Some(mirrored);
        self.inner.write("SetScreensMirrored", Some((mirrored,).to_variant()));
    }

    /// `SetDnd` whose answer is waited for (not blocking: `done` runs from the main loop with the engine's own refusal text,
    /// or "engine not running"). For the control interface, which must answer its caller with it.
    pub fn set_dnd_then(&self, on: bool, until_unix: i64, done: impl FnOnce(Result<(), String>) + 'static) {
        let inner = self.inner.clone();
        if !inner.cache.borrow().available {
            return done(Err("the notification engine is not running".to_string()));
        }
        let reply = inner.call("SetDnd", Some((on, until_unix).to_variant()));
        inner.spawn(async move {
            done(reply.await.map(|_| ()).map_err(|e| remote_message(&e)));
        });
    }

    /// Writes the history file now (main.rs calls it on the way out). Returns the number of entries written; None when
    /// there is no file, it is blocked, or the write failed.
    pub fn save_now(&self) -> Option<usize> {
        self.inner.save_now()
    }
}

impl Inner {
    // ---- plumbing --------------------------------------------------------------------------------------------

    /// One call to the engine, asynchronous: the answer (or the 2 s timeout) arrives on the main context.
    fn call(&self, method: &str, args: Option<Variant>) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Variant, glib::Error>>>> {
        self.conn.call_future(Some(BUS_NAME), PATH, IFACE, method, args.as_ref(), None, gio::DBusCallFlags::NO_AUTO_START, CALL_TIMEOUT_MS)
    }

    /// Runs `fut` on the backend's main context (needs the calling thread to own it: it does inside a signal handler or a
    /// frontend's callback; `acquire` makes it so before the loop runs). Dropped silently if another thread owns it.
    fn spawn(&self, fut: impl std::future::Future<Output = ()> + 'static) {
        let Ok(_owner) = self.ctx.acquire() else { return };
        self.ctx.spawn_local(fut);
    }

    /// A write: the call goes out and returns at once; a refusal (or silence) is logged, kept in `errors`, and followed by a
    /// re-read (the cache may be wrong). Refused without a call while the engine is not on the bus (`ShadowMode`).
    fn write(self: &Rc<Self>, method: &'static str, args: Option<Variant>) {
        let this = self.clone();
        let reply = self.call(method, args);
        self.spawn(async move {
            if let Err(e) = reply.await {
                this.failed(method, &e);
            }
        });
    }

    /// `write` for the `Backend` methods that return a `Result`: the same, after the one check that needs no answer.
    fn outcome(self: &Rc<Self>, method: &'static str, args: Option<Variant>) -> Result<(), Refusal> {
        if !self.cache.borrow().available {
            return Err(Refusal::ShadowMode);
        }
        self.write(method, args);
        Ok(())
    }

    fn failed(self: &Rc<Self>, method: &str, e: &glib::Error) {
        let r = refusal(e);
        let message = remote_message(e);
        eprintln!("normandy-notify: {method} was refused ({r:?}): {message}");
        let mut log = self.errors.borrow_mut();
        log.push(WriteError { method: method.to_string(), refusal: r, message });
        if log.len() > MAX_ERRORS {
            log.remove(0);
        }
        drop(log);
        self.request_refresh(Vec::new());
    }

    fn dispatch(&self, change: Change) {
        // Copy the list: a subscriber may subscribe again, and none may run while a borrow is held.
        let subs: Vec<Rc<dyn Fn(Change)>> = self.subs.borrow().clone();
        for f in subs {
            f(change.clone());
        }
    }

    /// Runs `f` on the next turn of the backend's main context (never inside the caller's own call). `spawn_local` needs
    /// the calling thread to own the context: it does inside a signal handler or a frontend's callback, and `acquire`
    /// makes it so for the first read in `connect` (before the loop runs). Dropped silently if another thread owns it.
    fn defer(self: &Rc<Self>, f: impl FnOnce(&Rc<Inner>) + 'static) {
        let Ok(_owner) = self.ctx.acquire() else { return };
        let weak: Weak<Inner> = Rc::downgrade(self);
        self.ctx.spawn_local(async move {
            if let Some(i) = weak.upgrade() {
                f(&i);
            }
        });
    }

    /// Announces `changes` from the main loop (for the changes this backend makes itself, which must not call the
    /// frontend from inside the frontend's own call).
    fn announce_later(self: &Rc<Self>, changes: Vec<Change>) {
        self.defer(move |i| {
            for c in changes {
                i.dispatch(c);
            }
        });
    }

    // ---- signals ---------------------------------------------------------------------------------------------

    fn link(self: &Rc<Self>) {
        let mut links = self.links.borrow_mut();
        let weak = Rc::downgrade(self);
        links.push(self.conn.subscribe_to_signal(Some(BUS_NAME), Some(IFACE), None, Some(PATH), None, gio::DBusSignalFlags::NONE, move |s| {
            if let Some(i) = weak.upgrade() {
                i.on_signal(s.signal_name, s.parameters);
            }
        }));
        let weak = Rc::downgrade(self);
        links.push(self.conn.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(BUS_NAME),
            gio::DBusSignalFlags::NONE,
            move |s| {
                if let Some(i) = weak.upgrade() {
                    // (name, old owner, new owner)
                    let new_owner = s.parameters.child_value(2).get::<String>().unwrap_or_default();
                    if new_owner.is_empty() {
                        i.vanished();
                    } else {
                        i.appeared();
                    }
                }
            },
        ));
    }

    fn on_signal(self: &Rc<Self>, name: &str, p: &Variant) {
        let arg = |i: usize| p.child_value(i);
        match name {
            "NotificationAdded" | "NotificationUpdated" => {
                let Some(id) = arg(0).get::<u32>() else { return };
                self.request_refresh(vec![if name == "NotificationAdded" { Change::Added(id) } else { Change::Updated(id) }]);
            }
            "NotificationRemoved" => {
                let Some(id) = arg(0).get::<u32>() else { return };
                // N4: the engine's NotificationRemoved means the item left its history (revoked by the sender: 3, cleared: 4,
                // closed by an action or a job's end), whatever the reason (E1 sends Updated, not Removed, for an expired or
                // dismissed entry that stays listed), so it leaves the file too. (The plan's "only 3 and 4" would bring
                // actioned entries back at the next start.) The reason (arg 1) is not needed.
                self.disk.borrow_mut().entries.retain(|e| e.engine_id != Some(id));
                self.removed.borrow_mut().push(id);
                self.queue_save();
                self.request_refresh(vec![Change::Removed(id)]);
            }
            "DndChanged" => {
                let this = self.clone();
                self.spawn(async move {
                    this.read_dnd().await;
                    this.dispatch(Change::Dnd);
                });
            }
            "HistoryToggleRequested" => {
                let token = arg(0).get::<String>().unwrap_or_default();
                self.dispatch(Change::ToggleHistory { output: String::new(), token });
            }
            "HistoryPanelChanged" => {
                let (output, width) = (arg(0).get::<String>().unwrap_or_default(), arg(1).get::<i32>().unwrap_or(0));
                self.cache.borrow_mut().panel = (width > 0).then_some((output, width));
                self.dispatch(Change::HistoryPanel);
            }
            "JobProgressChanged" => {
                self.cache.borrow_mut().jobs = (arg(0).get::<u32>().unwrap_or(0), arg(1).get::<u32>().unwrap_or(0));
                self.dispatch(Change::Counts);
            }
            "LastReadChanged" => {
                let ms = arg(0).get::<u64>().unwrap_or(0);
                self.cache.borrow_mut().last_read_ms = ms;
                let newer = {
                    let mut disk = self.disk.borrow_mut();
                    let newer = ms > disk.last_read_ms;
                    if newer {
                        disk.last_read_ms = ms;
                    }
                    newer
                };
                if newer {
                    self.queue_save();
                }
                // (no borrow is held here: a subscriber reads the lists)
                self.dispatch(Change::Counts);
            }
            "FullscreenChanged" => {
                self.cache.borrow_mut().fullscreen = arg(0).get::<Vec<String>>().unwrap_or_default();
                self.dispatch(Change::Windows);
            }
            _ => {}
        }
    }

    /// The engine left the bus.
    fn vanished(self: &Rc<Self>) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
        self.pending.borrow_mut().clear();
        let gone: Vec<u32> = {
            let mut c = self.cache.borrow_mut();
            if !c.available && c.live.is_empty() && c.history.is_empty() {
                return;
            }
            let ids = c.all_ids();
            *c = Cache { last_read_ms: c.last_read_ms, ..Cache::default() };
            ids
        };
        // The file's entries lose their engine item: they are listed on their own from now on (N4).
        for e in self.disk.borrow_mut().entries.iter_mut() {
            e.engine_id = None;
        }
        eprintln!("normandy-notify: {BUS_NAME} left the bus; showing the saved history only");
        for id in gone {
            self.dispatch(Change::Removed(id));
        }
        self.dispatch(Change::Dnd);
        self.dispatch(Change::HistoryPanel);
    }

    /// The engine (re)appeared: read everything and announce it.
    fn appeared(self: &Rc<Self>) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
        let this = self.clone();
        self.spawn(async move {
            this.read_all().await;
            // a restarted engine knows nothing of the windows and monitors: tell it again what was last reported
            let (outputs, focused, mirrored) = {
                let f = this.fed.borrow();
                (f.outputs.clone(), f.focused, f.mirrored)
            };
            if let Some(o) = outputs {
                this.write("SetFullscreenOutputs", Some((o,).to_variant()));
            }
            if let Some(b) = focused {
                this.write("SetFullscreenFocused", Some((b,).to_variant()));
            }
            if let Some(b) = mirrored {
                this.write("SetScreensMirrored", Some((b,).to_variant()));
            }
            let ids = this.cache.borrow().all_ids();
            for id in ids {
                this.dispatch(Change::Added(id));
            }
            this.dispatch(Change::Dnd);
            this.dispatch(Change::HistoryPanel);
        });
    }

    // ---- reading the engine (all asynchronous; `connect` runs the first read to its end) ---------------------------

    /// Everything: the lists, the properties and DND. Sets `available`.
    async fn read_all(self: &Rc<Self>) {
        let ok = self.read_props().await && self.read_lists().await;
        self.read_dnd().await;
        self.cache.borrow_mut().available = ok;
    }

    /// Asks for the lists to be read again, and for `changes` to be announced after a read that started after now has
    /// been stored. One read at a time: a request that comes in meanwhile only marks it dirty, and one more read follows.
    fn request_refresh(self: &Rc<Self>, changes: Vec<Change>) {
        self.pending.borrow_mut().extend(changes);
        if self.refreshing.replace(true) {
            self.dirty.set(true);
            return;
        }
        let this = self.clone();
        self.spawn(async move {
            loop {
                this.dirty.set(false);
                let batch = std::mem::take(&mut *this.pending.borrow_mut());
                this.read_lists().await;
                for c in batch {
                    this.dispatch(c);
                }
                if !this.dirty.get() {
                    break;
                }
            }
            this.refreshing.set(false);
            this.removed.borrow_mut().clear();
        });
    }

    async fn read_props(&self) -> bool {
        let reply = match self
            .conn
            .call_future(Some(BUS_NAME), PATH, "org.freedesktop.DBus.Properties", "GetAll", Some(&(IFACE,).to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, CALL_TIMEOUT_MS)
            .await
        {
            Ok(r) => r,
            Err(_) => return false,
        };
        let all = reply.child_value(0).get::<Dict>().unwrap_or_default();
        let mut c = self.cache.borrow_mut();
        c.last_read_ms = all.get("LastReadMs").and_then(|v| v.get::<u64>()).unwrap_or(0);
        c.outcomes = all.get("OutcomesAllowed").and_then(|v| v.get::<bool>()).unwrap_or(false);
        c.panel = all.get("HistoryPanel").and_then(|v| v.get::<(String, i32)>()).filter(|(_, w)| *w > 0);
        c.fullscreen = all.get("FullscreenOutputs").and_then(|v| v.get::<Vec<String>>()).unwrap_or_default();
        c.jobs = all.get("JobProgress").and_then(|v| v.get::<(u32, u32)>()).unwrap_or((0, 0));
        let ms = c.last_read_ms;
        drop(c);
        let mut disk = self.disk.borrow_mut();
        if ms > disk.last_read_ms {
            disk.last_read_ms = ms;
        }
        true
    }

    async fn read_dnd(&self) {
        match self.call("GetDnd", None).await {
            Ok(r) => self.cache.borrow_mut().dnd = dnd_from(&r),
            Err(_) => self.cache.borrow_mut().dnd = DndInfo::default(),
        }
    }

    /// `GetImage`: the pixels as `Image::Raw` (8-bit RGBA, no padding between rows).
    async fn fetch_image(&self, id: u32) -> Image {
        match self.call("GetImage", Some((id,).to_variant())).await {
            Ok(r) => {
                let (w, h) = (r.child_value(0).get::<i32>().unwrap_or(0), r.child_value(1).get::<i32>().unwrap_or(0));
                let data = r.child_value(2).get::<Vec<u8>>().unwrap_or_default();
                if w > 0 && h > 0 && data.len() >= (w as usize) * (h as usize) * 4 {
                    Image::Raw { width: w, height: h, rowstride: w * 4, has_alpha: true, channels: 4, rows: h, shown: spec::scaled_size(w, h), data }
                } else {
                    Image::None
                }
            }
            Err(e) => {
                eprintln!("normandy-notify: GetImage({id}) failed: {}", remote_message(&e));
                Image::None
            }
        }
    }

    /// Reads `GetLive` and `GetHistory` into the cache (and the file's mirror). False when a call failed (the cache is
    /// then left as it was).
    async fn read_lists(self: &Rc<Self>) -> bool {
        let epoch = self.epoch.get();
        let removed_mark = self.removed.borrow().len();
        let (live_d, hist_d) = match (self.call("GetLive", None).await, self.call("GetHistory", None).await) {
            (Ok(a), Ok(b)) => (dicts(&a), dicts(&b)),
            (a, b) => {
                let e = a.err().or(b.err());
                eprintln!("normandy-notify: could not read the lists: {}", e.map(|e| remote_message(&e)).unwrap_or_default());
                return false;
            }
        };
        // The pixels of the items whose picture we do not hold yet (once per id and (created, updated) stamp).
        let mut fetched: HashMap<u32, ((u64, u64), Image)> = HashMap::new();
        for d in live_d.iter().chain(&hist_d).filter(|d| bo(d, "has_image")) {
            let Some(id) = id_of(d) else { continue };
            let stamp = (uint(d, "wall_ms"), uint(d, "updated_wall_ms"));
            let held = self.cache.borrow().images.get(&id).is_some_and(|(s, _)| *s == stamp);
            if !held && !fetched.contains_key(&id) {
                let img = self.fetch_image(id).await;
                fetched.insert(id, (stamp, img));
            }
        }
        // The engine left or came back while we were reading: the answer is out of date (vanished / appeared read again).
        if epoch != self.epoch.get() {
            return false;
        }
        let removed_meanwhile: HashSet<u32> = self.removed.borrow().iter().skip(removed_mark).copied().collect();
        self.store_lists(live_d, hist_d, fetched, &removed_meanwhile);
        true
    }

    /// Puts what `read_lists` read into the cache (and the file's mirror).
    fn store_lists(self: &Rc<Self>, live_d: Vec<Dict>, hist_d: Vec<Dict>, fetched: HashMap<u32, ((u64, u64), Image)>, removed_meanwhile: &HashSet<u32>) {
        let (now, wall_now) = (now_ms(), wall_ms());
        let (mut clocks, mut images) = {
            let mut c = self.cache.borrow_mut();
            (std::mem::take(&mut c.clocks), std::mem::take(&mut c.images))
        };
        images.extend(fetched);
        // monotonic ms of a wall-clock moment
        let mono = |w: u64| now.saturating_sub(wall_now.saturating_sub(w));
        let mut build = |d: &Dict, clocks: &mut HashMap<u32, Clock>| -> Option<(u32, Notification, u64, u64, Option<u64>, Option<JobInfo>)> {
            let id = id_of(d)?;
            let (wall, updated_wall) = (uint(d, "wall_ms"), uint(d, "updated_wall_ms"));
            let job = bo(d, "is_job").then(|| job_from(d, id));
            let mut n = notification_from(d, job.as_ref());
            if bo(d, "has_image") {
                let stamp = (wall, updated_wall);
                if let Some((_, img)) = images.get(&id).filter(|(s, _)| *s == stamp) {
                    n.image = img.clone();
                }
            } else {
                images.remove(&id);
            }
            let fresh = || Clock { wall, updated_wall, created: mono(wall), updated: (updated_wall > 0).then(|| mono(updated_wall)) };
            let clock = clocks.entry(id).or_insert_with(fresh);
            if clock.wall != wall {
                *clock = fresh();
            } else if clock.updated_wall != updated_wall {
                clock.updated_wall = updated_wall;
                clock.updated = (updated_wall > 0).then(|| mono(updated_wall));
            }
            let info = job.as_ref().map(|j| job_info(d, j));
            Some((id, n, clock.created, wall, clock.updated, info))
        };
        let mut live: Vec<Live> = Vec::new();
        let mut live_walls: Vec<u64> = Vec::new();
        for d in &live_d {
            if let Some((id, n, created_ms, wall, updated_ms, job)) = build(d, &mut clocks) {
                live.push(Live { id, n, created_ms, updated_ms, card_timeout_ms: card_timeout(d), job });
                live_walls.push(wall);
            }
        }
        let mut history: Vec<HistoryItem> = Vec::new();
        for d in &hist_d {
            if let Some((id, n, _, wall, _, job)) = build(d, &mut clocks) {
                history.push(HistoryItem {
                    id,
                    n,
                    wall_ms: wall,
                    updated_wall_ms: Some(uint(d, "updated_wall_ms")).filter(|u| *u > 0),
                    expired: bo(d, "expired"),
                    dismissed: bo(d, "dismissed"),
                    read: bo(d, "read"),
                    resolved_entry: st(d, "resolved_entry"),
                    configurable: bo(d, "configurable"),
                    job_running: bo(d, "job_running"),
                    job,
                });
            }
        }
        // The Rust engine lists oldest first (the engine sends newest first): same order for the frontends.
        let mut keyed: Vec<(u64, Live)> = live_walls.into_iter().zip(live).collect();
        keyed.sort_by_key(|(w, l)| (*w, l.id));
        let live: Vec<Live> = keyed.into_iter().map(|(_, l)| l).collect();
        history.sort_by_key(|h| (h.wall_ms, h.id));
        let ids: std::collections::HashSet<u32> = live.iter().map(|l| l.id).chain(history.iter().map(|h| h.id)).collect();
        clocks.retain(|id, _| ids.contains(id));
        images.retain(|id, _| ids.contains(id));
        let mirrored: Vec<HistoryItem> = history.iter().filter(|h| !removed_meanwhile.contains(&h.id)).cloned().collect();
        self.mirror(&mirrored);
        let mut c = self.cache.borrow_mut();
        c.live = live;
        c.history = history;
        c.clocks = clocks;
        c.images = images;
    }

    // ---- the history file (N4) -------------------------------------------------------------------------------

    fn load_disk(&self) {
        let Some(path) = self.store.file.clone() else { return };
        let mut file = match HistoryFile::load(&path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("normandy-notify: not reading the history file {}: {e}; it will not be overwritten", path.display());
                self.blocked.set(true);
                return;
            }
        };
        file.compact(wall_ms(), self.store.days, self.store.max_entries, self.store.drop_oldest);
        let mut disk = self.disk.borrow_mut();
        disk.last_read_ms = file.last_read_ms;
        for rec in file.records {
            let local_id = disk.new_local_id();
            disk.entries.push(DiskEntry { engine_id: None, local_id, rec });
        }
        if !disk.entries.is_empty() {
            eprintln!("normandy-notify: {} history entries read from {}", disk.entries.len(), path.display());
        }
    }

    /// Makes the file's entries follow the engine's history: updates the ones it lists, adopts a saved one that is the
    /// same entry (a restart of this frontend only), adds the new ones. Jobs are not saved.
    fn mirror(self: &Rc<Self>, history: &[HistoryItem]) {
        if self.store.file.is_none() {
            return;
        }
        let mut changed = false;
        {
            let mut disk = self.disk.borrow_mut();
            for h in history.iter().filter(|h| h.job.is_none()) {
                let rec = record_of(h);
                if let Some(e) = disk.entries.iter_mut().find(|e| e.engine_id == Some(h.id)) {
                    if e.rec != rec {
                        e.rec = rec;
                        changed = true;
                    }
                    continue;
                }
                let same = |e: &DiskEntry| e.engine_id.is_none() && e.rec.created_ms == rec.created_ms && e.rec.summary == rec.summary;
                if let Some(e) = disk.entries.iter_mut().find(|e| same(e)) {
                    e.engine_id = Some(h.id);
                    e.rec = rec;
                } else {
                    let local_id = disk.new_local_id();
                    disk.entries.push(DiskEntry { engine_id: Some(h.id), local_id, rec });
                }
                changed = true;
            }
        }
        if changed {
            self.queue_save();
        }
    }

    fn queue_save(self: &Rc<Self>) {
        if self.store.file.is_none() || self.save_queued.replace(true) {
            return;
        }
        self.defer(|i| {
            let _ = i.save_now();
        });
    }

    fn save_now(&self) -> Option<usize> {
        self.save_queued.set(false);
        let path = self.store.file.as_ref().filter(|_| !self.blocked.get())?;
        let mut disk = self.disk.borrow_mut();
        let mut file = HistoryFile { last_read_ms: disk.last_read_ms, records: disk.entries.iter().map(|e| e.rec.clone()).collect() };
        file.compact(wall_ms(), self.store.days, self.store.max_entries, self.store.drop_oldest);
        // `compact` sorts and drops: keep our entries in step with what stays (records are compared whole).
        let mut left = std::mem::take(&mut disk.entries);
        let mut kept = Vec::with_capacity(file.records.len());
        for r in &file.records {
            if let Some(i) = left.iter().position(|e| e.rec == *r) {
                kept.push(left.remove(i));
            }
        }
        disk.entries = kept;
        match file.save(path) {
            Ok(()) => Some(file.records.len()),
            Err(e) => {
                eprintln!("normandy-notify: could not write the history file {}: {e}", path.display());
                None
            }
        }
    }

    /// An entry of the file that is shown on its own (the engine has no item for it).
    fn local_items(&self) -> Vec<HistoryItem> {
        self.disk.borrow().entries.iter().filter(|e| e.engine_id.is_none()).map(item_of).collect()
    }

    /// Changes one saved entry shown on its own; false when `id` names none.
    fn edit_local(self: &Rc<Self>, id: u32, f: impl FnOnce(&mut Record)) -> bool {
        let found = {
            let mut disk = self.disk.borrow_mut();
            match disk.entries.iter_mut().find(|e| e.engine_id.is_none() && e.local_id == id) {
                Some(e) => {
                    f(&mut e.rec);
                    true
                }
                None => false,
            }
        };
        if found {
            self.queue_save();
            self.announce_later(vec![Change::Updated(id)]);
        }
        found
    }
}

impl Backend for DbusBackend {
    fn live(&self) -> Vec<Live> {
        self.inner.cache.borrow().live.clone()
    }

    fn history(&self) -> Vec<HistoryItem> {
        let mut all = self.inner.cache.borrow().history.clone();
        all.extend(self.inner.local_items());
        all.sort_by_key(|h| (h.wall_ms, h.id));
        all
    }

    fn last_read_ms(&self) -> u64 {
        self.inner.cache.borrow().last_read_ms.max(self.inner.disk.borrow().last_read_ms)
    }

    fn outcomes_allowed(&self) -> bool {
        let c = self.inner.cache.borrow();
        c.available && c.outcomes
    }

    fn subscribe(&self, f: Box<dyn Fn(Change)>) {
        self.inner.subs.borrow_mut().push(Rc::from(f));
    }

    fn dismiss(&self, id: u32) -> Result<(), Refusal> {
        if is_local(id) {
            return if self.inner.edit_local(id, |r| {
                r.dismissed = true;
                r.read = true;
            }) {
                Ok(())
            } else {
                Err(Refusal::UnknownId)
            };
        }
        self.inner.outcome("Dismiss", Some((id,).to_variant()))
    }

    fn invoke_action(&self, id: u32, key: &str, token: &str) -> Result<(), Refusal> {
        // A saved entry has no sender any more: nothing to invoke.
        if is_local(id) {
            return Err(Refusal::UnknownId);
        }
        self.inner.outcome("InvokeAction", Some((id, key, token).to_variant()))
    }

    fn reply(&self, id: u32, text: &str) -> Result<(), Refusal> {
        if is_local(id) {
            return Err(Refusal::UnknownId);
        }
        self.inner.outcome("Reply", Some((id, text).to_variant()))
    }

    fn url_opened(&self, id: u32, from_history: bool) -> Result<(), Refusal> {
        if is_local(id) {
            return if self.inner.edit_local(id, |r| r.read = true) { Ok(()) } else { Err(Refusal::UnknownId) };
        }
        self.inner.outcome("UrlOpened", Some((id, from_history).to_variant()))
    }

    fn card_shown(&self, id: u32) -> Result<(), Refusal> {
        if is_local(id) {
            return Err(Refusal::UnknownId);
        }
        self.inner.outcome("CardShown", Some((id,).to_variant()))
    }

    fn card_timeout(&self, id: u32) -> Result<(), Refusal> {
        if is_local(id) {
            return Err(Refusal::UnknownId);
        }
        self.inner.outcome("CardTimeout", Some((id,).to_variant()))
    }

    fn card_gone(&self, id: u32) -> Result<(), Refusal> {
        if is_local(id) {
            return Err(Refusal::UnknownId);
        }
        self.inner.outcome("CardGone", Some((id,).to_variant()))
    }

    fn mark_read(&self, id: u32) -> Result<(), Refusal> {
        if is_local(id) {
            return if self.inner.edit_local(id, |r| r.read = true) { Ok(()) } else { Err(Refusal::UnknownId) };
        }
        self.inner.outcome("MarkRead", Some((id,).to_variant()))
    }

    fn mark_all_read(&self) {
        self.inner.write("MarkAllRead", None);
        let now = wall_ms();
        let ids: Vec<u32> = {
            let mut disk = self.inner.disk.borrow_mut();
            disk.last_read_ms = disk.last_read_ms.max(now);
            disk.entries.iter_mut().filter(|e| e.engine_id.is_none() && !e.rec.read).map(|e| {
                e.rec.read = true;
                e.local_id
            }).collect()
        };
        self.inner.queue_save();
        self.inner.announce_later(ids.into_iter().map(Change::Updated).collect());
    }

    fn clear(&self, ids: &[u32]) {
        let (local, engine): (Vec<u32>, Vec<u32>) = ids.iter().copied().partition(|id| is_local(*id));
        if !engine.is_empty() {
            self.inner.write("Clear", Some((engine.clone(),).to_variant()));
        }
        {
            let mut disk = self.inner.disk.borrow_mut();
            disk.entries.retain(|e| !(local.contains(&e.local_id) && e.engine_id.is_none()) && !e.engine_id.is_some_and(|id| engine.contains(&id)));
        }
        self.inner.queue_save();
        if !local.is_empty() {
            self.inner.announce_later(local.into_iter().map(Change::Removed).collect());
        }
    }

    fn clear_all(&self) {
        self.inner.write("ClearAll", None);
        let local: Vec<u32> = {
            let mut disk = self.inner.disk.borrow_mut();
            let local = disk.entries.iter().filter(|e| e.engine_id.is_none()).map(|e| e.local_id).collect();
            disk.entries.clear();
            local
        };
        self.inner.queue_save();
        self.inner.announce_later(local.into_iter().map(Change::Removed).collect());
    }

    fn history_shown(&self, output: &str, width: i32) {
        self.inner.write("HistoryShown", Some((output, width).to_variant()));
    }

    fn history_panel(&self) -> Option<(String, i32)> {
        self.inner.cache.borrow().panel.clone()
    }

    fn fullscreen_outputs(&self) -> Vec<String> {
        self.inner.cache.borrow().fullscreen.clone()
    }

    fn dnd(&self) -> DndInfo {
        self.inner.cache.borrow().dnd.clone()
    }

    fn set_dnd(&self, on: bool, until_unix: i64) -> Result<(), String> {
        // Asynchronous: the engine's refusal ("not in the future", plasmanotifyrc not writable) lands in `errors()`.
        self.inner.outcome("SetDnd", Some((on, until_unix).to_variant())).map_err(|_| "the notification engine is not running".to_string())
    }

    fn job_cancel(&self, id: u32) -> Result<(), Refusal> {
        self.inner.outcome("JobCancel", Some((id,).to_variant()))
    }

    fn job_suspend(&self, id: u32) -> Result<(), Refusal> {
        self.inner.outcome("JobSuspend", Some((id,).to_variant()))
    }

    fn job_resume(&self, id: u32) -> Result<(), Refusal> {
        self.inner.outcome("JobResume", Some((id,).to_variant()))
    }

    fn job_progress(&self) -> (u32, u32) {
        self.inner.cache.borrow().jobs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(items: Vec<(&str, Variant)>) -> Dict {
        items.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    #[test]
    fn a_plain_item_becomes_a_notification() {
        let d = dict(vec![
            ("id", 7u32.to_variant()),
            ("summary", "Hello".to_variant()),
            ("body", "world".to_variant()),
            ("app_name", "App".to_variant()),
            ("app_icon", "dialog-information".to_variant()),
            ("icon", "dialog-information".to_variant()),
            ("has_image", false.to_variant()),
            ("urgency", 2u8.to_variant()),
            ("timeout", (-1i32).to_variant()),
            ("card_timeout_ms", (-1i32).to_variant()),
            ("actions", vec![("act1".to_string(), "Do it".to_string())].to_variant()),
            ("has_default_action", true.to_variant()),
            ("default_action_label", "Open".to_variant()),
            ("has_reply", false.to_variant()),
            ("urls", vec!["file:///x".to_string()].to_variant()),
        ]);
        let n = notification_from(&d, None);
        assert_eq!((n.summary.as_str(), n.body.as_str(), n.app_name.as_str()), ("Hello", "world", "App"));
        assert_eq!(n.urgency, Urgency::Critical);
        assert_eq!(n.actions.buttons, vec![("act1".to_string(), "Do it".to_string())]);
        assert_eq!(n.actions.default.as_deref(), Some("Open"));
        assert_eq!(n.actions.reply, None);
        assert_eq!(n.urls, ["file:///x"]);
        // the icon is the app's own, not a second picture
        assert_eq!(n.image, Image::None);
        assert_eq!(card_timeout(&d), None);
        assert_eq!(id_of(&d), Some(7));
    }

    #[test]
    fn card_timeout_follows_the_engine() {
        assert_eq!(card_timeout(&dict(vec![("card_timeout_ms", 5000i32.to_variant())])), Some(5000));
        assert_eq!(card_timeout(&dict(vec![("card_timeout_ms", (-1i32).to_variant())])), None);
        assert_eq!(card_timeout(&dict(vec![])), None);
    }

    #[test]
    fn dnd_reply_is_read() {
        let reply = (true, "manual", 1234i64, vec!["App".to_string()], vec!["why".to_string()]).to_variant();
        let info = dnd_from(&reply);
        assert!(info.status.on);
        assert_eq!(info.status.reasons, vec![Reason::Manual]);
        assert_eq!(info.status.until_unix, 1234);
        assert_eq!(info.apps, vec![("App".to_string(), "why".to_string())]);
        let off = dnd_from(&(false, "", 0i64, Vec::<String>::new(), Vec::<String>::new()).to_variant());
        assert!(!off.status.on && off.status.reasons.is_empty());
    }

    #[test]
    fn local_ids_are_disjoint_from_jobs() {
        assert!(is_local(LOCAL_ID_BASE) && is_local(LOCAL_ID_BASE + 5));
        assert!(!is_local(1) && !is_local(JOB_FLAG | 3));
    }

    #[test]
    fn a_running_job_is_modelled() {
        let d = dict(vec![
            ("id", (JOB_FLAG | 1).to_variant()),
            ("summary", "Copying files".to_variant()),
            ("is_job", true.to_variant()),
            ("job_state", 1u32.to_variant()),
            ("job_percent", 40u32.to_variant()),
            ("job_killable", true.to_variant()),
            ("job_suspendable", true.to_variant()),
            ("job_effective_dest_url", "".to_variant()),
        ]);
        let j = job_from(&d, JOB_FLAG | 1);
        let n = notification_from(&d, Some(&j));
        let keys: Vec<&str> = n.actions.buttons.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["suspend", "cancel"]);
        let info = job_info(&d, &j);
        assert_eq!((info.state, info.percent, info.fraction), (JobState::Running, 40, Some(0.4)));
        assert_eq!(info.effective_dest_url, None);
    }
}
