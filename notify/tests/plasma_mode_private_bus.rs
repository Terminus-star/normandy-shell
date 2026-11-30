//! `normandy-notify` in its default `--backend plasma` mode (docs/plan-notify-engine.md, E2 follow-ups a, b, d) against the
//! real engine of normandy-menu, on a PRIVATE bus: the bell's interface `io.github.terminus_star.NormandyNotify` is served again, backed by
//! the engine. Ignored by default; run it with
//! `cargo test --release -p normandy-notify --test plasma_mode_private_bus -- --ignored --nocapture`.
//!
//! Needs a normandy-menu built with the engine (default `scratch/notify-agent/menu-build/normandy-menu`, or the path in
//! `NORMANDY_MENU_BIN`). Same safety as dbus_backend_private_bus.rs: a `dbus-daemon` from a config WITHOUT service
//! directories, the engine headless (`QT_QPA_PLATFORM=offscreen`), config / state / data folders inside `CARGO_TARGET_TMPDIR`,
//! every connection to the private address, normandy-notify started `--headless` (never a window), and every child dies with
//! the test (PR_SET_PDEATHSIG and a Drop guard).

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use glib::prelude::ToVariant;
use glib::Variant;

const FDO: &str = "org.freedesktop.Notifications";
const FDO_PATH: &str = "/org/freedesktop/Notifications";
const ENGINE: &str = "io.github.terminus_star.NormandyNotifications";
const ENGINE_PATH: &str = "/io/github/terminus_star/NormandyNotifications";
const CONTROL: &str = "io.github.terminus_star.NormandyNotify";
const CONTROL_PATH: &str = "/io/github/terminus_star/NormandyNotify";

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

fn wait(ctx: &glib::MainContext, what: &str, done: impl Fn() -> bool) {
    pump(ctx, Duration::from_secs(8), &done);
    assert!(done(), "timed out waiting for: {what}");
}

fn call_to(conn: &gio::DBusConnection, dest: &str, path: &str, iface: &str, method: &str, args: Option<Variant>) -> Result<Variant, glib::Error> {
    conn.call_sync(Some(dest), path, iface, method, args.as_ref(), None, gio::DBusCallFlags::NO_AUTO_START, 5000, gio::Cancellable::NONE)
}

