//! Shadow mode (plan S2) on a PRIVATE bus, against a fake plasmashell. Ignored by default; run it with
//! `cargo test --release -p normandy-notify -- --ignored`.
//!
//! The test process plays plasmashell: it owns `org.freedesktop.Notifications` on its own `dbus-daemon` BEFORE our
//! binary starts, accepts `RegisterWatcher` / `UnRegisterWatcher`, forwards notifications to our
//! `/NotificationWatcher` and broadcasts `NotificationClosed`. It then checks our `UnreadCount`, the history file, the
//! re-registration after a "plasmashell restart" (the name changes owner), that nobody else may feed the watcher, that
//! we never send anything on the fdo path, and that SIGTERM unregisters us.
//!
//! Children die with the test (PR_SET_PDEATHSIG plus a Drop guard, as in private_bus.rs); the bus socket and every
//! XDG folder of our binary are in a fresh folder under CARGO_TARGET_TMPDIR (inside target/), never in /tmp or the
//! owner's real folders.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use glib::prelude::ToVariant;
use glib::Variant;

const FDO: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const OURS: &str = "io.github.terminus_star.NormandyNotify";
const CONTROL: &str = "/io/github/terminus_star/NormandyNotify";

struct Guard(std::process::Child);

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: kill(2) on our own, not yet reaped child.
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

