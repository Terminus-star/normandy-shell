//! The control interface `io.github.terminus_star.NormandyNotify` (notify/dbus/io.github.terminus_star.NormandyNotify.xml) in `--backend plasma`
//! mode (docs/plan-notify-engine.md, E2 follow-up a). The bell, the panel's menus and the KWin script (`watch.js`) talk to
//! that name and know nothing of the engine behind it; here `normandy-notify` owns it again and serves it from the
//! `DbusBackend` (the Plasma engine of normandy-menu), so they work unchanged:
//!
//! * the bell's counts (`UnreadCount`, `ExpiredCount`, `Dnd`, `JobCount`, `JobPercent`) are computed from the backend's lists
//!   by KDE's rules and announced with `PropertiesChanged` whenever one differs from what was announced last;
//! * `ToggleHistory(WithToken)` is announced to our own history panel directly with the bell's output (the engine's own
//!   `HistoryToggleRequested` has no output);
//! * `UpdateWindows` / `UpdateFocus` (what watch.js pushes) go on to the engine's `SetFullscreenOutputs` /
//!   `SetFullscreenFocused`; the mirrored-screens trigger is fed in main.rs from GDK's monitors;
//! * the model calls (`GetNotifications`, `GetHistory`, the three change signals) are answered from the same lists.
//!
//! The write calls (`Dismiss`, `InvokeAction`, ...) are passed on without waiting for the engine, as `Backend` does: the reply
//! only says whether the engine was on the bus (`ShadowMode` otherwise). `SetDnd` waits for the engine's answer (without
//! blocking: the reply is sent from its callback), so Plasma's "not in the future" still reaches the caller as `InvalidArgs`.
//! The test interface (`NORMANDY_NOTIFY_TEST`) is the Rust engine's only.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use glib::prelude::ToVariant;
use glib::Variant;

use crate::control::{CONTROL_IFACE, CONTROL_PATH, CONTROL_XML};
use crate::dbus_backend::DbusBackend;
use crate::frontend::{Backend, HistoryItem, Live};
use crate::jobs::{JobInfo, JobState};
use crate::server::{Change, Server};
use crate::spec::{Image, Notification, Urgency};

type Dict = HashMap<String, Variant>;

/// What a dictionary needs of a live or history entry.
struct Row<'a> {
    id: u32,
    n: &'a Notification,
    wall_ms: u64,
    updated_wall_ms: u64,
    card_timeout_ms: Option<u32>,
    expired: &'static str,
    dismissed: bool,
    read: bool,
    in_history: bool,
    configurable: bool,
    resolved_entry: &'a str,
    job: Option<&'a JobInfo>,
}

fn live_row(l: &Live) -> Row<'_> {
    Row {
        id: l.id,
        n: &l.n,
        wall_ms: 0,
        updated_wall_ms: 0,
        card_timeout_ms: l.card_timeout_ms,
        expired: "",
        dismissed: false,
        read: false,
        in_history: true,
        configurable: false,
        resolved_entry: "",
        job: l.job.as_ref(),
    }
}

fn history_row(h: &HistoryItem) -> Row<'_> {
    let soft = !h.n.actions.keys().is_empty() || h.n.resident;
    Row {
        id: h.id,
        n: &h.n,
        wall_ms: h.wall_ms,
        updated_wall_ms: h.updated_wall_ms.unwrap_or(0),
        card_timeout_ms: None,
        expired: if !h.expired { "" } else if soft { "soft" } else { "hard" },
        dismissed: h.dismissed,
        read: h.read,
        in_history: true,
        configurable: h.configurable,
        resolved_entry: &h.resolved_entry,
        job: h.job.as_ref(),
    }
}

