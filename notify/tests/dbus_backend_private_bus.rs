//! E2 (docs/plan-notify-engine.md): `DbusBackend` against the real engine of normandy-menu, on a PRIVATE bus. Ignored by
//! default; run it with `cargo test --release -p normandy-notify --test dbus_backend_private_bus -- --ignored --nocapture`.
//!
//! It needs the E1 build of normandy-menu (default `scratch/notify-agent/menu-build/normandy-menu`, or the path in
//! `NORMANDY_MENU_BIN`; built with `-DNORMANDY_NOTIFY_ENGINE=ON`, see scratch/notify-e1/smoke.sh). It starts its own
//! `dbus-daemon` from a config file written here WITHOUT service directories (so the bus never starts anything on its
//! own: the E1 smoke test's bus had started portals and KDE services), then `normandy-menu --notify-engine` on it,
//! headless (`QT_QPA_PLATFORM=offscreen`), with config, state, cache and data folders inside `CARGO_TARGET_TMPDIR`.
//! Neither plasmashell nor the real session bus is ever contacted: every connection goes to the private address.
//! The engine is started WITHOUT `--notify-takeover`, as in E1's smoke test (the private bus has no plasmashell; the
//! engine owns `org.freedesktop.Notifications` there anyway).
//!
//! Both children die with the test (PR_SET_PDEATHSIG, and a Drop guard that stops and reaps them), as in
//! private_bus.rs. What it checks is what E1's smoke test showed, seen through the `Backend` trait.

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use glib::prelude::ToVariant;
use glib::Variant;
use normandy_notify::dbus_backend::{DbusBackend, HistoryStore, BUS_NAME, LOCAL_ID_BASE, PATH as ENGINE_PATH};
use normandy_notify::dnd::Reason;
use normandy_notify::frontend::Backend;
use normandy_notify::history::HistoryFile;
use normandy_notify::jobs::JobState;
use normandy_notify::model::Refusal;
use normandy_notify::server::Change;
use normandy_notify::spec::{Image, Urgency};

const FDO: &str = "org.freedesktop.Notifications";
const FDO_PATH: &str = "/org/freedesktop/Notifications";
const JOB_FLAG: u32 = 0x8000_0000;

struct Guard(std::process::Child);

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: kill(2) on our own child's PID, which is not reaped yet.
        unsafe {
            libc::kill(self.0.id() as libc::pid_t, libc::SIGTERM);
        }
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if let Ok(Some(_)) = self.0.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn(cmd: &mut Command) -> Guard {
    // SAFETY: prctl is async-signal-safe; nothing else runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Guard(cmd.spawn().expect("spawn"))
}

fn pump(ctx: &glib::MainContext, timeout: Duration, done: impl Fn() -> bool) {
    let end = Instant::now() + timeout;
    while !done() && Instant::now() < end {
        while ctx.iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
    while ctx.iteration(false) {}
}

/// Pumps until `done`, and fails with `what` if it never became true.
fn wait(ctx: &glib::MainContext, what: &str, done: impl Fn() -> bool) {
    pump(ctx, Duration::from_secs(8), &done);
    assert!(done(), "timed out waiting for: {what}");
}

fn call_to(conn: &gio::DBusConnection, dest: &str, path: &str, iface: &str, method: &str, args: Option<Variant>) -> Result<Variant, glib::Error> {
    conn.call_sync(Some(dest), path, iface, method, args.as_ref(), None, gio::DBusCallFlags::NO_AUTO_START, 5000, gio::Cancellable::NONE)
}

fn notify(conn: &gio::DBusConnection, summary: &str, actions: &[&str], mut hints: Vec<(&str, Variant)>, timeout: i32) -> u32 {
    hints.push(("desktop-entry", "org.kde.kate".to_variant()));
    let hints: std::collections::HashMap<String, Variant> = hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let actions: Vec<String> = actions.iter().map(|s| s.to_string()).collect();
    let args = ("backend-test", 0u32, "", summary, "body", actions, hints, timeout).to_variant();
    call_to(conn, FDO, FDO_PATH, FDO, "Notify", Some(args)).unwrap().child_value(0).get::<u32>().unwrap()
}

type Seen = Rc<RefCell<Vec<(String, Variant)>>>;

fn collect(conn: &gio::DBusConnection, iface: &str, path: Option<&str>) -> (Seen, gio::SignalSubscription) {
    let got: Seen = Rc::default();
    let sink = got.clone();
    let sub = conn.subscribe_to_signal(None, Some(iface), None, path, None, gio::DBusSignalFlags::NONE, move |s| {
        sink.borrow_mut().push((s.signal_name.to_string(), s.parameters.clone()));
    });
    (got, sub)
}

fn saw(seen: &Seen, name: &str, id: u32) -> bool {
    seen.borrow().iter().any(|(n, p)| n == name && p.child_value(0).get::<u32>() == Some(id))
}

/// A write returns at once (nothing blocks the GTK main loop); the engine's refusal arrives later, in `errors()`.
fn expect_refused(ctx: &glib::MainContext, backend: &DbusBackend, call: impl FnOnce() -> Result<(), Refusal>, want: Refusal) {
    let before = backend.errors().len();
    call().expect("accepted at the call (the engine answers later)");
    wait(ctx, "the engine's refusal", || backend.errors().len() > before);
    assert_eq!(backend.errors()[before].refusal, want);
}

fn menu_binary() -> PathBuf {
    match std::env::var_os("NORMANDY_MENU_BIN") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scratch/notify-agent/menu-build/normandy-menu"),
    }
}

