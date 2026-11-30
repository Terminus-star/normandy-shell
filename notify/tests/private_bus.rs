//! The S1a round trip on a PRIVATE bus (docs/plan-notifications.md S1a). Ignored by default; run it with
//! `cargo test --release -p normandy-notify -- --ignored`.
//!
//! It starts its own `dbus-daemon --session --nofork --print-address=1`, runs the server there under the real name
//! `org.freedesktop.Notifications` (with `--takeover`, which only that private bus ever sees), and drives it with gio
//! as a client. The real session bus is never opened: the client connects by the private address only, and the
//! server gets that address as its DBUS_SESSION_BUS_ADDRESS.
//!
//! Both children die with the test, two ways: `PR_SET_PDEATHSIG` (SIGKILL when the thread that spawned them ends,
//! set with libc's prctl in `pre_exec`), and a Drop guard that stops (SIGTERM, then SIGKILL) and reaps them when the
//! test returns or panics. The daemon's socket lives in `CARGO_TARGET_TMPDIR` (inside target/), never in /tmp.

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use glib::prelude::ToVariant;
use glib::Variant;

const FDO: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const EXCESS: &str = "org.freedesktop.Notifications.Error.ExcessNotificationGeneration";

/// Stops and reaps the child when dropped (the test ends or panics): SIGTERM first, so dbus-daemon can remove its
/// socket file, then SIGKILL after 2 s if it is still there.
struct Guard(std::process::Child);

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: kill(2) on our own child's PID, which is not reaped yet (so the PID cannot have been reused).
        unsafe {
            libc::kill(self.0.id() as libc::pid_t, libc::SIGTERM);
        }
        let end = Instant::now() + Duration::from_secs(2);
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

type Signals = Rc<RefCell<Vec<(String, Variant)>>>;

fn collect(conn: &gio::DBusConnection, iface: &str) -> (Signals, gio::SignalSubscription) {
    let got: Signals = Rc::default();
    let sink = got.clone();
    let sub = conn.subscribe_to_signal(None, Some(iface), None, Some(PATH), None, gio::DBusSignalFlags::NONE, move |s| {
        sink.borrow_mut().push((s.signal_name.to_string(), s.parameters.clone()));
    });
    (got, sub)
}

