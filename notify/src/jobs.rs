//! Job progress (docs/plan-notifications.md step S6; research 6): file copies and similar, as KDE's
//! `org.kde.JobViewServer` shows them. This file is the PURE part: one job's data, the update keys (KUiServerV2's
//! `update(a{sv})` and the older per-call setters), the state machine and KDE's texts, all given "now". The D-Bus
//! objects, the bus names and the timers are in `jobs/bus.rs`; the numbers' wording in `jobs/format.rs`.
//!
//! KDE's behaviour, read in plasma-workspace 6.8.3 (scratch/kde-notify-research/pw/libnotificationmanager:
//! `jobsmodel_p.cpp`, `job_p.cpp`, `job.cpp`, `jobsmodel.cpp`; applets/notifications `JobItem.qml`; `Summary.qml`,
//! `JobDetails.qml` and `HeadingButtons.qml` for the wording):
//!
//! * **When a job shows** (jobsmodel_p.cpp:293-322, job_p.cpp:444-447, 515): with the `immediate` hint after 50 ms,
//!   or at once on the first non-empty title, or on termination; without it only after 500 ms (so very short jobs
//!   never show). A job that stopped before it showed is dropped unseen.
//! * **The hints of `requestView` are its first update** (jobsmodel_p.cpp:332): KIO sends its whole state there.
//! * **Running**: no timeout (the card stays), not closable; the X minimises it (hidden from the cards, still in the
//!   history, back when it finishes). With `[Jobs] PermanentPopups=false` the card minimises itself after the normal
//!   timeout.
//! * **Finished** (job_p.cpp:298-318): the same row changes state and its "updated" stamp and is un-minimised. Success
//!   = the normal timeout, then it stays in the history; an error = persistent. **A cancelled job (error 1,
//!   `KIO::ERR_USER_CANCELED`) or a transient job that succeeded is removed silently.**
//! * **Cancel** (job_p.cpp:267-287) asks the app (`cancelRequested`) and force-finishes the job as cancelled after 2 s
//!   if the app does not answer. Pause / Resume only ask (`suspendRequested` / `resumeRequested`); the state changes
//!   when the app reports it (`setSuspended` / `update{suspended}`).
//! * **The app leaves the bus** (jobsmodel_p.cpp:476-491): every unfinished job of it fails with
//!   `KIO::ERR_OWNER_DIED` (175) and "Application closed unexpectedly.", so it becomes a persistent error card.
//! * **Jobs are always read** (jobsmodel.cpp:146): they never count on the bell.
//! * **Opening the result** (JobItem.qml, Globals.qml:645-653): a finished job offers "Open" (one file: the file) or
//!   "Open Containing Folder" (the destination) for `effectiveDestUrl` (job.cpp:182-203; never in the trash); opening
//!   closes it (the app is not told).
//!
//! Our deviation (owner override M14, as for notifications): closing a FINISHED job with the X keeps it in the history,
//! marked dismissed (KDE removes it). Clear removes it.

pub mod bus;
pub mod format;

use glib::Variant;

use crate::spec::{Actions, Image, Notification, Urgency};
use format::Unit;

/// `requestView`'s capabilities (KJob: Killable 0x1, Suspendable 0x2).
pub const CAP_KILLABLE: i32 = 0x1;
pub const CAP_SUSPENDABLE: i32 = 0x2;
/// `KIO::ERR_USER_CANCELED` (= `KJob::KilledJobError`, 1) and `KIO::ERR_OWNER_DIED` (`KJob::UserDefinedError` + 75),
/// from /usr/include/KF6/KIOCore/kio/global.h and kjob.h.
pub const ERR_USER_CANCELED: u32 = 1;
pub const ERR_OWNER_DIED: u32 = 175;
/// jobsmodel_p.cpp:487.
pub const OWNER_DIED_TEXT: &str = "Application closed unexpectedly.";
/// jobsmodel_p.cpp:315-322.
pub const SHOW_DELAY_MS: u64 = 500;
pub const IMMEDIATE_DELAY_MS: u64 = 50;
/// job_p.cpp:285.
pub const KILL_TIMEOUT_MS: u64 = 2000;

/// The action keys a job's buttons carry (in the `actions` list of its dictionary and its card): they reach the
/// server as `InvokeAction(id, key, token)`, the same call as a notification's buttons.
pub const KEY_SUSPEND: &str = "suspend";
pub const KEY_RESUME: &str = "resume";
pub const KEY_CANCEL: &str = "cancel";
pub const KEY_OPEN: &str = "open";

/// One D-Bus value of an update, reduced to what the keys need. Any integer type is accepted (clients differ: KIO
/// sends `t` and `u`, a script may send `i`).
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Str(String),
    Int(i64),
    Bool(bool),
}

impl Val {
    fn str(&self) -> Option<String> {
        match self {
            Val::Str(s) => Some(s.clone()),
            _ => None,
        }
    }
    fn uint(&self) -> Option<u64> {
        match self {
            Val::Int(n) => Some((*n).max(0) as u64),
            _ => None,
        }
    }
    fn int(&self) -> Option<i64> {
        match self {
            Val::Int(n) => Some(*n),
            _ => None,
        }
    }
    fn bool(&self) -> Option<bool> {
        match self {
            Val::Bool(b) => Some(*b),
            Val::Int(n) => Some(*n != 0),
            _ => None,
        }
    }
}

/// A D-Bus value as a `Val` (a variant inside a variant is unwrapped; strings and object paths are strings). None for
/// anything else (arrays, structs): the keys never use them.
pub fn val_of(v: &Variant) -> Option<Val> {
    // (as_variant asserts on any other type: check first)
    if v.is_type(glib::VariantTy::VARIANT) {
        return v.as_variant().and_then(|inner| val_of(&inner));
    }
    if let Some(s) = v.str() {
        return Some(Val::Str(s.to_string()));
    }
    if let Some(b) = v.get::<bool>() {
        return Some(Val::Bool(b));
    }
    v.get::<u8>()
        .map(i64::from)
        .or_else(|| v.get::<i16>().map(i64::from))
        .or_else(|| v.get::<u16>().map(i64::from))
        .or_else(|| v.get::<i32>().map(i64::from))
        .or_else(|| v.get::<u32>().map(i64::from))
        .or_else(|| v.get::<i64>())
        .or_else(|| v.get::<u64>().map(|n| n.min(i64::MAX as u64) as i64))
        .map(Val::Int)
}

/// An `a{sv}` dictionary's entries as (key, Val), skipping values no key uses.
pub fn props_of(dict: &Variant) -> Vec<(String, Val)> {
    let mut out = Vec::new();
    for i in 0..dict.n_children() {
        let entry = dict.child_value(i);
        let (Some(key), Some(val)) = (entry.child_value(0).str().map(str::to_string), val_of(&entry.child_value(1))) else { continue };
        out.push((key, val));
    }
    out
}

/// How much, in each unit (`processedBytes` .. `totalItems`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Amounts {
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub items: u64,
}

/// What the app told us about its job (the update keys, job_p.cpp:453-518).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobData {
    /// `title` (V2's `setInfoMessage` sets this too: job_p.cpp:388-393): "Copying".
    pub title: String,
    /// `infoMessage`: a status line ("Connecting to server..."); replaces the generated text while set.
    pub info_message: String,
    pub percent: u32,
    /// `destUrl`, a URL ("file:///home/me/Documents"), its trailing slash stripped.
    pub dest_url: String,
    /// `speed`, bytes per second.
    pub speed: u64,
    /// `elapsedTime`, ms.
    pub elapsed_ms: i64,
    pub processed: Amounts,
    pub total: Amounts,
    /// `descriptionLabel1` / `descriptionValue1` ("Source" / a URL) and the second pair ("Destination").
    pub label1: String,
    pub value1: String,
    pub label2: String,
    pub value2: String,
}

