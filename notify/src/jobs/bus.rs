//! The jobs' D-Bus side (S6): KDE's job server at `/JobViewServer` and one object per job, glued to the pure model
//! in jobs.rs, plus what the frontends see of the jobs.
//!
//! * `/JobViewServer` carries three interfaces, as plasmashell's (jobsmodel_p.cpp:103-171): `org.kde.JobViewServer`
//!   (V1, `requestView(ssi)o`), `org.kde.JobViewServerV2` (`requestView(sia{sv})o`, what KIO uses) and
//!   `org.kde.kuiserver` (`registerService` answers NotSupported as KDE's, `requiresJobTracker` = not
//!   `[Jobs] InNotifications`, `registeredJobContacts` = [], `emitJobUrlsChanged`, the signals `jobUrlsChanged(as)` and
//!   `requiresJobTrackerChanged(b)`). KIO's KDynamicJobTracker introspects this object through the name
//!   `org.kde.kuiserver`, looks for the V2 interface, then asks `requiresJobTracker`; true or an error sends it to
//!   its own progress dialog. The objects are exported whenever we are the server (not in shadow mode); the two bus
//!   names are owned only with `--takeover` (main.rs), so nothing reaches them on the real bus before S8.
//! * Each job is `/io/github/terminus_star/NormandyNotify/jobs/<id>` with `org.kde.JobViewV2` (the setters, `setError`,
//!   `terminate(s)`), `org.kde.JobViewV3` (`update(a{sv})`, `terminate(usa{sv})`) and, as an unverified extra,
//!   `org.kde.JobView` (V2 without `setError`: KDE's old V1 name; no client seen using it, both installed KF6 XMLs
//!   name V2, and Plasma exports only V2 + V3, job_p.cpp:34-36); the
//!   request signals `cancelRequested`, `suspendRequested`, `resumeRequested` are emitted on all three (KIO listens on
//!   V3). The object goes when the job ends (deferred to idle, as KDE unregisters it in `finish`).
//! * The caller's unique name is watched: when it leaves, its unfinished jobs fail (jobs.rs `owner_gone`).
//! * Frontends: a shown job is one more row in `GetNotifications` / `GetHistory` (with the `job_*` keys, see the
//!   XML) and in `Backend::live` / `history`; it is announced with the same `NotificationAdded` / `Updated` /
//!   `Removed` signals. Progress updates are coalesced to one `NotificationUpdated` per job per `FLUSH_MS` (KIO sends one
//!   per event-loop pass); they never touch the history file. The bell reads `JobCount` / `JobPercent`.
//! * `--headless` / `--events` print `JOB SHOW id`, `JOB FINISH id error=n`, `JOB REMOVE id`, `JOB SIGNAL id name`,
//!   `JOB OPEN id`, `JOB REQUEST id v1|v2` (IDs and names only, plan R8).

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Duration;

use gio::prelude::AppLaunchContextExt;
use glib::{prelude::ToVariant, Variant};

use super::{card_timeout_ms, decode_call, info, notification, props_of, val_of, Call, Job, JobEvent, JobRefusal, JobSettings, Jobs, Request};
use crate::control::{CONTROL_IFACE, CONTROL_PATH};
use crate::frontend::{HistoryItem, Live};
use crate::history::{self, PopupTag};
use crate::model::{AppClass, Refusal};
use crate::server::{desktop_entry_value, now_ms, wall_ms, watch_name, Change, Server, Unwatch};

pub const JOBVIEW_NAME: &str = "org.kde.JobViewServer";
pub const KUISERVER_NAME: &str = "org.kde.kuiserver";
pub const SERVER_PATH: &str = "/JobViewServer";
pub const JOB_PATH: &str = "/io/github/terminus_star/NormandyNotify/jobs";
const IFACE_V1: &str = "org.kde.JobViewServer";
const IFACE_V2: &str = "org.kde.JobViewServerV2";
const IFACE_KUI: &str = "org.kde.kuiserver";
const JOB_IFACES: [&str; 3] = ["org.kde.JobView", "org.kde.JobViewV2", "org.kde.JobViewV3"];
/// At most one `NotificationUpdated` per job this often while it reports progress.
pub const FLUSH_MS: u64 = 100;