fn start_engine(bin: &PathBuf, address: &str, home: &str, log: &str) -> Guard {
    let xdg = |d: &str| format!("{home}/xdg/{d}");
    for d in ["config", "state", "cache", "data"] {
        std::fs::create_dir_all(xdg(d)).unwrap();
    }
    spawn(
        Command::new(bin)
            .arg("--notify-engine")
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("QT_QPA_PLATFORM", "offscreen")
            .env("XDG_CONFIG_HOME", xdg("config"))
            .env("XDG_STATE_HOME", xdg("state"))
            .env("XDG_CACHE_HOME", xdg("cache"))
            .env("XDG_DATA_HOME", xdg("data"))
            .stdout(Stdio::null())
            .stderr(Stdio::from(std::fs::File::create(log).unwrap())),
    )
}

fn has_owner(conn: &gio::DBusConnection, name: &str) -> bool {
    call_to(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", Some((name,).to_variant()))
        .ok()
        .and_then(|r| r.child_value(0).get::<bool>())
        .unwrap_or(false)
}

fn wait_for_engine(conn: &gio::DBusConnection) {
    let end = Instant::now() + Duration::from_secs(30);
    while !(has_owner(conn, BUS_NAME) && has_owner(conn, FDO)) {
        assert!(Instant::now() < end, "the engine never owned {BUS_NAME} and {FDO}; see its log under target/tmp");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "starts a private dbus-daemon and normandy-menu --notify-engine; run with --ignored"]
fn backend_against_the_real_engine() {
    let bin = menu_binary();
    assert!(bin.exists(), "no engine build at {}: build E1 first (scratch/notify-e1/smoke.sh header) or set NORMANDY_MENU_BIN", bin.display());
    let tmp = env!("CARGO_TARGET_TMPDIR");
    let home = format!("{tmp}/dbus-backend-{}", std::process::id());
    std::fs::create_dir_all(&home).unwrap();

    // 1. A private bus without service directories: nothing can be started on it behind our back.
    let conf = format!("{home}/bus.conf");
    std::fs::write(
        &conf,
        format!(
            "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
             \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
             <busconfig><type>session</type><keep_umask/><listen>unix:dir={home}</listen><auth>EXTERNAL</auth>\
             <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy>\
             </busconfig>\n"
        ),
    )
    .unwrap();
    let mut daemon = spawn(Command::new("dbus-daemon").args(["--nofork", "--print-address=1", &format!("--config-file={conf}")]).stdout(Stdio::piped()));
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let address = address.trim().to_string();
    assert!(address.starts_with("unix:"), "dbus-daemon printed {address:?}");

    let mut engine = Some(start_engine(&bin, &address, &home, &format!("{home}/engine-1.log")));

    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let conn = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let other = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        wait_for_engine(&conn);

        let hist_path = PathBuf::from(format!("{home}/state/notifications.hist"));
        let store = HistoryStore { file: Some(hist_path.clone()), days: 30, max_entries: 1000, drop_oldest: 500 };
        let backend = DbusBackend::connect(conn.clone(), store.clone());
        let changes: Rc<RefCell<Vec<Change>>> = Rc::default();
        {
            let sink = changes.clone();
            backend.subscribe(Box::new(move |c| sink.borrow_mut().push(c)));
        }
        let got = |c: Change| changes.borrow().contains(&c);
        let (fdo_seen, _fdo_sub) = collect(&other, FDO, Some(FDO_PATH));

        // ---- start state
        assert!(backend.engine_present() && backend.outcomes_allowed());
        assert!(backend.live().is_empty() && backend.history_panel().is_none() && backend.fullscreen_outputs().is_empty());
        assert!(!backend.dnd().status.on);
        assert_eq!(backend.job_progress(), (0, 0));
        let read_at_start = backend.last_read_ms();
        println!("start: last_read_ms={read_at_start}");

        // ---- six notifications from a sender that stays connected (so its actions stay)
        let n1 = notify(&other, "Plain one", &[], vec![], -1);
        let n2 = notify(&other, "Actions", &["default", "Open", "act1", "Do it"], vec![], -1);
        let n3 = notify(&other, "Critical", &[], vec![("urgency", 2u8.to_variant())], -1);
        let n4 = notify(&other, "Never times out", &[], vec![], 0);
        let png = "/usr/share/pixmaps/pinentry.png";
        let n5 = notify(&other, "With image", &[], vec![("image-path", png.to_variant())], -1);
        let n6 = notify(&other, "Reply", &["inline-reply", "Reply"], vec![], -1);
        let ours = [n1, n2, n3, n4, n5, n6];
        wait(&ctx, "six live items", || backend.live().len() == 6);
        let live = backend.live();
        assert_eq!(live.iter().map(|l| l.id).collect::<Vec<_>>(), ours, "oldest first, as the Rust engine lists them");
        // (a change is announced after a read that started after its signal: it may come one read after the list holds the item)
        wait(&ctx, "the Added announcements", || ours.iter().all(|id| got(Change::Added(*id))));
        let by = |id: u32| backend.live().into_iter().find(|l| l.id == id).unwrap_or_else(|| panic!("{id} not live"));
        assert_eq!(by(n1).card_timeout_ms, Some(5000));
        assert_eq!(by(n1).n.summary, "Plain one");
        assert_eq!(by(n1).n.body, "body", "the engine hands over the markup itself, not the library's <?xml ...?><html> wrapper");
        assert_eq!(by(n2).n.actions.buttons, vec![("act1".to_string(), "Do it".to_string())]);
        // (the engine's DefaultActionLabelRole is empty for a "default" action: only its presence counts)
        assert!(by(n2).n.actions.default.is_some());
        assert_eq!((by(n3).n.urgency, by(n3).card_timeout_ms), (Urgency::Critical, None));
        assert_eq!(by(n4).card_timeout_ms, None, "timeout 0 never runs a timer");
        assert!(by(n6).n.actions.reply.is_some());
        if std::path::Path::new(png).exists() {
            match &by(n5).n.image {
                Image::Raw { width: 48, height: 48, rows: 48, data, has_alpha: true, channels: 4, .. } => assert_eq!(data.len(), 48 * 48 * 4),
                other => panic!("n5 image: {other:?}"),
            }
        }
        let created: Vec<u64> = backend.live().iter().map(|l| l.created_ms).collect();
        assert!(created.iter().all(|c| *c > 0) && created.windows(2).all(|w| w[0] <= w[1]), "monotonic created_ms: {created:?}");
        wait(&ctx, "six history entries", || backend.history().len() == 6);

        // ---- the card's hand-over
        for id in ours {
            backend.card_shown(id).unwrap();
        }
        expect_refused(&ctx, &backend, || backend.card_shown(99999), Refusal::UnknownId);

        // ---- MarkRead, Dismiss (M14: stays in history as dismissed)
        backend.mark_read(n1).unwrap();
        wait(&ctx, "n1 read", || backend.history().iter().any(|h| h.id == n1 && h.read));
        assert!(got(Change::Updated(n1)));
        expect_refused(&ctx, &backend, || backend.mark_read(99999), Refusal::UnknownId);
        backend.dismiss(n1).unwrap();
        wait(&ctx, "n1 gone from live", || backend.live().iter().all(|l| l.id != n1));
        wait(&ctx, "n1 dismissed", || backend.history().iter().any(|h| h.id == n1 && h.dismissed && h.read));
        expect_refused(&ctx, &backend, || backend.invoke_action(n1, "default", ""), Refusal::UnknownId); // Expired maps to UnknownId

        // ---- InvokeAction: the app is told, and a default action closes (reason 3)
        expect_refused(&ctx, &backend, || backend.invoke_action(n2, "nonsense", ""), Refusal::UnknownAction);
        expect_refused(&ctx, &backend, || backend.invoke_action(99999, "default", ""), Refusal::UnknownId);
        backend.invoke_action(n2, "default", "tok-1").unwrap();
        wait(&ctx, "the sender hears ActionInvoked", || saw(&fdo_seen, "ActionInvoked", n2));
        wait(&ctx, "n2 gone from live", || backend.live().iter().all(|l| l.id != n2));

        // ---- Reply
        expect_refused(&ctx, &backend, || backend.reply(n3, "x"), Refusal::UnknownAction);
        backend.reply(n6, "thanks, on my way").unwrap();
        wait(&ctx, "the sender hears NotificationReplied", || saw(&fdo_seen, "NotificationReplied", n6));

        // ---- CardTimeout: a plain notification expires (hard) and stays in the history as expired
        let t = notify(&other, "Plain for timeout", &[], vec![], -1);
        wait(&ctx, "t live", || backend.live().iter().any(|l| l.id == t));
        backend.card_shown(t).unwrap();
        backend.card_timeout(t).unwrap();
        wait(&ctx, "t expired", || backend.live().iter().all(|l| l.id != t) && backend.history().iter().any(|h| h.id == t && h.expired));
        backend.card_gone(t).ok();

        // ---- the engine's own signals that have no method: fullscreen outputs and the history toggle
        call_to(&conn, BUS_NAME, ENGINE_PATH, BUS_NAME, "SetFullscreenOutputs", Some((vec!["DP-1".to_string()],).to_variant())).unwrap();
        wait(&ctx, "fullscreen outputs", || backend.fullscreen_outputs() == ["DP-1"]);
        assert!(got(Change::Windows));
        call_to(&conn, BUS_NAME, ENGINE_PATH, BUS_NAME, "ToggleHistory", Some(("tok-2",).to_variant())).unwrap();
        wait(&ctx, "toggle", || got(Change::ToggleHistory { output: String::new(), token: "tok-2".into() }));
        backend.history_shown("DP-1", 400);
        wait(&ctx, "panel open", || backend.history_panel() == Some(("DP-1".to_string(), 400)));
        assert!(got(Change::HistoryPanel));
        backend.history_shown("", 0);
        wait(&ctx, "panel closed", || backend.history_panel().is_none());

        // ---- a job (what a file manager does), driven from the second connection
        let (job_seen, _job_sub) = collect(&other, "org.kde.JobViewV2", None);
        let view = call_to(&other, "org.kde.JobViewServer", "/JobViewServer", "org.kde.JobViewServer", "requestView", Some(("kate", "kate", 3i32).to_variant()))
            .unwrap()
            .child_value(0)
            .get::<String>()
            .unwrap();
        let job = |m: &str, a: Option<Variant>| call_to(&other, "org.kde.JobViewServer", &view, "org.kde.JobViewV2", m, a).unwrap();
        job("setInfoMessage", Some(("Copying files",).to_variant()));
        job("setPercent", Some((40u32,).to_variant()));
        wait(&ctx, "the job is live", || backend.live().iter().any(|l| l.id & JOB_FLAG != 0 && l.job.as_ref().is_some_and(|j| j.percent == 40)));
        let jl = backend.live().into_iter().find(|l| l.id & JOB_FLAG != 0).unwrap();
        let jid = jl.id;
        let info = jl.job.clone().unwrap();
        assert_eq!(info.state, JobState::Running);
        assert_eq!(info.fraction, Some(0.4));
        assert!(!info.label.is_empty(), "the bar label");
        assert!(jl.n.actions.buttons.iter().any(|(k, _)| k == "suspend") && jl.n.actions.buttons.iter().any(|(k, _)| k == "cancel"));
        wait(&ctx, "job progress property", || backend.job_progress() == (1, 40));
        assert!(backend.history().iter().any(|h| h.id == jid && h.job_running));
        backend.job_suspend(jid).unwrap();
        wait(&ctx, "suspendRequested", || job_seen.borrow().iter().any(|(n, _)| n == "suspendRequested"));
        backend.job_resume(jid).unwrap();
        wait(&ctx, "resumeRequested", || job_seen.borrow().iter().any(|(n, _)| n == "resumeRequested"));
        expect_refused(&ctx, &backend, || backend.invoke_action(jid, "bogus", ""), Refusal::UnknownAction);
        expect_refused(&ctx, &backend, || backend.job_suspend(n3), Refusal::UnknownAction); // a notification is not a job
        backend.job_cancel(jid).unwrap();
        wait(&ctx, "cancelRequested", || job_seen.borrow().iter().any(|(n, _)| n == "cancelRequested"));
        job("terminate", Some(("",).to_variant()));
        wait(&ctx, "the job stopped", || backend.history().iter().any(|h| h.id == jid && h.job.as_ref().is_some_and(|j| j.state == JobState::Stopped)));
        wait(&ctx, "no running jobs", || backend.job_progress().0 == 0);
        backend.dismiss(jid).unwrap();
        wait(&ctx, "the stopped job is gone", || backend.history().iter().all(|h| h.id != jid));

        // ---- DND
        let before = backend.errors().len();
        backend.set_dnd(true, 1000).expect("accepted at the call; the engine's refusal comes later");
        wait(&ctx, "the refusal of a DND end in the past", || backend.errors().len() > before);
        let past = backend.errors()[before].message.clone();
        assert!(past.contains("not in the future"), "message: {past}");
        let until = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 3600) as i64;
        backend.set_dnd(true, until).unwrap();
        wait(&ctx, "dnd on", || backend.dnd().status.on);
        let d = backend.dnd();
        assert_eq!((d.status.reasons.clone(), d.status.until_unix), (vec![Reason::Manual], until));
        assert!(got(Change::Dnd));
        backend.set_dnd(false, 0).unwrap();
        wait(&ctx, "dnd off", || !backend.dnd().status.on);

        // ---- MarkAllRead moves "last read" and reads everything
        backend.mark_all_read();
        wait(&ctx, "all read", || backend.history().iter().all(|h| h.read));
        assert!(backend.last_read_ms() > read_at_start, "last_read_ms {} vs {read_at_start}", backend.last_read_ms());

        // ---- N4: the history file (0600, no images), and a second backend that adopts instead of duplicating
        let written = backend.save_now().expect("history file written");
        // n2 (default action invoked) and n6 (replied) left the engine's history, so they left the file too
        assert_eq!(written, 5, "{written} entries");
        let mode = std::fs::metadata(&hist_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let file = HistoryFile::load(&hist_path).unwrap();
        for s in ["Plain one", "Critical", "Never times out", "With image", "Plain for timeout"] {
            assert!(file.records.iter().any(|r| r.summary == s), "{s} not in the file");
        }
        assert!(!file.records.iter().any(|r| r.summary == "Actions" || r.summary == "Reply"));
        let before: Vec<u32> = backend.history().iter().map(|h| h.id).collect();
        let second = DbusBackend::connect(conn.clone(), store.clone());
        assert_eq!(second.history().iter().map(|h| h.id).collect::<Vec<_>>(), before, "no entry listed twice");
        drop(second);

        // a monitor watcher's report that the NEW engine must still hear about after a restart (below)
        backend.set_screens_mirrored(true);
        wait(&ctx, "mirrored do-not-disturb before the restart", || backend.dnd().status.reasons.contains(&Reason::Mirrored));

        // ---- the engine dies: outcomes stop, live empties, the history stays from the file
        let kept: Vec<(String, bool, bool)> = backend.history().iter().filter(|h| h.job.is_none()).map(|h| (h.n.summary.clone(), h.dismissed, h.read)).collect();
        let live_before: Vec<u32> = backend.live().iter().map(|l| l.id).collect();
        drop(engine.take());
        wait(&ctx, "engine gone", || !backend.outcomes_allowed() && backend.live().is_empty());
        for id in &live_before {
            assert!(got(Change::Removed(*id)));
        }
        assert_eq!(backend.card_shown(n4), Err(Refusal::ShadowMode), "no answer from the engine");
        let restored = backend.history();
        assert_eq!(restored.iter().map(|h| (h.n.summary.clone(), h.dismissed, h.read)).collect::<Vec<_>>(), kept);
        assert!(restored.iter().all(|h| h.id >= LOCAL_ID_BASE && h.id < JOB_FLAG && h.expired && h.n.actions.buttons.is_empty()));
        let r1 = restored.iter().find(|h| h.n.summary == "Plain one").unwrap().id;
        let r3 = restored.iter().find(|h| h.n.summary == "Critical").unwrap().id;
        assert_eq!(backend.invoke_action(r1, "default", ""), Err(Refusal::UnknownId));
        backend.clear(&[r3]);
        wait(&ctx, "r3 cleared", || backend.history().iter().all(|h| h.id != r3));
        assert!(got(Change::Removed(r3)));
        assert_eq!(backend.save_now(), Some(restored.len() - 1));
        assert!(!HistoryFile::load(&hist_path).unwrap().records.iter().any(|r| r.summary == "Critical"));

        // ---- the engine comes back (a new one: empty, IDs from 1 again)
        engine = Some(start_engine(&bin, &address, &home, &format!("{home}/engine-2.log")));
        wait_for_engine(&conn);
        wait(&ctx, "engine back", || backend.outcomes_allowed());
        // (critical: do-not-disturb is on again by the time it arrives, see below, and only critical ones show then)
        let again = notify(&other, "After restart", &[], vec![("urgency", 2u8.to_variant())], -1);
        wait(&ctx, "new notification live", || backend.live().iter().any(|l| l.id == again));
        wait(&ctx, "the mirrored report was sent again to the new engine", || backend.dnd().status.reasons.contains(&Reason::Mirrored));
        backend.set_screens_mirrored(false);
        wait(&ctx, "mirrored off again", || !backend.dnd().status.on);
        assert!(backend.history().len() >= restored.len(), "the saved entries are still listed next to the new one");

        // ---- ClearAll empties everything, the file too
        backend.clear_all();
        wait(&ctx, "history empty", || backend.history().is_empty());
        assert_eq!(backend.save_now(), Some(0));
        assert!(HistoryFile::load(&hist_path).unwrap().records.is_empty());

        // ---- N12: the sound hints reach the frontend as sent (a card plays them, sound.rs; DND and suppress-sound are its rules)
        let s1 = notify(&other, "Sound by name", &[], vec![("sound-name", "message-new-instant".to_variant())], -1);
        let s2 = notify(&other, "Sound muted", &[], vec![("sound-file", "/usr/share/sounds/x.oga".to_variant()), ("suppress-sound", true.to_variant())], -1);
        wait(&ctx, "the sound notifications", || backend.live().iter().any(|l| l.id == s1) && backend.live().iter().any(|l| l.id == s2));
        let live_n = |id: u32| backend.live().into_iter().find(|l| l.id == id).unwrap().n;
        assert_eq!((live_n(s1).sound_name.as_str(), live_n(s1).suppress_sound), ("message-new-instant", false));
        assert_eq!((live_n(s2).sound_file.as_str(), live_n(s2).suppress_sound), ("/usr/share/sounds/x.oga", true));

        // ---- the feeders the engine cannot see for itself: the focused window and the mirrored screens
        backend.set_fullscreen_focused(true);
        wait(&ctx, "fullscreen do-not-disturb", || backend.dnd().status.reasons.contains(&Reason::Fullscreen));
        backend.set_fullscreen_focused(false);
        wait(&ctx, "fullscreen do-not-disturb off", || !backend.dnd().status.on);
        backend.set_screens_mirrored(true);
        wait(&ctx, "mirrored do-not-disturb", || backend.dnd().status.reasons.contains(&Reason::Mirrored));
        backend.set_screens_mirrored(false);
        wait(&ctx, "mirrored do-not-disturb off", || !backend.dnd().status.on);
        assert!(backend.fullscreen_outputs().is_empty() || backend.fullscreen_outputs() == ["DP-1"], "outputs are the window report's own, not the focus flag's");
        println!("all checks passed; changes seen: {}", changes.borrow().len());
    })
    .unwrap();

    // Stop the engine first (it may still be talking to the bus), then the bus.
    drop(engine);
    drop(daemon);
}