/// A URL with its trailing slash stripped (KDE's `adjusted(StripTrailingSlash)`), and a bare absolute path made a
/// `file://` URL (V2's `setDestUrl`, job_p.cpp:418-428).
fn normalise_url(s: &str) -> String {
    let s = if s.len() > 1 { s.trim_end_matches('/') } else { s };
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        s.to_string()
    }
}

/// Applies `update(a{sv})`'s keys (job_p.cpp:453-518; unknown keys, e.g. KIO's own `terminated` / `errorCode`, are
/// ignored). Returns whether anything changed and the `suspended` value when one was sent.
pub fn apply_update(d: &mut JobData, props: &[(String, Val)]) -> (bool, Option<bool>) {
    let before = d.clone();
    let mut suspended = None;
    for (key, v) in props {
        let s = || v.str();
        let n = || v.uint();
        match key.as_str() {
            "title" => d.title = s().unwrap_or(d.title.clone()),
            "infoMessage" => d.info_message = s().unwrap_or(d.info_message.clone()),
            "percent" => d.percent = n().map(|p| p.min(u32::MAX as u64) as u32).unwrap_or(d.percent),
            "destUrl" => d.dest_url = s().map(|u| normalise_url(&u)).unwrap_or(d.dest_url.clone()),
            "speed" => d.speed = n().unwrap_or(d.speed),
            "elapsedTime" => d.elapsed_ms = v.int().unwrap_or(d.elapsed_ms),
            "processedBytes" => d.processed.bytes = n().unwrap_or(d.processed.bytes),
            "processedFiles" => d.processed.files = n().unwrap_or(d.processed.files),
            "processedDirectories" => d.processed.dirs = n().unwrap_or(d.processed.dirs),
            "processedItems" => d.processed.items = n().unwrap_or(d.processed.items),
            "totalBytes" => d.total.bytes = n().unwrap_or(d.total.bytes),
            "totalFiles" => d.total.files = n().unwrap_or(d.total.files),
            "totalDirectories" => d.total.dirs = n().unwrap_or(d.total.dirs),
            "totalItems" => d.total.items = n().unwrap_or(d.total.items),
            "descriptionLabel1" => d.label1 = s().unwrap_or(d.label1.clone()),
            "descriptionValue1" => d.value1 = s().unwrap_or(d.value1.clone()),
            "descriptionLabel2" => d.label2 = s().unwrap_or(d.label2.clone()),
            "descriptionValue2" => d.value2 = s().unwrap_or(d.value2.clone()),
            "suspended" => suspended = v.bool(),
            _ => {}
        }
    }
    (*d != before, suspended)
}

/// One call on a job's object, decoded (the V1 / V2 setters, V3's `update` and `terminate`).
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Update(Vec<(String, Val)>),
    /// `setError(u)` (V2): kept for the next V2 `terminate`.
    SetError(u32),
    /// `terminate`: the error code (None = the one `setError` gave, V2's `terminate(s)`) and the message.
    Terminate(Option<u32>, String),
}

/// The V1 / V2 setters as update keys (job_p.cpp:320-433), so one code path applies them all. `args` are the call's
/// arguments in order. None for a method no job interface has.
pub fn decode_call(method: &str, args: &[Val]) -> Option<Call> {
    let arg = |i: usize| args.get(i).cloned();
    let one = |key: &str| Some(Call::Update(vec![(key.to_string(), arg(0)?)]));
    let unit_key = |prefix: &str| -> Option<Call> {
        let amount = arg(0)?;
        let unit = arg(1)?.str()?;
        let name = match unit.as_str() {
            "bytes" => "Bytes",
            "files" => "Files",
            "dirs" => "Directories",
            "items" => "Items",
            _ => return Some(Call::Update(Vec::new())),
        };
        Some(Call::Update(vec![(format!("{prefix}{name}"), amount)]))
    };
    match method {
        "update" => None, // decoded from its dictionary by the caller (`props_of`)
        "setInfoMessage" => one("title"),
        "setPercent" => one("percent"),
        "setSpeed" => one("speed"),
        "setElapsedTime" => one("elapsedTime"),
        "setSuspended" => one("suspended"),
        "setTotalAmount" => unit_key("total"),
        "setProcessedAmount" => unit_key("processed"),
        "setDestUrl" => Some(Call::Update(vec![("destUrl".into(), Val::Str(normalise_url(&arg(0)?.str()?)))])),
        "setDescriptionField" | "clearDescriptionField" => {
            let n = arg(0)?.uint()?;
            let (name, value) = if method == "setDescriptionField" { (arg(1)?.str()?, arg(2)?.str()?) } else { (String::new(), String::new()) };
            let (lk, vk) = match n {
                0 => ("descriptionLabel1", "descriptionValue1"),
                1 => ("descriptionLabel2", "descriptionValue2"),
                _ => return Some(Call::Update(Vec::new())),
            };
            Some(Call::Update(vec![(lk.into(), Val::Str(name)), (vk.into(), Val::Str(value))]))
        }
        "setError" => Some(Call::SetError(arg(0)?.uint()? as u32)),
        "terminate" if args.len() >= 2 => Some(Call::Terminate(Some(arg(0)?.uint()? as u32), arg(1)?.str()?)),
        "terminate" => Some(Call::Terminate(None, arg(0)?.str()?)),
        _ => None,
    }
}

/// KDE's three job states (`Notifications::JobState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Running,
    Suspended,
    Stopped,
}

/// Who asked for the view (`requestView`'s arguments, the app's identity already looked up by the caller).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    /// The caller's unique bus name: its jobs fail when it leaves.
    pub sender: String,
    pub desktop_entry: String,
    pub app_name: String,
    pub app_icon: String,
    pub capabilities: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub id: u32,
    pub sender: String,
    pub desktop_entry: String,
    pub app_name: String,
    pub app_icon: String,
    pub killable: bool,
    pub suspendable: bool,
    pub transient: bool,
    /// The `immediate` hint: shown after 50 ms, on the first title, or on termination.
    pub immediate: bool,
    pub state: JobState,
    /// `setError` / `terminate`'s code (0 = none).
    pub error: u32,
    pub error_text: String,
    pub data: JobData,
    /// Monotonic and wall-clock ms of the request, and of the end (KDE's "updated", set on finish only).
    pub created_ms: u64,
    pub wall_ms: u64,
    pub finished_ms: Option<u64>,
    pub finished_wall_ms: Option<u64>,
    /// When the delayed show is due (monotonic ms), and whether it has shown (it is then in the models).
    pub show_at_ms: u64,
    pub shown: bool,
    /// A card shows it now.
    pub on_card: bool,
    /// KDE's `dismissed` for a running job: the X hid it from the cards; finishing un-minimises it.
    pub minimised: bool,
    /// A finished (successful) job's card timed out: it stays in the history only.
    pub expired: bool,
    /// Owner override M14: a finished job closed with the X, kept in the history.
    pub dismissed: bool,
    /// A cancel was asked: when it is forced (monotonic ms).
    pub kill_deadline_ms: Option<u64>,
}