/// The three server interfaces (shapes from /usr/share/dbus-1/interfaces/kf6_org.kde.JobViewServer.xml and Plasma's
/// org.kde.JobViewServerV2.xml / org.kde.kuiserver.xml).
const SERVER_XML: &str = r#"<node>
  <interface name="org.kde.JobViewServer">
    <method name="requestView">
      <arg name="appName" type="s" direction="in"/>
      <arg name="appIconName" type="s" direction="in"/>
      <arg name="capabilities" type="i" direction="in"/>
      <arg name="trackerPath" type="o" direction="out"/>
    </method>
  </interface>
  <interface name="org.kde.JobViewServerV2">
    <method name="requestView">
      <arg name="desktopEntry" type="s" direction="in"/>
      <arg name="capabilities" type="i" direction="in"/>
      <arg name="hints" type="a{sv}" direction="in"/>
      <arg name="trackerPath" type="o" direction="out"/>
    </method>
  </interface>
  <interface name="org.kde.kuiserver">
    <method name="registerService">
      <arg name="service" type="s" direction="in"/>
      <arg name="objectPath" type="s" direction="in"/>
    </method>
    <method name="emitJobUrlsChanged"/>
    <method name="requiresJobTracker"><arg type="b" direction="out"/></method>
    <method name="registeredJobContacts"><arg type="as" direction="out"/></method>
    <signal name="jobUrlsChanged"><arg type="as"/></signal>
    <signal name="requiresJobTrackerChanged"><arg type="b"/></signal>
  </interface>
</node>"#;

/// One job's object: V2's setters (kf6_org.kde.JobViewV2.xml), V1 the same without `setError`, V3 (Plasma's
/// org.kde.JobViewV3.xml).
const JOB_XML: &str = r#"<node>
  <interface name="org.kde.JobView">
    <method name="terminate"><arg name="errorMessage" type="s" direction="in"/></method>
    <method name="setSuspended"><arg name="suspended" type="b" direction="in"/></method>
    <method name="setTotalAmount"><arg name="amount" type="t" direction="in"/><arg name="unit" type="s" direction="in"/></method>
    <method name="setProcessedAmount"><arg name="amount" type="t" direction="in"/><arg name="unit" type="s" direction="in"/></method>
    <method name="setPercent"><arg name="percent" type="u" direction="in"/></method>
    <method name="setSpeed"><arg name="bytesPerSecond" type="t" direction="in"/></method>
    <method name="setInfoMessage"><arg name="message" type="s" direction="in"/></method>
    <method name="setDescriptionField">
      <arg name="number" type="u" direction="in"/><arg name="name" type="s" direction="in"/><arg name="value" type="s" direction="in"/>
      <arg name="res" type="b" direction="out"/>
    </method>
    <method name="clearDescriptionField"><arg name="number" type="u" direction="in"/></method>
    <method name="setDestUrl"><arg name="destUrl" type="v" direction="in"/></method>
    <signal name="suspendRequested"/>
    <signal name="resumeRequested"/>
    <signal name="cancelRequested"/>
  </interface>
  <interface name="org.kde.JobViewV2">
    <method name="terminate"><arg name="errorMessage" type="s" direction="in"/></method>
    <method name="setSuspended"><arg name="suspended" type="b" direction="in"/></method>
    <method name="setTotalAmount"><arg name="amount" type="t" direction="in"/><arg name="unit" type="s" direction="in"/></method>
    <method name="setProcessedAmount"><arg name="amount" type="t" direction="in"/><arg name="unit" type="s" direction="in"/></method>
    <method name="setPercent"><arg name="percent" type="u" direction="in"/></method>
    <method name="setSpeed"><arg name="bytesPerSecond" type="t" direction="in"/></method>
    <method name="setElapsedTime"><arg name="elapsedTime" type="t" direction="in"/></method>
    <method name="setInfoMessage"><arg name="message" type="s" direction="in"/></method>
    <method name="setDescriptionField">
      <arg name="number" type="u" direction="in"/><arg name="name" type="s" direction="in"/><arg name="value" type="s" direction="in"/>
      <arg name="res" type="b" direction="out"/>
    </method>
    <method name="clearDescriptionField"><arg name="number" type="u" direction="in"/></method>
    <method name="setDestUrl"><arg name="destUrl" type="v" direction="in"/></method>
    <method name="setError"><arg name="errorCode" type="u" direction="in"/></method>
    <signal name="suspendRequested"/>
    <signal name="resumeRequested"/>
    <signal name="cancelRequested"/>
  </interface>
  <interface name="org.kde.JobViewV3">
    <method name="terminate">
      <arg name="errorCode" type="u" direction="in"/><arg name="errorMessage" type="s" direction="in"/><arg name="hints" type="a{sv}" direction="in"/>
    </method>
    <method name="update"><arg name="properties" type="a{sv}" direction="in"/></method>
    <signal name="updateRequested"/>
    <signal name="suspendRequested"/>
    <signal name="resumeRequested"/>
    <signal name="cancelRequested"/>
  </interface>
</node>"#;

/// What the server keeps for the jobs.
pub struct Tracker {
    pub jobs: Jobs,
    pub settings: JobSettings,
    /// The registrations of each job's object.
    objects: HashMap<u32, Vec<gio::RegistrationId>>,
    /// The bus-name watch of each app with unfinished jobs.
    watches: HashMap<String, Unwatch>,
    timer: Option<glib::SourceId>,
    /// Jobs changed since the last flush.
    dirty: BTreeSet<u32>,
    flush_queued: bool,
    /// (JobCount, JobPercent) last announced, and the job URLs.
    announced: (u32, u32),
    urls: Vec<String>,
    /// The home folder, for "~/Documents" in the texts.
    pub home: String,
    /// The server objects are exported (not in shadow mode).
    serving: bool,
}