/// Runs the private main context until `done` or the timeout.
fn pump(ctx: &glib::MainContext, timeout: Duration, done: impl Fn() -> bool) {
    let end = Instant::now() + timeout;
    while !done() && Instant::now() < end {
        while ctx.iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
    while ctx.iteration(false) {}
}

fn call(conn: &gio::DBusConnection, path: &str, iface: &str, method: &str, args: Option<Variant>) -> Result<Variant, glib::Error> {
    conn.call_sync(Some(FDO), path, iface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE)
}

fn notify(conn: &gio::DBusConnection, replaces: u32, summary: &str, actions: &[&str], hints: Vec<(&str, Variant)>, timeout: i32) -> Result<u32, glib::Error> {
    let hints: std::collections::HashMap<String, Variant> = hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let actions: Vec<String> = actions.iter().map(|s| s.to_string()).collect();
    let args = ("Private bus test", replaces, "", summary, "body", actions, hints, timeout).to_variant();
    call(conn, PATH, FDO, "Notify", Some(args)).map(|r| r.child_value(0).get::<u32>().unwrap())
}

fn test_call(conn: &gio::DBusConnection, method: &str, args: Variant) -> Result<Variant, glib::Error> {
    call(conn, "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify.Test", method, Some(args))
}

fn dump(conn: &gio::DBusConnection) -> String {
    call(conn, "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify", "Dump", None).unwrap().child_value(0).get::<String>().unwrap()
}

fn names(sig: &Signals, id: u32) -> Vec<String> {
    sig.borrow().iter().filter(|(_, p)| p.child_value(0).get::<u32>() == Some(id)).map(|(n, _)| n.clone()).collect()
}

#[test]
#[ignore = "starts a private dbus-daemon; run with --ignored"]
fn round_trip_on_a_private_bus() {
    // 1. The private bus.
    // Its socket goes in Cargo's per-test temp folder inside target/, not /tmp.
    let socket_dir = format!("unix:dir={}", env!("CARGO_TARGET_TMPDIR"));
    let mut daemon = spawn(
        Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1", "--address", &socket_dir]).stdout(Stdio::piped()),
    );
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let address = address.trim().to_string();
    assert!(address.starts_with("unix:"), "dbus-daemon printed {address:?}");

    // 2. The server, under the real fdo name, but only on that bus. Its state, config and plasmanotifyrc cascade
    //    point into a fresh folder of this run (inside target/), so the owner's real history and settings are
    //    never read or written.
    let home = format!("{}/private-bus-{}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::create_dir_all(&home).unwrap();
    let mut server = spawn(
        Command::new(env!("CARGO_BIN_EXE_normandy-notify"))
            .args(["--backend", "rust", "--bus-name", FDO, "--takeover", "--headless"])
            .env("XDG_STATE_HOME", format!("{home}/state"))
            .env("XDG_CONFIG_HOME", format!("{home}/config"))
            .env("XDG_CONFIG_DIRS", format!("{home}/xdg"))
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("NORMANDY_NOTIFY_TEST", "1")
            .stdout(Stdio::piped()),
    );
    let (tx, lines) = mpsc::channel::<String>();
    let out = server.0.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });

    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let conn = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let other = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();

        // 3. Wait for OUR server to own the name before the first Notify: a Notify to an unowned name would be
        //    D-Bus-activated into plasma_waitforname (plan F3), even on a private --session bus.
        let has_owner = || {
            conn.call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameHasOwner",
                Some(&(FDO,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|r| r.child_value(0).get::<bool>())
            .unwrap_or(false)
        };
        let end = Instant::now() + Duration::from_secs(10);
        while !has_owner() {
            assert!(Instant::now() < end, "the server never owned {FDO}");
            std::thread::sleep(Duration::from_millis(20));
        }

        let (sig, _sub) = collect(&conn, FDO);
        let (other_sig, _other_sub) = collect(&other, FDO);
        let (props, _props_sub) = collect(&conn, "org.freedesktop.DBus.Properties");

        // research 1.6
        let caps = call(&conn, PATH, FDO, "GetCapabilities", None).unwrap().child_value(0).get::<Vec<String>>().unwrap();
        // "sound": built since 2026-11-29 (sound.rs), so apps send sound hints to us instead of playing their own
        for c in ["body-hyperlinks", "body-markup", "actions", "inline-reply", "sound", "x-kde-urls", "inhibitions"] {
            assert!(caps.iter().any(|x| x == c), "capability {c} missing: {caps:?}");
        }
        let info = call(&conn, PATH, FDO, "GetServerInformation", None).unwrap();
        assert_eq!(info.child_value(0).get::<String>().as_deref(), Some("Normandy"));

        // research 1.2 #1, #6: first ID 1; an identical one within 1 s is refused with the named D-Bus error.
        assert_eq!(notify(&conn, 0, "one", &[], vec![], -1).unwrap(), 1);
        let err = notify(&conn, 0, "one", &[], vec![], -1).unwrap_err();
        assert_eq!(gio::DBusError::remote_error(&err).as_deref(), Some(EXCESS));
        // A replace keeps the ID.
        assert_eq!(notify(&conn, 1, "one, updated", &[], vec![], -1).unwrap(), 1);

        // research 1.5: an action: ActivationToken, then ActionInvoked, then NotificationClosed(3), in that order.
        let id = notify(&conn, 0, "act", &["default", "Open", "ok", "OK"], vec![("desktop-entry", "org.example.test".to_variant())], -1).unwrap();
        assert_eq!(id, 3, "the refused duplicate used up ID 2, as KDE's counter does");
        test_call(&conn, "Invoke", (id, "ok").to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || names(&sig, 3).len() >= 3);
        assert_eq!(names(&sig, 3), ["ActivationToken", "ActionInvoked", "NotificationClosed"]);
        let closed3 = sig.borrow().iter().find(|(n, p)| n == "NotificationClosed" && p.child_value(0).get::<u32>() == Some(3)).unwrap().1.clone();
        assert_eq!(closed3.child_value(1).get::<u32>(), Some(3));

        // research 1.4-1.5: a reply goes to the sender only, with no ActionInvoked, then reason 3.
        let id = notify(&conn, 0, "reply", &["inline-reply", "Reply"], vec![], -1).unwrap();
        test_call(&other, "Reply", (id, "hello").to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || names(&sig, id).len() >= 2 && !names(&other_sig, id).is_empty());
        assert_eq!(names(&sig, id), ["NotificationReplied", "NotificationClosed"]);
        assert_eq!(names(&other_sig, id), ["NotificationClosed"], "another client sees the close but never the reply");

        // research 1.3: the app's CloseNotification on an unknown ID still signals reason 3.
        call(&conn, PATH, FDO, "CloseNotification", Some((999u32,).to_variant())).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, 999).is_empty());
        let c = sig.borrow().iter().find(|(_, p)| p.child_value(0).get::<u32>() == Some(999)).unwrap().1.clone();
        assert_eq!(c.child_value(1).get::<u32>(), Some(3));

        // research 4.6 + owner override M14: X = reason 2, and the entry stays (dismissed).
        let id = notify(&conn, 0, "dismiss", &[], vec![], -1).unwrap();
        test_call(&conn, "Dismiss", (id,).to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, id).is_empty());
        let reason = sig.borrow().iter().rev().find(|(_, p)| p.child_value(0).get::<u32>() == Some(id)).unwrap().1.child_value(1).get::<u32>();
        assert_eq!(reason, Some(2));
        assert!(dump(&conn).lines().any(|l| l.starts_with(&format!("id={id} ")) && l.contains("dismissed=true")));

        // research 4.6: a card timeout without actions -> reason 1.
        let id = notify(&conn, 0, "plain timeout", &[], vec![], -1).unwrap();
        test_call(&conn, "CardShown", (id,).to_variant()).unwrap();
        assert!(dump(&conn).lines().any(|l| l.starts_with(&format!("id={id} ")) && l.contains("safety_in_ms=none")), "a card switches the safety timer off");
        test_call(&conn, "CardTimeout", (id,).to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, id).is_empty());
        assert_eq!(names(&sig, id), ["NotificationClosed"]);

        // research 4.6: with an action -> expired locally, nothing on D-Bus.
        let soft = notify(&conn, 0, "soft", &["default", "Open"], vec![], -1).unwrap();
        test_call(&conn, "CardShown", (soft,).to_variant()).unwrap();
        test_call(&conn, "CardTimeout", (soft,).to_variant()).unwrap();

        // research 3.2: the safety timer's expiry is always reason 1.
        let id = notify(&conn, 0, "safety", &[], vec![], -1).unwrap();
        test_call(&conn, "FireSafety", (id,).to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, id).is_empty());
        assert_eq!(names(&sig, id), ["NotificationClosed"]);
        assert!(names(&sig, soft).is_empty(), "the soft expiry sent nothing");
        assert!(dump(&conn).lines().any(|l| l.starts_with(&format!("id={soft} ")) && l.contains("expired=soft") && l.contains("actions=default")));

        // research 1.5: KDE's InvokeAction emits ActionInvoked only.
        let id = notify(&conn, 0, "manager", &["ok", "OK"], vec![], -1).unwrap();
        call(&conn, PATH, "org.kde.NotificationManager", "InvokeAction", Some((id, "ok").to_variant())).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, id).is_empty());
        std::thread::sleep(Duration::from_millis(200));
        pump(&ctx, Duration::from_millis(100), || false);
        assert_eq!(names(&sig, id), ["ActionInvoked"]);

        // research 1.7: Inhibit / UnInhibit and the Inhibited property.
        let inhibited = || {
            call(&conn, PATH, "org.freedesktop.DBus.Properties", "Get", Some((FDO, "Inhibited").to_variant()))
                .unwrap()
                .child_value(0)
                .as_variant()
                .unwrap()
                .get::<bool>()
                .unwrap()
        };
        assert!(!inhibited());
        let hints: std::collections::HashMap<String, Variant> = Default::default();
        let cookie = call(&conn, PATH, FDO, "Inhibit", Some(("", "testing", hints).to_variant())).unwrap().child_value(0).get::<u32>().unwrap();
        assert!(inhibited());
        call(&conn, PATH, FDO, "UnInhibit", Some((cookie,).to_variant())).unwrap();
        assert!(!inhibited());
        pump(&ctx, Duration::from_secs(3), || props.borrow().len() >= 2);
        assert_eq!(props.borrow().len(), 2, "PropertiesChanged on and off");

        // research 2.2, 4.3: critical = no card timer, no safety timer.
        let id = notify(&conn, 0, "critical", &[], vec![("urgency", 2u8.to_variant())], 5000).unwrap();
        let line = dump(&conn).lines().find(|l| l.starts_with(&format!("id={id} "))).unwrap().to_string();
        assert!(line.contains("timeout=0") && line.contains("card_timeout_ms=none") && line.contains("safety_in_ms=none"), "{line}");

        // The test methods refuse what a card could not do.
        let err = test_call(&conn, "Invoke", (1u32, "nope").to_variant()).unwrap_err();
        assert_eq!(gio::DBusError::remote_error(&err).as_deref(), Some("io.github.terminus_star.NormandyNotify.Error.UnknownAction"));
    })
    .unwrap();

    // 4. The headless lines, in order.
    let mut got = Vec::new();
    let end = Instant::now() + Duration::from_secs(3);
    while got.len() < 21 && Instant::now() < end {
        if let Ok(l) = lines.recv_timeout(Duration::from_millis(100)) {
            got.push(l);
        }
    }
    // S5: the Inhibit / UnInhibit pair switches do-not-disturb on and off (headless prints "DND on|off reasons").
    let want = [
        "ADD 1", "REPLACE 1", "ADD 3", "ACTION 3 ok", "CLOSE 3 3", "ADD 4", "REPLY 4", "CLOSE 4 3", "CLOSE 999 3", "ADD 5", "CLOSE 5 2", "ADD 6",
        "CLOSE 6 1", "ADD 7", "ADD 8", "CLOSE 8 1", "ADD 9", "ACTION 9 ok", "DND on app", "DND off", "ADD 10",
    ];
    assert_eq!(got, want);
    drop(server);
    drop(daemon);
}