impl Job {
    pub fn running(&self) -> bool {
        self.state != JobState::Stopped
    }
    /// May a card show it: shown, not minimised, not closed, not expired.
    pub fn card_eligible(&self) -> bool {
        self.shown && !self.minimised && !self.dismissed && !self.expired
    }
    /// The history lists every shown job (jobs are never `@other`, research 3.3; jobsmodel.cpp).
    pub fn in_history(&self) -> bool {
        self.shown
    }
    /// What `ClearAll` removes (KDE's `clear(ClearExpired)` for jobs, jobsmodel.cpp:254-271): finished and no card
    /// any more (expired, or closed: M14).
    pub fn clearable(&self) -> bool {
        self.state == JobState::Stopped && (self.expired || self.dismissed)
    }
}

/// What the server must do after a call, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum JobEvent {
    /// The delayed show happened: the job enters the models (`NotificationAdded`).
    Shown(u32),
    /// Something a frontend draws changed (`NotificationUpdated`, coalesced by the caller).
    Changed(u32),
    /// It stopped and stays (success or error): its object goes, the card changes state.
    Finished(u32),
    /// Gone without a trace in the history (cancelled, transient success, never shown, cleared, opened).
    Removed { id: u32, was_shown: bool },
    /// Emit this signal on the job's object (`cancelRequested`, `suspendRequested`, `resumeRequested`).
    Signal { id: u32, name: &'static str },
}

/// Why a frontend's call on a job was not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobRefusal {
    UnknownId,
    /// Not possible in this state, or the job lacks the capability (not killable / suspendable).
    NotNow,
}

/// The jobs, in request order.
#[derive(Clone, Debug, Default)]
pub struct Jobs {
    jobs: Vec<Job>,
}

impl Jobs {
    pub fn all(&self) -> &[Job] {
        &self.jobs
    }
    pub fn get(&self, id: u32) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }
    fn get_mut(&mut self, id: u32) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }
    fn take(&mut self, id: u32) -> Vec<JobEvent> {
        let was_shown = self.get(id).is_some_and(|j| j.shown);
        self.jobs.retain(|j| j.id != id);
        vec![JobEvent::Removed { id, was_shown }]
    }

    /// `requestView` (jobsmodel_p.cpp:242-387) under the ID the caller reserved. The hints are the first update.
    pub fn request(&mut self, id: u32, r: Request, hints: &[(String, Val)], now: u64, wall: u64) -> Vec<JobEvent> {
        let hint = |k: &str| hints.iter().find(|(key, _)| key == k).and_then(|(_, v)| v.bool()).unwrap_or(false);
        let immediate = hint("immediate");
        let mut job = Job {
            id,
            sender: r.sender,
            desktop_entry: r.desktop_entry,
            app_name: r.app_name,
            app_icon: r.app_icon,
            killable: r.capabilities & CAP_KILLABLE != 0,
            suspendable: r.capabilities & CAP_SUSPENDABLE != 0,
            transient: hint("transient"),
            immediate,
            state: JobState::Running,
            error: 0,
            error_text: String::new(),
            data: JobData::default(),
            created_ms: now,
            wall_ms: wall,
            finished_ms: None,
            finished_wall_ms: None,
            show_at_ms: now + if immediate { IMMEDIATE_DELAY_MS } else { SHOW_DELAY_MS },
            shown: false,
            on_card: false,
            minimised: false,
            expired: false,
            dismissed: false,
            kill_deadline_ms: None,
        };
        let (_, suspended) = apply_update(&mut job.data, hints);
        if suspended == Some(true) {
            job.state = JobState::Suspended;
        }
        self.jobs.push(job);
        self.after_update(id)
    }

    /// The `immediate` show on the first non-empty title (job_p.cpp:515-517).
    fn after_update(&mut self, id: u32) -> Vec<JobEvent> {
        let Some(j) = self.get_mut(id) else { return Vec::new() };
        if j.immediate && !j.shown && j.running() && !j.data.title.is_empty() {
            j.shown = true;
            return vec![JobEvent::Shown(id)];
        }
        Vec::new()
    }

    /// A decoded call on the job's object. Calls after the end are ignored (KDE unregisters the object then).
    pub fn call(&mut self, id: u32, call: Call, now: u64, wall: u64) -> Vec<JobEvent> {
        let Some(j) = self.get_mut(id).filter(|j| j.running()) else { return Vec::new() };
        match call {
            Call::Update(props) => {
                let (changed, suspended) = apply_update(&mut j.data, &props);
                let state = match suspended {
                    Some(true) => JobState::Suspended,
                    Some(false) => JobState::Running,
                    None => j.state,
                };
                let changed = changed || state != j.state;
                j.state = state;
                let shown = j.shown;
                let mut events = self.after_update(id);
                if changed && shown {
                    events.push(JobEvent::Changed(id));
                }
                events
            }
            Call::SetError(code) => {
                j.error = code;
                Vec::new()
            }
            Call::Terminate(code, message) => self.terminate(id, code, &message, now, wall),
        }
    }

    /// `terminate` (job_p.cpp:436-451, 298-318): the end, with an error code (None = `setError`'s).
    pub fn terminate(&mut self, id: u32, code: Option<u32>, message: &str, now: u64, wall: u64) -> Vec<JobEvent> {
        let Some(j) = self.get_mut(id).filter(|j| j.running()) else { return Vec::new() };
        if let Some(code) = code {
            j.error = code;
        }
        j.error_text = message.to_string();
        j.state = JobState::Stopped;
        j.finished_ms = Some(now);
        j.finished_wall_ms = Some(wall);
        j.kill_deadline_ms = None;
        // OnTermination (immediate only): show it just before stopping, so it is not discarded.
        let show_now = j.immediate && !j.shown;
        let silent = j.error == ERR_USER_CANCELED || (j.error == 0 && j.transient);
        if silent || (!j.shown && !show_now) {
            return self.take(id);
        }
        j.minimised = false;
        let mut events = Vec::new();
        if show_now {
            j.shown = true;
            events.push(JobEvent::Shown(id));
        }
        events.push(JobEvent::Finished(id));
        events
    }

    /// The timers: delayed shows that are due, and cancels the app did not answer in time (forced as cancelled, so
    /// removed silently).
    pub fn due(&mut self, now: u64) -> Vec<JobEvent> {
        let mut events = Vec::new();
        for j in self.jobs.iter_mut().filter(|j| !j.shown && j.running() && j.show_at_ms <= now) {
            j.shown = true;
            events.push(JobEvent::Shown(j.id));
        }
        let late: Vec<u32> = self.jobs.iter().filter(|j| j.running() && j.kill_deadline_ms.is_some_and(|d| d <= now)).map(|j| j.id).collect();
        for id in late {
            events.extend(self.terminate(id, Some(ERR_USER_CANCELED), "", now, now));
        }
        events
    }

    /// The next time `due` has something to do.
    pub fn next_deadline(&self) -> Option<u64> {
        self.jobs
            .iter()
            .filter(|j| j.running())
            .flat_map(|j| [(!j.shown).then_some(j.show_at_ms), j.kill_deadline_ms].into_iter().flatten())
            .min()
    }

    /// The app (`sender`) left the bus: its unfinished jobs fail (jobsmodel_p.cpp:476-491).
    pub fn owner_gone(&mut self, sender: &str, now: u64, wall: u64) -> Vec<JobEvent> {
        let ids: Vec<u32> = self.jobs.iter().filter(|j| j.sender == sender && j.running()).map(|j| j.id).collect();
        ids.into_iter().flat_map(|id| self.terminate(id, Some(ERR_OWNER_DIED), OWNER_DIED_TEXT, now, wall)).collect()
    }

    /// Does any unfinished job still belong to `sender` (else its bus-name watch can go)?
    pub fn has_sender(&self, sender: &str) -> bool {
        self.jobs.iter().any(|j| j.sender == sender && j.running())
    }

    // ---- the frontend's calls ----

    /// Cancel (job_p.cpp:267-287): ask the app; forced after 2 s (`due`).
    pub fn cancel(&mut self, id: u32, now: u64) -> Result<Vec<JobEvent>, JobRefusal> {
        let j = self.get_mut(id).ok_or(JobRefusal::UnknownId)?;
        if !j.running() || !j.killable {
            return Err(JobRefusal::NotNow);
        }
        j.kill_deadline_ms.get_or_insert(now + KILL_TIMEOUT_MS);
        Ok(vec![JobEvent::Signal { id, name: "cancelRequested" }])
    }

    /// Pause: only asks the app (job.cpp:311-314).
    pub fn suspend(&mut self, id: u32) -> Result<Vec<JobEvent>, JobRefusal> {
        let j = self.get(id).ok_or(JobRefusal::UnknownId)?;
        if j.state != JobState::Running || !j.suspendable {
            return Err(JobRefusal::NotNow);
        }
        Ok(vec![JobEvent::Signal { id, name: "suspendRequested" }])
    }

    /// Resume: only asks the app (job.cpp:316-319).
    pub fn resume(&mut self, id: u32) -> Result<Vec<JobEvent>, JobRefusal> {
        let j = self.get(id).ok_or(JobRefusal::UnknownId)?;
        if j.state != JobState::Suspended || !j.suspendable {
            return Err(JobRefusal::NotNow);
        }
        Ok(vec![JobEvent::Signal { id, name: "resumeRequested" }])
    }

    /// The X (research 4.6): a running job is minimised (KDE: not closable, only dismissable); a finished one is
    /// closed, kept in the history (M14).
    pub fn dismiss(&mut self, id: u32) -> Result<Vec<JobEvent>, JobRefusal> {
        let j = self.get_mut(id).filter(|j| j.shown).ok_or(JobRefusal::UnknownId)?;
        j.on_card = false;
        if j.running() {
            j.minimised = true;
        } else {
            j.dismissed = true;
        }
        Ok(vec![JobEvent::Changed(id)])
    }

    pub fn card_shown(&mut self, id: u32) -> Result<(), JobRefusal> {
        let j = self.get_mut(id).filter(|j| j.card_eligible()).ok_or(JobRefusal::UnknownId)?;
        j.on_card = true;
        Ok(())
    }

    pub fn card_gone(&mut self, id: u32) -> Result<(), JobRefusal> {
        let j = self.get_mut(id).ok_or(JobRefusal::UnknownId)?;
        j.on_card = false;
        Ok(())
    }

    /// The card's timer fired: a finished job goes to the history only (expired); a running one (only with
    /// `PermanentPopups=false`, Globals.qml:540-543) is minimised.
    pub fn card_timeout(&mut self, id: u32) -> Result<Vec<JobEvent>, JobRefusal> {
        let j = self.get_mut(id).filter(|j| j.on_card).ok_or(JobRefusal::UnknownId)?;
        j.on_card = false;
        if j.running() {
            j.minimised = true;
        } else {
            j.expired = true;
        }
        Ok(vec![JobEvent::Changed(id)])
    }

    /// Clear in the history (one entry or a group): a finished job is removed; a running one is not closable (KDE's
    /// `ClosableRole` is false while it runs) and stays.
    pub fn clear(&mut self, id: u32) -> Result<Vec<JobEvent>, JobRefusal> {
        let j = self.get(id).ok_or(JobRefusal::UnknownId)?;
        if j.running() {
            return Err(JobRefusal::NotNow);
        }
        Ok(self.take(id))
    }

    /// "Open" / "Open Containing Folder" was used: the URL to open, and the job goes (Globals.qml:645-653: the app is
    /// not told, the popup closes; not resident).
    pub fn open(&mut self, id: u32) -> Result<(String, Vec<JobEvent>), JobRefusal> {
        let j = self.get(id).ok_or(JobRefusal::UnknownId)?;
        let url = effective_dest_url(j).ok_or(JobRefusal::NotNow)?;
        Ok((url, self.take(id)))
    }

    // ---- what the bell and kuiserver report ----

    /// KDE's `activeJobsCount` and `jobsPercentage` (notifications.cpp:326-360): the shown, unfinished jobs and their
    /// average percentage.
    pub fn progress(&self) -> (u32, u32) {
        let running: Vec<&Job> = self.jobs.iter().filter(|j| j.shown && j.running()).collect();
        if running.is_empty() {
            return (0, 0);
        }
        let sum: u64 = running.iter().map(|j| j.data.percent.min(100) as u64).sum();
        (running.len() as u32, (sum / running.len() as u64) as u32)
    }

    /// kuiserver's `jobUrls` (jobsmodel_p.cpp:180-194): the destinations of the unfinished jobs, shown or pending.
    pub fn job_urls(&self) -> Vec<String> {
        self.jobs.iter().filter(|j| j.running() && !j.data.dest_url.is_empty()).map(|j| j.data.dest_url.clone()).collect()
    }
}

