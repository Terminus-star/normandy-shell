//! The D-Bus side: `org.freedesktop.Notifications` and KDE's `org.kde.NotificationManager.InvokeAction` at
//! `/org/freedesktop/Notifications`, exported with gio. It turns calls into model.rs operations, sends the events
//! they return as signals (and, with `--headless`, one stdout line each), and owns the only real timers: the store's
//! safety timers (research 3.2). There is no card timer here; the cards (S3, cards.rs) own that (research 4.3).
//!
//! Frontends (S3): the methods under "the frontend's calls" are what a popup frontend does (close, invoke, the
//! card / safety-timer hand-over, mark read). The control interface's public methods of the same names call them, and
//! so does our own in-process card frontend through `frontend::Backend`; `subscribe` delivers exactly the control
//! interface's change signals in process. So the in-process cards and an out-of-process frontend see one interface.
//!
//! In shadow mode (plan S2, `Config::shadow`) the fdo object is NOT exported and nothing is ever sent on
//! `/org/freedesktop/Notifications`: plasmashell is the server, watcher.rs feeds the store, and only our own control
//! object (control.rs) speaks. Both modes keep the history file (history.rs) and the bell's counts.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};
use std::time::Duration;

use glib::{prelude::ToVariant, Variant};

use crate::control::{CONTROL_IFACE, CONTROL_PATH};
use crate::dnd;
use crate::history::{self, HistoryFile, PopupDnd, Record, Rules};
use crate::jobs;
use crate::model::{Entry, Event, Refusal, Store, ERROR_EXCESS};
use crate::settings::Settings;
use crate::spec::{self, NotifyInput};

pub const FDO_NAME: &str = "org.freedesktop.Notifications";
pub const FDO_PATH: &str = "/org/freedesktop/Notifications";
pub const FDO_IFACE: &str = "org.freedesktop.Notifications";
pub const KDE_MANAGER_IFACE: &str = "org.kde.NotificationManager";

/// research 1.6, plan F7: Plasma's list, advertised from the start because KNotification caches it per process. Since
/// 2026-11-24 `body-hyperlinks` is advertised again (the card and the history panel open body links); `sound` was left out
/// then (not built, so KNotification apps played their own event sounds) and is back since 2026-11-29 (owner): a card plays
/// its sound hints (`sound.rs`), so apps now send them to us. `inline-reply` and `x-kde-urls` are built since S4.
pub const CAPABILITIES: &[&str] = &[
    "body",
    "body-hyperlinks",
    "body-markup",
    "body-images",
    "icon-static",
    "actions",
    "persistence",
    "inline-reply",
    "sound",
    "x-kde-urls",
    "x-kde-origin-name",
    "x-kde-display-appname",
    "inhibitions",
];

/// With `--takeover`, the do-not-queue lock name owned before `org.freedesktop.Notifications` (plan 8.3, S8): a second
/// copy fails here, so two copies can never race for the fdo names.
pub const GUARD_NAME: &str = "io.github.terminus_star.NormandyNotifyService";