/// S4 (S3 gap 3): the bus dies BEFORE the server. gio-rs's name-lost callback used to get a NULL connection there and
/// abort the process without saving the history. Now every exit path ends in main's tail: the history file is written
/// and the process exits with code 1 (the name was lost), not by a signal.
#[test]
#[ignore = "starts a private dbus-daemon; run with --ignored"]
fn history_is_saved_when_the_bus_dies_first() {
    let socket_dir = format!("unix:dir={}", env!("CARGO_TARGET_TMPDIR"));
    let mut daemon = spawn(
        Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1", "--address", &socket_dir]).stdout(Stdio::piped()),
    );
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let address = address.trim().to_string();
    assert!(address.starts_with("unix:"), "dbus-daemon printed {address:?}");
    let home = format!("{}/bus-dies-{}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::create_dir_all(&home).unwrap();
    let hist = format!("{home}/state/normandy-shell/notifications.hist");
    let mut server = spawn(
        Command::new(env!("CARGO_BIN_EXE_normandy-notify"))
            .args(["--backend", "rust", "--bus-name", FDO, "--takeover", "--headless"])
            .env("XDG_STATE_HOME", format!("{home}/state"))
            .env("XDG_CONFIG_HOME", format!("{home}/config"))
            .env("XDG_CONFIG_DIRS", format!("{home}/xdg"))
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env_remove("NORMANDY_NOTIFY_TEST")
            .stdout(Stdio::null())
            .stderr(Stdio::piped()),
    );
    let err = server.0.stderr.take().unwrap();
    let (tx, err_lines) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let conn = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let owned = conn
                .call_sync(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    "org.freedesktop.DBus",
                    "NameHasOwner",
                    Some(&(FDO,).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    1000,
                    gio::Cancellable::NONE,
                )
                .ok()
                .and_then(|r| r.child_value(0).get::<bool>())
                .unwrap_or(false);
            if owned {
                break;
            }
            assert!(Instant::now() < end, "the server never owned {FDO}");
            std::thread::sleep(Duration::from_millis(20));
        }
        // No desktop entry and no /etc/xdg in this run's cascade: nothing hides it from the history.
        notify(&conn, 0, "kept across the crash", &[], vec![], -1).unwrap();
        conn.close_sync(gio::Cancellable::NONE).unwrap();
    })
    .unwrap();
    // The bus goes first (SIGKILL: no goodbye to its clients).
    let _ = daemon.0.kill();
    let _ = daemon.0.wait();
    let end = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(s) = server.0.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < end, "the server did not exit after its bus died");
        std::thread::sleep(Duration::from_millis(20));
    };
    // Reaped: the guard must not signal that PID again.
    std::mem::forget(server);
    let stderr: Vec<String> = err_lines.try_iter().collect();
    assert_eq!(status.code(), Some(1), "exit code 1 (bus lost), not killed by a signal: {status:?}; stderr {stderr:?}");
    assert!(stderr.iter().any(|l| l.contains("history saved")), "the exit path saved the history: {stderr:?}");
    let text = std::fs::read_to_string(&hist).expect("history file");
    assert_eq!(text.lines().filter(|l| l.starts_with("n\t")).count(), 1, "{text}");
    // Also reaped above.
    std::mem::forget(daemon);
}