// ---- KDE's texts ----

/// A URL from a description value (job_p.cpp:65-77): one with a scheme as it is, an absolute path as a file URL,
/// anything else (a device name) none.
fn local_file_or_url(s: &str) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    if s.starts_with('/') {
        return Some(format!("file://{s}"));
    }
    match s.find(':') {
        Some(i) if i > 0 && s[..i].chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) => Some(s.to_string()),
        _ => None,
    }
}

/// `%XX` decoded (QUrl's `fileName()` and display forms are decoded).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(hi * 16 + lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The URL's path part (after the scheme and authority), decoded.
fn url_path(url: &str) -> String {
    let rest = match url.find("://") {
        Some(i) => {
            let after = &url[i + 3..];
            after.find('/').map_or("", |p| &after[p..])
        }
        None => url.split_once(':').map_or(url, |(_, p)| p),
    };
    percent_decode(rest)
}

/// The last part of a URL's path.
fn file_name(url: &str) -> String {
    url_path(url).rsplit('/').next().unwrap_or("").to_string()
}

fn scheme(url: &str) -> &str {
    url.split_once(':').map_or("", |(s, _)| s)
}

/// The URL without its last part (`RemoveFilename | StripTrailingSlash`).
fn parent_url(url: &str) -> String {
    match url.rfind('/') {
        Some(i) if i > url.find("://").map_or(0, |s| s + 2) => url[..i].to_string(),
        _ => url.to_string(),
    }
}

/// A URL as KDE shows it (job_p.cpp:94-142, reduced): a local path with the home folder as "~"; others as they are,
/// decoded. (KDE first tries the Places panel's names, "Documents/foo"; we have no places model.)
pub fn pretty_url(url: &str, home: &str) -> String {
    if url.is_empty() {
        return String::new();
    }
    let url = url.strip_suffix("/.").unwrap_or(url);
    if scheme(url) == "file" {
        let path = url_path(url);
        if !home.is_empty() && (path == home || path.starts_with(&format!("{home}/"))) {
            return format!("~{}", &path[home.len()..]);
        }
        return path;
    }
    percent_decode(url)
}

/// job_p.cpp:84-92: the destination, or for a single file without one the second value's folder.
fn dest_url(j: &Job) -> Option<String> {
    if !j.data.dest_url.is_empty() {
        return Some(j.data.dest_url.clone());
    }
    if j.data.total.files == 1 {
        return local_file_or_url(&j.data.value2).map(|u| parent_url(&u));
    }
    None
}

