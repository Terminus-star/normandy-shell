//! Our own control object `io.github.terminus_star.NormandyNotify` at `/io/github/terminus_star/NormandyNotify`. The interface is defined and
//! documented in notify/dbus/io.github.terminus_star.NormandyNotify.xml (compiled in from there): `Dump` (state, never message text:
//! plan R8), the model for other frontends (`GetNotifications`, `GetHistory`, the change signals), the bell's
//! `UnreadCount` / `ExpiredCount`, and `ToggleHistory`, `ClearAll`, `ClearApp`, `MarkAllRead`; since S3 also what a
//! popup frontend does (`Dismiss`, `InvokeAction`, `CardShown`, `CardTimeout`, `CardGone`, `MarkRead`) and the window
//! report `UpdateWindows`; since S4 `Reply`, `UrlOpened`, `Clear`, `HistoryShown` and the `LastRead` / `HistoryPanel`
//! properties; since S5 do-not-disturb (`SetDnd`, `UpdateFocus`, the `Dnd`, `DndReason`, `DndUntil`, `DndApps`
//! properties) and `ToggleHistoryWithToken`; since S6 the jobs in `GetNotifications` / `GetHistory` (the `job_*`
//! keys), `JobCancel`, `JobSuspend`, `JobResume` and the bell's `JobCount` / `JobPercent`.
//!
//! With NORMANDY_NOTIFY_TEST set, also `io.github.terminus_star.NormandyNotify.Test`: the calls a card will make (S3), so the
//! headless server's rules can be driven from a script. Same pattern as the panel's test trigger
//! (`panel/src/lib.rs:26-28`).

use std::collections::HashMap;
use std::rc::Rc;

use glib::{prelude::ToVariant, Variant};

use crate::model::{Entry, Expiry};
use crate::server::{now_ms, Server};
use crate::spec::{self, Image, Urgency};

pub const CONTROL_PATH: &str = "/io/github/terminus_star/NormandyNotify";
pub const CONTROL_IFACE: &str = "io.github.terminus_star.NormandyNotify";
pub const TEST_IFACE: &str = "io.github.terminus_star.NormandyNotify.Test";
/// TEST ONLY: with this environment variable set (any value) the test interface is registered.
pub const TEST_ENV: &str = "NORMANDY_NOTIFY_TEST";

/// The public interface, documented in the file itself.
pub const CONTROL_XML: &str = include_str!("../dbus/io.github.terminus_star.NormandyNotify.xml");

/// Internal: the calls the cards (S3) will make, for scripted tests only.
const TEST_XML: &str = r#"<node>
  <interface name="io.github.terminus_star.NormandyNotify.Test">
    <method name="Dismiss"><arg type="u" name="id" direction="in"/></method>
    <method name="Invoke"><arg type="u" name="id" direction="in"/><arg type="s" name="key" direction="in"/></method>
    <method name="Reply"><arg type="u" name="id" direction="in"/><arg type="s" name="text" direction="in"/></method>
    <method name="CardShown"><arg type="u" name="id" direction="in"/></method>
    <method name="CardTimeout"><arg type="u" name="id" direction="in"/></method>
    <method name="CardGone"><arg type="u" name="id" direction="in"/></method>
    <method name="FireSafety"><arg type="u" name="id" direction="in"/></method>
    <method name="Clear"><arg type="u" name="id" direction="in"/></method>
  </interface>
</node>"#;

pub(crate) fn register(server: &Rc<Server>) -> Result<(), glib::Error> {
    let mut ifaces = vec![(CONTROL_XML, CONTROL_IFACE)];
    if server.cfg.test_methods {
        ifaces.push((TEST_XML, TEST_IFACE));
    }
    for (xml, iface) in ifaces {
        let node = gio::DBusNodeInfo::for_xml(xml)?;
        let info = node.lookup_interface(iface).expect("interface in its XML");
        let (call_weak, prop_weak) = (Rc::downgrade(server), Rc::downgrade(server));
        let id = server
            .conn
            .register_object(CONTROL_PATH, &info)
            .method_call(move |_c, _sender, _path, iface, method, params, inv| {
                if let Some(s) = call_weak.upgrade() {
                    call(&s, iface.unwrap_or_default(), method, &params, inv);
                }
            })
            .property(move |_c, _sender, _path, _iface, name| match prop_weak.upgrade() {
                Some(s) => property(&s, name),
                None => 0u32.to_variant(),
            })
            .build()?;
        server.keep_registration(id);
    }
    Ok(())
}