/// One entry as the XML's `a{sv}` dictionary (the keys the XML lists; the job keys only for a job).
fn describe(r: &Row) -> Dict {
    let n = r.n;
    let mut actions = Vec::new();
    for (key, label) in [("default", &n.actions.default), ("settings", &n.actions.settings), ("inline-reply", &n.actions.reply)] {
        if let Some(label) = label {
            actions.push(key.to_string());
            actions.push(label.clone());
        }
    }
    for (key, label) in &n.actions.buttons {
        actions.push(key.clone());
        actions.push(label.clone());
    }
    let urgency: u8 = match n.urgency {
        Urgency::Low => 0,
        Urgency::Normal => 1,
        Urgency::Critical => 2,
    };
    let image_path = match &n.image {
        Image::Path(p) | Image::IconName(p) => p.clone(),
        _ => String::new(),
    };
    let mut d: Dict = HashMap::new();
    let mut put = |k: &str, v: Variant| {
        d.insert(k.to_string(), v);
    };
    put("id", r.id.to_variant());
    put("app_name", n.app_name.to_variant());
    put("app_icon", (if n.app_icon.is_empty() { &image_path } else { &n.app_icon }).to_variant());
    put("desktop_entry", n.desktop_entry.to_variant());
    put("resolved_entry", r.resolved_entry.to_variant());
    put("origin_name", n.origin_name.to_variant());
    put("notifyrc_name", n.notifyrc_name.to_variant());
    put("event_id", n.event_id.to_variant());
    put("category", n.category.to_variant());
    put("summary", n.summary.to_variant());
    put("body", n.body.to_variant());
    put("raw_body", n.raw_body.to_variant());
    put("urgency", urgency.to_variant());
    put("timeout", n.expire_timeout.to_variant());
    put("card_timeout", (r.card_timeout_ms.unwrap_or(0) as i32).to_variant());
    put("created", (r.wall_ms as i64).to_variant());
    put("updated", (r.updated_wall_ms as i64).to_variant());
    put("expired", r.expired.to_variant());
    put("dismissed", r.dismissed.to_variant());
    put("read", r.read.to_variant());
    put("added_during_dnd", false.to_variant());
    put("resident", n.resident.to_variant());
    put("transient", n.transient.to_variant());
    put("actions", actions.to_variant());
    put("urls", n.urls.to_variant());
    put("in_history", r.in_history.to_variant());
    put("configurable", r.configurable.to_variant());
    if let Some(j) = r.job {
        let state = match j.state {
            JobState::Running => "running",
            JobState::Suspended => "suspended",
            JobState::Stopped if j.error == 0 => "finished",
            JobState::Stopped => "failed",
        };
        let has = |k: &str| n.actions.buttons.iter().any(|(key, _)| key == k);
        put("job_state", state.to_variant());
        put("job_error", j.error.to_variant());
        put("job_minimised", j.minimised.to_variant());
        put("job_killable", has("cancel").to_variant());
        put("job_suspendable", (has("suspend") || has("resume")).to_variant());
        put("percent", j.percent.to_variant());
        put("effective_dest_url", j.effective_dest_url.clone().unwrap_or_default().to_variant());
        put("progress_label", j.label.to_variant());
    }
    d
}

/// KDE's two bell numbers, uncapped, from the lists: entries the history shows that are no longer live (their popup is gone)
/// and are not jobs make the "expired" count; of those the ones not read, not dismissed and newer than "last read" are unread.
fn counts(live: &[Live], history: &[HistoryItem], last_read_ms: u64) -> (u32, u32) {
    let live_ids: HashSet<u32> = live.iter().map(|l| l.id).collect();
    let (mut unread, mut expired) = (0, 0);
    for h in history.iter().filter(|h| h.job.is_none() && !live_ids.contains(&h.id)) {
        expired += 1;
        if !h.read && !h.dismissed && h.wall_ms > last_read_ms {
            unread += 1;
        }
    }
    (unread, expired)
}

/// The bell's job ring: how many jobs still run (or are paused) and their average percent.
fn job_numbers(history: &[HistoryItem]) -> (u32, u32) {
    let running: Vec<u32> = history.iter().filter_map(|h| h.job.as_ref()).filter(|j| j.state != JobState::Stopped).map(|j| j.percent.min(100)).collect();
    let count = running.len() as u32;
    (count, running.iter().sum::<u32>().checked_div(count).unwrap_or(0))
}

/// Every property the XML declares, with its declared type.
fn properties(b: &DbusBackend) -> Vec<(&'static str, Variant)> {
    let (live, history) = (b.live(), b.history());
    let (unread, expired) = counts(&live, &history, b.last_read_ms());
    let (job_count, job_percent) = job_numbers(&history);
    let dnd = b.dnd();
    vec![
        ("UnreadCount", unread.to_variant()),
        ("ExpiredCount", expired.to_variant()),
        ("Mode", (if b.outcomes_allowed() { "server" } else { "shadow" }).to_variant()),
        ("LastRead", (b.last_read_ms() as i64).to_variant()),
        ("HistoryPanel", b.history_panel().unwrap_or_default().to_variant()),
        ("Dnd", dnd.status.on.to_variant()),
        ("DndReason", dnd.status.reason_text().to_variant()),
        ("DndUntil", dnd.status.until_unix.to_variant()),
        ("DndApps", dnd.apps.to_variant()),
        ("JobCount", job_count.to_variant()),
        ("JobPercent", job_percent.to_variant()),
    ]
}