/// S3: the public frontend methods of io.github.terminus_star.NormandyNotify (what our cards call in process, and what another
/// frontend calls over D-Bus), on a headless server: no windows, no test interface.
#[test]
#[ignore = "starts a private dbus-daemon; run with --ignored"]
fn frontend_methods_on_a_private_bus() {
    const CTL: &str = "io.github.terminus_star.NormandyNotify";
    const CTL_PATH: &str = "/io/github/terminus_star/NormandyNotify";
    let socket_dir = format!("unix:dir={}", env!("CARGO_TARGET_TMPDIR"));
    let mut daemon = spawn(
        Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1", "--address", &socket_dir]).stdout(Stdio::piped()),
    );
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let address = address.trim().to_string();
    assert!(address.starts_with("unix:"), "dbus-daemon printed {address:?}");
    let home = format!("{}/frontend-bus-{}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::create_dir_all(format!("{home}/xdg")).unwrap();
    // S4 (S3 gap 1): this run's plasmanotifyrc cascade silences the popups of one notifyrc service.
    std::fs::write(format!("{home}/xdg/plasmanotifyrc"), "[Services][silenced]\nShowPopups=false\n").unwrap();
    let server = spawn(
        Command::new(env!("CARGO_BIN_EXE_normandy-notify"))
            .args(["--backend", "rust", "--bus-name", FDO, "--takeover", "--headless"])
            .env("XDG_STATE_HOME", format!("{home}/state"))
            .env("XDG_CONFIG_HOME", format!("{home}/config"))
            .env("XDG_CONFIG_DIRS", format!("{home}/xdg"))
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env_remove("NORMANDY_NOTIFY_TEST")
            .stdout(Stdio::null()),
    );
    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let conn = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        // Wait for OUR server to own the name before the first call to it: a call to an unowned name would be
        // D-Bus-activated into plasma_waitforname on this --session bus (plan F3).
        let has_owner = || {
            conn.call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameHasOwner",
                Some(&(FDO,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                1000,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|r| r.child_value(0).get::<bool>())
            .unwrap_or(false)
        };
        let end = Instant::now() + Duration::from_secs(10);
        while !has_owner() {
            assert!(Instant::now() < end, "the server never owned {FDO}");
            std::thread::sleep(Duration::from_millis(20));
        }
        let (sig, _sub) = collect(&conn, FDO);
        let updates: Signals = Rc::default();
        let sink = updates.clone();
        let _ctl_sub = conn.subscribe_to_signal(None, Some(CTL), None, Some(CTL_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
            sink.borrow_mut().push((s.signal_name.to_string(), s.parameters.clone()));
        });
        let ctl = |method: &str, args: Variant| call(&conn, CTL_PATH, CTL, method, Some(args));
        let line = |id: u32| dump(&conn).lines().find(|l| l.starts_with(&format!("id={id} "))).unwrap_or_default().to_string();

        // GetNotifications carries the card timeout: -1 -> KDE's default 5000 (no plasmanotifyrc here).
        let id = notify(&conn, 0, "token", &["default", "Open"], vec![("desktop-entry", "org.example.test".to_variant())], -1).unwrap();
        let list = call(&conn, CTL_PATH, CTL, "GetNotifications", None).unwrap().child_value(0);
        let first = list.child_value(0).get::<std::collections::HashMap<String, Variant>>().unwrap();
        assert_eq!(first.get("card_timeout").and_then(|v| v.get::<i32>()), Some(5000));

        // research 3.2 hand-over: CardShown stops the safety timer, CardGone starts it again.
        ctl("CardShown", (id,).to_variant()).unwrap();
        assert!(line(id).contains("on_card=true") && line(id).contains("safety_in_ms=none"), "{}", line(id));
        ctl("CardGone", (id,).to_variant()).unwrap();
        assert!(line(id).contains("on_card=false") && !line(id).contains("safety_in_ms=none"), "{}", line(id));

        // research 4.6: MarkRead (hover) is announced once.
        ctl("MarkRead", (id,).to_variant()).unwrap();
        ctl("MarkRead", (id,).to_variant()).unwrap();
        assert!(line(id).contains("read=true"));
        pump(&ctx, Duration::from_millis(300), || false);
        let updated = |id: u32| updates.borrow().iter().filter(|(n, p)| n == "NotificationUpdated" && p.child_value(0).get::<u32>() == Some(id)).count();
        assert_eq!(updated(id), 1);

        // research 1.5: InvokeAction sends the frontend's token first, then ActionInvoked, then reason 3.
        ctl("InvokeAction", (id, "default", "tok-123").to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || names(&sig, id).len() >= 3);
        assert_eq!(names(&sig, id), ["ActivationToken", "ActionInvoked", "NotificationClosed"]);
        let token = sig.borrow().iter().find(|(n, _)| n == "ActivationToken").unwrap().1.child_value(1).get::<String>();
        assert_eq!(token.as_deref(), Some("tok-123"));

        // CardTimeout only for a notification on a card; then hard (no actions) = reason 1.
        let plain = notify(&conn, 0, "plain", &[], vec![], -1).unwrap();
        let err = ctl("CardTimeout", (plain,).to_variant()).unwrap_err();
        assert_eq!(gio::DBusError::remote_error(&err).as_deref(), Some("io.github.terminus_star.NormandyNotify.Error.UnknownId"));
        ctl("CardShown", (plain,).to_variant()).unwrap();
        ctl("CardTimeout", (plain,).to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, plain).is_empty());
        assert!(line(plain).contains("expired=hard"));

        // A soft expiry sends nothing to the app but is announced to frontends (the entry is no longer live).
        let soft = notify(&conn, 0, "soft", &["ok", "OK"], vec![], -1).unwrap();
        ctl("CardShown", (soft,).to_variant()).unwrap();
        let before = updated(soft);
        ctl("CardTimeout", (soft,).to_variant()).unwrap();
        pump(&ctx, Duration::from_millis(300), || false);
        assert!(names(&sig, soft).is_empty() && line(soft).contains("expired=soft"));
        assert_eq!(updated(soft), before + 1);

        // Dismiss: reason 2, kept (M14). An unknown action is refused.
        let x = notify(&conn, 0, "x", &["ok", "OK"], vec![], -1).unwrap();
        let err = ctl("InvokeAction", (x, "nope", "").to_variant()).unwrap_err();
        assert_eq!(gio::DBusError::remote_error(&err).as_deref(), Some("io.github.terminus_star.NormandyNotify.Error.UnknownAction"));
        ctl("Dismiss", (x,).to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, x).is_empty());
        let reason = sig.borrow().iter().find(|(n, p)| n == "NotificationClosed" && p.child_value(0).get::<u32>() == Some(x)).unwrap().1.child_value(1).get::<u32>();
        assert_eq!(reason, Some(2));
        assert!(line(x).contains("dismissed=true"));

        // UpdateWindows takes the KWin report payload; Dump counts the reports and shows the fullscreen outputs.
        ctl("UpdateWindows", ("-\u{1E}eDP-1\u{1E}",).to_variant()).unwrap();
        let head = dump(&conn).lines().next().unwrap().to_string();
        assert!(head.contains("window_reports=1") && head.contains("fullscreen=eDP-1"), "{head}");

        // ---- S4 ----
        let ids_of = |method: &str| -> Vec<u32> {
            let list = call(&conn, CTL_PATH, CTL, method, None).unwrap().child_value(0);
            (0..list.n_children())
                .filter_map(|i| list.child_value(i).get::<std::collections::HashMap<String, Variant>>())
                .filter_map(|d| d.get("id").and_then(|v| v.get::<u32>()))
                .collect()
        };
        // S3 gap 1: an app that silenced its popups gets no popup (not in GetNotifications) but is in the history.
        let quiet = notify(&conn, 0, "quiet", &[], vec![("x-kde-appname", "silenced".to_variant())], -1).unwrap();
        assert!(!ids_of("GetNotifications").contains(&quiet));
        assert!(ids_of("GetHistory").contains(&quiet));
        assert!(line(quiet).contains("popup=false") && !line(quiet).contains("safety_in_ms=none"), "on the safety timer: {}", line(quiet));

        // Capabilities: inline-reply, x-kde-urls and body-hyperlinks are built.
        let caps = call(&conn, PATH, FDO, "GetCapabilities", None).unwrap().child_value(0).get::<Vec<String>>().unwrap();
        assert!(caps.iter().any(|c| c == "inline-reply") && caps.iter().any(|c| c == "x-kde-urls"));
        assert!(caps.iter().any(|c| c == "body-hyperlinks"), "{caps:?}");

        // research 1.4-1.5: the public Reply goes to the sender only (another connection sent it), then reason 3.
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let sender = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let (sender_sig, _sender_sub) = collect(&sender, FDO);
        let chat = notify(&sender, 0, "chat", &["inline-reply", "Reply"], vec![("x-kde-reply-placeholder-text", "Answer".to_variant())], -1).unwrap();
        ctl("Reply", (chat, "on my way").to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || names(&sender_sig, chat).len() >= 2 && !names(&sig, chat).is_empty());
        assert_eq!(names(&sender_sig, chat), ["NotificationReplied", "NotificationClosed"]);
        let text = sender_sig.borrow().iter().find(|(n, _)| n == "NotificationReplied").unwrap().1.child_value(1).get::<String>();
        assert_eq!(text.as_deref(), Some("on my way"));
        assert_eq!(names(&sig, chat), ["NotificationClosed"], "the other client never sees the reply");
        let err = ctl("Reply", (plain, "x").to_variant()).unwrap_err();
        assert_eq!(gio::DBusError::remote_error(&err).as_deref(), Some("io.github.terminus_star.NormandyNotify.Error.UnknownAction"));

        // research 4.6: a URL opened from a popup = reason 2 and removed (M15); resident = kept, soft.
        let urls = vec!["file:///tmp/a.txt".to_string(), "file:///tmp/b.png".to_string()];
        let files = notify(&conn, 0, "files", &[], vec![("x-kde-urls", urls.to_variant())], -1).unwrap();
        assert!(line(files).contains("urls=2") && line(files).contains("card_timeout_ms=10000"), "+5 s for urls: {}", line(files));
        ctl("UrlOpened", (files, false).to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, files).is_empty());
        let reason = sig.borrow().iter().find(|(n, p)| n == "NotificationClosed" && p.child_value(0).get::<u32>() == Some(files)).unwrap().1.child_value(1).get::<u32>();
        assert_eq!(reason, Some(2));
        assert!(line(files).is_empty(), "removed");
        let kept = notify(&conn, 0, "kept", &[], vec![("x-kde-urls", urls.to_variant()), ("resident", true.to_variant())], -1).unwrap();
        ctl("UrlOpened", (kept, false).to_variant()).unwrap();
        assert!(line(kept).contains("expired=soft"), "{}", line(kept));

        // Clear(ids): exactly these go (a live one gets reason 2); unknown IDs are skipped.
        let a = notify(&conn, 0, "clear a", &[], vec![], -1).unwrap();
        let b = notify(&conn, 0, "clear b", &[], vec![], -1).unwrap();
        ctl("Clear", (vec![a, 9999u32],).to_variant()).unwrap();
        pump(&ctx, Duration::from_secs(3), || !names(&sig, a).is_empty());
        assert!(line(a).is_empty() && !line(b).is_empty());

        // HistoryShown -> the HistoryPanel property; LastRead moves with MarkAllRead.
        let prop = |name: &str| {
            call(&conn, CTL_PATH, "org.freedesktop.DBus.Properties", "Get", Some((CTL, name).to_variant())).unwrap().child_value(0).as_variant().unwrap()
        };
        assert_eq!(prop("HistoryPanel").get::<(String, i32)>(), Some((String::new(), 0)));
        ctl("HistoryShown", ("eDP-1", 306i32).to_variant()).unwrap();
        assert_eq!(prop("HistoryPanel").get::<(String, i32)>(), Some(("eDP-1".to_string(), 306)));
        assert!(dump(&conn).lines().next().unwrap().contains("history_open=true"));
        ctl("HistoryShown", ("eDP-1", 0i32).to_variant()).unwrap();
        assert_eq!(prop("HistoryPanel").get::<(String, i32)>(), Some((String::new(), 0)));
        assert_eq!(prop("LastRead").get::<i64>(), Some(0));
        call(&conn, CTL_PATH, CTL, "MarkAllRead", None).unwrap();
        assert!(prop("LastRead").get::<i64>().unwrap() > 0);
    })
    .unwrap();
    drop(server);
    drop(daemon);
}

/// KConfig's local DateTime for `unix` (what Plasma's bell writes into `[DoNotDisturb] Until`).
fn kconfig_local(unix: i64) -> String {
    let d = glib::DateTime::from_unix_local(unix).unwrap();
    format!("{},{},{},{},{},{}", d.year(), d.month(), d.day_of_month(), d.hour(), d.minute(), d.second())
}