fn pump(ctx: &glib::MainContext, timeout: Duration, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + timeout;
    while !done() && Instant::now() < end {
        while ctx.iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
    while ctx.iteration(false) {}
    done()
}

fn bus_call(conn: &gio::DBusConnection, method: &str, args: Variant) -> Variant {
    conn.call_sync(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", method, Some(&args), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE)
        .unwrap()
}

/// The fake plasmashell's `org.kde.NotificationManager`: records (method, caller).
type Calls = Rc<RefCell<Vec<(String, String)>>>;

const MANAGER_XML: &str = r#"<node><interface name="org.kde.NotificationManager">
  <method name="RegisterWatcher"/><method name="UnRegisterWatcher"/>
  <method name="InvokeAction"><arg type="u" direction="in"/><arg type="s" direction="in"/></method>
</interface></node>"#;

fn fake_plasmashell(address: &str, calls: &Calls) -> (gio::DBusConnection, gio::RegistrationId) {
    let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
    let conn = gio::DBusConnection::for_address_sync(address, flags, None, gio::Cancellable::NONE).unwrap();
    let node = gio::DBusNodeInfo::for_xml(MANAGER_XML).unwrap();
    let info = node.lookup_interface("org.kde.NotificationManager").unwrap();
    let sink = calls.clone();
    let id = conn
        .register_object(PATH, &info)
        .method_call(move |_c, sender, _p, _i, method, _params, inv| {
            sink.borrow_mut().push((method.to_string(), sender.unwrap_or_default().to_string()));
            inv.return_value(None);
        })
        .build()
        .unwrap();
    // DO_NOT_QUEUE (4); 1 = primary owner.
    let reply = bus_call(&conn, "RequestName", (FDO, 4u32).to_variant());
    assert_eq!(reply.child_value(0).get::<u32>(), Some(1), "the fake owns {FDO}");
    (conn, id)
}

fn forward(fake: &gio::DBusConnection, watcher: &str, id: u32, summary: &str, hints: Vec<(&str, Variant)>) -> Result<Variant, glib::Error> {
    let hints: HashMap<String, Variant> = hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let args = (id, "Example", 0u32, "", summary, "a body", Vec::<String>::new(), hints, -1i32).to_variant();
    fake.call_sync(Some(watcher), "/NotificationWatcher", "org.kde.NotificationWatcher", "Notify", Some(&args), None, gio::DBusCallFlags::NONE, 3000, gio::Cancellable::NONE)
}

fn property(conn: &gio::DBusConnection, name: &str) -> Variant {
    conn.call_sync(Some(OURS), CONTROL, "org.freedesktop.DBus.Properties", "Get", Some(&("io.github.terminus_star.NormandyNotify", name).to_variant()), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE)
        .unwrap()
        .child_value(0)
        .as_variant()
        .unwrap()
}

fn control(conn: &gio::DBusConnection, method: &str, args: Option<Variant>) -> Variant {
    conn.call_sync(Some(OURS), CONTROL, "io.github.terminus_star.NormandyNotify", method, args.as_ref(), None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE)
        .unwrap()
}

fn unread(conn: &gio::DBusConnection) -> u32 {
    property(conn, "UnreadCount").get::<u32>().unwrap()
}

#[test]
#[ignore = "starts a private dbus-daemon; run with --ignored"]
fn shadow_mode_against_a_fake_plasmashell() {
    let home = format!("{}/shadow-bus-{}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    for d in ["state", "config", "xdg", "data/applications", "sysdata"] {
        std::fs::create_dir_all(format!("{home}/{d}")).unwrap();
    }
    // The cascade's system part (as /etc/xdg) hides @other; one installed app, so its notifications are not @other.
    std::fs::write(format!("{home}/xdg/plasmanotifyrc"), "[Applications][@other]\nShowInHistory=false\n").unwrap();
    std::fs::write(format!("{home}/data/applications/org.example.app.desktop"), "[Desktop Entry]\nType=Application\nName=Example App\n").unwrap();
    let hist = format!("{home}/state/normandy-shell/notifications.hist");

    let socket_dir = format!("unix:dir={}", env!("CARGO_TARGET_TMPDIR"));
    let mut daemon = spawn(Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1", "--address", &socket_dir]).stdout(Stdio::piped()));
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let address = address.trim().to_string();

    let ctx = glib::MainContext::new();
    let (ours, lines) = ctx.with_thread_default(|| {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let client = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();

        // Everything sent on the fdo path, with its sender: only the fake may appear there.
        let fdo_senders: Rc<RefCell<Vec<String>>> = Rc::default();
        let sink = fdo_senders.clone();
        let _fdo_sub = client.subscribe_to_signal(None, None, None, Some(PATH), None, gio::DBusSignalFlags::NONE, move |s| {
            sink.borrow_mut().push(s.sender_name.to_string());
        });
        let control_signals: Rc<RefCell<Vec<String>>> = Rc::default();
        let sink = control_signals.clone();
        let _control_sub = client.subscribe_to_signal(None, None, None, Some(CONTROL), None, gio::DBusSignalFlags::NONE, move |s| {
            sink.borrow_mut().push(s.signal_name.to_string());
        });

        // 1. The fake owns the fdo name first (plan F3: nothing may ever activate the real one).
        let calls: Calls = Rc::default();
        let (fake, fake_obj) = fake_plasmashell(&address, &calls);
        let fake_name = fake.unique_name().unwrap().to_string();

        // 2. Our binary, in shadow mode. --takeover and the fdo name are refused with --shadow.
        let refused = Command::new(env!("CARGO_BIN_EXE_normandy-notify")).args(["--backend", "rust", "--shadow", "--takeover"]).env("DBUS_SESSION_BUS_ADDRESS", &address).status().unwrap();
        assert_eq!(refused.code(), Some(2), "--shadow --takeover is refused");
        let refused = Command::new(env!("CARGO_BIN_EXE_normandy-notify")).args(["--backend", "rust", "--shadow", "--bus-name", FDO]).env("DBUS_SESSION_BUS_ADDRESS", &address).status().unwrap();
        assert_eq!(refused.code(), Some(2), "--shadow with the fdo name is refused");
        let mut ours = spawn(
            Command::new(env!("CARGO_BIN_EXE_normandy-notify"))
                .args(["--backend", "rust", "--shadow", "--headless"])
                .env("XDG_STATE_HOME", format!("{home}/state"))
                .env("XDG_CONFIG_HOME", format!("{home}/config"))
                .env("XDG_CONFIG_DIRS", format!("{home}/xdg"))
                .env("XDG_DATA_HOME", format!("{home}/data"))
                .env("XDG_DATA_DIRS", format!("{home}/sysdata"))
                .env("DBUS_SESSION_BUS_ADDRESS", &address)
                .stdout(Stdio::piped()),
        );
        let (tx, lines) = mpsc::channel::<String>();
        let out = ours.0.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });

        // 3. It registers as a watcher of the fake.
        assert!(pump(&ctx, Duration::from_secs(10), || calls.borrow().iter().any(|(m, _)| m == "RegisterWatcher")), "RegisterWatcher never came");
        let watcher = calls.borrow().iter().find(|(m, _)| m == "RegisterWatcher").unwrap().1.clone();
        let has_owner = bus_call(&client, "NameHasOwner", (OURS,).to_variant()).child_value(0).get::<bool>();
        assert_eq!(has_owner, Some(true));
        assert_eq!(property(&client, "Mode").get::<String>().as_deref(), Some("shadow"));

        // 4. Two notifications: one from an installed app, one bare (@other, never in the history).
        forward(&fake, &watcher, 1, "from an app", vec![("desktop-entry", "org.example.app".to_variant())]).unwrap();
        forward(&fake, &watcher, 2, "bare", vec![]).unwrap();
        assert_eq!(unread(&client), 0, "plan S2: nothing counts while Plasma's popup is up");
        assert_eq!(control(&client, "GetNotifications", None).child_value(0).n_children(), 2, "both are live");
        // Nobody but the server may feed the watcher.
        let spoof = forward(&client, &watcher, 9, "spoof", vec![]).unwrap_err();
        assert_eq!(gio::DBusError::remote_error(&spoof).as_deref(), Some("org.freedesktop.DBus.Error.AccessDenied"));

        // 5. Plasma's popups time out: NotificationClosed(id, 1), broadcast. The count rises for the app's only.
        for id in [1u32, 2] {
            fake.emit_signal(None, PATH, FDO, "NotificationClosed", Some(&(id, 1u32).to_variant())).unwrap();
        }
        assert!(pump(&ctx, Duration::from_secs(5), || unread(&client) == 1), "UnreadCount did not become 1");
        assert_eq!(property(&client, "ExpiredCount").get::<u32>(), Some(1));
        let history = client
            .call_sync(Some(OURS), CONTROL, "io.github.terminus_star.NormandyNotify", "GetHistory", None, None, gio::DBusCallFlags::NONE, 2000, gio::Cancellable::NONE)
            .unwrap();
        let list = history.child_value(0);
        assert_eq!(list.n_children(), 1, "@other is not in the history");
        let first = glib::VariantDict::new(Some(&list.child_value(0)));
        assert_eq!(first.lookup_value("summary", None).and_then(|v| v.get::<String>()).as_deref(), Some("from an app"));
        assert_eq!(first.lookup_value("resolved_entry", None).and_then(|v| v.get::<String>()).as_deref(), Some("org.example.app"));
        assert_eq!(first.lookup_value("expired", None).and_then(|v| v.get::<String>()).as_deref(), Some("hard"));
        assert!(pump(&ctx, Duration::from_secs(2), || control_signals.borrow().iter().any(|n| n == "PropertiesChanged")));
        assert!(control_signals.borrow().iter().any(|n| n == "NotificationAdded"));

        // 6. "plasmashell restarts": the name goes away and comes back under a new owner; we register again.
        //    Its IDs start at 1 again; ours do not collide.
        let _ = bus_call(&fake, "ReleaseName", (FDO,).to_variant());
        fake.unregister_object(fake_obj).unwrap();
        let (fake2, _fake2_obj) = fake_plasmashell(&address, &calls);
        let fake2_name = fake2.unique_name().unwrap().to_string();
        assert!(
            pump(&ctx, Duration::from_secs(10), || calls.borrow().iter().filter(|(m, _)| m == "RegisterWatcher").count() == 2),
            "no re-registration after the owner changed"
        );
        forward(&fake2, &watcher, 1, "after the restart", vec![("desktop-entry", "org.example.app".to_variant())]).unwrap();
        // The OLD owner's signals are no longer listened to.
        fake.emit_signal(None, PATH, FDO, "NotificationClosed", Some(&(1u32, 1u32).to_variant())).unwrap();
        pump(&ctx, Duration::from_millis(300), || false);
        assert_eq!(unread(&client), 1, "a close from the old owner is ignored");
        fake2.emit_signal(None, PATH, FDO, "NotificationClosed", Some(&(1u32, 1u32).to_variant())).unwrap();
        assert!(pump(&ctx, Duration::from_secs(5), || unread(&client) == 2));

        // MarkAllRead brings the count to 0.
        control(&client, "MarkAllRead", None);
        assert_eq!(unread(&client), 0);

        // S5: in shadow mode Dnd follows plasmashell's Inhibited (announced, for the bell's look); the reason is "app"
        // when we cannot see why (the inhibition went to plasmashell).
        let dnd = |c: &gio::DBusConnection| property(c, "Dnd").get::<bool>();
        assert_eq!(dnd(&client), Some(false));
        let inhibited = |on: bool| {
            let changed: std::collections::HashMap<String, Variant> = [("Inhibited".to_string(), on.to_variant())].into_iter().collect();
            let args = (FDO, changed, Vec::<String>::new()).to_variant();
            fake2.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args)).unwrap();
        };
        inhibited(true);
        assert!(pump(&ctx, Duration::from_secs(3), || dnd(&client) == Some(true)), "Dnd did not follow Inhibited=true");
        assert_eq!(property(&client, "DndReason").get::<String>().as_deref(), Some("app"));
        inhibited(false);
        assert!(pump(&ctx, Duration::from_secs(3), || dnd(&client) == Some(false)), "Dnd did not follow Inhibited=false");

        // ToggleHistory is announced for any frontend.
        control(&client, "ToggleHistory", Some(("eDP-1",).to_variant()));
        assert!(pump(&ctx, Duration::from_secs(2), || control_signals.borrow().iter().any(|n| n == "HistoryToggleRequested")));

        // Clearing (the bell menu's "Clear All Notifications"): a live one stays; in shadow mode nothing goes to apps.
        forward(&fake2, &watcher, 2, "still live", vec![("desktop-entry", "org.example.app".to_variant())]).unwrap();
        assert_eq!(property(&client, "ExpiredCount").get::<u32>(), Some(2));
        control(&client, "ClearApp", Some(("org.example.app",).to_variant()));
        assert_eq!(property(&client, "ExpiredCount").get::<u32>(), Some(0), "ClearApp took the app's two expired ones");
        control(&client, "ClearAll", None);
        assert!(pump(&ctx, Duration::from_secs(2), || control_signals.borrow().iter().filter(|n| *n == "NotificationRemoved").count() == 3));
        let live = control(&client, "GetNotifications", None).child_value(0);
        assert_eq!(live.n_children(), 1, "the live one was not cleared");
        assert_eq!(control(&client, "GetHistory", None).child_value(0).n_children(), 1);

        // 7. SIGTERM: UnRegisterWatcher reaches the current owner, the history is written, and we exit.
        // SAFETY: kill(2) on our own child.
        unsafe {
            libc::kill(ours.0.id() as libc::pid_t, libc::SIGTERM);
        }
        assert!(
            pump(&ctx, Duration::from_secs(5), || calls.borrow().iter().any(|(m, who)| m == "UnRegisterWatcher" && *who == watcher)),
            "UnRegisterWatcher never came"
        );
        let end = Instant::now() + Duration::from_secs(5);
        let status = loop {
            if let Some(s) = ours.0.try_wait().unwrap() {
                break s;
            }
            assert!(Instant::now() < end, "it did not exit after SIGTERM");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success(), "a clean exit: {status:?}");

        // Nothing of ours was ever sent on the fdo path.
        for sender in fdo_senders.borrow().iter() {
            assert!(*sender == fake_name || *sender == fake2_name, "a signal on {PATH} from {sender}");
        }
        (ours, lines)
    })
    .unwrap();

    // 8. The history file: 0600, only the live app entry left after the clears (never @other), "last read" set by
    //    MarkAllRead.
    let mode = std::fs::metadata(&hist).expect("the history file").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let text = std::fs::read_to_string(&hist).unwrap();
    assert_eq!(text.lines().filter(|l| l.starts_with("n\t")).count(), 1);
    assert!(text.contains("still live") && !text.contains("bare"), "@other is not written");
    assert!(text.lines().any(|l| l.starts_with("last_read\t") && l != "last_read\t0"));

    // 9. The headless lines (IDs are ours: plasmashell's second "1" became our 3); S5: plasmashell's Inhibited on
    //    and off.
    let mut got = Vec::new();
    while let Ok(l) = lines.recv_timeout(Duration::from_millis(200)) {
        got.push(l);
    }
    assert_eq!(got, ["ADD 1", "ADD 2", "CLOSE 1 1", "CLOSE 2 1", "ADD 3", "CLOSE 3 1", "DND on app", "DND off", "ADD 4"]);
    drop(ours);
    drop(daemon);
}