/// The readable properties (the XML's `<property>` lines).
pub(crate) fn property(s: &Server, name: &str) -> Variant {
    match name {
        "UnreadCount" => s.unread_count().to_variant(),
        "ExpiredCount" => s.expired_count().to_variant(),
        "Mode" => (if s.cfg.shadow { "shadow" } else { "server" }).to_variant(),
        "LastRead" => (s.last_read_ms() as i64).to_variant(),
        "HistoryPanel" => s.history_panel().unwrap_or_default().to_variant(),
        "Dnd" => s.dnd_status().on.to_variant(),
        "DndReason" => s.dnd_status().reason_text().to_variant(),
        "DndUntil" => s.dnd_status().until_unix.to_variant(),
        "DndApps" => dnd_apps(s),
        "JobCount" => s.job_progress().0.to_variant(),
        "JobPercent" => s.job_progress().1.to_variant(),
        _ => 0u32.to_variant(),
    }
}

/// The `DndApps` property: the apps inhibiting now, (name, reason), oldest first.
pub(crate) fn dnd_apps(s: &Server) -> Variant {
    s.dnd_info().apps.to_variant()
}

fn call(s: &Rc<Server>, iface: &str, method: &str, params: &Variant, inv: gio::DBusMethodInvocation) {
    if iface == CONTROL_IFACE {
        match method {
            "Dump" => inv.return_value(Some(&(dump(s),).to_variant())),
            "GetNotifications" => {
                let mut list: Vec<HashMap<String, Variant>> = s.store.borrow().entries().iter().filter(|e| s.popup_eligible(e)).map(|e| describe(s, e)).collect();
                // S6: the jobs a card shows, after the notifications (each with the job_* keys)
                list.extend(s.job_dicts(false));
                inv.return_value(Some(&(list,).to_variant()));
            }
            "GetHistory" => {
                let mut list: Vec<HashMap<String, Variant>> = s.store.borrow().entries().iter().filter(|e| s.in_history(e)).map(|e| describe(s, e)).collect();
                list.extend(s.job_dicts(true));
                inv.return_value(Some(&(list,).to_variant()));
            }
            // S6: a job's controls (they only ask the app; the state changes when it answers)
            "JobCancel" | "JobSuspend" | "JobResume" => {
                let id = params.child_value(0).get::<u32>().unwrap_or(0);
                let result = match method {
                    "JobCancel" => s.job_cancel(id),
                    "JobSuspend" => s.job_suspend(id),
                    _ => s.job_resume(id),
                };
                match result {
                    Ok(()) => inv.return_value(None),
                    Err(r) => Server::refusal_error(inv, r),
                }
            }
            "ToggleHistory" => {
                let output = params.child_value(0).get::<String>().unwrap_or_default();
                inv.return_value(None);
                s.toggle_history(&output);
            }
            "ToggleHistoryWithToken" => {
                let output = params.child_value(0).get::<String>().unwrap_or_default();
                let token = params.child_value(1).get::<String>().unwrap_or_default();
                inv.return_value(None);
                s.toggle_history_with(&output, &token);
            }
            "SetDnd" => {
                let on = params.child_value(0).get::<bool>().unwrap_or(false);
                let until = params.child_value(1).get::<i64>().unwrap_or(0);
                match s.set_dnd(on, until) {
                    Ok(()) => inv.return_value(None),
                    Err(e) => inv.return_dbus_error("org.freedesktop.DBus.Error.InvalidArgs", &e),
                }
            }
            "UpdateFocus" => {
                let fullscreen = params.child_value(0).get::<bool>().unwrap_or(false);
                inv.return_value(None);
                s.update_focus(fullscreen);
            }
            "ClearAll" => {
                inv.return_value(None);
                s.clear_all();
            }
            "ClearApp" => {
                let app = params.child_value(0).get::<String>().unwrap_or_default();
                inv.return_value(None);
                s.clear_app(&app);
            }
            "MarkAllRead" => {
                inv.return_value(None);
                s.mark_all_read();
            }
            // S3 / S4: what a frontend does (our cards and history panel call the same Server methods in process,
            // frontend.rs).
            "Dismiss" | "InvokeAction" | "Reply" | "UrlOpened" | "CardShown" | "CardTimeout" | "CardGone" | "MarkRead" => {
                let id = params.child_value(0).get::<u32>().unwrap_or(0);
                let arg = |i: usize| params.child_value(i).get::<String>().unwrap_or_default();
                let result = match method {
                    "Dismiss" => s.dismiss(id),
                    "InvokeAction" => s.invoke_action(id, &arg(1), &arg(2)),
                    "Reply" => s.reply(id, &arg(1)),
                    "UrlOpened" => s.url_opened(id, params.child_value(1).get::<bool>().unwrap_or(false)),
                    "CardShown" => s.card_shown(id),
                    "CardTimeout" => s.card_timeout(id),
                    "CardGone" => s.card_gone(id),
                    _ => s.mark_read(id),
                };
                match result {
                    Ok(()) => inv.return_value(None),
                    Err(r) => Server::refusal_error(inv, r),
                }
            }
            "UpdateWindows" => {
                let payload = params.child_value(0).get::<String>().unwrap_or_default();
                inv.return_value(None);
                s.update_windows(&payload);
            }
            "Clear" => {
                let ids = params.child_value(0).get::<Vec<u32>>().unwrap_or_default();
                inv.return_value(None);
                s.clear(&ids);
            }
            "HistoryShown" => {
                let output = params.child_value(0).get::<String>().unwrap_or_default();
                let width = params.child_value(1).get::<i32>().unwrap_or(0);
                inv.return_value(None);
                s.history_shown(&output, width);
            }
            _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method"),
        }
        return;
    }
    let id = params.child_value(0).get::<u32>().unwrap_or(0);
    let text = || params.child_value(1).get::<String>().unwrap_or_default();
    let result = match method {
        // plan 8.2: X / middle click (reason 2; owner override M14: kept).
        "Dismiss" => s.store.borrow_mut().user_close(id),
        "Invoke" => s.store.borrow_mut().invoke(id, &text()),
        "Reply" => s.store.borrow_mut().reply(id, &text()),
        "CardShown" => s.store.borrow_mut().card_shown(id).map(|_| Vec::new()),
        "CardTimeout" => s.store.borrow_mut().card_timeout(id),
        "CardGone" => s.store.borrow_mut().card_gone(id, now_ms()).map(|_| Vec::new()),
        "FireSafety" => Ok(s.store.borrow_mut().safety_expire(id, now_ms(), true)),
        "Clear" => s.store.borrow_mut().clear(id),
        _ => {
            inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method");
            return;
        }
    };
    match result {
        Ok(events) => {
            inv.return_value(None);
            s.send(events);
            s.reschedule(id);
        }
        Err(r) => Server::refusal_error(inv, r),
    }
}