/// S5: do not disturb on a headless server. SetDnd and the four properties, the shared `Until` in a scratch
/// plasmanotifyrc (the rest of the file kept byte for byte, KConfig's ConfigChanged sent), the cards rule during DND
/// (critical only), the end-of-DND soft expiry and summary, the summary's button, the activation token passed through
/// ToggleHistoryWithToken, an app's Inhibit released when the app leaves the bus, the fullscreen trigger with Plasma's
/// "switch off" override and its WhenFullscreen switch, and Plasma's bell writing Until itself.
#[test]
#[ignore = "starts a private dbus-daemon; run with --ignored"]
fn do_not_disturb_on_a_private_bus() {
    const CTL: &str = "io.github.terminus_star.NormandyNotify";
    const CTL_PATH: &str = "/io/github/terminus_star/NormandyNotify";
    let socket_dir = format!("unix:dir={}", env!("CARGO_TARGET_TMPDIR"));
    let mut daemon = spawn(
        Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1", "--address", &socket_dir]).stdout(Stdio::piped()),
    );
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let address = address.trim().to_string();
    assert!(address.starts_with("unix:"), "dbus-daemon printed {address:?}");
    // The cascade: the /etc/xdg lines that matter (research 5) and a user file of the owner's shape. Both are copies
    // in this run's folder inside target/; the real ~/.config/plasmanotifyrc is never touched.
    let home = format!("{}/dnd-bus-{}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    for d in ["xdg", "config"] {
        std::fs::create_dir_all(format!("{home}/{d}")).unwrap();
    }
    std::fs::write(format!("{home}/xdg/plasmanotifyrc"), "[Applications][@other]\nShowInHistory=false\n[Services][libnotificationmanager]\nShowInHistory=false\n").unwrap();
    let user_file = format!("{home}/config/plasmanotifyrc");
    let original = "# a comment\n[Applications][org.kde.discover]\nShowInHistory=false\nShowPopups=false\n\n[Notifications]\nLowPriorityHistory=true\n";
    std::fs::write(&user_file, original).unwrap();
    let server = spawn(
        Command::new(env!("CARGO_BIN_EXE_normandy-notify"))
            .args(["--backend", "rust", "--bus-name", FDO, "--takeover", "--headless"])
            .env("XDG_STATE_HOME", format!("{home}/state"))
            .env("XDG_CONFIG_HOME", format!("{home}/config"))
            .env("XDG_CONFIG_DIRS", format!("{home}/xdg"))
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env_remove("NORMANDY_NOTIFY_TEST")
            .stdout(Stdio::null()),
    );
    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let conn = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let has_owner = || {
            conn.call_sync(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", Some(&(FDO,).to_variant()), None, gio::DBusCallFlags::NONE, 1000, gio::Cancellable::NONE)
                .ok()
                .and_then(|r| r.child_value(0).get::<bool>())
                .unwrap_or(false)
        };
        let end = Instant::now() + Duration::from_secs(10);
        while !has_owner() {
            assert!(Instant::now() < end, "the server never owned {FDO}");
            std::thread::sleep(Duration::from_millis(20));
        }
        let ctl_signals: Signals = Rc::default();
        let sink = ctl_signals.clone();
        let _ctl_sub = conn.subscribe_to_signal(None, Some(CTL), None, Some(CTL_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
            sink.borrow_mut().push((s.signal_name.to_string(), s.parameters.clone()));
        });
        let props: Signals = Rc::default();
        let sink = props.clone();
        let _props_sub = conn.subscribe_to_signal(None, Some("org.freedesktop.DBus.Properties"), Some("PropertiesChanged"), Some(CTL_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
            sink.borrow_mut().push((s.signal_name.to_string(), s.parameters.clone()));
        });
        let kconfig: Signals = Rc::default();
        let sink = kconfig.clone();
        let _kconfig_sub = conn.subscribe_to_signal(None, Some("org.kde.kconfig.notify"), Some("ConfigChanged"), Some("/plasmanotifyrc"), None, gio::DBusSignalFlags::NONE, move |s| {
            sink.borrow_mut().push((s.signal_name.to_string(), s.parameters.clone()));
        });
        let ctl = |method: &str, args: Option<Variant>| call(&conn, CTL_PATH, CTL, method, args);
        let prop = |name: &str| call(&conn, CTL_PATH, "org.freedesktop.DBus.Properties", "Get", Some((CTL, name).to_variant())).unwrap().child_value(0).as_variant().unwrap();
        let dnd = || prop("Dnd").get::<bool>().unwrap();
        let reason = || prop("DndReason").get::<String>().unwrap();
        let inhibited = || {
            call(&conn, PATH, "org.freedesktop.DBus.Properties", "Get", Some((FDO, "Inhibited").to_variant())).unwrap().child_value(0).as_variant().unwrap().get::<bool>().unwrap()
        };
        let ids_of = |method: &str| -> Vec<u32> {
            let list = ctl(method, None).unwrap().child_value(0);
            (0..list.n_children()).filter_map(|i| list.child_value(i).get::<std::collections::HashMap<String, Variant>>()?.get("id")?.get::<u32>()).collect()
        };
        let line = |id: u32| dump(&conn).lines().find(|l| l.starts_with(&format!("id={id} "))).unwrap_or_default().to_string();
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let toggles = || -> Vec<(String, String)> {
            ctl_signals.borrow().iter().filter(|(n, _)| n == "HistoryToggleRequested").filter_map(|(_, p)| p.get::<(String, String)>()).collect()
        };

        // Off at start.
        assert!(!dnd() && reason().is_empty() && prop("DndUntil").get::<i64>() == Some(0) && !inhibited());

        // 1. Manual, for an hour: the four properties, Inhibited, the file (rest kept) and KConfig's signal.
        let until = now() + 3600;
        ctl("SetDnd", Some((true, until).to_variant())).unwrap();
        assert!(dnd() && inhibited());
        assert_eq!(reason(), "manual");
        assert_eq!(prop("DndUntil").get::<i64>(), Some(until));
        let text = std::fs::read_to_string(&user_file).unwrap();
        assert_eq!(text, format!("{original}\n[DoNotDisturb]\nUntil={}\n", kconfig_local(until)), "only the Until group was added");
        assert!(pump_until(&ctx, || !kconfig.borrow().is_empty()), "no ConfigChanged on /plasmanotifyrc");
        let changed = kconfig.borrow()[0].1.child_value(0).get::<std::collections::HashMap<String, Vec<Vec<u8>>>>().unwrap();
        assert_eq!(changed.get("DoNotDisturb"), Some(&vec![b"Until".to_vec()]));
        assert!(
            pump_until(&ctx, || props.borrow().iter().any(|(_, p)| glib::VariantDict::new(Some(&p.child_value(1))).contains("Dnd"))),
            "Dnd was not announced with PropertiesChanged"
        );

        // 2. During DND: a normal one gets no card but reaches the history (a bare one, @other, too: it arrived during
        //    DND); a critical one gets a card.
        let normal = notify(&conn, 0, "during dnd", &[], vec![], -1).unwrap();
        let critical = notify(&conn, 0, "critical during dnd", &[], vec![("urgency", 2u8.to_variant())], -1).unwrap();
        let live = ids_of("GetNotifications");
        assert!(live.contains(&critical) && !live.contains(&normal), "live: {live:?}");
        assert!(ids_of("GetHistory").contains(&normal));
        assert!(line(normal).contains("dnd=true") && line(normal).contains("popup=false"), "{}", line(normal));

        // 3. Off: Plasma's revokeInhibitions; the file back as it was; the tagged ones soft-expired (no late popup);
        //    one summary, low and not in the history.
        ctl("SetDnd", Some((false, 0i64).to_variant())).unwrap();
        assert!(!dnd() && !inhibited());
        assert_eq!(std::fs::read_to_string(&user_file).unwrap(), original, "the file is byte for byte the original again");
        assert!(line(normal).contains("expired=soft") && line(critical).contains("expired=soft"));
        let live = ids_of("GetNotifications");
        assert_eq!(live.len(), 1, "only the summary is live: {live:?}");
        let summary = live[0];
        assert!(!ids_of("GetHistory").contains(&summary), "the libnotificationmanager service is hidden from the history");
        let list = ctl("GetNotifications", None).unwrap().child_value(0);
        let d = list.child_value(0).get::<std::collections::HashMap<String, Variant>>().unwrap();
        assert_eq!(d.get("summary").and_then(|v| v.get::<String>()).as_deref(), Some("Unread Notifications"));
        assert_eq!(d.get("body").and_then(|v| v.get::<String>()).as_deref(), Some("2 notifications were received while Do Not Disturb was active."));
        assert_eq!(d.get("urgency").and_then(|v| v.get::<u8>()), Some(0));

        // 4. The summary's button opens the history, passing the click's token; the summary goes.
        ctl("InvokeAction", Some((summary, "show", "token-of-the-click").to_variant())).unwrap();
        assert!(pump_until(&ctx, || toggles().contains(&(String::new(), "token-of-the-click".to_string()))), "{:?}", toggles());
        assert!(line(summary).is_empty(), "the summary is gone");

        // 5. The token pass-through, and the old one-argument form (token "").
        ctl("ToggleHistoryWithToken", Some(("eDP-1", "abc").to_variant())).unwrap();
        ctl("ToggleHistory", Some(("HDMI-A-1",).to_variant())).unwrap();
        assert!(pump_until(&ctx, || toggles().len() >= 3), "{:?}", toggles());
        assert_eq!(toggles()[1..], [("eDP-1".to_string(), "abc".to_string()), ("HDMI-A-1".to_string(), String::new())]);

        // 6. An end in the past is refused.
        let err = ctl("SetDnd", Some((true, now() - 10).to_variant())).unwrap_err();
        assert_eq!(gio::DBusError::remote_error(&err).as_deref(), Some("org.freedesktop.DBus.Error.InvalidArgs"));
        assert!(!dnd());

        // 7. An app's Inhibit: its cookie is tied to its unique name; when it leaves the bus, DND ends.
        let app = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let hints: std::collections::HashMap<String, Variant> = Default::default();
        app.call_sync(Some(FDO), PATH, FDO, "Inhibit", Some(&("", "testing", hints).to_variant()), None, gio::DBusCallFlags::NONE, 3000, gio::Cancellable::NONE).unwrap();
        assert!(dnd());
        assert_eq!(reason(), "app");
        let apps = prop("DndApps").get::<Vec<(String, String)>>().unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].1, "testing");
        app.close_sync(gio::Cancellable::NONE).unwrap();
        assert!(pump_until(&ctx, || !dnd()), "the inhibition outlived its app");
        assert!(prop("DndApps").get::<Vec<(String, String)>>().unwrap().is_empty());

        // 8. The focused window fullscreen (WhenFullscreen defaults to true); Plasma's switch-off overrides it until
        //    the input changes.
        ctl("UpdateFocus", Some((true,).to_variant())).unwrap();
        assert!(dnd());
        assert_eq!(reason(), "fullscreen");
        ctl("SetDnd", Some((false, 0i64).to_variant())).unwrap();
        assert!(!dnd(), "switched off while the fullscreen window stays focused");
        ctl("UpdateFocus", Some((false,).to_variant())).unwrap();
        ctl("UpdateFocus", Some((true,).to_variant())).unwrap();
        assert!(dnd(), "the next fullscreen focus turns it on again");
        // System Settings switches WhenFullscreen off: the plasmanotifyrc watch reads it, DND goes off.
        std::fs::write(&user_file, format!("{original}\n[DoNotDisturb]\nWhenFullscreen=false\n")).unwrap();
        assert!(pump_until(&ctx, || !dnd()), "WhenFullscreen=false was not picked up");
        ctl("UpdateFocus", Some((false,).to_variant())).unwrap();

        // 9. Plasma's bell writes Until itself, through KConfig (kwriteconfig6 writes a temporary file and renames it
        //    over, as Plasma does; only into this run's XDG_CONFIG_HOME): we follow, and when it is removed, DND ends.
        let status = Command::new("kwriteconfig6")
            .args(["--file", "plasmanotifyrc", "--group", "DoNotDisturb", "--key", "Until", &kconfig_local(now() + 600)])
            .env("XDG_CONFIG_HOME", format!("{home}/config"))
            .status()
            .expect("kwriteconfig6");
        assert!(status.success());
        assert!(pump_until(&ctx, || dnd() && reason() == "manual"), "Plasma's Until was not picked up: {}", reason());
        std::fs::write(&user_file, original).unwrap();
        assert!(pump_until(&ctx, || !dnd()), "the removed Until was not picked up");
    })
    .unwrap();
    drop(server);
    drop(daemon);
}