/// job_p.cpp:289-296: the second value as a URL, else the first.
fn description_url(j: &Job) -> Option<String> {
    local_file_or_url(&j.data.value2).or_else(|| local_file_or_url(&j.data.value1))
}

/// job.cpp:182-203: what "Open" opens: only after a success; one file = that file, else the destination; never in
/// the trash.
pub fn effective_dest_url(j: &Job) -> Option<String> {
    if j.state != JobState::Stopped || j.error != 0 {
        return None;
    }
    let url = if j.data.total.files == 1 { description_url(j) } else { (!j.data.dest_url.is_empty()).then(|| j.data.dest_url.clone()) };
    url.filter(|u| scheme(u) != "trash")
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The body KDE generates for a job (job_p.cpp:168-256), as plain text (KDE makes the destination a link): the error,
/// else the info message, else "2 of 5 files to ~/Documents", "photo.jpg to ~/Pictures", "to ~/Backup" ...
pub fn text(j: &Job, home: &str) -> String {
    if !j.error_text.is_empty() {
        return j.error_text.clone();
    }
    if !j.data.info_message.is_empty() {
        return j.data.info_message.clone();
    }
    let d = &j.data;
    let dest = dest_url(j).map(|u| pretty_url(&u, home)).unwrap_or_default();
    let (pf, tf, pi, ti) = (d.processed.files, d.total.files, d.processed.items, d.total.items);
    if tf > 1 {
        let of = pf > 0 && pf <= tf;
        let n = if pf > 0 { pf } else { tf };
        return match (dest.is_empty(), of) {
            (false, true) => format!("{pf} of {} to {dest}", plural(tf, "file", "files")),
            (false, false) => format!("{} to {dest}", plural(n, "file", "files")),
            (true, true) => format!("{pf} of {}", plural(tf, "file", "files")),
            (true, false) => plural(n, "file", "files"),
        };
    }
    if ti > 1 {
        if pi > 0 && pi <= ti {
            return format!("{pi} of {}", plural(ti, "item", "items"));
        }
        return plural(if pi > 0 { pi } else { ti }, "item", "items");
    }
    if tf == 1 || ti == 1 {
        let url = description_url(j);
        if !dest.is_empty() {
            let name = url.as_deref().map(file_name).unwrap_or_default();
            if !name.is_empty() {
                return format!("{name} to {dest}");
            }
            return if ti > 0 { format!("{} to {dest}", plural(ti, "file", "items")) } else { format!("{} to {dest}", plural(tf, "file", "files")) };
        }
        if let Some(u) = url {
            return pretty_url(&u, home);
        }
        return if ti > 0 { plural(ti, "item", "items") } else { plural(tf, "file", "files") };
    }
    if tf == 0 {
        if !dest.is_empty() {
            return if pf > 0 { format!("{} to {dest}", plural(pf, "file", "files")) } else { format!("to {dest}") };
        }
        if pf > 0 {
            return plural(pf, "file", "files");
        }
    }
    String::new()
}

/// The title KDE's card shows (Summary.qml): "Copying (Paused)", "Copying (Finished)", "Copying (Failed)", or "Job
/// Finished" / "Job Failed" without a title.
pub fn summary(j: &Job) -> String {
    let t = &j.data.title;
    match j.state {
        JobState::Suspended if !t.is_empty() => format!("{t} (Paused)"),
        JobState::Stopped if j.error != 0 => if t.is_empty() { "Job Failed".to_string() } else { format!("{t} (Failed)") },
        JobState::Stopped => if t.is_empty() { "Job Finished".to_string() } else { format!("{t} (Finished)") },
        _ => t.clone(),
    }
}

/// The buttons (JobItem.qml): Pause or Resume while it runs (when suspendable), Cancel (when killable); after a
/// success "Open" (one file) or "Open Containing Folder" (several), when there is something to open.
pub fn buttons(j: &Job) -> Vec<(String, String)> {
    let mut b = Vec::new();
    match j.state {
        JobState::Running | JobState::Suspended => {
            if j.suspendable {
                b.push(if j.state == JobState::Suspended { (KEY_RESUME.to_string(), "Resume".to_string()) } else { (KEY_SUSPEND.to_string(), "Pause".to_string()) });
            }
            if j.killable {
                b.push((KEY_CANCEL.to_string(), "Cancel".to_string()));
            }
        }
        JobState::Stopped => {
            if effective_dest_url(j).is_some() {
                let label = if j.data.total.files != 1 { "Open Containing Folder" } else { "Open" };
                b.push((KEY_OPEN.to_string(), label.to_string()));
            }
        }
    }
    b
}

/// The progress bar's label in the card's pill row and the history: "40% · 1.2 GiB of 3.0 GiB · 12.0 MiB/s · 2 min
/// remaining" (parts left out when unknown; no speed or time left while paused).
pub fn bar_label(j: &Job) -> String {
    let d = &j.data;
    let mut parts = vec![format::percent(d.percent.min(100))];
    let amount = format::amount(d.processed.bytes, d.total.bytes, Unit::Bytes)
        .or_else(|| format::amount(d.processed.files, d.total.files, Unit::Files))
        .or_else(|| format::amount(d.processed.items, d.total.items, Unit::Items))
        .or_else(|| format::amount(d.processed.dirs, d.total.dirs, Unit::Dirs));
    parts.extend(amount);
    if j.state == JobState::Running {
        if d.speed > 0 {
            parts.push(format::speed(d.speed));
        }
        parts.extend(format::remaining(d.total.bytes, d.processed.bytes, d.speed));
    }
    parts.join(format::SEP)
}

/// What a frontend draws for a job besides its texts (frontend.rs `Live::job`, `HistoryItem::job`).
#[derive(Clone, Debug, PartialEq)]
pub struct JobInfo {
    pub state: JobState,
    pub error: u32,
    pub percent: u32,
    /// The bar, 0..1, while it runs; None once it stopped (KDE hides the bar then).
    pub fraction: Option<f64>,
    pub label: String,
    pub minimised: bool,
    /// What "Open" opens (finished successfully only).
    pub effective_dest_url: Option<String>,
}

pub fn info(j: &Job) -> JobInfo {
    JobInfo {
        state: j.state,
        error: j.error,
        percent: j.data.percent,
        fraction: j.running().then(|| j.data.percent.min(100) as f64 / 100.0),
        label: bar_label(j),
        minimised: j.minimised,
        effective_dest_url: effective_dest_url(j),
    }
}

/// `&`, `<`, `>` escaped, so the body reads as the sanitised markup a notification's body is (spec.rs research 2.5).
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The job as a notification, so the cards and the history draw it with the same code: the app's name and icon, KDE's
/// title and text, its buttons, Normal urgency, no timeout while it runs or after an error (-1 after a success).
pub fn notification(j: &Job, home: &str) -> Notification {
    let body = text(j, home);
    Notification {
        sender: j.sender.clone(),
        app_name: j.app_name.clone(),
        raw_app_name: j.app_name.clone(),
        desktop_entry: j.desktop_entry.clone(),
        notifyrc_name: String::new(),
        origin_name: String::new(),
        event_id: String::new(),
        summary: summary(j),
        body: escape(&body),
        raw_body: body,
        app_icon: j.app_icon.clone(),
        image: Image::None,
        actions: Actions { buttons: buttons(j), ..Actions::default() },
        expire_timeout: if j.state == JobState::Stopped && j.error == 0 { -1 } else { 0 },
        urgency: Urgency::Normal,
        resident: false,
        transient: j.transient,
        user_action_feedback: false,
        urls: Vec::new(),
        category: String::new(),
        reply_placeholder: String::new(),
        reply_submit_text: String::new(),
        reply_submit_icon: String::new(),
        sound_file: String::new(),
        sound_name: String::new(),
        suppress_sound: false,
    }
}

/// The card's timeout for a job (jobsmodel.cpp:128-129, Globals.qml:540-543): none while it runs (with
/// `PermanentPopups=false` the normal one, then it minimises), the normal one after a success, none after an error.
pub fn card_timeout_ms(j: &Job, popup_timeout_ms: u32, permanent_popups: bool) -> Option<u32> {
    match j.state {
        JobState::Running | JobState::Suspended => (!permanent_popups).then_some(popup_timeout_ms),
        JobState::Stopped if j.error == 0 => Some(popup_timeout_ms),
        JobState::Stopped => None,
    }
}

/// plasmanotifyrc `[Jobs]` (jobsettings.kcfg:9-12), read through the cascade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobSettings {
    /// `InNotifications` (default true): jobs show in the notifications; false = kuiserver's `requiresJobTracker`
    /// answers true, so KIO shows its own progress dialog.
    pub in_notifications: bool,
    /// `PermanentPopups` (default true): a running job's card stays.
    pub permanent_popups: bool,
}