/// One entry as the XML's a{sv} dictionary.
pub(crate) fn describe(s: &Server, e: &Entry) -> HashMap<String, Variant> {
    let n = &e.n;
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
    let expired = match e.expired {
        None => "",
        Some(Expiry::Soft) => "soft",
        Some(Expiry::Hard) => "hard",
    };
    let image_path = match &n.image {
        Image::Path(p) | Image::IconName(p) => p.clone(),
        _ => String::new(),
    };
    let mut d: HashMap<String, Variant> = HashMap::new();
    let mut put = |k: &str, v: Variant| {
        d.insert(k.to_string(), v);
    };
    put("id", e.id.to_variant());
    put("app_name", n.app_name.to_variant());
    put("app_icon", (if n.app_icon.is_empty() { &image_path } else { &n.app_icon }).to_variant());
    put("desktop_entry", n.desktop_entry.to_variant());
    put("resolved_entry", e.class.resolved_entry.to_variant());
    put("origin_name", n.origin_name.to_variant());
    put("notifyrc_name", n.notifyrc_name.to_variant());
    put("event_id", n.event_id.to_variant());
    put("category", n.category.to_variant());
    put("summary", n.summary.to_variant());
    put("body", n.body.to_variant());
    put("raw_body", n.raw_body.to_variant());
    put("urgency", urgency.to_variant());
    put("timeout", n.expire_timeout.to_variant());
    put("card_timeout", (s.card_timeout_ms(n).unwrap_or(0) as i32).to_variant());
    put("created", (e.wall_ms as i64).to_variant());
    put("updated", (e.updated_wall_ms.unwrap_or(0) as i64).to_variant());
    put("expired", expired.to_variant());
    put("dismissed", e.dismissed_by_user.to_variant());
    put("read", e.read.to_variant());
    put("added_during_dnd", e.added_during_dnd.to_variant());
    put("resident", n.resident.to_variant());
    put("transient", n.transient.to_variant());
    put("actions", actions.to_variant());
    put("urls", n.urls.to_variant());
    put("in_history", s.in_history(e).to_variant());
    put("configurable", e.class.configurable.to_variant());
    d
}