/// The names this run owns, in request order: the guard name first with `--takeover` (and never in shadow mode), then
/// the main name, then KDE's job names, then the control name (`[Service] Name`, default `io.github.terminus_star.NormandyNotify`)
/// that the bell, the panel and the tab bar's KWin script address. Pure, so the order is unit-tested.
pub fn names_to_own(bus_name: &str, takeover: bool, shadow: bool, control_name: &str) -> Vec<String> {
    let full = takeover && !shadow;
    let mut names: Vec<String> = Vec::new();
    if full {
        names.push(GUARD_NAME.to_string());
    }
    if !names.iter().any(|n| n == bus_name) {
        names.push(bus_name.to_string());
    }
    if full {
        for name in [jobs::bus::JOBVIEW_NAME, jobs::bus::KUISERVER_NAME, control_name] {
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// research 1.6 (interface shape, written from the spec and the method list; not KDE's XML file).
const FDO_XML: &str = r#"<node>
  <interface name="org.freedesktop.Notifications">
    <method name="Notify">
      <arg type="s" name="app_name" direction="in"/>
      <arg type="u" name="replaces_id" direction="in"/>
      <arg type="s" name="app_icon" direction="in"/>
      <arg type="s" name="summary" direction="in"/>
      <arg type="s" name="body" direction="in"/>
      <arg type="as" name="actions" direction="in"/>
      <arg type="a{sv}" name="hints" direction="in"/>
      <arg type="i" name="expire_timeout" direction="in"/>
      <arg type="u" name="id" direction="out"/>
    </method>
    <method name="CloseNotification"><arg type="u" name="id" direction="in"/></method>
    <method name="GetCapabilities"><arg type="as" name="capabilities" direction="out"/></method>
    <method name="GetServerInformation">
      <arg type="s" name="name" direction="out"/>
      <arg type="s" name="vendor" direction="out"/>
      <arg type="s" name="version" direction="out"/>
      <arg type="s" name="spec_version" direction="out"/>
    </method>
    <method name="Inhibit">
      <arg type="s" name="desktop_entry" direction="in"/>
      <arg type="s" name="reason" direction="in"/>
      <arg type="a{sv}" name="hints" direction="in"/>
      <arg type="u" name="cookie" direction="out"/>
    </method>
    <method name="UnInhibit"><arg type="u" name="cookie" direction="in"/></method>
    <property name="Inhibited" type="b" access="read"/>
    <signal name="NotificationClosed"><arg type="u" name="id"/><arg type="u" name="reason"/></signal>
    <signal name="ActionInvoked"><arg type="u" name="id"/><arg type="s" name="action_key"/></signal>
    <signal name="ActivationToken"><arg type="u" name="id"/><arg type="s" name="activation_token"/></signal>
    <signal name="NotificationReplied"><arg type="u" name="id"/><arg type="s" name="text"/></signal>
  </interface>
  <interface name="org.kde.NotificationManager">
    <method name="InvokeAction">
      <arg type="u" name="id" direction="in"/>
      <arg type="s" name="action_key" direction="in"/>
    </method>
  </interface>
</node>"#;

pub struct Config {
    /// The default card timeout: `[Cards] Timeout` in notify.conf, else `[Notifications] PopupTimeout` (plan F9).
    /// Used by the card-timeout rule (`card_timeout_ms`) shown in `Dump` and given to frontends.
    pub popup_timeout_ms: u32,
    /// Print one line per event on stdout (`--headless`, or `--events` with the cards; tests and demos only; plan
    /// R8: IDs and keys, never message text).
    pub headless: bool,
    /// Register the test-only control methods (NORMANDY_NOTIFY_TEST).
    pub test_methods: bool,
    /// Shadow mode: no fdo object, no fdo signals (plasmashell is the server; watcher.rs observes it).
    pub shadow: bool,
    /// notify.conf (settings.rs): the history file and the store's limits.
    pub settings: Settings,
}

/// Stops one bus-name watch. (gio 0.22's `bus_watch_name_on_connection` returns a `WatcherId` that the crate does
/// not export under a usable name, so the call that ends the watch is kept instead.)
pub(crate) type Unwatch = Box<dyn FnOnce()>;

pub(crate) fn watch_name(conn: &gio::DBusConnection, name: &str, vanished: impl Fn(&str) + 'static) -> Unwatch {
    let id = gio::bus_watch_name_on_connection(conn, name, gio::BusNameWatcherFlags::NONE, |_, _, _| {}, move |_, n| vanished(n));
    Box::new(move || gio::bus_unwatch_name(id))
}

/// What an in-process frontend is told: the control interface's change signals (`NotificationAdded`,
/// `NotificationUpdated`, `NotificationRemoved`, `HistoryToggleRequested`), delivered from the same place they are
/// emitted, plus `Windows` when `UpdateWindows` brought a new fullscreen report, `HistoryPanel` when a history
/// frontend reported its panel opened or closed (`HistoryShown`, the `HistoryPanel` property), and `Dnd` when
/// do-not-disturb changed (the `Dnd*` properties) or plasmanotifyrc's rules were read again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Added(u32),
    Updated(u32),
    Removed(u32),
    Windows,
    /// `ToggleHistory(output)` or `ToggleHistoryWithToken(output, token)` was called (token "" when none).
    ToggleHistory { output: String, token: String },
    HistoryPanel,
    Dnd,
    /// The bell's numbers may have changed without an entry changing: "last read" moved, or the jobs' progress (the
    /// engine's `LastReadChanged` / `JobProgressChanged`; only the D-Bus backend sends it).
    Counts,
}

/// An in-process frontend's callback (`Server::subscribe`).
type Listener = Box<dyn Fn(Change)>;

/// One app-side inhibition (research 1.7).
pub(crate) struct Inhibition {
    /// The caller's unique bus name: its cookies go when it leaves the bus.
    pub sender: String,
    pub name: String,
    /// The `reason` argument as sent (Plasma shows "While <name> is active (<reason>)").
    pub reason: String,
    /// Sent by xdg-desktop-portal-kde for a screencast (dnd.rs: `sharing`).
    pub sharing: bool,
}

pub struct Server {
    pub(crate) conn: gio::DBusConnection,
    pub(crate) cfg: Config,
    pub(crate) store: RefCell<Store>,
    timers: RefCell<HashMap<u32, glib::SourceId>>,
    sender_watches: RefCell<HashMap<String, Unwatch>>,
    pub(crate) inhibitions: RefCell<BTreeMap<u32, Inhibition>>,
    inhibit_watches: RefCell<HashMap<String, Unwatch>>,
    next_cookie: Cell<u32>,
    registrations: RefCell<Vec<gio::RegistrationId>>,
    /// KDE's history rules from the plasmanotifyrc cascade (read at start; S5 watches the file).
    pub(crate) rules: RefCell<Rules>,
    /// Wall-clock "last read" (research 4.10, 4.12), Unix ms; saved in the history file.
    pub(crate) last_read_ms: Cell<u64>,
    /// A history save is queued on the main loop (several changes in one burst are written once).
    save_queued: Cell<bool>,
    /// The history file could not be read (unreadable, or not ours): it is then never overwritten in this run.
    history_blocked: Cell<bool>,
    /// The (UnreadCount, ExpiredCount) last announced, so PropertiesChanged is sent only on a change.
    announced: Cell<(u32, u32)>,
    /// Shadow mode: plasmashell's `Inhibited` (its overall do-not-disturb flag, research 1.7), kept by watcher.rs.
    pub(crate) shadow_inhibited: Cell<bool>,
    /// In-process frontends (`subscribe`): called with every change signal. They must not call back into the server
    /// from inside the call (the cards only queue a sync on the main loop).
    frontends: RefCell<Vec<Listener>>,
    /// The outputs (connector names) with a fullscreen window on the current desktop, from the last `UpdateWindows`
    /// (common/src/kwin_report.rs format). Empty until a report arrives.
    fullscreen_outputs: RefCell<Vec<String>>,
    /// The history panel a frontend reported open (`HistoryShown`): its output and width in logical px. Popups move
    /// out of its way (plan section 6, research 4.2).
    history_panel: RefCell<Option<(String, i32)>>,
    /// How many `UpdateWindows` reports arrived (shown by `Dump`, to check the KWin script reaches us).
    pub(crate) window_reports: Cell<u32>,
    /// Do not disturb (S5, dnd.rs): its settings, triggers, state and the plasmanotifyrc watch.
    pub(crate) dnd: RefCell<dnd::Tracker>,
    /// Job progress (S6, jobs.rs and jobs/bus.rs): the jobs, their objects, timers and the apps' watches.
    pub(crate) jobs: RefCell<jobs::bus::Tracker>,
}

/// Milliseconds on the monotonic clock (the model's "now").
pub fn now_ms() -> u64 {
    (glib::monotonic_time() / 1000) as u64
}

/// Wall-clock milliseconds since the Unix epoch (the history's times).
pub fn wall_ms() -> u64 {
    (glib::real_time() / 1000).max(0) as u64
}

impl Server {
    /// Exports the objects on `conn`. The caller owns the bus name afterwards (main.rs), so no call can arrive
    /// before everything is in place.
    pub fn new(conn: gio::DBusConnection, cfg: Config) -> Result<Rc<Self>, glib::Error> {
        let store = Store::with_limits(cfg.settings.max_entries, cfg.settings.drop_oldest);
        let server = Rc::new(Self {
            conn: conn.clone(),
            cfg,
            store: RefCell::new(store),
            timers: RefCell::new(HashMap::new()),
            sender_watches: RefCell::new(HashMap::new()),
            inhibitions: RefCell::new(BTreeMap::new()),
            inhibit_watches: RefCell::new(HashMap::new()),
            next_cookie: Cell::new(1),
            registrations: RefCell::new(Vec::new()),
            rules: RefCell::new(Rules::load()),
            last_read_ms: Cell::new(0),
            save_queued: Cell::new(false),
            history_blocked: Cell::new(false),
            announced: Cell::new((0, 0)),
            shadow_inhibited: Cell::new(false),
            frontends: RefCell::new(Vec::new()),
            fullscreen_outputs: RefCell::new(Vec::new()),
            history_panel: RefCell::new(None),
            window_reports: Cell::new(0),
            dnd: RefCell::new(dnd::Tracker::default()),
            jobs: RefCell::new(jobs::bus::Tracker::default()),
        });
        server.restore_history();
        // S5: the DND settings and the plasmanotifyrc watch (the history rules are read again on a change too).
        server.dnd_start();
        server.announced.set((server.unread_count(), server.expired_count()));
        crate::control::register(&server)?;
        // Shadow mode: plasmashell is the server; we export nothing at the fdo path (watcher.rs exports
        // /NotificationWatcher instead).
        if server.cfg.shadow {
            return Ok(server);
        }
        // S6: KDE's job server at /JobViewServer (its bus names only with --takeover, main.rs).
        server.jobs_start()?;
        let node = gio::DBusNodeInfo::for_xml(FDO_XML)?;
        for iface in [FDO_IFACE, KDE_MANAGER_IFACE] {
            let info = node.lookup_interface(iface).expect("interface in FDO_XML");
            let (call, prop) = (Rc::downgrade(&server), Rc::downgrade(&server));
            let id = conn
                .register_object(FDO_PATH, &info)
                .method_call(move |_c, sender, _path, iface, method, params, inv| {
                    if let Some(s) = call.upgrade() {
                        s.fdo_call(sender.unwrap_or_default(), iface.unwrap_or_default(), method, params, inv);
                    }
                })
                .property(move |_c, _sender, _path, _iface, name| match (prop.upgrade(), name) {
                    (Some(s), "Inhibited") => s.inhibited().to_variant(),
                    _ => false.to_variant(),
                })
                .build()?;
            server.registrations.borrow_mut().push(id);
        }
        Ok(server)
    }

    pub(crate) fn keep_registration(&self, id: gio::RegistrationId) {
        self.registrations.borrow_mut().push(id);
    }

    /// research 1.7: the overall do-not-disturb flag (dnd.rs: manual, an app's Inhibit, the focused window
    /// fullscreen, mirrored screens). In shadow mode it is plasmashell's own `Inhibited`.
    pub fn inhibited(&self) -> bool {
        if self.cfg.shadow {
            return self.shadow_inhibited.get();
        }
        self.dnd_status().on
    }

    // ---- history and the bell's counts ---------------------------------------------------------------------

    /// Does KDE's history show this entry (history.rs rules)?
    pub fn in_history(&self, e: &Entry) -> bool {
        self.rules.borrow().shows_entry(e)
    }

    /// The `UnreadCount` property (uncapped).
    pub fn unread_count(&self) -> u32 {
        let rules = self.rules.borrow();
        self.store.borrow().unread_where(self.last_read_ms.get(), |e| rules.shows_entry(e))
    }

    /// The `ExpiredCount` property (with the finished jobs `ClearAll` removes, S6).
    pub fn expired_count(&self) -> u32 {
        let rules = self.rules.borrow();
        self.store.borrow().inactive_where(|e| rules.shows_entry(e)) + self.job_clearable(None).len() as u32
    }

    /// Reads the history file into the store (at start). Only file names and counts are logged (plan R8).
    fn restore_history(&self) {
        let Some(path) = self.cfg.settings.history_file.clone() else { return };
        let mut file = match HistoryFile::load(&path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("normandy-notify: not reading the history file {}: {e}; it will not be overwritten", path.display());
                self.history_blocked.set(true);
                return;
            }
        };
        let s = &self.cfg.settings;
        file.compact(wall_ms(), s.history_days, s.max_entries, s.drop_oldest);
        self.last_read_ms.set(file.last_read_ms);
        let mut store = self.store.borrow_mut();
        for r in &file.records {
            store.restore(r.restored(&spec::local_image_ok), now_ms());
        }
        if !file.records.is_empty() {
            eprintln!("normandy-notify: {} history entries read from {}", file.records.len(), path.display());
        }
    }

    /// Writes the history file now: the entries the history shows, plus "last read". Returns how many entries were
    /// written; None when there is no file to write (disabled, or blocked) or the write failed.
    pub fn save_history(&self) -> Option<usize> {
        self.save_queued.set(false);
        let path = self.cfg.settings.history_file.as_ref().filter(|_| !self.history_blocked.get())?;
        let records: Vec<Record> = {
            let rules = self.rules.borrow();
            self.store.borrow().entries().iter().filter(|e| rules.shows_entry(e)).map(Record::of).collect()
        };
        let mut file = HistoryFile { last_read_ms: self.last_read_ms.get(), records };
        let s = &self.cfg.settings;
        file.compact(wall_ms(), s.history_days, s.max_entries, s.drop_oldest);
        match file.save(path) {
            Ok(()) => Some(file.records.len()),
            Err(e) => {
                eprintln!("normandy-notify: could not write the history file {}: {e}", path.display());
                None
            }
        }
    }

    /// After any change: queue one history save on the main loop and announce changed counts.
    pub(crate) fn touch(self: &Rc<Self>) {
        if self.cfg.settings.history_file.is_some() && !self.save_queued.replace(true) {
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(s) = weak.upgrade() {
                    let _ = s.save_history();
                }
            });
        }
        let now = (self.unread_count(), self.expired_count());
        let was = self.announced.replace(now);
        if now != was {
            let mut changed: HashMap<String, Variant> = HashMap::new();
            if now.0 != was.0 {
                changed.insert("UnreadCount".into(), now.0.to_variant());
            }
            if now.1 != was.1 {
                changed.insert("ExpiredCount".into(), now.1.to_variant());
            }
            let args = (CONTROL_IFACE, changed, Vec::<String>::new()).to_variant();
            let _ = self.conn.emit_signal(None, CONTROL_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
        }
    }

    /// A signal of our control interface (the XML's `<signal>` lines). The three change signals also go to the
    /// in-process frontends (`subscribe`), so they hear exactly what a D-Bus frontend hears.
    pub(crate) fn control_signal(&self, name: &str, args: Variant) {
        if let Err(e) = self.conn.emit_signal(None, CONTROL_PATH, CONTROL_IFACE, name, Some(&args)) {
            eprintln!("normandy-notify: could not send {name}: {e}");
        }
        let id = || args.child_value(0).get::<u32>().unwrap_or(0);
        let change = match name {
            "NotificationAdded" => Change::Added(id()),
            "NotificationUpdated" => Change::Updated(id()),
            "NotificationRemoved" => Change::Removed(id()),
            "HistoryToggleRequested" => Change::ToggleHistory {
                output: args.child_value(0).get::<String>().unwrap_or_default(),
                token: args.try_child_value(1).and_then(|v| v.get::<String>()).unwrap_or_default(),
            },
            _ => return,
        };
        self.tell(change);
    }

    pub(crate) fn tell(&self, change: Change) {
        for f in self.frontends.borrow().iter() {
            f(change.clone());
        }
    }

    // ---- the frontend's calls (control interface: Dismiss, InvokeAction, CardShown, CardTimeout, CardGone,
    //      MarkRead, UpdateWindows; and frontend::Backend in process) -------------------------------------------

    /// An in-process frontend's subscription to the change signals. The callback must not call the server back
    /// synchronously (queue the work on the main loop instead).
    pub fn subscribe(&self, f: Box<dyn Fn(Change)>) {
        self.frontends.borrow_mut().push(f);
    }

    /// The card timeout of `n` (research 4.3) with our default: None = no timer (0, critical).
    pub fn card_timeout_ms(&self, n: &spec::Notification) -> Option<u32> {
        spec::card_timeout_ms(n, self.cfg.popup_timeout_ms)
    }

    /// May a popup show `e` now: live (not expired, not dismissed) and let through by KDE's popup rules
    /// (plasmanotifyrc `ShowPopups`, `LowPriorityPopups`, and while do-not-disturb is on its whitelist and
    /// `CriticalInDndMode`; history.rs `shows_popup_in`). One silenced by its app or by DND is not listed: it stays on
    /// the store's safety timer and goes to the history (research 3.2-3.4, 4.9).
    pub fn popup_eligible(&self, e: &Entry) -> bool {
        e.card_eligible() && self.rules.borrow().shows_popup_entry(e, self.popup_dnd())
    }

    /// Do not disturb as the popup rule reads it.
    pub(crate) fn popup_dnd(&self) -> PopupDnd {
        PopupDnd { on: self.inhibited(), critical_in_dnd: self.critical_in_dnd() }
    }

    /// The notifications a popup frontend shows (what `GetNotifications` lists), oldest first.
    pub fn live(&self) -> Vec<Entry> {
        self.store.borrow().entries().iter().filter(|e| self.popup_eligible(e)).cloned().collect()
    }

    /// In shadow mode plasmashell shows the popups and owns the outcomes: a frontend's outcome calls are refused.
    fn frontend_allowed(&self) -> Result<(), Refusal> {
        if self.cfg.shadow {
            Err(Refusal::ShadowMode)
        } else {
            Ok(())
        }
    }

    /// Applies what the model decided for `id`: the events in order, then the safety timer.
    fn apply(self: &Rc<Self>, id: u32, result: Result<Vec<Event>, Refusal>) -> Result<(), Refusal> {
        let events = result?;
        self.send(events);
        self.reschedule(id);
        Ok(())
    }

    /// X / middle click (research 4.6): reason 2. Owner override M14: the entry stays, dismissed and read.
    pub fn dismiss(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        self.frontend_allowed()?;
        // S6: a job's ID goes to jobs/bus.rs (no store entry, nothing on the fdo object).
        if self.is_job(id) {
            return self.job_dismiss(id);
        }
        let result = self.store.borrow_mut().user_close(id);
        self.apply(id, result)
    }

    /// A click on the card (`default`), a button, or Configure (`settings`) (research 1.5, 4.6): the activation
    /// token the frontend got from the compositor (empty when none), then `ActionInvoked`, then (not resident, not
    /// `settings`) reason 3 and removed.
    pub fn invoke_action(self: &Rc<Self>, id: u32, key: &str, token: &str) -> Result<(), Refusal> {
        self.frontend_allowed()?;
        // S6: a job's buttons (suspend, resume, cancel, open).
        if self.is_job(id) {
            return self.job_invoke(id, key, token);
        }
        // Our own end-of-DND summary (dnd.rs): its button opens the history (with the click's token) and it goes;
        // no app owns it, so nothing is sent on the fdo object.
        if self.is_summary(id) && self.store.borrow().get(id).is_some() {
            if key != dnd::SUMMARY_ACTION && key != "default" {
                return Err(Refusal::UnknownAction);
            }
            self.drop_summary();
            if !self.history_open() {
                self.toggle_history_with("", token);
            }
            return Ok(());
        }
        let result = self.store.borrow_mut().invoke(id, key).map(|events| {
            events
                .into_iter()
                .map(|e| match e {
                    Event::ActivationToken { id, desktop_entry, .. } => Event::ActivationToken { id, desktop_entry, token: token.to_string() },
                    other => other,
                })
                .collect()
        });
        self.apply(id, result)
    }

    /// research 3.2, 4.1: a card took the notification; its safety timer goes off.
    pub fn card_shown(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        self.frontend_allowed()?;
        if self.is_job(id) {
            return self.job_card_shown(id);
        }
        let result = self.store.borrow_mut().card_shown(id).map(|_| Vec::new());
        self.apply(id, result)
    }

    /// research 4.3, 4.6: the card's own timer fired: soft (nothing sent) or hard (reason 1).
    pub fn card_timeout(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        self.frontend_allowed()?;
        if self.is_job(id) {
            return self.job_card_timeout(id);
        }
        let result = self.store.borrow_mut().card_timeout(id);
        // A soft expiry sends nothing to the app, but the entry changed (expired): tell the frontends.
        let soft = matches!(&result, Ok(events) if events.is_empty());
        self.apply(id, result)?;
        if soft {
            self.control_signal("NotificationUpdated", (id,).to_variant());
        }
        Ok(())
    }

    /// research 3.2, 4.1: the card went without an outcome; the safety timer goes back on.
    pub fn card_gone(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        self.frontend_allowed()?;
        if self.is_job(id) {
            return self.job_card_gone(id);
        }
        let result = self.store.borrow_mut().card_gone(id, now_ms()).map(|_| Vec::new());
        self.apply(id, result)
    }

    /// research 4.6: hovering a card marks it read. Announced only when it was unread.
    pub fn mark_read(self: &Rc<Self>, id: u32) -> Result<(), Refusal> {
        // S6: jobs are always read (jobsmodel.cpp:146).
        if self.is_job(id) {
            return Ok(());
        }
        let already_read = self.store.borrow().get(id).ok_or(Refusal::UnknownId)?.read;
        if !already_read {
            self.store.borrow_mut().mark_read(id);
            self.control_signal("NotificationUpdated", (id,).to_variant());
            self.touch();
        }
        Ok(())
    }

    /// `UpdateWindows(payload)`: the KWin window report (common/src/kwin_report.rs); only its fullscreen-outputs
    /// field is used, for the cards' fullscreen rule.
    pub fn update_windows(&self, payload: &str) {
        self.window_reports.set(self.window_reports.get().wrapping_add(1));
        let outputs = normandy_common::kwin_report::fullscreen_outputs_of(payload);
        if *self.fullscreen_outputs.borrow() != outputs {
            *self.fullscreen_outputs.borrow_mut() = outputs;
            self.tell(Change::Windows);
        }
    }

    /// The outputs the last window report said have a fullscreen window. Empty while `[DoNotDisturb]
    /// WhenFullscreen` is false: Plasma's popups then go above fullscreen windows (research 4.9), so ours stay too.
    pub fn fullscreen_outputs(&self) -> Vec<String> {
        if !self.when_fullscreen() {
            return Vec::new();
        }
        self.fullscreen_outputs.borrow().clone()
    }

    /// research 1.4-1.5: an inline reply typed into a popup or the history: the targeted `NotificationReplied` to the
    /// sender only (no `ActionInvoked`), then (not resident) reason 3 and removed.
    pub fn reply(self: &Rc<Self>, id: u32, text: &str) -> Result<(), Refusal> {
        self.frontend_allowed()?;
        if self.is_job(id) {
            return Err(Refusal::UnknownAction);
        }
        let result = self.store.borrow_mut().reply(id, text);
        self.apply(id, result)
    }

    /// research 4.6: a frontend opened one of the notification's URLs (model.rs `url_opened`).
    pub fn url_opened(self: &Rc<Self>, id: u32, from_history: bool) -> Result<(), Refusal> {
        self.frontend_allowed()?;
        if self.is_job(id) {
            return Err(Refusal::UnknownAction);
        }
        let result = self.store.borrow_mut().url_opened(id, from_history);
        // A soft expiry sends nothing to the app, but the entry changed: tell the frontends.
        let soft = matches!(&result, Ok(events) if events.is_empty());
        self.apply(id, result)?;
        if soft {
            self.control_signal("NotificationUpdated", (id,).to_variant());
        }
        Ok(())
    }

    /// `HistoryShown(output, width)`: a history frontend's panel is open on `output`, `width` logical px wide (0 =
    /// closed). Announced as the `HistoryPanel` property; the popups move out of its way.
    pub fn history_shown(self: &Rc<Self>, output: &str, width: i32) {
        let now = (width > 0).then(|| (output.to_string(), width));
        // research 4.10: opening the history closes the DND summary.
        if now.is_some() {
            self.drop_summary();
        }
        if *self.history_panel.borrow() == now {
            return;
        }
        *self.history_panel.borrow_mut() = now.clone();
        let value = now.unwrap_or_default().to_variant();
        let changed: HashMap<String, Variant> = [("HistoryPanel".to_string(), value)].into_iter().collect();
        let args = (CONTROL_IFACE, changed, Vec::<String>::new()).to_variant();
        let _ = self.conn.emit_signal(None, CONTROL_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
        self.tell(Change::HistoryPanel);
    }

    /// The history panel last reported open: (output, width).
    pub fn history_panel(&self) -> Option<(String, i32)> {
        self.history_panel.borrow().clone()
    }

    pub fn history_open(&self) -> bool {
        self.history_panel.borrow().is_some()
    }

    /// The entries KDE's history rules show (what `GetHistory` lists), oldest first.
    pub fn history(&self) -> Vec<Entry> {
        self.store.borrow().entries().iter().filter(|e| self.in_history(e)).cloned().collect()
    }

    /// "Last read", wall-clock Unix ms (the `LastRead` property).
    pub fn last_read_ms(&self) -> u64 {
        self.last_read_ms.get()
    }

    /// `ToggleHistory(output)`: announced (`HistoryToggleRequested`) for whichever history frontend runs (ours is
    /// panel.rs).
    pub fn toggle_history(&self, output: &str) {
        self.toggle_history_with(output, "");
    }

    /// `ToggleHistoryWithToken(output, token)`: the same with the xdg-activation token of the click that asked (the
    /// panel needs it to get the keyboard focus from KWin), passed on in `HistoryToggleRequested(output, token)`.
    pub fn toggle_history_with(&self, output: &str, token: &str) {
        self.control_signal("HistoryToggleRequested", (output, token).to_variant());
    }

    /// `Clear(ids)` (the history's Clear on one entry or one group): removes exactly these entries, live or not, each
    /// app told as `Store::clear` decides (reason 2 unless it was told already). Unknown IDs are skipped.
    pub fn clear(self: &Rc<Self>, ids: &[u32]) {
        // S6: a finished job goes; a running one is not closable and stays.
        for id in ids.iter().copied().filter(|id| self.is_job(*id)) {
            self.job_clear(id);
        }
        let known: Vec<u32> = ids.iter().copied().filter(|id| self.store.borrow().get(*id).is_some()).collect();
        self.clear_ids(known);
    }

    /// `ClearAll` (KDE's "Clear All Notifications", research 3.2 `clear(ClearExpired)`; S6: also the finished jobs
    /// that have no card any more, jobsmodel.cpp:254-271).
    pub fn clear_all(self: &Rc<Self>) {
        for id in self.job_clearable(None) {
            self.job_clear(id);
        }
        let ids = self.store.borrow().clearable_ids();
        self.clear_ids(ids);
    }

    /// `ClearApp(app)`: the same for the entries whose resolved entry, desktop entry or app name is `app`.
    pub fn clear_app(self: &Rc<Self>, app: &str) {
        for id in self.job_clearable(Some(app)) {
            self.job_clear(id);
        }
        let ids = {
            let store = self.store.borrow();
            let clearable = store.clearable_ids();
            store
                .entries()
                .iter()
                .filter(|e| clearable.contains(&e.id))
                .filter(|e| !app.is_empty() && (e.class.resolved_entry == app || e.n.desktop_entry == app || e.n.app_name == app))
                .map(|e| e.id)
                .collect::<Vec<_>>()
        };
        self.clear_ids(ids);
    }

    fn clear_ids(self: &Rc<Self>, ids: Vec<u32>) {
        for id in ids {
            let events = self.store.borrow_mut().clear(id).unwrap_or_default();
            // To the app as KDE's clear does (never in shadow mode); to frontends one NotificationRemoved(id, 0).
            self.send_with(events, false);
            self.control_signal("NotificationRemoved", (id, 0u32).to_variant());
            self.reschedule(id);
        }
        self.touch();
    }

    /// `MarkAllRead` (research 4.10: opening the history marks every row read; closing it moves "last read").
    pub fn mark_all_read(self: &Rc<Self>) {
        let unread: Vec<u32> = self.store.borrow().entries().iter().filter(|e| !e.read).map(|e| e.id).collect();
        self.store.borrow_mut().mark_all_read();
        self.last_read_ms.set(wall_ms());
        for id in unread {
            self.control_signal("NotificationUpdated", (id,).to_variant());
        }
        self.touch();
    }

    fn fdo_call(self: &Rc<Self>, sender: &str, iface: &str, method: &str, params: Variant, inv: gio::DBusMethodInvocation) {
        match (iface, method) {
            (FDO_IFACE, "Notify") => self.notify(sender, &params, inv),
            (FDO_IFACE, "CloseNotification") => {
                let id = params.child_value(0).get::<u32>().unwrap_or(0);
                let events = self.store.borrow_mut().app_close(id);
                self.send(events);
                self.reschedule(id);
                inv.return_value(None);
            }
            (FDO_IFACE, "GetCapabilities") => {
                let caps: Vec<String> = CAPABILITIES.iter().map(|s| s.to_string()).collect();
                inv.return_value(Some(&(caps,).to_variant()));
            }
            (FDO_IFACE, "GetServerInformation") => {
                // research 1.6 (Plasma says spec "1.2"; plan 8.2 keeps "1.3").
                inv.return_value(Some(&("Normandy", "normandy-shell", env!("CARGO_PKG_VERSION"), "1.3").to_variant()));
            }
            (FDO_IFACE, "Inhibit") => self.inhibit(sender, &params, inv),
            (FDO_IFACE, "UnInhibit") => {
                let cookie = params.child_value(0).get::<u32>().unwrap_or(0);
                let removed = self.inhibitions.borrow_mut().remove(&cookie).is_some();
                inv.return_value(None);
                if removed {
                    self.inhibitions_changed();
                }
            }
            (KDE_MANAGER_IFACE, "InvokeAction") => {
                let (id, key) = params.get::<(u32, String)>().unwrap_or_default();
                let events = self.store.borrow().manager_invoke(id, &key);
                self.send(events);
                inv.return_value(None);
            }
            _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method"),
        }
    }

    /// research 1.2: `Notify`, synchronously inside the call.
    fn notify(self: &Rc<Self>, sender: &str, params: &Variant, inv: gio::DBusMethodInvocation) {
        type Args = (String, u32, String, String, String, Vec<String>, HashMap<String, Variant>, i32);
        let Some((app_name, replaces_id, app_icon, summary, body, actions, hints, expire_timeout)) = params.get::<Args>() else {
            inv.return_dbus_error("org.freedesktop.DBus.Error.InvalidArgs", "bad arguments");
            return;
        };
        let input = NotifyInput {
            sender: sender.to_string(),
            app_name,
            replaces_id,
            app_icon,
            summary,
            body,
            actions,
            hints: hints.into_iter().collect(),
            expire_timeout,
        };
        // research 1.2 #5: the desktop entry's name; the process name only when nothing else names the app.
        let entry = input.hints.iter().find(|(k, _)| k == "desktop-entry").and_then(|(_, v)| v.str().map(str::to_string));
        let desktop_name = entry.as_deref().and_then(desktop_entry_name);
        let display_set = input.hints.iter().any(|(k, _)| k == "x-kde-display-appname");
        let process_name =
            if input.app_name.is_empty() && desktop_name.is_none() && !display_set { self.process_name(sender) } else { None };
        let n = spec::parse(&input, desktop_name.as_deref(), process_name.as_deref(), &spec::local_image_ok);
        let watch = Store::wants_sender_watch(&n);
        let class = history::classify(&n, &history::desktop_service, &history::notifyrc_has_events);
        let result = self.store.borrow_mut().notify_at(n, replaces_id, now_ms(), wall_ms(), self.inhibited());
        match result {
            Ok(event) => {
                let id = match event {
                    Event::Added(id) | Event::Replaced(id) => id,
                    _ => unreachable!("notify returns Added or Replaced"),
                };
                self.store.borrow_mut().set_class(id, class);
                inv.return_value(Some(&(id,).to_variant()));
                self.send(vec![event]);
                self.reschedule(id);
                if watch {
                    self.watch_sender(sender);
                }
            }
            // research 1.2 #6: an error reply, not a silent 0.
            Err(_) => inv.return_dbus_error(ERROR_EXCESS, "Created too many similar notifications in quick succession"),
        }
    }

    /// research 1.7.
    fn inhibit(self: &Rc<Self>, sender: &str, params: &Variant, inv: gio::DBusMethodInvocation) {
        let desktop_entry = params.child_value(0).get::<String>().unwrap_or_default();
        let name = if desktop_entry.is_empty() { self.process_name(sender) } else { desktop_entry_name(&desktop_entry).or(Some(desktop_entry)) };
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            inv.return_dbus_error("org.freedesktop.DBus.Error.InvalidArgs", "No app name found for this inhibition");
            return;
        };
        let reason = params.child_value(1).get::<String>().unwrap_or_default();
        // dnd.rs: xdg-desktop-portal-kde inhibits for a screencast (it reads WhenScreenSharing itself).
        let sharing = self.process_name(sender).as_deref() == Some(dnd::SHARING_PROCESS);
        let cookie = self.next_cookie.get();
        self.next_cookie.set(cookie.wrapping_add(1).max(1));
        self.inhibitions.borrow_mut().insert(cookie, Inhibition { sender: sender.to_string(), name, reason, sharing });
        self.watch_inhibitor(sender);
        inv.return_value(Some(&(cookie,).to_variant()));
        // `Inhibited` (PropertiesChanged, research 1.7) and our Dnd properties follow in dnd.rs.
        self.inhibitions_changed();
    }

    /// Sends what the model decided, in order (research 1.4-1.5), and tells frontends (the control signals).
    /// Headless runs print one line per event.
    pub(crate) fn send(self: &Rc<Self>, events: Vec<Event>) {
        self.send_with(events, true);
        self.touch();
    }

    /// `send` without `touch`; `control` = also emit the control interface's change signals.
    fn send_with(&self, events: Vec<Event>, control: bool) {
        for event in events {
            if control {
                match &event {
                    Event::Added(id) => self.control_signal("NotificationAdded", (*id,).to_variant()),
                    Event::Replaced(id) => self.control_signal("NotificationUpdated", (*id,).to_variant()),
                    // Still in the store (expired or dismissed, kept): an update, not a removal.
                    Event::Closed { id, .. } if self.store.borrow().get(*id).is_some() => self.control_signal("NotificationUpdated", (*id,).to_variant()),
                    // S6: an app's CloseNotification naming a job's ID (KDE: another ID space) leaves the job alone.
                    Event::Closed { id, .. } if self.is_job(*id) => {}
                    Event::Closed { id, reason } => self.control_signal("NotificationRemoved", (*id, *reason as u32).to_variant()),
                    _ => {}
                }
            }
            let line = match &event {
                Event::Added(id) => Some(format!("ADD {id}")),
                Event::Replaced(id) => Some(format!("REPLACE {id}")),
                Event::Closed { id, reason } => {
                    self.signal(None, "NotificationClosed", (*id, *reason as u32).to_variant());
                    Some(format!("CLOSE {id} {}", *reason as u32))
                }
                Event::ActivationToken { id, desktop_entry: _, token } => {
                    // research 1.5: KDE asks the compositor for an xdg-activation token and sends whatever it got.
                    // The card asks for it (cards.rs); headless there is no compositor, so it is empty.
                    self.signal(None, "ActivationToken", (*id, token.as_str()).to_variant());
                    None
                }
                Event::ActionInvoked { id, key } => {
                    self.signal(None, "ActionInvoked", (*id, key.as_str()).to_variant());
                    Some(format!("ACTION {id} {key}"))
                }
                Event::Replied { sender, id, text } => {
                    // research 1.4: targeted at the sender only.
                    self.signal(Some(sender), "NotificationReplied", (*id, text.as_str()).to_variant());
                    Some(format!("REPLY {id}"))
                }
            };
            if let (true, Some(line)) = (self.cfg.headless, line) {
                println!("{line}");
            }
        }
    }

    /// An fdo signal. Never in shadow mode: plasmashell is the server there, and apps must hear only from it.
    fn signal(&self, destination: Option<&str>, name: &str, args: Variant) {
        if self.cfg.shadow {
            return;
        }
        if let Err(e) = self.conn.emit_signal(destination, FDO_PATH, FDO_IFACE, name, Some(&args)) {
            eprintln!("normandy-notify: could not send {name}: {e}");
        }
    }

    /// Puts the real glib timer in line with the model's safety deadline for `id` (none, new, or moved).
    pub(crate) fn reschedule(self: &Rc<Self>, id: u32) {
        if let Some(old) = self.timers.borrow_mut().remove(&id) {
            old.remove();
        }
        let Some(deadline) = self.store.borrow().get(id).and_then(|e| e.safety_deadline_ms) else { return };
        let weak: Weak<Self> = Rc::downgrade(self);
        let wait = Duration::from_millis(deadline.saturating_sub(now_ms()));
        let source = glib::timeout_add_local_once(wait, move || {
            let Some(s) = weak.upgrade() else { return };
            // This source is finished: forget it without removing it again.
            s.timers.borrow_mut().remove(&id);
            let events = s.store.borrow_mut().safety_expire(id, now_ms(), false);
            s.send(events);
        });
        self.timers.borrow_mut().insert(id, source);
    }

    /// research 3.2: strip the actions of a sender's notifications when it leaves the bus.
    fn watch_sender(self: &Rc<Self>, sender: &str) {
        if sender.is_empty() || self.sender_watches.borrow().contains_key(sender) {
            return;
        }
        let weak = Rc::downgrade(self);
        let unwatch = watch_name(&self.conn, sender, move |name| {
            let Some(s) = weak.upgrade() else { return };
            // The XML promises NotificationUpdated when an entry loses its actions (a card then redraws without
            // its buttons).
            let stripped: Vec<u32> = s.store.borrow().entries().iter().filter(|e| e.n.sender == name && e.n.actions.any()).map(|e| e.id).collect();
            s.store.borrow_mut().sender_gone(name);
            for id in stripped {
                s.control_signal("NotificationUpdated", (id,).to_variant());
            }
            let name = name.to_string();
            let weak = Rc::downgrade(&s);
            // Unwatch outside the watcher's own callback.
            glib::idle_add_local_once(move || {
                if let Some(unwatch) = weak.upgrade().and_then(|s| s.sender_watches.borrow_mut().remove(&name)) {
                    unwatch();
                }
            });
        });
        self.sender_watches.borrow_mut().insert(sender.to_string(), unwatch);
    }

    /// research 1.7: all of a sender's inhibitions go when it leaves the bus.
    fn watch_inhibitor(self: &Rc<Self>, sender: &str) {
        if sender.is_empty() || self.inhibit_watches.borrow().contains_key(sender) {
            return;
        }
        let weak = Rc::downgrade(self);
        let unwatch = watch_name(&self.conn, sender, move |name| {
            let Some(s) = weak.upgrade() else { return };
            let before = s.inhibitions.borrow().len();
            s.inhibitions.borrow_mut().retain(|_, i| i.sender != name);
            if s.inhibitions.borrow().len() != before {
                s.inhibitions_changed();
            }
            let name = name.to_string();
            let weak = Rc::downgrade(&s);
            glib::idle_add_local_once(move || {
                if let Some(unwatch) = weak.upgrade().and_then(|s| s.inhibit_watches.borrow_mut().remove(&name)) {
                    unwatch();
                }
            });
        });
        self.inhibit_watches.borrow_mut().insert(sender.to_string(), unwatch);
    }

    /// research 1.2 #5: the sender's process name (`/proc/<pid>/comm`), asked from the bus (a blocking call, as KDE's).
    fn process_name(&self, sender: &str) -> Option<String> {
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

    pub(crate) fn refusal_error(inv: gio::DBusMethodInvocation, r: Refusal) {
        let (name, msg) = match r {
            Refusal::UnknownId => ("io.github.terminus_star.NormandyNotify.Error.UnknownId", "no such notification (or not in that state)"),
            Refusal::UnknownAction => ("io.github.terminus_star.NormandyNotify.Error.UnknownAction", "the notification has no such action"),
            Refusal::Duplicate => (ERROR_EXCESS, "duplicate"),
            Refusal::ShadowMode => ("io.github.terminus_star.NormandyNotify.Error.ShadowMode", "plasmashell shows the popups in shadow mode"),
            Refusal::NotNow => ("io.github.terminus_star.NormandyNotify.Error.NotNow", "the job cannot do that now (its state, or it lacks the capability)"),
        };
        inv.return_dbus_error(name, msg);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        for id in self.registrations.take() {
            let _ = self.conn.unregister_object(id);
        }
        for (_, t) in self.timers.take() {
            t.remove();
        }
        for (_, unwatch) in self.sender_watches.take().into_iter().chain(self.inhibit_watches.take()) {
            unwatch();
        }
    }
}

/// research 1.2 #5 / 2.2 (reduced): the `Name=` of `<entry>.desktop` (then the lower-case entry) in the XDG data
/// dirs. KDE goes through KService, which also knows renamed Flatpaks and Snaps (later steps).
pub fn desktop_entry_name(entry: &str) -> Option<String> {
    desktop_entry_value(entry, "Name")
}

/// One key of `[Desktop Entry]` in `<entry>.desktop` (then the lower-case entry), found as `desktop_entry_name` finds
/// the file. S6 reads `Name` and `Icon` for a job's app.
pub fn desktop_entry_value(entry: &str, key: &str) -> Option<String> {
    if entry.is_empty() || entry.contains('/') {
        return None;
    }
    let home = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("HOME").ok().map(|h| format!("{h}/.local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let candidates = [entry.to_string(), entry.to_lowercase()];
    for dir in home.into_iter().chain(dirs.split(':').map(str::to_string)) {
        for name in &candidates {
            let path = format!("{dir}/applications/{name}.desktop");
            if let Ok(text) = std::fs::read_to_string(&path) {
                let groups = normandy_common::kde_settings::parse_kconfig(&text);
                if let Some(n) = groups.get("Desktop Entry").and_then(|g| g.get(key)) {
                    return Some(n.clone());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // F7, owner 2026-11-24: body links are drawn and clickable. N12, owner 2026-11-29: sounds are built (sound.rs), so `sound`
    // is advertised again: apps then send sound hints to us instead of playing their own event sounds.
    #[test]
    fn the_capability_list_claims_links_and_sound() {
        assert!(CAPABILITIES.contains(&"body-hyperlinks"));
        for c in ["body", "body-markup", "body-images", "icon-static", "actions", "persistence", "inline-reply", "sound", "x-kde-urls", "x-kde-origin-name", "x-kde-display-appname", "inhibitions"] {
            assert!(CAPABILITIES.contains(&c), "{c}");
        }
        assert_eq!(CAPABILITIES.len(), 13);
    }

    // Plan 8.3 / S8: with --takeover the guard name is requested first; a second copy exits before the fdo names.
    #[test]
    fn the_guard_name_is_owned_first() {
        const CTL: &str = "io.github.terminus_star.NormandyNotify";
        let names = names_to_own(FDO_NAME, true, false, CTL);
        assert_eq!(names, [GUARD_NAME, FDO_NAME, jobs::bus::JOBVIEW_NAME, jobs::bus::KUISERVER_NAME, CTL]);
        assert_eq!(names_to_own(FDO_NAME, false, false, CTL), [FDO_NAME], "no takeover: no guard, no job or control names");
        assert_eq!(names_to_own(FDO_NAME, true, true, CTL), [FDO_NAME], "shadow never takes the guard, jobs or control");
        assert_eq!(names_to_own(GUARD_NAME, true, false, CTL).iter().filter(|n| *n == GUARD_NAME).count(), 1, "no duplicate");
        assert_eq!(names_to_own(jobs::bus::JOBVIEW_NAME, true, false, CTL).len(), 4, "a name both guard-like and main is not added twice");
        assert_eq!(names_to_own(CTL, true, false, CTL).iter().filter(|n| *n == CTL).count(), 1, "control as --bus-name: once");
    }

    // The takeover's real start (systemd/normandy-notify.service, no extra flags besides these) owns the control name
    // the bell, the panel and the tab bar's KWin script call: without it they would find no one (found 2026-11-24).
    #[test]
    fn the_takeover_owns_the_control_name_for_the_bell() {
        let names = names_to_own(FDO_NAME, true, false, "io.github.terminus_star.NormandyNotify");
        assert!(names.iter().any(|n| n == "io.github.terminus_star.NormandyNotify"));
    }
}