impl Default for JobSettings {
    fn default() -> Self {
        Self { in_notifications: true, permanent_popups: true }
    }
}

impl JobSettings {
    /// The cascade's texts, lowest priority first.
    pub fn from_texts(texts: &[String]) -> Self {
        let mut s = Self::default();
        for text in texts {
            let groups = normandy_common::kde_settings::parse_kconfig(text);
            let Some(g) = groups.get("Jobs") else { continue };
            if let Some(v) = g.get("InNotifications").and_then(|v| crate::history::kconfig_bool(v)) {
                s.in_notifications = v;
            }
            if let Some(v) = g.get("PermanentPopups").and_then(|v| crate::history::kconfig_bool(v)) {
                s.permanent_popups = v;
            }
        }
        s
    }

    pub fn load() -> Self {
        let texts: Vec<String> = crate::history::plasmanotifyrc_files().iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        Self::from_texts(&texts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glib::prelude::ToVariant;

    fn s(v: &str) -> Val {
        Val::Str(v.to_string())
    }
    fn kv(k: &str, v: Val) -> (String, Val) {
        (k.to_string(), v)
    }
    fn req(caps: i32) -> Request {
        Request { sender: ":1.5".into(), desktop_entry: "org.kde.dolphin".into(), app_name: "Dolphin".into(), app_icon: "system-file-manager".into(), capabilities: caps }
    }
    const ALL: i32 = CAP_KILLABLE | CAP_SUSPENDABLE;

    // job_p.cpp:453-518: the update keys, any integer type, unknown keys ignored
    #[test]
    fn the_update_keys() {
        let dict: std::collections::HashMap<String, Variant> = [
            ("title", "Copying".to_variant()),
            ("infoMessage", "Connecting".to_variant()),
            ("percent", 40u32.to_variant()),
            ("destUrl", "file:///home/me/Docs/".to_variant()),
            ("speed", 12_582_912u64.to_variant()),
            ("elapsedTime", 3000i64.to_variant()),
            ("processedBytes", 100u64.to_variant()),
            ("processedFiles", 2i32.to_variant()),
            ("processedDirectories", 1u32.to_variant()),
            ("processedItems", 4u64.to_variant()),
            ("totalBytes", 300u64.to_variant()),
            ("totalFiles", 5u64.to_variant()),
            ("totalDirectories", 2u64.to_variant()),
            ("totalItems", 9u64.to_variant()),
            ("descriptionLabel1", "Source".to_variant()),
            ("descriptionValue1", "/a/b".to_variant()),
            ("descriptionLabel2", "Destination".to_variant()),
            ("descriptionValue2", "/home/me/Docs".to_variant()),
            ("suspended", true.to_variant()),
            ("terminated", true.to_variant()),
            ("x-unknown", Variant::from_variant(&7u8.to_variant())),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let props = props_of(&dict.to_variant());
        let mut d = JobData::default();
        let (changed, suspended) = apply_update(&mut d, &props);
        assert!(changed);
        assert_eq!(suspended, Some(true));
        assert_eq!((d.title.as_str(), d.info_message.as_str(), d.percent), ("Copying", "Connecting", 40));
        assert_eq!(d.dest_url, "file:///home/me/Docs", "the trailing slash is stripped");
        assert_eq!((d.speed, d.elapsed_ms), (12_582_912, 3000));
        assert_eq!(d.processed, Amounts { bytes: 100, files: 2, dirs: 1, items: 4 });
        assert_eq!(d.total, Amounts { bytes: 300, files: 5, dirs: 2, items: 9 });
        assert_eq!((d.label1.as_str(), d.value1.as_str(), d.label2.as_str(), d.value2.as_str()), ("Source", "/a/b", "Destination", "/home/me/Docs"));
        let (again, _) = apply_update(&mut d, &props);
        assert!(!again, "the same values again change nothing");
        assert_eq!(val_of(&Variant::from_variant(&"x".to_variant())), Some(s("x")), "a variant in a variant");
        assert_eq!(val_of(&vec!["a"].to_variant()), None);
    }

    // job_p.cpp:320-433: the V1 / V2 setters as keys
    #[test]
    fn the_v2_setters() {
        let u = |n: i64| Val::Int(n);
        assert_eq!(decode_call("setInfoMessage", &[s("Copying")]), Some(Call::Update(vec![kv("title", s("Copying"))])), "V2's info message is the title");
        assert_eq!(decode_call("setPercent", &[u(40)]), Some(Call::Update(vec![kv("percent", u(40))])));
        assert_eq!(decode_call("setTotalAmount", &[u(5), s("files")]), Some(Call::Update(vec![kv("totalFiles", u(5))])));
        assert_eq!(decode_call("setProcessedAmount", &[u(9), s("dirs")]), Some(Call::Update(vec![kv("processedDirectories", u(9))])));
        assert_eq!(decode_call("setProcessedAmount", &[u(9), s("parsecs")]), Some(Call::Update(vec![])), "an unknown unit is ignored");
        assert_eq!(
            decode_call("setDescriptionField", &[u(1), s("Destination"), s("/x")]),
            Some(Call::Update(vec![kv("descriptionLabel2", s("Destination")), kv("descriptionValue2", s("/x"))]))
        );
        assert_eq!(decode_call("clearDescriptionField", &[u(0)]), Some(Call::Update(vec![kv("descriptionLabel1", s("")), kv("descriptionValue1", s(""))])));
        assert_eq!(decode_call("setDestUrl", &[s("/home/me/x/")]), Some(Call::Update(vec![kv("destUrl", s("file:///home/me/x"))])), "no scheme: file");
        assert_eq!(decode_call("setSuspended", &[Val::Bool(true)]), Some(Call::Update(vec![kv("suspended", Val::Bool(true))])));
        assert_eq!(decode_call("setError", &[u(42)]), Some(Call::SetError(42)));
        assert_eq!(decode_call("terminate", &[s("boom")]), Some(Call::Terminate(None, "boom".into())), "V2: the code from setError");
        assert_eq!(decode_call("terminate", &[u(0), s("")]), Some(Call::Terminate(Some(0), String::new())), "V3");
        assert_eq!(decode_call("setFoo", &[]), None);
    }

    // jobsmodel_p.cpp:315-322: 500 ms, or 50 ms / the first title with `immediate`
    #[test]
    fn five_hundred_ms_unless_immediate() {
        let mut jobs = Jobs::default();
        assert!(jobs.request(1, req(ALL), &[], 1000, 0).is_empty());
        assert_eq!(jobs.next_deadline(), Some(1500));
        assert!(jobs.due(1499).is_empty());
        assert_eq!(jobs.due(1500), vec![JobEvent::Shown(1)]);
        assert!(jobs.due(9999).is_empty(), "shown once");
        // a title alone does not show a non-immediate job
        jobs.request(2, req(ALL), &[], 2000, 0);
        assert!(jobs.call(2, Call::Update(vec![kv("title", s("Copying"))]), 2010, 0).is_empty());
        // immediate: 50 ms ...
        jobs.request(3, req(ALL), &[kv("immediate", Val::Bool(true))], 3000, 0);
        assert_eq!(jobs.next_deadline(), Some(2500), "job 2's 500 ms comes first");
        assert_eq!(jobs.due(3050), vec![JobEvent::Shown(2), JobEvent::Shown(3)]);
        // ... or at once with a title in the hints (KIO sends its state there)
        assert_eq!(jobs.request(4, req(ALL), &[kv("immediate", Val::Bool(true)), kv("title", s("Copying"))], 4000, 0), vec![JobEvent::Shown(4)]);
    }

    // jobsmodel_p.cpp:293-300, job_p.cpp:298-307, 444-447
    #[test]
    fn short_cancelled_and_transient_jobs_vanish() {
        let mut jobs = Jobs::default();
        jobs.request(1, req(ALL), &[], 0, 0);
        assert_eq!(jobs.terminate(1, Some(0), "", 100, 100), vec![JobEvent::Removed { id: 1, was_shown: false }], "done before its 500 ms");
        // immediate + terminated before the 50 ms: shown on termination, then finished
        jobs.request(2, req(ALL), &[kv("immediate", Val::Bool(true))], 0, 0);
        assert_eq!(jobs.terminate(2, Some(0), "", 10, 10), vec![JobEvent::Shown(2), JobEvent::Finished(2)]);
        // cancelled: silent
        jobs.request(3, req(ALL), &[], 0, 0);
        jobs.due(500);
        assert_eq!(jobs.terminate(3, Some(ERR_USER_CANCELED), "", 600, 600), vec![JobEvent::Removed { id: 3, was_shown: true }]);
        // transient success: silent; transient error: stays
        jobs.request(4, req(ALL), &[kv("transient", Val::Bool(true))], 0, 0);
        jobs.request(5, req(ALL), &[kv("transient", Val::Bool(true))], 0, 0);
        jobs.due(500);
        assert_eq!(jobs.terminate(4, Some(0), "", 700, 700), vec![JobEvent::Removed { id: 4, was_shown: true }]);
        assert_eq!(jobs.terminate(5, Some(2), "No space", 700, 700), vec![JobEvent::Finished(5)]);
        assert!(jobs.terminate(5, Some(0), "", 800, 800).is_empty(), "after the end nothing more");
    }

    // the state machine: running -> suspended -> resumed -> finished ok / error / cancelled
    #[test]
    fn the_state_machine() {
        let mut jobs = Jobs::default();
        jobs.request(1, req(ALL), &[kv("title", s("Copying")), kv("totalFiles", Val::Int(3)), kv("destUrl", s("file:///home/me/Docs"))], 0, 0);
        jobs.due(500);
        let j = |jobs: &Jobs| jobs.get(1).unwrap().clone();
        assert_eq!(j(&jobs).state, JobState::Running);
        assert_eq!(jobs.suspend(1), Ok(vec![JobEvent::Signal { id: 1, name: "suspendRequested" }]));
        assert_eq!(j(&jobs).state, JobState::Running, "Pause only asks; the app reports the state");
        assert_eq!(jobs.resume(1), Err(JobRefusal::NotNow), "not paused yet");
        assert_eq!(jobs.call(1, Call::Update(vec![kv("suspended", Val::Bool(true))]), 600, 600), vec![JobEvent::Changed(1)]);
        assert_eq!(j(&jobs).state, JobState::Suspended);
        assert_eq!(summary(&j(&jobs)), "Copying (Paused)");
        assert_eq!(buttons(&j(&jobs))[0], (KEY_RESUME.to_string(), "Resume".to_string()));
        assert_eq!(jobs.resume(1), Ok(vec![JobEvent::Signal { id: 1, name: "resumeRequested" }]));
        jobs.call(1, decode_call("setSuspended", &[Val::Bool(false)]).unwrap(), 700, 700);
        assert_eq!(j(&jobs).state, JobState::Running);
        assert_eq!(jobs.terminate(1, Some(0), "", 900, 9000), vec![JobEvent::Finished(1)]);
        let done = j(&jobs);
        assert_eq!((done.state, done.finished_ms, done.finished_wall_ms), (JobState::Stopped, Some(900), Some(9000)));
        assert_eq!(summary(&done), "Copying (Finished)");
        assert_eq!(text(&done, "/home/me"), "3 files to ~/Docs");
        assert_eq!(buttons(&done), vec![(KEY_OPEN.to_string(), "Open Containing Folder".to_string())]);
        assert_eq!(effective_dest_url(&done).as_deref(), Some("file:///home/me/Docs"));
        assert_eq!(card_timeout_ms(&done, 5000, true), Some(5000), "a success times out normally");
        // error: persistent, failed title, no Open
        jobs.request(2, req(ALL), &[kv("title", s("Copying"))], 0, 0);
        jobs.due(500);
        jobs.call(2, Call::SetError(3), 600, 600);
        assert_eq!(jobs.call(2, Call::Terminate(None, "Disk full".into()), 700, 700), vec![JobEvent::Finished(2)]);
        let failed = jobs.get(2).unwrap().clone();
        assert_eq!((failed.error, summary(&failed), text(&failed, "")), (3, "Copying (Failed)".to_string(), "Disk full".to_string()));
        assert!(buttons(&failed).is_empty());
        assert_eq!(card_timeout_ms(&failed, 5000, true), None, "an error stays");
        // cancel: asks, then forced after 2 s
        jobs.request(3, req(ALL), &[], 0, 0);
        jobs.due(500);
        assert_eq!(jobs.cancel(3, 1000), Ok(vec![JobEvent::Signal { id: 3, name: "cancelRequested" }]));
        jobs.cancel(3, 1500).unwrap();
        assert_eq!(jobs.next_deadline(), Some(3000), "the first cancel's deadline holds");
        assert!(jobs.due(2999).is_empty());
        assert_eq!(jobs.due(3000), vec![JobEvent::Removed { id: 3, was_shown: true }], "the app did not answer: cancelled");
        // capabilities
        jobs.request(4, req(0), &[], 0, 0);
        assert_eq!((jobs.cancel(4, 0), jobs.suspend(4)), (Err(JobRefusal::NotNow), Err(JobRefusal::NotNow)));
        assert!(buttons(jobs.get(4).unwrap()).is_empty());
        assert_eq!(jobs.cancel(99, 0), Err(JobRefusal::UnknownId));
    }

    // jobsmodel_p.cpp:476-491: the app leaves -> its unfinished jobs fail (a persistent error card)
    #[test]
    fn the_owner_leaving_fails_its_jobs() {
        let mut jobs = Jobs::default();
        jobs.request(1, req(ALL), &[], 0, 0);
        jobs.request(2, req(ALL), &[], 0, 0);
        jobs.request(3, Request { sender: ":1.9".into(), ..req(ALL) }, &[], 0, 0);
        jobs.due(500);
        jobs.terminate(2, Some(0), "", 600, 600);
        assert!(jobs.has_sender(":1.5"));
        assert_eq!(jobs.owner_gone(":1.5", 700, 700), vec![JobEvent::Finished(1)]);
        let j = jobs.get(1).unwrap();
        assert_eq!((j.error, j.error_text.as_str(), summary(j)), (ERR_OWNER_DIED, OWNER_DIED_TEXT, "Job Failed".to_string()));
        assert_eq!(jobs.get(2).unwrap().error, 0, "a finished one is left alone");
        assert!(jobs.get(3).unwrap().running(), "another app's job is left alone");
        assert!(!jobs.has_sender(":1.5"));
    }

    // research 4.6, 6 + M14: the X minimises a running job, closes (keeps) a finished one; clear only finished ones
    #[test]
    fn the_frontend_calls() {
        let mut jobs = Jobs::default();
        jobs.request(1, req(ALL), &[], 0, 0);
        assert_eq!(jobs.dismiss(1), Err(JobRefusal::UnknownId), "not shown yet");
        jobs.due(500);
        jobs.card_shown(1).unwrap();
        jobs.dismiss(1).unwrap();
        let j = jobs.get(1).unwrap();
        assert!(j.minimised && !j.card_eligible() && j.in_history());
        assert_eq!(jobs.clear(1), Err(JobRefusal::NotNow), "a running job is not closable");
        jobs.terminate(1, Some(0), "", 900, 900);
        assert!(jobs.get(1).unwrap().card_eligible(), "finishing brings the card back");
        jobs.card_shown(1).unwrap();
        jobs.card_timeout(1).unwrap();
        let j = jobs.get(1).unwrap();
        assert!(j.expired && !j.card_eligible() && j.in_history() && j.clearable());
        assert_eq!(jobs.clear(1), Ok(vec![JobEvent::Removed { id: 1, was_shown: true }]));
        // PermanentPopups=false: the running card's timer minimises it
        jobs.request(2, req(ALL), &[], 0, 0);
        jobs.due(500);
        assert_eq!(card_timeout_ms(jobs.get(2).unwrap(), 5000, false), Some(5000));
        assert_eq!(card_timeout_ms(jobs.get(2).unwrap(), 5000, true), None, "a running job never times out");
        jobs.card_shown(2).unwrap();
        jobs.card_timeout(2).unwrap();
        assert!(jobs.get(2).unwrap().minimised);
        // the X on a finished one: dismissed, kept (M14)
        jobs.request(3, req(ALL), &[kv("totalFiles", Val::Int(1)), kv("descriptionValue2", s("/home/me/a.txt"))], 0, 0);
        jobs.due(500);
        jobs.terminate(3, Some(0), "", 600, 600);
        jobs.dismiss(3).unwrap();
        assert!(jobs.get(3).unwrap().dismissed && jobs.get(3).unwrap().clearable());
        // Open: the file of a one-file job, and the job goes
        assert_eq!(jobs.open(3), Ok(("file:///home/me/a.txt".to_string(), vec![JobEvent::Removed { id: 3, was_shown: true }])));
        assert_eq!(jobs.open(2), Err(JobRefusal::NotNow), "nothing to open while it runs");
    }

    // notifications.cpp:326-360 and jobsmodel_p.cpp:180-194
    #[test]
    fn the_bells_progress_and_the_job_urls() {
        let mut jobs = Jobs::default();
        assert_eq!(jobs.progress(), (0, 0));
        jobs.request(1, req(ALL), &[kv("percent", Val::Int(20)), kv("destUrl", s("file:///a"))], 0, 0);
        jobs.request(2, req(ALL), &[kv("percent", Val::Int(61))], 0, 0);
        assert_eq!(jobs.progress(), (0, 0), "pending jobs are not counted");
        assert_eq!(jobs.job_urls(), vec!["file:///a".to_string()], "but their URLs are");
        jobs.due(500);
        assert_eq!(jobs.progress(), (2, 40), "the average, rounded down");
        jobs.terminate(1, Some(0), "", 600, 600);
        assert_eq!(jobs.progress(), (1, 61));
        assert!(jobs.job_urls().is_empty());
    }

    // job_p.cpp:168-256, Summary.qml, JobItem.qml
    #[test]
    fn kdes_texts() {
        let mut j = Jobs::default();
        let mk = |j: &mut Jobs, id: u32, props: Vec<(String, Val)>| {
            j.request(id, req(ALL), &props, 0, 0);
            j.get(id).unwrap().clone()
        };
        let home = "/home/me";
        let a = mk(&mut j, 1, vec![kv("totalFiles", Val::Int(5)), kv("processedFiles", Val::Int(2)), kv("destUrl", s("file:///home/me/Docs"))]);
        assert_eq!(text(&a, home), "2 of 5 files to ~/Docs");
        let b = mk(&mut j, 2, vec![kv("totalFiles", Val::Int(1)), kv("descriptionValue1", s("/src/photo%20one.jpg")), kv("descriptionValue2", s("/home/me/Pictures/photo one.jpg"))]);
        assert_eq!(text(&b, home), "photo one.jpg to ~/Pictures", "one file: its name, to the folder of the second value");
        let c = mk(&mut j, 3, vec![kv("destUrl", s("smb://server/share"))]);
        assert_eq!(text(&c, home), "to smb://server/share");
        let d = mk(&mut j, 4, vec![kv("totalItems", Val::Int(4)), kv("processedItems", Val::Int(1))]);
        assert_eq!(text(&d, home), "1 of 4 items");
        let e = mk(&mut j, 5, vec![kv("infoMessage", s("Connecting to server"))]);
        assert_eq!(text(&e, home), "Connecting to server", "the info message wins");
        assert_eq!(summary(&e), "", "no title yet");
        let f = mk(&mut j, 6, vec![kv("title", s("Moving")), kv("percent", Val::Int(40)), kv("totalBytes", Val::Int(3 * 1024 * 1024 * 1024)), kv("processedBytes", Val::Int(1_288_490_189)), kv("speed", Val::Int(16 * 1024 * 1024))]);
        // 1.8 GiB left at 16 MiB/s = 115 s: "2 min" (HeadingButtons.qml rounds)
        assert_eq!(bar_label(&f), "40% \u{b7} 1.2 GiB of 3.0 GiB \u{b7} 16.0 MiB/s \u{b7} 2 min remaining");
        assert_eq!(info(&f).fraction, Some(0.4));
        let n = notification(&f, home);
        assert_eq!((n.app_name.as_str(), n.summary.as_str(), n.expire_timeout, n.urgency), ("Dolphin", "Moving", 0, Urgency::Normal));
        assert_eq!(n.actions.keys(), vec!["suspend", "cancel"]);
        // trash: nothing to open
        let mut t = mk(&mut j, 7, vec![kv("destUrl", s("trash:/"))]);
        t.state = JobState::Stopped;
        assert_eq!(effective_dest_url(&t), None);
        assert_eq!(pretty_url("file:///etc/x", home), "/etc/x");
        assert_eq!(pretty_url("file:///home/me", home), "~");
    }

    // plasmanotifyrc [Jobs] through the cascade
    #[test]
    fn job_settings_from_the_cascade() {
        assert_eq!(JobSettings::from_texts(&[]), JobSettings { in_notifications: true, permanent_popups: true });
        let s = JobSettings::from_texts(&["[Jobs]\nPermanentPopups=false\n".into(), "[Jobs]\nInNotifications=false\n".into()]);
        assert_eq!(s, JobSettings { in_notifications: false, permanent_popups: false });
    }
}