/// One header line, then one line per stored notification: its state, no summary or body.
fn dump(s: &Server) -> String {
    let now = now_ms();
    let store = s.store.borrow();
    let mut out = format!(
        "mode={} inhibited={} inhibitions={} entries={} unread={} expired={} window_reports={} fullscreen={} history_open={}\n",
        if s.cfg.shadow { "shadow" } else { "server" },
        s.inhibited(),
        s.inhibitions.borrow().len(),
        store.entries().len(),
        s.unread_count(),
        s.expired_count(),
        s.window_reports.get(),
        s.fullscreen_outputs().join(","),
        s.history_open()
    );
    let dnd = s.dnd_status();
    let (focus_fullscreen, mirrored) = {
        let t = s.dnd.borrow();
        (t.focused_fullscreen, t.mirrored)
    };
    out.push_str(&format!(
        "dnd={} reason={} until={} focus_fullscreen={focus_fullscreen} mirrored={mirrored}\n",
        dnd.on,
        if dnd.reasons.is_empty() { "-".to_string() } else { dnd.reason_text() },
        dnd.until_unix
    ));
    for (cookie, i) in s.inhibitions.borrow().iter() {
        out.push_str(&format!("inhibition cookie={cookie} app={:?} sender={} sharing={}\n", i.name, i.sender, i.sharing));
    }
    for e in store.entries() {
        let expired = match e.expired {
            None => "no",
            Some(Expiry::Soft) => "soft",
            Some(Expiry::Hard) => "hard",
        };
        let card = spec::card_timeout_ms(&e.n, s.cfg.popup_timeout_ms).map_or("none".to_string(), |ms| ms.to_string());
        let safety = e.safety_deadline_ms.map_or("none".to_string(), |d| d.saturating_sub(now).to_string());
        out.push_str(&format!(
            "id={} app={:?} urgency={:?} timeout={} card_timeout_ms={} actions={} urls={} expired={} dismissed={} read={} dnd={} on_card={} safety_in_ms={} history={} popup={}\n",
            e.id,
            e.n.app_name,
            e.n.urgency,
            e.n.expire_timeout,
            card,
            e.n.actions.keys().join(","),
            e.n.urls.len(),
            expired,
            e.dismissed_by_user,
            e.read,
            e.added_during_dnd,
            e.on_card,
            safety,
            s.in_history(e),
            s.rules.borrow().shows_popup_entry(e, s.popup_dnd())
        ));
    }
    drop(store);
    // S6
    out.push_str(&s.jobs_dump());
    out
}