impl Default for Tracker {
    fn default() -> Self {
        Tracker {
            jobs: Jobs::default(),
            settings: JobSettings::load(),
            objects: HashMap::new(),
            watches: HashMap::new(),
            timer: None,
            dirty: BTreeSet::new(),
            flush_queued: false,
            announced: (0, 0),
            urls: Vec::new(),
            home: std::env::var("HOME").unwrap_or_default(),
            serving: false,
        }
    }
}

/// The object path of job `id`.
pub fn job_path(id: u32) -> String {
    format!("{JOB_PATH}/{id}")
}

/// A job as the history rules see it (they are KDE's popup / history filters, research 3.3): a Normal notification
/// of its desktop entry, never `@other` (notificationfilterproxymodel.cpp:170-178: jobs are exempt).
fn class_of(j: &Job) -> AppClass {
    AppClass { resolved_entry: j.desktop_entry.clone(), configurable: true }
}

fn str_arg(params: &Variant, i: usize) -> String {
    params.try_child_value(i).and_then(|v| v.get::<String>()).unwrap_or_default()
}

impl Server {
    /// Exports `/JobViewServer` (not in shadow mode: plasmashell is the job server there).
    pub(crate) fn jobs_start(self: &Rc<Self>) -> Result<(), glib::Error> {
        let node = gio::DBusNodeInfo::for_xml(SERVER_XML)?;
        for iface in [IFACE_V1, IFACE_V2, IFACE_KUI] {
            let info = node.lookup_interface(iface).expect("interface in SERVER_XML");
            let weak = Rc::downgrade(self);
            let id = self
                .conn
                .register_object(SERVER_PATH, &info)
                .method_call(move |_c, sender, _path, iface, method, params, inv| {
                    if let Some(s) = weak.upgrade() {
                        s.job_server_call(sender.unwrap_or_default(), iface.unwrap_or_default(), method, &params, inv);
                    }
                })
                .build()?;
            self.keep_registration(id);
        }
        self.jobs.borrow_mut().serving = true;
        Ok(())
    }

    fn job_server_call(self: &Rc<Self>, sender: &str, iface: &str, method: &str, params: &Variant, inv: gio::DBusMethodInvocation) {
        match (iface, method) {
            (IFACE_V1, "requestView") => {
                let (app, icon) = (str_arg(params, 0), str_arg(params, 1));
                let caps = params.try_child_value(2).and_then(|v| v.get::<i32>()).unwrap_or(0);
                // jobsmodel_p.cpp:211-240: V1 sends only a name; try it (and "org.kde." + it) as a desktop entry.
                let found = [app.clone(), format!("org.kde.{app}")].into_iter().find_map(|e| history::desktop_service(&e).map(|(name, _)| name));
                let r = match found {
                    Some(entry) => Request {
                        app_name: desktop_entry_value(&entry, "Name").unwrap_or_else(|| app.clone()),
                        app_icon: desktop_entry_value(&entry, "Icon").unwrap_or(icon),
                        desktop_entry: entry,
                        ..Request::default()
                    },
                    None => Request { app_name: app, app_icon: icon, ..Request::default() },
                };
                self.job_request(sender, Request { capabilities: caps, ..r }, Vec::new(), "v1", inv);
            }
            (IFACE_V2, "requestView") => {
                let entry = str_arg(params, 0);
                let caps = params.try_child_value(1).and_then(|v| v.get::<i32>()).unwrap_or(0);
                let hints = params.try_child_value(2).map(|d| props_of(&d)).unwrap_or_default();
                let hint = |k: &str| hints.iter().find(|(key, _)| key == k).and_then(|(_, v)| if let super::Val::Str(s) = v { Some(s.clone()) } else { None }).filter(|s| !s.is_empty());
                // jobsmodel_p.cpp:253-288: the hints' names, else the desktop file's, else the process name.
                let app_name = hint("application-display-name")
                    .or_else(|| desktop_entry_value(&entry, "Name"))
                    .or_else(|| self.sender_process(sender))
                    .unwrap_or_default();
                let app_icon = hint("application-icon-name").or_else(|| desktop_entry_value(&entry, "Icon")).unwrap_or_default();
                let r = Request { desktop_entry: entry, app_name, app_icon, capabilities: caps, ..Request::default() };
                self.job_request(sender, r, hints, "v2", inv);
            }
            (IFACE_KUI, "registerService") => {
                // jobsmodel_p.cpp:173-178
                inv.return_dbus_error("org.freedesktop.DBus.Error.NotSupported", "kuiserver proxying capabilities are deprecated and defunct.");
            }
            (IFACE_KUI, "emitJobUrlsChanged") => {
                inv.return_value(None);
                let urls = self.jobs.borrow().jobs.job_urls();
                self.kui_signal("jobUrlsChanged", (urls,).to_variant());
            }
            (IFACE_KUI, "requiresJobTracker") => {
                let requires = !self.jobs.borrow().settings.in_notifications;
                inv.return_value(Some(&(requires,).to_variant()));
            }
            (IFACE_KUI, "registeredJobContacts") => inv.return_value(Some(&(Vec::<String>::new(),).to_variant())),
            _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method"),
        }
    }