/// `pump` for up to 5 s; true when `done` became true.
fn pump_until(ctx: &glib::MainContext, done: impl Fn() -> bool) -> bool {
    pump(ctx, Duration::from_secs(5), &done);
    done()
}

// ---- S6: jobs (docs/research-kde-notifications.md 6; KDE's JobViewServer / kuiserver) ----

const JOBVIEW: &str = "org.kde.JobViewServer";
const KUISERVER: &str = "org.kde.kuiserver";
const GUARD: &str = "io.github.terminus_star.NormandyNotifyService";

fn has_owner(conn: &gio::DBusConnection, name: &str) -> bool {
    conn.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(name,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|r| r.child_value(0).get::<bool>())
    .unwrap_or(false)
}

fn call_at(conn: &gio::DBusConnection, dest: &str, path: &str, iface: &str, method: &str, args: Option<Variant>) -> Result<Variant, glib::Error> {
    conn.call_sync(Some(dest), path, iface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE)
}

/// One list's dictionary of `id` (GetNotifications or GetHistory).
fn entry(conn: &gio::DBusConnection, list: &str, id: u32) -> Option<std::collections::HashMap<String, Variant>> {
    let r = call(conn, "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify", list, None).ok()?;
    let all: Vec<std::collections::HashMap<String, Variant>> = r.child_value(0).get().unwrap_or_default();
    all.into_iter().find(|d| d.get("id").and_then(|v| v.get::<u32>()) == Some(id))
}

fn key_str(d: &std::collections::HashMap<String, Variant>, k: &str) -> String {
    d.get(k).and_then(|v| v.get::<String>()).unwrap_or_default()
}

fn key_u32(d: &std::collections::HashMap<String, Variant>, k: &str) -> u32 {
    d.get(k).and_then(|v| v.get::<u32>()).unwrap_or(u32::MAX)
}

/// The job server's `requestView` (V2) from `conn`: the job's ID (the last part of its path) and the path.
fn request_v2(conn: &gio::DBusConnection, hints: Vec<(&str, Variant)>) -> (u32, String) {
    let hints: std::collections::HashMap<String, Variant> = hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let r = call_at(conn, JOBVIEW, "/JobViewServer", "org.kde.JobViewServerV2", "requestView", Some(("org.kde.dolphin", 3i32, hints).to_variant())).unwrap();
    let path = r.child_value(0).str().unwrap().to_string();
    let id = path.rsplit('/').next().unwrap().parse::<u32>().unwrap();
    (id, path)
}

fn update(conn: &gio::DBusConnection, path: &str, props: Vec<(&str, Variant)>) {
    let props: std::collections::HashMap<String, Variant> = props.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    call_at(conn, JOBVIEW, path, "org.kde.JobViewV3", "update", Some((props,).to_variant())).unwrap();
}

fn terminate(conn: &gio::DBusConnection, path: &str, code: u32, message: &str) {
    let hints: std::collections::HashMap<String, Variant> = Default::default();
    call_at(conn, JOBVIEW, path, "org.kde.JobViewV3", "terminate", Some((code, message, hints).to_variant())).unwrap();
}

/// The signals a client receives on its job objects: (path, interface, name).
type JobSignals = Rc<RefCell<Vec<(String, String, String)>>>;