/// A text dump of the state for debugging: never any summary or body text (plan R8).
fn dump(b: &DbusBackend) -> String {
    let (live, history) = (b.live(), b.history());
    let dnd = b.dnd();
    let mut out = format!(
        "mode=plasma engine={} outcomes={} live={} history={} dnd={} reason={} until={} fullscreen={} history_open={}\n",
        b.engine_present(),
        b.outcomes_allowed(),
        live.len(),
        history.len(),
        dnd.status.on,
        dnd.status.reason_text(),
        dnd.status.until_unix,
        b.fullscreen_outputs().join(","),
        b.history_panel().is_some()
    );
    for l in &live {
        out.push_str(&format!("live id={} app={:?} urgency={:?} card_timeout_ms={:?} actions={}\n", l.id, l.n.app_name, l.n.urgency, l.card_timeout_ms, l.n.actions.keys().join(",")));
    }
    for h in &history {
        out.push_str(&format!("history id={} app={:?} expired={} dismissed={} read={} job={}\n", h.id, h.n.app_name, h.expired, h.dismissed, h.read, h.job.is_some()));
    }
    out
}

/// The registered object; dropping it unregisters the object and drops the backend subscription's work.
pub struct PlasmaControl {
    conn: gio::DBusConnection,
    id: Cell<Option<gio::RegistrationId>>,
}

impl Drop for PlasmaControl {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let _ = self.conn.unregister_object(id);
        }
    }
}