fn has_owner(conn: &gio::DBusConnection, name: &str) -> bool {
    call_to(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", Some((name,).to_variant()))
        .ok()
        .and_then(|r| r.child_value(0).get::<bool>())
        .unwrap_or(false)
}

fn wait_for(conn: &gio::DBusConnection, names: &[&str]) {
    let end = Instant::now() + Duration::from_secs(30);
    while !names.iter().all(|n| has_owner(conn, n)) {
        assert!(Instant::now() < end, "{names:?} never all owned; see the logs under target/tmp");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// All the control interface's properties, as a name -> value map.
fn props(conn: &gio::DBusConnection) -> std::collections::HashMap<String, Variant> {
    let r = call_to(conn, CONTROL, CONTROL_PATH, "org.freedesktop.DBus.Properties", "GetAll", Some((CONTROL,).to_variant())).unwrap();
    r.child_value(0).get::<std::collections::HashMap<String, Variant>>().unwrap()
}

/// One property of any object (`Properties.Get`), unwrapped from its variant.
fn props_of(conn: &gio::DBusConnection, name: &str, path: &str, iface: &str, prop: &str) -> Option<Variant> {
    let r = call_to(conn, name, path, "org.freedesktop.DBus.Properties", "Get", Some((iface, prop).to_variant())).ok()?;
    r.child_value(0).as_variant()
}

fn ctl(conn: &gio::DBusConnection, method: &str, args: Option<Variant>) -> Result<Variant, glib::Error> {
    call_to(conn, CONTROL, CONTROL_PATH, CONTROL, method, args)
}

#[test]
#[ignore = "starts a private dbus-daemon, normandy-menu --notify-engine and normandy-notify; run with --ignored"]
fn the_bell_interface_over_the_plasma_engine() {
    let bin = std::env::var_os("NORMANDY_MENU_BIN").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scratch/notify-agent/menu-build/normandy-menu"));
    assert!(bin.exists(), "no engine build at {}: build it or set NORMANDY_MENU_BIN", bin.display());
    let tmp = env!("CARGO_TARGET_TMPDIR");
    let home = format!("{tmp}/plasma-mode-{}", std::process::id());
    std::fs::create_dir_all(&home).unwrap();
    let xdg = |d: &str| format!("{home}/xdg/{d}");
    for d in ["config", "state", "cache", "data"] {
        std::fs::create_dir_all(xdg(d)).unwrap();
    }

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

    let env = |c: &mut Command| {
        c.env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("QT_QPA_PLATFORM", "offscreen")
            .env("XDG_CONFIG_HOME", xdg("config"))
            .env("XDG_STATE_HOME", xdg("state"))
            .env("XDG_CACHE_HOME", xdg("cache"))
            .env("XDG_DATA_HOME", xdg("data"))
            .env("HOME", &home);
    };
    let mut engine_cmd = Command::new(&bin);
    engine_cmd.arg("--notify-engine").stdout(Stdio::null()).stderr(Stdio::from(std::fs::File::create(format!("{home}/engine.log")).unwrap()));
    env(&mut engine_cmd);
    let engine = spawn(&mut engine_cmd);

    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let conn = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        let app = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();
        wait_for(&conn, &[ENGINE, FDO]);

        // The default backend is plasma: no --backend flag. --headless: never a window.
        let mut notify_cmd = Command::new(env!("CARGO_BIN_EXE_normandy-notify"));
        notify_cmd.arg("--headless").stdout(Stdio::null()).stderr(Stdio::from(std::fs::File::create(format!("{home}/notify.log")).unwrap()));
        env(&mut notify_cmd);
        let mut ours = spawn(&mut notify_cmd);
        wait_for(&conn, &[CONTROL]);

        // A second copy cannot take the control name (do-not-queue): it stops at once.
        let mut second_cmd = Command::new(env!("CARGO_BIN_EXE_normandy-notify"));
        second_cmd.arg("--headless").stdout(Stdio::null()).stderr(Stdio::null());
        env(&mut second_cmd);
        let second = second_cmd.status().unwrap();
        assert_eq!(second.code(), Some(1), "a second normandy-notify stops: the name is taken");
        // The Rust engine's options are refused without --backend rust.
        let mut refused_cmd = Command::new(env!("CARGO_BIN_EXE_normandy-notify"));
        refused_cmd.args(["--takeover", "--headless"]).stdout(Stdio::null()).stderr(Stdio::null());
        env(&mut refused_cmd);
        assert_eq!(refused_cmd.status().unwrap().code(), Some(2));

        // ---- every property the XML declares, with its declared type (the bell reads GetAll)
        let p = props(&conn);
        for (name, ty) in [
            ("UnreadCount", "u"),
            ("ExpiredCount", "u"),
            ("Mode", "s"),
            ("LastRead", "x"),
            ("HistoryPanel", "(si)"),
            ("Dnd", "b"),
            ("DndReason", "s"),
            ("DndUntil", "x"),
            ("DndApps", "a(ss)"),
            ("JobCount", "u"),
            ("JobPercent", "u"),
        ] {
            let v = p.get(name).unwrap_or_else(|| panic!("no property {name}"));
            assert_eq!(v.type_().as_str(), ty, "{name}");
        }
        assert_eq!(p["Mode"].get::<String>().as_deref(), Some("server"));
        assert_eq!(p["UnreadCount"].get::<u32>(), Some(0));

        // The bell's subscription: PropertiesChanged and the change signals.
        let changed: Rc<RefCell<Vec<(String, Variant)>>> = Rc::default();
        let sink = changed.clone();
        let _sub = conn.subscribe_to_signal(Some(CONTROL), None, None, Some(CONTROL_PATH), None, gio::DBusSignalFlags::NONE, move |s| {
            sink.borrow_mut().push((s.signal_name.to_string(), s.parameters.clone()));
        });
        let changed_prop = |name: &str| {
            changed.borrow().iter().any(|(n, p)| n == "PropertiesChanged" && p.child_value(1).get::<std::collections::HashMap<String, Variant>>().is_some_and(|d| d.contains_key(name)))
        };

        // ---- a notification: the model calls, and the bell's counts after its popup is gone
        let hints: std::collections::HashMap<String, Variant> = [("desktop-entry".to_string(), "org.kde.kate".to_variant())].into_iter().collect();
        let args = ("plasma-mode-test", 0u32, "", "Hello bell", "body text", vec!["default".to_string(), "Open".to_string()], hints, -1i32).to_variant();
        let id = call_to(&app, FDO, FDO_PATH, FDO, "Notify", Some(args)).unwrap().child_value(0).get::<u32>().unwrap();
        wait(&ctx, "NotificationAdded", || changed.borrow().iter().any(|(n, p)| n == "NotificationAdded" && p.child_value(0).get::<u32>() == Some(id)));
        let list = ctl(&conn, "GetNotifications", None).unwrap().child_value(0);
        assert_eq!(list.n_children(), 1);
        let item = list.child_value(0).get::<std::collections::HashMap<String, Variant>>().unwrap();
        assert_eq!(item["summary"].get::<String>().as_deref(), Some("Hello bell"));
        // (the engine's label for a "default" action is empty: only its presence counts)
        assert_eq!(item["actions"].get::<Vec<String>>().unwrap().first().map(String::as_str), Some("default"));
        assert_eq!(p["UnreadCount"].get::<u32>(), Some(0));
        // the popup's own timer runs out (what a card does): now it is history, unread
        ctl(&conn, "CardShown", Some((id,).to_variant())).unwrap();
        ctl(&conn, "CardTimeout", Some((id,).to_variant())).unwrap();
        wait(&ctx, "UnreadCount 1", || props(&conn)["UnreadCount"].get::<u32>() == Some(1));
        wait(&ctx, "PropertiesChanged for UnreadCount", || changed_prop("UnreadCount"));
        assert_eq!(props(&conn)["ExpiredCount"].get::<u32>(), Some(1));
        let history = ctl(&conn, "GetHistory", None).unwrap().child_value(0);
        assert_eq!(history.n_children(), 1);
        // MarkAllRead: the bell goes back to 0 unread
        ctl(&conn, "MarkAllRead", None).unwrap();
        wait(&ctx, "UnreadCount 0", || props(&conn)["UnreadCount"].get::<u32>() == Some(0));
        let dump = ctl(&conn, "Dump", None).unwrap().child_value(0).get::<String>().unwrap();
        assert!(dump.starts_with("mode=plasma") && !dump.contains("Hello bell"), "the dump never carries message text");

        // ---- the bell's history toggle: announced with ITS output (the engine's own signal has none)
        ctl(&conn, "ToggleHistoryWithToken", Some(("DP-9", "tok-bell").to_variant())).unwrap();
        wait(&ctx, "HistoryToggleRequested", || {
            changed.borrow().iter().any(|(n, p)| n == "HistoryToggleRequested" && p.child_value(0).get::<String>().as_deref() == Some("DP-9") && p.child_value(1).get::<String>().as_deref() == Some("tok-bell"))
        });

        // ---- DND from the bell: on, the properties follow, off again; a past end is refused as InvalidArgs
        let err = ctl(&conn, "SetDnd", Some((true, 1000i64).to_variant())).unwrap_err();
        assert_eq!(gio::DBusError::remote_error(&err).as_deref(), Some("org.freedesktop.DBus.Error.InvalidArgs"), "{err}");
        ctl(&conn, "SetDnd", Some((true, 0i64).to_variant())).unwrap();
        wait(&ctx, "Dnd on", || props(&conn)["Dnd"].get::<bool>() == Some(true));
        assert_eq!(props(&conn)["DndReason"].get::<String>().as_deref(), Some("manual"));
        assert!(changed_prop("Dnd"));
        ctl(&conn, "SetDnd", Some((false, 0i64).to_variant())).unwrap();
        wait(&ctx, "Dnd off", || props(&conn)["Dnd"].get::<bool>() == Some(false));

        // ---- what watch.js pushes: the focused window's fullscreen state is a do-not-disturb trigger ...
        ctl(&conn, "UpdateFocus", Some((true,).to_variant())).unwrap();
        wait(&ctx, "Dnd for a fullscreen focus", || props(&conn)["DndReason"].get::<String>().as_deref() == Some("fullscreen"));
        ctl(&conn, "UpdateFocus", Some((false,).to_variant())).unwrap();
        wait(&ctx, "Dnd off again", || props(&conn)["Dnd"].get::<bool>() == Some(false));
        // ... and the report's outputs reach the engine (the 0x1E / 0x1F format of common/src/kwin_report.rs)
        ctl(&conn, "UpdateWindows", Some(("0\u{1E}DP-1\u{1F}HDMI-A-1",).to_variant())).unwrap();
        let engine_outputs = || {
            call_to(&conn, ENGINE, ENGINE_PATH, "org.freedesktop.DBus.Properties", "Get", Some((ENGINE, "FullscreenOutputs").to_variant()))
                .ok()
                .and_then(|r| r.child_value(0).as_variant().and_then(|v| v.get::<Vec<String>>()))
                .unwrap_or_default()
        };
        wait(&ctx, "the engine's fullscreen outputs", || engine_outputs() == ["DP-1", "HDMI-A-1"]);
        ctl(&conn, "UpdateWindows", Some(("0\u{1E}",).to_variant())).unwrap();
        wait(&ctx, "no fullscreen outputs", || engine_outputs().is_empty());

        // ---- S7: the Flatpak route. The ENGINE serves Plasma's portal backend name itself, so nothing needs installing: what
        // xdg-desktop-portal would send for a Flatpak app's notification ...
        const PORTAL: &str = "org.freedesktop.impl.portal.desktop.plasmanotify"; // the engine's: libnotificationmanager serves it itself
        wait_for(&conn, &[PORTAL]);
        let button: std::collections::HashMap<String, Variant> =
            [("label".to_string(), "Reply".to_variant()), ("action".to_string(), "app.reply".to_variant()), ("target".to_string(), 7i32.to_variant())].into_iter().collect();
        let note: std::collections::HashMap<String, Variant> = [
            ("title".to_string(), "Flatpak says hi".to_variant()),
            ("body".to_string(), "from the sandbox".to_variant()),
            ("priority".to_string(), "high".to_variant()),
            ("icon".to_string(), ("themed", vec!["mail-unread".to_string()].to_variant()).to_variant()),
            ("buttons".to_string(), vec![button].to_variant()),
        ]
        .into_iter()
        .collect();
        let portal = |method: &str, args: Variant| call_to(&conn, PORTAL, "/org/freedesktop/portal/desktop", "org.freedesktop.impl.portal.Notification", method, Some(args));
        let ask = |m: &str| props_of(&conn, PORTAL, "/org/freedesktop/portal/desktop", "org.freedesktop.impl.portal.Notification", m);
        assert_eq!(ask("version").and_then(|v| v.get::<u32>()), Some(1));
        portal("AddNotification", ("org.example.App", "note-1", note).to_variant()).unwrap();
        // ... is an ordinary notification of the engine (here: live, from the app id, with the converted button)
        let find_live = || {
            let list = ctl(&conn, "GetNotifications", None).unwrap().child_value(0);
            (0..list.n_children())
                .filter_map(|i| list.child_value(i).get::<std::collections::HashMap<String, Variant>>())
                .find(|d| d["summary"].get::<String>().as_deref() == Some("Flatpak says hi"))
        };
        wait(&ctx, "the portal notification is live", || find_live().is_some());
        let live = find_live().unwrap();
        assert_eq!(live["actions"].get::<Vec<String>>().unwrap().first().map(String::as_str), Some("app.reply"), "the library keeps the portal's own action names for the buttons");
        let id = live["id"].get::<u32>().unwrap();
        assert!(id & 0x8000_0000 == 0 && id & 0x2000_0000 != 0, "a portal notification gets its own id range, not a job's: {id:#x}");
        // the same (app, id) replaces it, it does not add a second
        let again: std::collections::HashMap<String, Variant> = [("title".to_string(), "Flatpak says hi".to_variant()), ("body".to_string(), "second text".to_variant())].into_iter().collect();
        portal("AddNotification", ("org.example.App", "note-1", again).to_variant()).unwrap();
        wait(&ctx, "the replacement", || find_live().is_some_and(|d| d["body"].get::<String>().as_deref() == Some("second text")));
        let count = ctl(&conn, "GetNotifications", None).unwrap().child_value(0).n_children();
        assert_eq!(count, 1, "a replaced portal notification stays one notification");
        // a button: invoking it is accepted by the engine. (That the library then sends the portal's ActionInvoked to the app was
        // NOT seen on this private bus: nothing came; it needs a real xdg-desktop-portal and a Flatpak app, see the live checklist.)
        portal("AddNotification", ("org.example.App", "note-2", {
            let b: std::collections::HashMap<String, Variant> = [("label".to_string(), "Reply".to_variant()), ("action".to_string(), "app.reply".to_variant()), ("target".to_string(), 7i32.to_variant())].into_iter().collect();
            let n: std::collections::HashMap<String, Variant> = [("title".to_string(), "With button".to_variant()), ("buttons".to_string(), vec![b].to_variant())].into_iter().collect();
            n
        }).to_variant()).unwrap();
        let find_two = || {
            let list = ctl(&conn, "GetNotifications", None).unwrap().child_value(0);
            (0..list.n_children()).filter_map(|i| list.child_value(i).get::<std::collections::HashMap<String, Variant>>()).find(|d| d["summary"].get::<String>().as_deref() == Some("With button"))
        };
        wait(&ctx, "the button notification is live", || find_two().is_some());
        let two_id = find_two().unwrap()["id"].get::<u32>().unwrap();
        ctl(&conn, "InvokeAction", Some((two_id, "app.reply", "").to_variant())).unwrap();
        // (it also stayed on the list here: whether the library closes it, and tells the app, is part of that live check)
        // RemoveNotification (the app withdraws it) takes it off the list
        portal("RemoveNotification", ("org.example.App", "note-1").to_variant()).unwrap();
        wait(&ctx, "note-1 removed", || find_live().is_none());

        // ---- our spare backend (portal.rs; nothing routes to it, see notify/README.md): an ordinary Notify, and
        // the engine's ActionInvoked comes back as the portal's, with the portal's action name and target
        const OURS: &str = "org.freedesktop.impl.portal.desktop.normandy";
        wait_for(&conn, &[OURS]);
        let ours_invoked: Rc<RefCell<Vec<Variant>>> = Rc::default();
        let sink = ours_invoked.clone();
        let _ours_sub = conn.subscribe_to_signal(Some(OURS), Some("org.freedesktop.impl.portal.Notification"), Some("ActionInvoked"), None, None, gio::DBusSignalFlags::NONE, move |s| {
            sink.borrow_mut().push(s.parameters.clone());
        });
        let button: std::collections::HashMap<String, Variant> =
            [("label".to_string(), "Reply".to_variant()), ("action".to_string(), "app.reply".to_variant()), ("target".to_string(), 7i32.to_variant())].into_iter().collect();
        let note: std::collections::HashMap<String, Variant> = [("title".to_string(), "Spare backend".to_variant()), ("buttons".to_string(), vec![button].to_variant())].into_iter().collect();
        call_to(&conn, OURS, "/org/freedesktop/portal/desktop", "org.freedesktop.impl.portal.Notification", "AddNotification", Some(("org.example.Spare", "n-1", note).to_variant())).unwrap();
        let find_spare = || {
            let list = ctl(&conn, "GetNotifications", None).unwrap().child_value(0);
            (0..list.n_children()).filter_map(|i| list.child_value(i).get::<std::collections::HashMap<String, Variant>>()).find(|d| d["summary"].get::<String>().as_deref() == Some("Spare backend"))
        };
        wait(&ctx, "the spare backend's notification is live", || find_spare().is_some());
        let spare_id = find_spare().unwrap()["id"].get::<u32>().unwrap();
        ctl(&conn, "InvokeAction", Some((spare_id, "btn-0", "").to_variant())).unwrap();
        wait(&ctx, "the spare backend's ActionInvoked", || {
            ours_invoked.borrow().iter().any(|p| {
                p.child_value(0).get::<String>().as_deref() == Some("org.example.Spare")
                    && p.child_value(1).get::<String>().as_deref() == Some("n-1")
                    && p.child_value(2).get::<String>().as_deref() == Some("app.reply")
                    && p.child_value(3).n_children() == 1
            })
        });

        // ---- the engine goes: the bell still gets answers (Mode "shadow"), the frontend keeps running
        drop(engine);
        wait(&ctx, "Mode shadow", || props(&conn)["Mode"].get::<String>().as_deref() == Some("shadow"));
        assert!(ours.0.try_wait().unwrap().is_none(), "normandy-notify keeps running without the engine");

        // ---- SIGTERM: it stops cleanly (exit 0), the name is released
        // SAFETY: kill(2) on our own child's PID, which is not reaped yet.
        unsafe {
            libc::kill(ours.0.id() as libc::pid_t, libc::SIGTERM);
        }
        let end = Instant::now() + Duration::from_secs(5);
        let status = loop {
            if let Some(s) = ours.0.try_wait().unwrap() {
                break s;
            }
            assert!(Instant::now() < end, "normandy-notify did not stop on SIGTERM");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(status.code(), Some(0));
        assert!(!has_owner(&conn, CONTROL));
        println!("all checks passed");
    })
    .unwrap();
    drop(daemon);
}