fn job_signals(conn: &gio::DBusConnection) -> (JobSignals, gio::SignalSubscription) {
    let got: JobSignals = Rc::default();
    let sink = got.clone();
    let sub = conn.subscribe_to_signal(None, None, None, None, None, gio::DBusSignalFlags::NONE, move |s| {
        if s.object_path.starts_with("/io/github/terminus_star/NormandyNotify/jobs/") {
            sink.borrow_mut().push((s.object_path.to_string(), s.interface_name.to_string(), s.signal_name.to_string()));
        }
    });
    (got, sub)
}

#[test]
#[ignore = "starts a private dbus-daemon; run with --ignored"]
fn jobs_on_a_private_bus() {
    let socket_dir = format!("unix:dir={}", env!("CARGO_TARGET_TMPDIR"));
    let mut daemon = spawn(
        Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1", "--address", &socket_dir]).stdout(Stdio::piped()),
    );
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let address = address.trim().to_string();
    assert!(address.starts_with("unix:"), "dbus-daemon printed {address:?}");
    let home = format!("{}/private-bus-jobs-{}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::create_dir_all(&home).unwrap();
    let server_cmd = |args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_normandy-notify"));
        c.args(["--backend", "rust"]).args(args)
            .env("XDG_STATE_HOME", format!("{home}/state"))
            .env("XDG_CONFIG_HOME", format!("{home}/config"))
            .env("XDG_CONFIG_DIRS", format!("{home}/xdg"))
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("HOME", &home)
            .stdout(Stdio::piped());
        c
    };

    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let conn = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let wait_for = |name: &str| {
            let end = Instant::now() + Duration::from_secs(10);
            while !has_owner(&conn, name) {
                assert!(Instant::now() < end, "nobody owned {name}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };

        // 1. Without --takeover the job and guard names are refused as --bus-name, and a server does not take them.
        let refused = server_cmd(&["--bus-name", JOBVIEW, "--headless"]).status().unwrap();
        assert_eq!(refused.code(), Some(2), "org.kde.JobViewServer without --takeover is refused");
        let refused = server_cmd(&["--bus-name", GUARD, "--headless"]).status().unwrap();
        assert_eq!(refused.code(), Some(2), "the guard name without --takeover is refused");
        let plain = spawn(&mut server_cmd(&["--headless"]));
        wait_for("io.github.terminus_star.NormandyNotify.Test");
        assert!(!has_owner(&conn, JOBVIEW) && !has_owner(&conn, KUISERVER) && !has_owner(&conn, GUARD), "no --takeover: the job and guard names stay free");
        drop(plain);

        // 2. With --takeover: all four names (the guard first; a second copy fails here).
        let mut server = spawn(server_cmd(&["--bus-name", FDO, "--takeover", "--headless"]).env("NORMANDY_NOTIFY_TEST", "1"));
        let (tx, lines) = mpsc::channel::<String>();
        let out = server.0.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        let seen: Rc<RefCell<Vec<String>>> = Rc::default();
        let saw = |want: &str| {
            let end = Instant::now() + Duration::from_secs(5);
            loop {
                while let Ok(l) = lines.try_recv() {
                    seen.borrow_mut().push(l);
                }
                if seen.borrow().iter().any(|l| l == want) {
                    return true;
                }
                if Instant::now() > end {
                    return false;
                }
                while ctx.iteration(false) {}
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        for n in [GUARD, FDO, JOBVIEW, KUISERVER] {
            wait_for(n);
        }
        // S8: a second copy exits at the guard name and never asks for the fdo name.
        let second = server_cmd(&["--bus-name", "io.github.terminus_star.NormandyNotify.Test2", "--takeover", "--headless"]).status().unwrap();
        assert_eq!(second.code(), Some(1), "the second copy stops at the taken guard name");
        assert!(has_owner(&conn, FDO), "the first copy still owns the fdo name");

        // 3. kuiserver as KDE answers it; KIO's check: /JobViewServer through org.kde.kuiserver has the V2 interface.
        let xml = call_at(&conn, KUISERVER, "/JobViewServer", "org.freedesktop.DBus.Introspectable", "Introspect", None).unwrap();
        let xml = xml.child_value(0).get::<String>().unwrap();
        for iface in ["org.kde.JobViewServerV2", "org.kde.JobViewServer", "org.kde.kuiserver"] {
            assert!(xml.contains(&format!("\"{iface}\"")), "{iface} missing at /JobViewServer");
        }
        let kui = |method: &str, args: Option<Variant>| call_at(&conn, KUISERVER, "/JobViewServer", "org.kde.kuiserver", method, args);
        assert_eq!(kui("requiresJobTracker", None).unwrap().child_value(0).get::<bool>(), Some(false), "KIO must not also show its dialog");
        assert_eq!(kui("registeredJobContacts", None).unwrap().child_value(0).get::<Vec<String>>(), Some(vec![]));
        let e = kui("registerService", Some(("org.example", "/x").to_variant())).unwrap_err();
        assert!(e.to_string().contains("NotSupported"), "registerService is defunct: {e}");
        let (kui_sig, _kui_sub) = collect_on(&conn, "org.kde.kuiserver", "/JobViewServer");

        // 4. A job from a separate client connection (the app).
        let app = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let (sig, _sig_sub) = job_signals(&app);
        let (id, path) = request_v2(&app, vec![("title", "Copying".to_variant()), ("totalFiles", 3u64.to_variant())]);
        assert!(saw(&format!("JOB REQUEST {id} v2")));
        update(&app, &path, vec![("percent", 10u32.to_variant()), ("destUrl", format!("file://{home}/Docs").to_variant())]);
        // 500 ms before it shows (no `immediate`)
        std::thread::sleep(Duration::from_millis(200));
        assert!(entry(&conn, "GetNotifications", id).is_none(), "not before 500 ms");
        assert!(saw(&format!("JOB SHOW {id}")));
        let d = entry(&conn, "GetNotifications", id).expect("shown after 500 ms");
        assert_eq!((key_str(&d, "job_state"), key_u32(&d, "percent"), key_str(&d, "summary")), ("running".into(), 10, "Copying".into()));
        assert_eq!(key_str(&d, "body"), "3 files to ~/Docs", "KDE's text, the home folder as ~");
        // the desktop file's Name (read from the system's XDG data dirs), else the test process's name
        assert!(!key_str(&d, "app_name").is_empty(), "an app name");
        assert_eq!(d.get("actions").and_then(|v| v.get::<Vec<String>>()), Some(vec!["suspend".into(), "Pause".into(), "cancel".into(), "Cancel".into()]));
        assert!(pump_until(&ctx, || kui_sig.borrow().iter().any(|(n, _)| n == "jobUrlsChanged")), "jobUrlsChanged");
        let props = |name: &str| {
            call(&conn, "/io/github/terminus_star/NormandyNotify", "org.freedesktop.DBus.Properties", "Get", Some(("io.github.terminus_star.NormandyNotify", name).to_variant()))
                .unwrap()
                .child_value(0)
                .as_variant()
                .unwrap()
                .get::<u32>()
                .unwrap()
        };
        assert_eq!((props("JobCount"), props("JobPercent")), (1, 10));

        // 5. Pause / Resume: our methods only ask; the app reports the state.
        let ctl = |method: &str, id: u32| call(&conn, "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify", method, Some((id,).to_variant()));
        ctl("JobSuspend", id).unwrap();
        assert!(pump_until(&ctx, || sig.borrow().iter().any(|(p, i, n)| *p == path && i == "org.kde.JobViewV3" && n == "suspendRequested")), "suspendRequested on V3");
        assert!(sig.borrow().iter().any(|(_, i, n)| i == "org.kde.JobViewV2" && n == "suspendRequested"), "and on V2");
        assert_eq!(key_str(&entry(&conn, "GetNotifications", id).unwrap(), "job_state"), "running", "only asked");
        update(&app, &path, vec![("suspended", true.to_variant())]);
        let d = entry(&conn, "GetNotifications", id).unwrap();
        assert_eq!((key_str(&d, "job_state"), key_str(&d, "summary")), ("suspended".into(), "Copying (Paused)".into()));
        assert!(ctl("JobSuspend", id).unwrap_err().to_string().contains("NotNow"), "already paused");
        ctl("JobResume", id).unwrap();
        assert!(pump_until(&ctx, || sig.borrow().iter().any(|(_, _, n)| n == "resumeRequested")));
        update(&app, &path, vec![("suspended", false.to_variant()), ("percent", 70u32.to_variant())]);
        assert_eq!(key_str(&entry(&conn, "GetNotifications", id).unwrap(), "job_state"), "running");

        // 6. The X on a running job minimises it: no popup, still in the history; Clear leaves it.
        call(&conn, "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify", "Dismiss", Some((id,).to_variant())).unwrap();
        assert!(entry(&conn, "GetNotifications", id).is_none(), "minimised: no card");
        call(&conn, "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify", "Clear", Some((vec![id],).to_variant())).unwrap();
        let h = entry(&conn, "GetHistory", id).expect("a running job is not closable");
        assert_eq!(h.get("job_minimised").and_then(|v| v.get::<bool>()), Some(true));
        assert_eq!(h.get("read").and_then(|v| v.get::<bool>()), Some(true), "jobs are always read");

        // 7. Finished OK: the same entry changes state, back on a card, Open offered; its object goes.
        terminate(&app, &path, 0, "");
        assert!(saw(&format!("JOB FINISH {id} error=0")));
        let d = entry(&conn, "GetNotifications", id).expect("un-minimised on finish");
        assert_eq!((key_str(&d, "job_state"), key_str(&d, "summary")), ("finished".into(), "Copying (Finished)".into()));
        assert_eq!(d.get("actions").and_then(|v| v.get::<Vec<String>>()), Some(vec!["open".into(), "Open Containing Folder".into()]));
        assert_eq!(key_str(&d, "effective_dest_url"), format!("file://{home}/Docs"));
        assert_eq!(props("JobCount"), 0);
        pump(&ctx, Duration::from_millis(100), || false);
        assert!(call_at(&app, JOBVIEW, &path, "org.kde.JobViewV3", "update", Some((std::collections::HashMap::<String, Variant>::new(),).to_variant())).is_err(), "the object is gone");
        // headless: Open removes it and only prints (nothing is launched in a test)
        call(&conn, "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify", "InvokeAction", Some((id, "open", "").to_variant())).unwrap();
        assert!(saw(&format!("JOB OPEN {id}")) && saw(&format!("JOB REMOVE {id}")));
        assert!(entry(&conn, "GetHistory", id).is_none());

        // 8. Cancelled by the app: gone silently. Cancel the app ignores: forced after 2 s.
        let (c1, p1) = request_v2(&app, vec![("immediate", true.to_variant()), ("title", "Moving".to_variant())]);
        assert!(saw(&format!("JOB SHOW {c1}")), "immediate with a title: at once");
        ctl("JobCancel", c1).unwrap();
        assert!(pump_until(&ctx, || sig.borrow().iter().any(|(p, _, n)| *p == p1 && n == "cancelRequested")));
        terminate(&app, &p1, 1, "");
        assert!(saw(&format!("JOB REMOVE {c1}")));
        assert!(entry(&conn, "GetHistory", c1).is_none(), "a cancelled job vanishes");
        let (c2, _p2) = request_v2(&app, vec![("immediate", true.to_variant()), ("title", "Moving".to_variant())]);
        let t0 = Instant::now();
        ctl("JobCancel", c2).unwrap();
        assert!(saw(&format!("JOB REMOVE {c2}")), "forced after 2 s");
        assert!(t0.elapsed() >= Duration::from_millis(1900), "not before the 2 s");

        // 9. A short job (done within 500 ms) never shows.
        let (s1, ps1) = request_v2(&app, vec![("title", "Stat".to_variant())]);
        terminate(&app, &ps1, 0, "");
        assert!(saw(&format!("JOB REMOVE {s1}")));
        assert!(!seen.borrow().iter().any(|l| *l == format!("JOB SHOW {s1}")));

        // 10. V2's setters and an error (setError, then terminate(s)).
        let (e1, pe1) = request_v2(&app, vec![("immediate", true.to_variant())]);
        let v2 = |method: &str, args: Variant| call_at(&app, JOBVIEW, &pe1, "org.kde.JobViewV2", method, Some(args)).unwrap();
        v2("setInfoMessage", ("Copying",).to_variant());
        v2("setTotalAmount", (2048u64, "bytes").to_variant());
        v2("setProcessedAmount", (1024u64, "bytes").to_variant());
        v2("setPercent", (50u32,).to_variant());
        v2("setDestUrl", (format!("{home}/Out/").to_variant(),).to_variant());
        assert_eq!(v2("setDescriptionField", (0u32, "Source", "/a").to_variant()).child_value(0).get::<bool>(), Some(false), "KDE answers false");
        let d = entry(&conn, "GetNotifications", e1).expect("shown by its first title");
        assert_eq!((key_str(&d, "dest_url"), key_str(&d, "progress_label")), (format!("file://{home}/Out"), "50% \u{b7} 1.0 KiB of 2.0 KiB".to_string()));
        v2("setError", (3u32,).to_variant());
        v2("terminate", ("Disk full",).to_variant());
        assert!(saw(&format!("JOB FINISH {e1} error=3")));
        let d = entry(&conn, "GetNotifications", e1).unwrap();
        let card_timeout = d.get("card_timeout").and_then(|v| v.get::<i32>());
        assert_eq!((key_str(&d, "job_state"), key_str(&d, "body"), card_timeout), ("failed".into(), "Disk full".into(), Some(0)), "an error stays");

        // 11. V1 still works.
        let r = call_at(&app, JOBVIEW, "/JobViewServer", "org.kde.JobViewServer", "requestView", Some(("someapp", "folder", 1i32).to_variant())).unwrap();
        let v1 = r.child_value(0).str().unwrap().rsplit('/').next().unwrap().parse::<u32>().unwrap();
        assert!(saw(&format!("JOB REQUEST {v1} v1")));

        // 12. The app leaves the bus: its unfinished jobs fail (a persistent error card), as KDE's.
        let app2 = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let (g1, _) = request_v2(&app2, vec![("immediate", true.to_variant()), ("title", "Copying".to_variant())]);
        assert!(saw(&format!("JOB SHOW {g1}")));
        app2.close_sync(gio::Cancellable::NONE).unwrap();
        assert!(saw(&format!("JOB FINISH {g1} error=175")));
        let d = entry(&conn, "GetNotifications", g1).unwrap();
        assert_eq!((key_str(&d, "job_state"), key_str(&d, "job_error_text")), ("failed".into(), "Application closed unexpectedly.".into()));

        // 13. A notification never takes a job's ID; CloseNotification of a job's ID leaves the job alone.
        let n = notify(&conn, g1, "replaces a job's id?", &[], vec![], -1).unwrap();
        assert_ne!(n, g1);
        call(&conn, PATH, FDO, "CloseNotification", Some((g1,).to_variant())).unwrap();
        assert!(entry(&conn, "GetHistory", g1).is_some(), "the job is still there");
        assert!(dump(&conn).contains(&format!("job id={g1} state=Stopped error=175")));
        drop(server);
    })
    .unwrap();
    drop(daemon);
}

/// Signals of `iface` at `path` (any sender).
fn collect_on(conn: &gio::DBusConnection, iface: &str, path: &str) -> (Signals, gio::SignalSubscription) {
    let got: Signals = Rc::default();
    let sink = got.clone();
    let sub = conn.subscribe_to_signal(None, Some(iface), None, Some(path), None, gio::DBusSignalFlags::NONE, move |s| {
        sink.borrow_mut().push((s.signal_name.to_string(), s.parameters.clone()));
    });
    (got, sub)
}