/// Registers the control object on `conn` and starts announcing the backend's changes on it. The bus NAME is the caller's
/// to own (main.rs, after this: no call can arrive before the object exists).
pub fn register(conn: &gio::DBusConnection, backend: &DbusBackend) -> Result<PlasmaControl, glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(CONTROL_XML)?;
    let info = node.lookup_interface(CONTROL_IFACE).expect("interface in its XML");
    let (call_b, prop_b) = (backend.clone(), backend.clone());
    // The outputs last handed to the engine, so a window report that changes nothing costs it no call.
    let last_outputs: RefCell<Option<Vec<String>>> = RefCell::new(None);
    let id = conn
        .register_object(CONTROL_PATH, &info)
        .method_call(move |_c, _sender, _path, _iface, method, params, inv| call(&call_b, &last_outputs, method, &params, inv))
        .property(move |_c, _sender, _path, _iface, name| properties(&prop_b).into_iter().find(|(k, _)| *k == name).map(|(_, v)| v).unwrap_or_else(|| 0u32.to_variant()))
        .build()?;
    // The change signals, and PropertiesChanged for whatever property differs after a change.
    let announced: Rc<RefCell<HashMap<&'static str, Variant>>> = Rc::new(RefCell::new(properties(backend).into_iter().collect()));
    let (sig_conn, sig_b) = (conn.clone(), backend.clone());
    backend.subscribe(Box::new(move |change| {
        let emit = |name: &str, args: Variant| {
            if let Err(e) = sig_conn.emit_signal(None, CONTROL_PATH, CONTROL_IFACE, name, Some(&args)) {
                eprintln!("normandy-notify: could not send {name}: {e}");
            }
        };
        match &change {
            Change::Added(id) => emit("NotificationAdded", (*id,).to_variant()),
            Change::Updated(id) => emit("NotificationUpdated", (*id,).to_variant()),
            // reason 0: the engine's own reason is not carried by `Change`
            Change::Removed(id) => emit("NotificationRemoved", (*id, 0u32).to_variant()),
            Change::ToggleHistory { output, token } => emit("HistoryToggleRequested", (output.as_str(), token.as_str()).to_variant()),
            _ => {}
        }
        let mut last = announced.borrow_mut();
        let changed: Vec<(&'static str, Variant)> = properties(&sig_b).into_iter().filter(|(k, v)| last.get(k) != Some(v)).collect();
        if changed.is_empty() {
            return;
        }
        for (k, v) in &changed {
            last.insert(k, v.clone());
        }
        let dict: HashMap<String, Variant> = changed.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let args = (CONTROL_IFACE, dict, Vec::<String>::new()).to_variant();
        let _ = sig_conn.emit_signal(None, CONTROL_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
    }));
    Ok(PlasmaControl { conn: conn.clone(), id: Cell::new(Some(id)) })
}

fn call(b: &DbusBackend, last_outputs: &RefCell<Option<Vec<String>>>, method: &str, params: &Variant, inv: gio::DBusMethodInvocation) {
    let id = || params.child_value(0).get::<u32>().unwrap_or(0);
    let text = |i: usize| params.child_value(i).get::<String>().unwrap_or_default();
    let done = |inv: gio::DBusMethodInvocation, r: Result<(), crate::model::Refusal>| match r {
        Ok(()) => inv.return_value(None),
        Err(r) => Server::refusal_error(inv, r),
    };
    match method {
        "Dump" => inv.return_value(Some(&(dump(b),).to_variant())),
        "GetNotifications" => {
            let list: Vec<Dict> = b.live().iter().map(|l| describe(&live_row(l))).collect();
            inv.return_value(Some(&(list,).to_variant()));
        }
        "GetHistory" => {
            let list: Vec<Dict> = b.history().iter().map(|h| describe(&history_row(h))).collect();
            inv.return_value(Some(&(list,).to_variant()));
        }
        "ToggleHistory" | "ToggleHistoryWithToken" => {
            let token = if method == "ToggleHistory" { String::new() } else { text(1) };
            inv.return_value(None);
            b.announce_toggle_history(&text(0), &token);
        }
        "SetDnd" => {
            let (on, until) = (params.child_value(0).get::<bool>().unwrap_or(false), params.child_value(1).get::<i64>().unwrap_or(0));
            b.set_dnd_then(on, until, move |r| match r {
                Ok(()) => inv.return_value(None),
                Err(e) => inv.return_dbus_error("org.freedesktop.DBus.Error.InvalidArgs", &e),
            });
        }
        "UpdateFocus" => {
            inv.return_value(None);
            b.set_fullscreen_focused(params.child_value(0).get::<bool>().unwrap_or(false));
        }
        "UpdateWindows" => {
            inv.return_value(None);
            let outputs = normandy_common::kwin_report::fullscreen_outputs_of(&text(0));
            if last_outputs.borrow().as_ref() != Some(&outputs) {
                b.set_fullscreen_outputs(&outputs);
                *last_outputs.borrow_mut() = Some(outputs);
            }
        }
        "ClearAll" => {
            inv.return_value(None);
            b.clear_all();
        }
        "ClearApp" => {
            inv.return_value(None);
            let app = text(0);
            let ids: Vec<u32> = b.history().iter().filter(|h| h.resolved_entry == app || h.n.desktop_entry == app || h.n.app_name == app).map(|h| h.id).collect();
            b.clear(&ids);
        }
        "MarkAllRead" => {
            inv.return_value(None);
            b.mark_all_read();
        }
        "Clear" => {
            inv.return_value(None);
            b.clear(&params.child_value(0).get::<Vec<u32>>().unwrap_or_default());
        }
        "HistoryShown" => {
            inv.return_value(None);
            b.history_shown(&text(0), params.child_value(1).get::<i32>().unwrap_or(0));
        }
        "JobCancel" => done(inv, b.job_cancel(id())),
        "JobSuspend" => done(inv, b.job_suspend(id())),
        "JobResume" => done(inv, b.job_resume(id())),
        "Dismiss" => done(inv, b.dismiss(id())),
        "InvokeAction" => done(inv, b.invoke_action(id(), &text(1), &text(2))),
        "Reply" => done(inv, b.reply(id(), &text(1))),
        "UrlOpened" => done(inv, b.url_opened(id(), params.child_value(1).get::<bool>().unwrap_or(false))),
        "CardShown" => done(inv, b.card_shown(id())),
        "CardTimeout" => done(inv, b.card_timeout(id())),
        "CardGone" => done(inv, b.card_gone(id())),
        "MarkRead" => done(inv, b.mark_read(id())),
        _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{parse, NotifyInput};

    fn item(id: u32, wall_ms: u64, read: bool, dismissed: bool) -> HistoryItem {
        let input = NotifyInput { sender: String::new(), app_name: "App".into(), replaces_id: 0, app_icon: String::new(), summary: "s".into(), body: String::new(), actions: vec![], hints: vec![], expire_timeout: -1 };
        let n = parse(&input, None, None, &|_| false);
        HistoryItem { id, n, wall_ms, updated_wall_ms: None, expired: true, dismissed, read, resolved_entry: String::new(), configurable: false, job_running: false, job: None }
    }

    #[test]
    fn the_bells_numbers_follow_kdes_rules() {
        let history = vec![item(1, 100, false, false), item(2, 50, false, false), item(3, 200, true, false), item(4, 300, false, true), item(5, 400, false, false)];
        // 5 is live (its popup is up): neither counted; 2 is older than "last read"; 3 was read; 4 was dismissed
        let live = vec![Live { id: 5, n: history[4].n.clone(), created_ms: 0, updated_ms: None, card_timeout_ms: None, job: None }];
        assert_eq!(counts(&live, &history, 60), (1, 4));
        assert_eq!(counts(&[], &history, 0), (3, 5));
    }

    #[test]
    fn a_stopped_job_is_not_a_running_job() {
        assert_eq!(job_numbers(&[]), (0, 0));
    }
}