    /// The process name of a bus client (`server.rs process_name`).
    fn sender_process(&self, sender: &str) -> Option<String> {
        let reply = self
            .conn
            .call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "GetConnectionUnixProcessID",
                Some(&(sender,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                gio::Cancellable::NONE,
            )
            .ok()?;
        let pid = reply.child_value(0).get::<u32>()?;
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        Some(comm.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn job_request(self: &Rc<Self>, sender: &str, r: Request, hints: Vec<(String, super::Val)>, version: &str, inv: gio::DBusMethodInvocation) {
        let id = self.store.borrow_mut().reserve_id();
        let path = job_path(id);
        if let Err(e) = self.export_job(id, &path) {
            self.store.borrow_mut().release_id(id);
            inv.return_dbus_error("org.freedesktop.DBus.Error.Failed", &format!("could not export the job: {e}"));
            return;
        }
        let Ok(op) = glib::variant::ObjectPath::try_from(path) else {
            inv.return_dbus_error("org.freedesktop.DBus.Error.Failed", "bad object path");
            return;
        };
        inv.return_value(Some(&(op,).to_variant()));
        if self.cfg.headless {
            println!("JOB REQUEST {id} {version}");
        }
        let events = self.jobs.borrow_mut().jobs.request(id, Request { sender: sender.to_string(), ..r }, &hints, now_ms(), wall_ms());
        self.watch_job_owner(sender);
        self.jobs_apply(events);
    }

    fn export_job(self: &Rc<Self>, id: u32, path: &str) -> Result<(), glib::Error> {
        let node = gio::DBusNodeInfo::for_xml(JOB_XML)?;
        let mut ids = Vec::new();
        for iface in JOB_IFACES {
            let info = node.lookup_interface(iface).expect("interface in JOB_XML");
            let weak = Rc::downgrade(self);
            let reg = self
                .conn
                .register_object(path, &info)
                .method_call(move |_c, _sender, _path, _iface, method, params, inv| {
                    if let Some(s) = weak.upgrade() {
                        s.job_object_call(id, method, &params, inv);
                    }
                })
                .build();
            match reg {
                Ok(r) => ids.push(r),
                Err(e) => {
                    for r in ids {
                        let _ = self.conn.unregister_object(r);
                    }
                    return Err(e);
                }
            }
        }
        self.jobs.borrow_mut().objects.insert(id, ids);
        Ok(())
    }

    fn job_object_call(self: &Rc<Self>, id: u32, method: &str, params: &Variant, inv: gio::DBusMethodInvocation) {
        let call = if method == "update" {
            Some(Call::Update(params.try_child_value(0).map(|d| props_of(&d)).unwrap_or_default()))
        } else {
            // the arguments in order; V3's terminate ends with a dictionary (reserved hints), which `val_of` skips
            let args: Vec<super::Val> = (0..params.n_children()).filter_map(|i| val_of(&params.child_value(i))).collect();
            decode_call(method, &args)
        };
        let Some(call) = call else {
            inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method");
            return;
        };
        // job_p.cpp:395-411: setDescriptionField answers false.
        if method == "setDescriptionField" {
            inv.return_value(Some(&(false,).to_variant()));
        } else {
            inv.return_value(None);
        }
        let events = self.jobs.borrow_mut().jobs.call(id, call, now_ms(), wall_ms());
        self.jobs_apply(events);
    }

    /// The app's unique name is watched while it has unfinished jobs; when it leaves they fail.
    fn watch_job_owner(self: &Rc<Self>, sender: &str) {
        if sender.is_empty() || self.jobs.borrow().watches.contains_key(sender) {
            return;
        }
        let weak = Rc::downgrade(self);
        let unwatch = watch_name(&self.conn, sender, move |name| {
            let Some(s) = weak.upgrade() else { return };
            let events = s.jobs.borrow_mut().jobs.owner_gone(name, now_ms(), wall_ms());
            s.jobs_apply(events);
        });
        self.jobs.borrow_mut().watches.insert(sender.to_string(), unwatch);
    }

    /// Carries out what the model decided, in order; then the timer, the bell's numbers and the job URLs.
    pub(crate) fn jobs_apply(self: &Rc<Self>, events: Vec<JobEvent>) {
        // (also with no events: an update of a job not shown yet can still change the job URLs)
        let mut touched = false;
        for event in events {
            match event {
                JobEvent::Shown(id) => {
                    self.say_job(format!("JOB SHOW {id}"));
                    self.control_signal("NotificationAdded", (id,).to_variant());
                    touched = true;
                }
                JobEvent::Changed(id) => {
                    self.jobs.borrow_mut().dirty.insert(id);
                    self.queue_job_flush();
                }
                JobEvent::Finished(id) => {
                    let error = self.jobs.borrow().jobs.get(id).map_or(0, |j| j.error);
                    self.say_job(format!("JOB FINISH {id} error={error}"));
                    self.jobs.borrow_mut().dirty.remove(&id);
                    self.drop_job_object(id);
                    self.control_signal("NotificationUpdated", (id,).to_variant());
                    touched = true;
                }
                JobEvent::Removed { id, was_shown } => {
                    self.say_job(format!("JOB REMOVE {id}"));
                    self.jobs.borrow_mut().dirty.remove(&id);
                    self.drop_job_object(id);
                    self.store.borrow_mut().release_id(id);
                    if was_shown {
                        self.control_signal("NotificationRemoved", (id, 0u32).to_variant());
                    }
                    touched = true;
                }
                JobEvent::Signal { id, name } => {
                    self.say_job(format!("JOB SIGNAL {id} {name}"));
                    let path = job_path(id);
                    for iface in JOB_IFACES {
                        if let Err(e) = self.conn.emit_signal(None, &path, iface, name, None) {
                            eprintln!("normandy-notify: could not send {name}: {e}");
                        }
                    }
                }
            }
        }
        // apps with no unfinished job left are not watched any more (outside the watcher's own callback)
        let idle: Vec<String> = {
            let t = self.jobs.borrow();
            t.watches.keys().filter(|s| !t.jobs.has_sender(s)).cloned().collect()
        };
        if !idle.is_empty() {
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                let Some(s) = weak.upgrade() else { return };
                for name in idle {
                    // the app may have asked for a new job in between: then it stays watched
                    if s.jobs.borrow().jobs.has_sender(&name) {
                        continue;
                    }
                    let unwatch = s.jobs.borrow_mut().watches.remove(&name);
                    if let Some(unwatch) = unwatch {
                        unwatch();
                    }
                }
            });
        }
        self.jobs_reschedule();
        self.jobs_announce();
        if touched {
            // the clear-all count (expired jobs count there); the history file itself never holds jobs
            self.touch();
        }
    }

    fn say_job(&self, line: String) {
        if self.cfg.headless {
            println!("{line}");
        }
    }

    /// The job's object goes, on the next idle (not from inside one of its own calls).
    fn drop_job_object(self: &Rc<Self>, id: u32) {
        let Some(regs) = self.jobs.borrow_mut().objects.remove(&id) else { return };
        let conn = self.conn.clone();
        glib::idle_add_local_once(move || {
            for r in regs {
                let _ = conn.unregister_object(r);
            }
        });
    }

    fn queue_job_flush(self: &Rc<Self>) {
        if std::mem::replace(&mut self.jobs.borrow_mut().flush_queued, true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(FLUSH_MS), move || {
            let Some(s) = weak.upgrade() else { return };
            let ids: Vec<u32> = {
                let mut t = s.jobs.borrow_mut();
                t.flush_queued = false;
                std::mem::take(&mut t.dirty).into_iter().filter(|id| t.jobs.get(*id).is_some_and(|j| j.shown)).collect()
            };
            for id in ids {
                s.control_signal("NotificationUpdated", (id,).to_variant());
            }
            s.jobs_announce();
        });
    }

    /// One timer for the model's next deadline (a delayed show or a forced cancel).
    fn jobs_reschedule(self: &Rc<Self>) {
        if let Some(old) = self.jobs.borrow_mut().timer.take() {
            old.remove();
        }
        let Some(deadline) = self.jobs.borrow().jobs.next_deadline() else { return };
        let weak = Rc::downgrade(self);
        let wait = Duration::from_millis(deadline.saturating_sub(now_ms()));
        let source = glib::timeout_add_local_once(wait, move || {
            let Some(s) = weak.upgrade() else { return };
            s.jobs.borrow_mut().timer = None;
            let events = s.jobs.borrow_mut().jobs.due(now_ms());
            s.jobs_apply(events);
            s.jobs_reschedule();
        });
        self.jobs.borrow_mut().timer = Some(source);
    }

    /// `JobCount` / `JobPercent` (PropertiesChanged on our control object) and kuiserver's `jobUrlsChanged`, each
    /// only on a change.
    fn jobs_announce(&self) {
        let (now, was, urls, urls_changed) = {
            let mut t = self.jobs.borrow_mut();
            let now = if t.settings.in_notifications { t.jobs.progress() } else { (0, 0) };
            let was = std::mem::replace(&mut t.announced, now);
            let urls = t.jobs.job_urls();
            let urls_changed = urls != t.urls;
            if urls_changed {
                t.urls = urls.clone();
            }
            (now, was, urls, urls_changed)
        };
        if now != was {
            let mut changed: HashMap<String, Variant> = HashMap::new();
            if now.0 != was.0 {
                changed.insert("JobCount".into(), now.0.to_variant());
            }
            if now.1 != was.1 {
                changed.insert("JobPercent".into(), now.1.to_variant());
            }
            let args = (CONTROL_IFACE, changed, Vec::<String>::new()).to_variant();
            let _ = self.conn.emit_signal(None, CONTROL_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
        }
        if urls_changed {
            self.kui_signal("jobUrlsChanged", (urls,).to_variant());
        }
    }

    fn kui_signal(&self, name: &str, args: Variant) {
        if !self.jobs.borrow().serving {
            return;
        }
        if let Err(e) = self.conn.emit_signal(None, SERVER_PATH, IFACE_KUI, name, Some(&args)) {
            eprintln!("normandy-notify: could not send {name}: {e}");
        }
    }

    /// plasmanotifyrc changed: `[Jobs]` again; `requiresJobTrackerChanged` when `InNotifications` flipped.
    pub(crate) fn jobs_config_reload(self: &Rc<Self>) {
        let new = JobSettings::load();
        let old = std::mem::replace(&mut self.jobs.borrow_mut().settings, new);
        if old.in_notifications != new.in_notifications {
            self.kui_signal("requiresJobTrackerChanged", (!new.in_notifications,).to_variant());
        }
        if old != new {
            self.jobs_announce();
            self.tell(Change::Dnd);
        }
    }

    // ---- what the frontends see ----

    pub fn is_job(&self, id: u32) -> bool {
        self.jobs.borrow().jobs.get(id).is_some()
    }

    /// (`JobCount`, `JobPercent`): the shown unfinished jobs and their average percentage (0, 0 while
    /// `[Jobs] InNotifications` is off).
    pub fn job_progress(&self) -> (u32, u32) {
        let t = self.jobs.borrow();
        if t.settings.in_notifications {
            t.jobs.progress()
        } else {
            (0, 0)
        }
    }

    /// May a card show this job: shown, not minimised / closed / expired, and KDE's popup filter lets it through
    /// (its app's `ShowPopups`, and in do-not-disturb only whitelisted apps: a job is Normal urgency).
    fn job_popup_ok(&self, j: &Job) -> bool {
        let t = self.jobs.borrow();
        t.settings.in_notifications
            && j.card_eligible()
            && self.rules.borrow().shows_popup_in(&notification(j, &t.home), &class_of(j), PopupTag { added_during_dnd: false, on_card: j.on_card }, self.popup_dnd())
    }

    /// Does the history list this job (every shown job, unless its app is off the history by `ShowInHistory`).
    fn job_history_ok(&self, j: &Job) -> bool {
        let t = self.jobs.borrow();
        t.settings.in_notifications && j.in_history() && self.rules.borrow().shows(&notification(j, &t.home), &class_of(j), false)
    }

    fn job_list(&self, keep: impl Fn(&Job) -> bool) -> Vec<Job> {
        let all: Vec<Job> = self.jobs.borrow().jobs.all().to_vec();
        all.into_iter().filter(|j| keep(j)).collect()
    }

    /// The jobs a popup frontend shows (`Backend::live`).
    pub fn job_lives(&self) -> Vec<Live> {
        let (home, permanent) = {
            let t = self.jobs.borrow();
            (t.home.clone(), t.settings.permanent_popups)
        };
        self.job_list(|j| self.job_popup_ok(j))
            .iter()
            .map(|j| Live {
                id: j.id,
                n: notification(j, &home),
                created_ms: j.created_ms,
                updated_ms: j.finished_ms,
                card_timeout_ms: card_timeout_ms(j, self.cfg.popup_timeout_ms, permanent),
                job: Some(info(j)),
            })
            .collect()
    }

    /// The jobs the history shows (`Backend::history`).
    pub fn job_history(&self) -> Vec<HistoryItem> {
        let home = self.jobs.borrow().home.clone();
        self.job_list(|j| self.job_history_ok(j))
            .iter()
            .map(|j| HistoryItem {
                id: j.id,
                n: notification(j, &home),
                wall_ms: j.wall_ms,
                updated_wall_ms: j.finished_wall_ms,
                expired: j.expired,
                dismissed: j.dismissed,
                // jobsmodel.cpp:146: jobs are always read
                read: true,
                resolved_entry: j.desktop_entry.clone(),
                configurable: false,
                job_running: j.running(),
                job: Some(info(j)),
            })
            .collect()
    }

    /// The finished jobs `ClearAll` removes (expired or closed), optionally only of one app.
    pub(crate) fn job_clearable(&self, app: Option<&str>) -> Vec<u32> {
        self.jobs
            .borrow()
            .jobs
            .all()
            .iter()
            .filter(|j| j.clearable() && app.is_none_or(|a| !a.is_empty() && (j.desktop_entry == a || j.app_name == a)))
            .map(|j| j.id)
            .collect()
    }

    /// A job's row of `GetNotifications` / `GetHistory`: the notification keys (its app, KDE's title and text, the
    /// buttons as actions) plus the `job_*` keys (dbus/io.github.terminus_star.NormandyNotify.xml).
    pub(crate) fn job_dict(&self, id: u32) -> Option<HashMap<String, Variant>> {
        let (j, n, card) = {
            let t = self.jobs.borrow();
            let j = t.jobs.get(id)?.clone();
            let n = notification(&j, &t.home);
            let card = card_timeout_ms(&j, self.cfg.popup_timeout_ms, t.settings.permanent_popups);
            (j, n, card)
        };
        let j = &j;
        let mut d: HashMap<String, Variant> = HashMap::new();
        let mut put = |k: &str, v: Variant| {
            d.insert(k.to_string(), v);
        };
        let actions: Vec<String> = n.actions.buttons.iter().flat_map(|(k, l)| [k.clone(), l.clone()]).collect();
        let state = match (j.state, j.error) {
            (super::JobState::Running, _) => "running",
            (super::JobState::Suspended, _) => "suspended",
            (super::JobState::Stopped, 0) => "finished",
            (super::JobState::Stopped, _) => "failed",
        };
        let d0 = &j.data;
        put("id", j.id.to_variant());
        put("app_name", n.app_name.to_variant());
        put("app_icon", n.app_icon.to_variant());
        put("desktop_entry", j.desktop_entry.to_variant());
        put("resolved_entry", j.desktop_entry.to_variant());
        put("origin_name", "".to_variant());
        put("notifyrc_name", "".to_variant());
        put("event_id", "".to_variant());
        put("category", "".to_variant());
        put("summary", n.summary.to_variant());
        put("body", n.body.to_variant());
        put("raw_body", n.raw_body.to_variant());
        put("urgency", 1u8.to_variant());
        put("timeout", n.expire_timeout.to_variant());
        put("card_timeout", (card.unwrap_or(0) as i32).to_variant());
        put("created", (j.wall_ms as i64).to_variant());
        put("updated", (j.finished_wall_ms.unwrap_or(0) as i64).to_variant());
        put("expired", (if j.expired { "soft" } else { "" }).to_variant());
        put("dismissed", j.dismissed.to_variant());
        put("read", true.to_variant());
        put("added_during_dnd", false.to_variant());
        put("resident", false.to_variant());
        put("transient", j.transient.to_variant());
        put("actions", actions.to_variant());
        put("urls", Vec::<String>::new().to_variant());
        put("in_history", self.job_history_ok(j).to_variant());
        put("configurable", false.to_variant());
        put("job_state", state.to_variant());
        put("job_error", j.error.to_variant());
        put("job_error_text", j.error_text.to_variant());
        put("job_title", d0.title.to_variant());
        put("job_info_message", d0.info_message.to_variant());
        put("job_minimised", j.minimised.to_variant());
        put("job_killable", j.killable.to_variant());
        put("job_suspendable", j.suspendable.to_variant());
        put("percent", d0.percent.to_variant());
        put("processed_bytes", d0.processed.bytes.to_variant());
        put("processed_files", d0.processed.files.to_variant());
        put("processed_dirs", d0.processed.dirs.to_variant());
        put("processed_items", d0.processed.items.to_variant());
        put("total_bytes", d0.total.bytes.to_variant());
        put("total_files", d0.total.files.to_variant());
        put("total_dirs", d0.total.dirs.to_variant());
        put("total_items", d0.total.items.to_variant());
        put("speed", d0.speed.to_variant());
        put("elapsed_ms", d0.elapsed_ms.to_variant());
        put("dest_url", d0.dest_url.to_variant());
        put("effective_dest_url", super::effective_dest_url(j).unwrap_or_default().to_variant());
        put("description_label1", d0.label1.to_variant());
        put("description_value1", d0.value1.to_variant());
        put("description_label2", d0.label2.to_variant());
        put("description_value2", d0.value2.to_variant());
        put("progress_label", super::bar_label(j).to_variant());
        Some(d)
    }

    /// The dictionaries of the jobs `GetNotifications` / `GetHistory` list.
    pub(crate) fn job_dicts(&self, history: bool) -> Vec<HashMap<String, Variant>> {
        let ids: Vec<u32> = self.job_list(|j| if history { self.job_history_ok(j) } else { self.job_popup_ok(j) }).iter().map(|j| j.id).collect();
        ids.into_iter().filter_map(|id| self.job_dict(id)).collect()
    }

    /// One line per job for `Dump` (state only, no texts).
    pub(crate) fn jobs_dump(&self) -> String {
        let t = self.jobs.borrow();
        let mut out = format!(
            "jobs={} serving={} in_notifications={} permanent_popups={} watched_apps={}\n",
            t.jobs.all().len(),
            t.serving,
            t.settings.in_notifications,
            t.settings.permanent_popups,
            t.watches.len()
        );
        for j in t.jobs.all() {
            out.push_str(&format!(
                "job id={} state={:?} error={} percent={} shown={} on_card={} minimised={} expired={} dismissed={} killable={} suspendable={} transient={} immediate={} buttons={}\n",
                j.id,
                j.state,
                j.error,
                j.data.percent,
                j.shown,
                j.on_card,
                j.minimised,
                j.expired,
                j.dismissed,
                j.killable,
                j.suspendable,
                j.transient,
                j.immediate,
                super::buttons(j).iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(",")
            ));
        }
        out
    }

    // ---- the frontend's calls on a job (server.rs routes a job's ID here) ----

    fn job_result(self: &Rc<Self>, r: Result<Vec<JobEvent>, JobRefusal>) -> Result<(), Refusal> {
        match r {
            Ok(events) => {
                self.jobs_apply(events);
                Ok(())
            }
            Err(JobRefusal::UnknownId) => Err(Refusal::UnknownId),
            Err(JobRefusal::NotNow) => Err(Refusal::NotNow),
        }
    }

    /// `JobCancel(u)`: asks the app; forced as cancelled after 2 s.
    pub fn job_cancel(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        let r = self.jobs.borrow_mut().jobs.cancel(id, now_ms());
        self.job_result(r)
    }

    /// `JobSuspend(u)` (Pause): asks the app.
    pub fn job_suspend(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        let r = self.jobs.borrow_mut().jobs.suspend(id);
        self.job_result(r)
    }

    /// `JobResume(u)`: asks the app.
    pub fn job_resume(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        let r = self.jobs.borrow_mut().jobs.resume(id);
        self.job_result(r)
    }

    /// A job's button (`InvokeAction(id, key, token)`): suspend / resume / cancel, or open (the result is opened with
    /// its default app, the token handed to it through the launch environment; headless runs only print it).
    pub(crate) fn job_invoke(self: &Rc<Self>, id: u32, key: &str, token: &str) -> Result<(), Refusal> {
        match key {
            super::KEY_SUSPEND => self.job_suspend(id),
            super::KEY_RESUME => self.job_resume(id),
            super::KEY_CANCEL => self.job_cancel(id),
            super::KEY_OPEN => {
                let r = self.jobs.borrow_mut().jobs.open(id);
                let (url, events) = match r {
                    Ok(x) => x,
                    Err(JobRefusal::UnknownId) => return Err(Refusal::UnknownId),
                    Err(JobRefusal::NotNow) => return Err(Refusal::UnknownAction),
                };
                self.say_job(format!("JOB OPEN {id}"));
                if !self.cfg.headless {
                    let ctx = gio::AppLaunchContext::new();
                    if !token.is_empty() {
                        ctx.setenv("XDG_ACTIVATION_TOKEN", token);
                        ctx.setenv("DESKTOP_STARTUP_ID", token);
                    }
                    // The opened app is the user's, not tied to our lifetime (as the file chips, cards.rs).
                    if let Err(e) = gio::AppInfo::launch_default_for_uri(&url, Some(&ctx)) {
                        eprintln!("normandy-notify: could not open a job's result: {}", e.message());
                    }
                }
                self.jobs_apply(events);
                Ok(())
            }
            _ => Err(Refusal::UnknownAction),
        }
    }

    pub(crate) fn job_dismiss(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        let r = self.jobs.borrow_mut().jobs.dismiss(id);
        self.job_result(r)?;
        // a finished job closed with the X is now clearable: ExpiredCount changes
        self.touch();
        Ok(())
    }

    pub(crate) fn job_card_shown(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        let r = self.jobs.borrow_mut().jobs.card_shown(id).map(|_| Vec::new());
        self.job_result(r)
    }

    pub(crate) fn job_card_gone(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        let r = self.jobs.borrow_mut().jobs.card_gone(id).map(|_| Vec::new());
        self.job_result(r)
    }

    pub(crate) fn job_card_timeout(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        let r = self.jobs.borrow_mut().jobs.card_timeout(id);
        self.job_result(r)?;
        // a finished job whose card timed out is now clearable: ExpiredCount changes
        self.touch();
        Ok(())
    }

    /// Clear on a job: finished ones go; a running one is not closable and stays (no error: a group's Clear lists it).
    pub(crate) fn job_clear(self: &Rc<Self>, id: u32) {
        let r = self.jobs.borrow_mut().jobs.clear(id);
        if let Ok(events) = r {
            self.jobs_apply(events);
        }
    }
}
