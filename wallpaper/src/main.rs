//! `normandy-wallpaper`: one mpvpaper per output, from ~/.config/normandy-shell/wallpaper.conf (wallpaper/README.md).
//!
//!   normandy-wallpaper run    [--config FILE]            the launcher (what the systemd unit runs)
//!   normandy-wallpaper plan   [--config FILE] [--outputs A,B]   print the mpvpaper commands; starts nothing
//!   normandy-wallpaper import --screens A,B [--appletsrc FILE] [--out FILE]   suggest a config from Plasma's wallpapers
//!
//! Event-driven GLib main loop with zero idle work: outputs come from GTK/GDK (`gdk::Display::default().monitors()`),
//! config edits from `gio::FileMonitor` (debounced 200 ms), child exits from `glib::child_watch_add_local` (retried
//! after 10 s), and shutdown from GLib's unix signal source (`g_unix_signal_add` for SIGTERM/SIGINT). Children also get
//! `PR_SET_PDEATHSIG` (SIGTERM), and the systemd unit's control-group kill covers anything they spawn.
//!
//! Pausing (Plasma's pause modes, `pause.rs`) is event-driven too: the KWin script pushes its window report to the D-Bus
//! name `io.github.terminus_star.NormandyWallpaper`, UPower's DisplayDevice signals battery changes, and every change that flips an
//! output's result sends `set_property pause` over that output's mpv IPC socket.

use glib::ffi::{gboolean, gpointer, GSourceFunc, G_SOURCE_CONTINUE};
use gtk::prelude::*;
use gtk::{gdk, gio};
use normandy_common::screens;
use normandy_wallpaper::pause::{output_windows, send_pause, should_pause, Battery, PauseMode};
use normandy_wallpaper::{
    config_event_matches, import_appletsrc, missing_watch_target, parse_config, pause_rule, plan, reconcile_diff, Config,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Debounce for config file events so multi-step editor saves trigger one reload.
const CONFIG_DEBOUNCE: Duration = Duration::from_millis(200);
/// A child that exited is not restarted for this long (a bad file would otherwise respawn in a tight loop).
const RESTART_DELAY: Duration = Duration::from_secs(10);

/// The D-Bus interface the KWin script pushes its window report to (`tab-indicator/kwin-script/watch.js`).
const REPORT_NAME: &str = "io.github.terminus_star.NormandyWallpaper";
const REPORT_PATH: &str = "/io/github/terminus_star/NormandyWallpaper/Windows";
const REPORT_IFACE: &str = "io.github.terminus_star.NormandyWallpaper.Windows";
/// A pause sent while mpv has not opened its socket yet is tried again this often, this many times (about 9 s).
const IPC_RETRY_DELAY: Duration = Duration::from_millis(300);
const IPC_RETRY_LIMIT: u32 = 30;

thread_local! {
    static MAIN_LOOP: RefCell<Option<glib::MainLoop>> = const { RefCell::new(None) };
}

// Same pattern as the HUD's `src/main.rs`: `glib::unix_signal_add_local` is not exposed in glib 0.22, so we call
// GLib's `g_unix_signal_add` directly (exported by libglib-2.0, which glib-sys already links). GLib installs the
// async-signal-safe handler and dispatches `quit_on_signal` on the main loop with zero polling.
extern "C" {
    fn g_unix_signal_add(signum: libc::c_int, handler: GSourceFunc, user_data: gpointer) -> libc::c_uint;
    fn g_source_remove(tag: libc::c_uint) -> gboolean;
}

/// Runs on the GLib main loop (not inside the signal handler), so quitting the loop here is safe.
unsafe extern "C" fn quit_on_signal(_user_data: gpointer) -> gboolean {
    MAIN_LOOP.with(|slot| {
        if let Some(main_loop) = slot.borrow().as_ref() {
            main_loop.quit();
        }
    });
    G_SOURCE_CONTINUE
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("plan") => show_plan(&args[1..]),
        Some("import") => import(&args[1..]),
        _ => Err("usage: normandy-wallpaper run | plan | import (see wallpaper/README.md)".into()),
    };
    if let Err(e) = result {
        eprintln!("normandy-wallpaper: {e}");
        std::process::exit(1);
    }
}

/// `--name value` from the arguments.
fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| "HOME is not set".to_string())
}

fn runtime_dir() -> Result<PathBuf, String> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or_else(|| "XDG_RUNTIME_DIR is not set".to_string())
}

fn config_path(args: &[String]) -> Result<PathBuf, String> {
    if let Some(p) = opt(args, "--config") {
        return Ok(p.into());
    }
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or(home_dir()?.join(".config"));
    Ok(base.join("normandy-shell/wallpaper.conf"))
}

fn load_config(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_config(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn gdk_outputs() -> Result<Vec<String>, String> {
    gtk::init().map_err(|e| format!("cannot initialize GTK: {e}"))?;
    if gdk::Display::default().is_none() {
        return Err("no GDK display available".into());
    }
    Ok(screens::gdk_connectors())
}

fn show_plan(args: &[String]) -> Result<(), String> {
    let cfg = load_config(&config_path(args)?)?;
    let present = match opt(args, "--outputs") {
        Some(list) => list.split(',').map(str::to_string).collect(),
        None => gdk_outputs()?,
    };
    let (run, skipped) = plan(&cfg, &present, &runtime_dir()?);
    for (_, a) in &run {
        println!("mpvpaper {}", a.iter().map(|x| shell_quote(x)).collect::<Vec<_>>().join(" "));
    }
    for o in skipped {
        println!("# {o}: no file configured, nothing started");
    }
    Ok(())
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:,".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn import(args: &[String]) -> Result<(), String> {
    let screens: Vec<String> = opt(args, "--screens")
        .ok_or("--screens A,B is needed: the connectors in Plasma's screen order (cargo run --release -p normandy-common --bin print_screens)")?
        .split(',')
        .map(str::to_string)
        .collect();
    let src = match opt(args, "--appletsrc") {
        Some(p) => PathBuf::from(p),
        None => home_dir()?.join(".config/plasma-org.kde.plasma.desktop-appletsrc"),
    };
    let text = std::fs::read_to_string(&src).map_err(|e| format!("cannot read {}: {e}", src.display()))?;
    let (conf, notes) = import_appletsrc(&text, &screens);
    for n in notes {
        eprintln!("note: {n}");
    }
    match opt(args, "--out") {
        // Never overwrite the live config: the owner copies a suggestion over it by hand.
        Some(out) if Path::new(out) == config_path(&[])? => Err("refusing to write the live config; write elsewhere and copy it".into()),
        Some(out) => std::fs::write(out, conf).map_err(|e| format!("cannot write {out}: {e}")),
        None => {
            print!("{conf}");
            Ok(())
        }
    }
}

struct RunningChild {
    child: Child,
    args: Vec<String>,
    watch_id: glib::SourceId,
}

struct RetryEntry {
    args: Vec<String>,
    timer_id: glib::SourceId,
}

struct Launcher {
    runtime_dir: PathBuf,
    /// Last KWin window report (`common/src/kwin_report.rs` format); empty until the first push.
    report: String,
    /// UPower's DisplayDevice, `None` without a battery or without UPower.
    battery: Option<Battery>,
    /// Pause rule per output from the config: (mode, battery level).
    rules: HashMap<String, (PauseMode, u8)>,
    /// What each running output's mpv was last told: a new mpv plays, so it starts as `false`.
    sent: HashMap<String, bool>,
    ipc_retry: Option<glib::SourceId>,
    ipc_tries: u32,
    report_owner: Option<gio::OwnerId>,
    upower: Option<gio::DBusProxy>,
    config_path: PathBuf,
    config_dir: PathBuf,
    config_name: OsString,
    children: HashMap<String, RunningChild>,
    retrying: HashMap<String, RetryEntry>,
    last_error: String,
    debounce_timer: Option<glib::SourceId>,
    config_monitor: Option<(PathBuf, gio::FileMonitor)>,
    monitors: Option<(gio::ListModel, glib::SignalHandlerId)>,
    stopped: bool,
}

impl Launcher {
    fn schedule_config_reconcile(&mut self, weak: Weak<RefCell<Launcher>>) {
        if self.stopped {
            return;
        }
        if let Some(id) = self.debounce_timer.take() {
            id.remove();
        }
        let id = glib::timeout_add_local_once(CONFIG_DEBOUNCE, move || {
            let Some(launcher) = weak.upgrade() else { return };
            // One-shot source has already fired; clear it without calling SourceId::remove().
            launcher.borrow_mut().debounce_timer = None;
            reconcile(&launcher);
        });
        self.debounce_timer = Some(id);
    }

    fn shutdown(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        if let Some(id) = self.debounce_timer.take() {
            id.remove();
        }
        for (_, retry) in self.retrying.drain() {
            retry.timer_id.remove();
        }
        if let Some((_, monitor)) = self.config_monitor.take() {
            monitor.cancel();
        }
        if let Some((monitors, id)) = self.monitors.take() {
            monitors.disconnect(id);
        }
        if let Some(id) = self.ipc_retry.take() {
            id.remove();
        }
        if let Some(owner) = self.report_owner.take() {
            gio::bus_unown_name(owner);
        }
        self.upower = None;
        for (out, mut running) in self.children.drain() {
            println!("normandy-wallpaper: stopping {out}");
            running.watch_id.remove();
            stop_child(&mut running.child);
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let raw_path = config_path(args)?;
    let abs_path = if raw_path.is_absolute() {
        raw_path
    } else {
        std::env::current_dir().map_err(|e| format!("cannot read current directory: {e}"))?.join(raw_path)
    };
    let config_name = abs_path
        .file_name()
        .ok_or_else(|| format!("invalid config path: {}", abs_path.display()))?
        .to_os_string();
    let config_dir = abs_path
        .parent()
        .ok_or_else(|| format!("invalid config path: {}", abs_path.display()))?
        .to_path_buf();

    gtk::init().map_err(|e| format!("cannot initialize GTK: {e}"))?;
    let display = gdk::Display::default().ok_or_else(|| "no GDK display available".to_string())?;
    let main_loop = glib::MainLoop::new(None, false);
    MAIN_LOOP.with(|slot| *slot.borrow_mut() = Some(main_loop.clone()));

    let launcher = Rc::new(RefCell::new(Launcher {
        runtime_dir: runtime_dir()?,
        report: String::new(),
        battery: None,
        rules: HashMap::new(),
        sent: HashMap::new(),
        ipc_retry: None,
        ipc_tries: 0,
        report_owner: None,
        upower: None,
        config_path: abs_path,
        config_dir,
        config_name,
        children: HashMap::new(),
        retrying: HashMap::new(),
        last_error: String::new(),
        debounce_timer: None,
        config_monitor: None,
        monitors: None,
        stopped: false,
    }));

    // SAFETY: plain GLib calls with a valid `extern "C"` callback that ignores its (null) user data.
    let signal_tags = unsafe {
        [
            g_unix_signal_add(libc::SIGTERM, Some(quit_on_signal), std::ptr::null_mut()),
            g_unix_signal_add(libc::SIGINT, Some(quit_on_signal), std::ptr::null_mut()),
        ]
    };

    let monitors = display.monitors();
    let weak = Rc::downgrade(&launcher);
    let monitors_handler = monitors.connect_items_changed(move |_model, _pos, _removed, _added| {
        if let Some(launcher) = weak.upgrade() {
            reconcile(&launcher);
        }
    });
    launcher.borrow_mut().monitors = Some((monitors, monitors_handler));

    own_report_name(&launcher);
    watch_battery(&launcher);
    refresh_config_watch(&launcher);
    reconcile(&launcher);

    main_loop.run();

    MAIN_LOOP.with(|slot| *slot.borrow_mut() = None);
    for tag in signal_tags {
        if tag != 0 {
            // SAFETY: each tag was returned by `g_unix_signal_add` and `quit_on_signal` returns G_SOURCE_CONTINUE.
            unsafe {
                g_source_remove(tag);
            }
        }
    }
    launcher.borrow_mut().shutdown();
    Ok(())
}

fn stop_child(child: &mut Child) {
    // If already exited or reaped by GLib, do not signal a potentially reused PID.
    if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
        return;
    }
    // SAFETY: plain kill(2) on a child we spawned that has not yet exited/been reaped.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }
    let _ = child.wait();
}

/// Watches the config file's directory (or its deepest existing ancestor when the folder does not exist yet so GIO
/// uses inotify instead of stat-polling a missing path).
fn refresh_config_watch(launcher: &Rc<RefCell<Launcher>>) {
    let mut l = launcher.borrow_mut();
    if l.stopped {
        return;
    }
    let weak = Rc::downgrade(launcher);
    // Bounded loop closes the race where `mkdir -p` creates a directory while installing an ancestor monitor.
    for _ in 0..8 {
        if l.config_dir.is_dir() {
            let already = l.config_monitor.as_ref().is_some_and(|(p, _)| p == &l.config_dir);
            if !already {
                if let Some((_, old)) = l.config_monitor.take() {
                    old.cancel();
                }
                if let Some(mon) = watch_config_dir(&l.config_dir, &l.config_name, weak.clone()) {
                    l.config_monitor = Some((l.config_dir.clone(), mon));
                }
            }
            return;
        }
        let Some((ancestor, next_missing)) = missing_watch_target(&l.config_dir, |p| p.is_dir()) else {
            if let Some((_, old)) = l.config_monitor.take() {
                old.cancel();
            }
            return;
        };
        let same = l.config_monitor.as_ref().is_some_and(|(p, _)| p == &ancestor);
        if !same {
            if let Some((_, old)) = l.config_monitor.take() {
                old.cancel();
            }
            if let Some(mon) = watch_ancestor_dir(&ancestor, &next_missing, &l.config_dir, weak.clone()) {
                l.config_monitor = Some((ancestor, mon));
            }
        }
        if !next_missing.is_dir() {
            return;
        }
    }
}

fn watch_config_dir(dir: &Path, config_name: &OsString, weak: Weak<RefCell<Launcher>>) -> Option<gio::FileMonitor> {
    let monitor = match gio::File::for_path(dir).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("normandy-wallpaper: cannot watch {}: {e}", dir.display());
            return None;
        }
    };
    let dir_path = dir.to_path_buf();
    let target_name = config_name.clone();
    monitor.connect_changed(move |_, file, other, event| {
        let Some(launcher) = weak.upgrade() else { return };
        let interesting = matches!(
            event,
            gio::FileMonitorEvent::Changed
                | gio::FileMonitorEvent::ChangesDoneHint
                | gio::FileMonitorEvent::Created
                | gio::FileMonitorEvent::Deleted
                | gio::FileMonitorEvent::MovedIn
                | gio::FileMonitorEvent::MovedOut
                | gio::FileMonitorEvent::Renamed
        );
        if !interesting {
            return;
        }
        let dir_gone = !dir_path.is_dir()
            || (file.path().as_deref() == Some(dir_path.as_path())
                && matches!(
                    event,
                    gio::FileMonitorEvent::Deleted | gio::FileMonitorEvent::MovedOut | gio::FileMonitorEvent::Renamed
                ));
        if dir_gone {
            refresh_config_watch(&launcher);
            launcher.borrow_mut().schedule_config_reconcile(Rc::downgrade(&launcher));
            return;
        }
        let file_name = file.basename();
        let other_name = other.and_then(|o| o.basename());
        if config_event_matches(
            &target_name,
            file_name.as_deref().map(Path::as_os_str),
            other_name.as_deref().map(Path::as_os_str),
        ) {
            launcher.borrow_mut().schedule_config_reconcile(Rc::downgrade(&launcher));
        }
    });
    Some(monitor)
}

fn watch_ancestor_dir(
    ancestor: &Path,
    next_missing: &Path,
    config_dir: &Path,
    weak: Weak<RefCell<Launcher>>,
) -> Option<gio::FileMonitor> {
    let monitor = match gio::File::for_path(ancestor).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("normandy-wallpaper: cannot watch {}: {e}", ancestor.display());
            return None;
        }
    };
    let ancestor_path = ancestor.to_path_buf();
    let next_missing = next_missing.to_path_buf();
    let config_dir = config_dir.to_path_buf();
    monitor.connect_changed(move |_, _, _, _| {
        let Some(launcher) = weak.upgrade() else { return };
        if next_missing.is_dir() || !ancestor_path.is_dir() {
            refresh_config_watch(&launcher);
            if config_dir.is_dir() {
                launcher.borrow_mut().schedule_config_reconcile(Rc::downgrade(&launcher));
            }
        }
    });
    Some(monitor)
}

/// Brings running mpvpaper processes in line with the config and GDK's current outputs.
/// A broken or missing config keeps what is running and prints the error once per change.
fn reconcile(launcher: &Rc<RefCell<Launcher>>) {
    let mut l = launcher.borrow_mut();
    if l.stopped {
        return;
    }
    let cfg = match load_config(&l.config_path) {
        Ok(cfg) => {
            l.last_error.clear();
            cfg
        }
        Err(e) => {
            if e != l.last_error {
                eprintln!("normandy-wallpaper: {e}; keeping what runs");
                l.last_error = e;
            }
            return;
        }
    };
    let present = screens::gdk_connectors();
    let (wanted, _) = plan(&cfg, &present, &l.runtime_dir);
    l.rules = present.iter().map(|o| (o.clone(), pause_rule(&cfg, o))).collect();

    let running_args: HashMap<String, Vec<String>> = l.children.iter().map(|(o, r)| (o.clone(), r.args.clone())).collect();
    let retrying_args: HashMap<String, Vec<String>> = l.retrying.iter().map(|(o, r)| (o.clone(), r.args.clone())).collect();
    let diff = reconcile_diff(&running_args, &retrying_args, &wanted);

    for out in diff.stop {
        if let Some(mut running) = l.children.remove(&out) {
            println!("normandy-wallpaper: {out} unplugged or reconfigured, stopping its mpvpaper");
            running.watch_id.remove();
            stop_child(&mut running.child);
        }
        l.sent.remove(&out);
    }
    for out in diff.cancel_retry {
        if let Some(retry) = l.retrying.remove(&out) {
            retry.timer_id.remove();
        }
    }
    let weak = Rc::downgrade(launcher);
    for (out, args) in diff.start {
        spawn_output(&mut l, &weak, out, args);
    }
    drop(l);
    apply_pause(launcher);
}

fn spawn_output(l: &mut Launcher, weak: &Weak<RefCell<Launcher>>, out: String, args: Vec<String>) {
    let mut cmd = Command::new("mpvpaper");
    cmd.args(&args).stdin(Stdio::null());
    // SAFETY: only async-signal-safe prctl between fork and exec. The child gets SIGTERM if this process dies.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong);
            Ok(())
        });
    }
    match cmd.spawn() {
        Ok(child) => {
            let pid = child.id() as libc::pid_t;
            println!("normandy-wallpaper: started mpvpaper on {out} (pid {pid})");
            let weak_cb = weak.clone();
            let out_cb = out.clone();
            let watch_id = glib::child_watch_add_local(glib::Pid(pid), move |_, _status| {
                let Some(launcher) = weak_cb.upgrade() else { return };
                on_child_exit(&launcher, &out_cb, pid);
            });
            // nothing recorded as sent: the next apply_pause tells the new mpv the rule's state, whatever it started in
            l.children.insert(out, RunningChild { child, args, watch_id });
        }
        Err(e) => {
            eprintln!("normandy-wallpaper: cannot start mpvpaper on {out}: {e}");
            schedule_retry(l, weak, out, args);
        }
    }
}

fn on_child_exit(launcher: &Rc<RefCell<Launcher>>, out: &str, pid: libc::pid_t) {
    let mut l = launcher.borrow_mut();
    if l.stopped {
        return;
    }
    if !l.children.get(out).is_some_and(|r| r.child.id() as libc::pid_t == pid) {
        return;
    }
    // GLib has already reaped the child and removed this child-watch source.
    let Some(running) = l.children.remove(out) else { return };
    l.sent.remove(out);
    eprintln!("normandy-wallpaper: mpvpaper on {out} exited");
    let weak = Rc::downgrade(launcher);
    schedule_retry(&mut l, &weak, out.to_string(), running.args);
}

fn schedule_retry(l: &mut Launcher, weak: &Weak<RefCell<Launcher>>, out: String, args: Vec<String>) {
    if let Some(old) = l.retrying.remove(&out) {
        old.timer_id.remove();
    }
    let weak_cb = weak.clone();
    let out_cb = out.clone();
    let timer_id = glib::timeout_add_local_once(RESTART_DELAY, move || {
        let Some(launcher) = weak_cb.upgrade() else { return };
        {
            let mut l = launcher.borrow_mut();
            if l.stopped {
                return;
            }
            // One-shot source has already fired; remove from map without calling SourceId::remove().
            l.retrying.remove(&out_cb);
        }
        reconcile(&launcher);
    });
    l.retrying.insert(out, RetryEntry { args, timer_id });
}

/// Sends `pause` to every running output whose rule result differs from what its mpv was last told. Called on every input
/// change (report, battery, config, a child starting); costs nothing when nothing flips.
fn apply_pause(launcher: &Rc<RefCell<Launcher>>) {
    let mut l = launcher.borrow_mut();
    if l.stopped {
        return;
    }
    let mut failed = false;
    let outs: Vec<String> = l.children.keys().cloned().collect();
    for out in outs {
        let (mode, below) = l.rules.get(&out).copied().unwrap_or((PauseMode::Maximized, 10));
        let want = should_pause(mode, &output_windows(&l.report, &out), l.battery, below);
        if l.sent.get(&out) == Some(&want) {
            continue;
        }
        match send_pause(&normandy_wallpaper::pause::socket_path(&l.runtime_dir, &out), want) {
            Ok(()) => {
                println!("normandy-wallpaper: {out} {}", if want { "paused" } else { "playing" });
                l.sent.insert(out, want);
            }
            Err(e) => {
                // mpv opens its socket a moment after it starts; try again shortly (bounded)
                if l.ipc_tries == 0 {
                    eprintln!("normandy-wallpaper: {out}: pause not sent yet ({e}); retrying");
                }
                failed = true;
            }
        }
    }
    if !failed {
        l.ipc_tries = 0;
        if let Some(id) = l.ipc_retry.take() {
            id.remove();
        }
        return;
    }
    if l.ipc_retry.is_some() || l.ipc_tries >= IPC_RETRY_LIMIT {
        return;
    }
    l.ipc_tries += 1;
    let weak = Rc::downgrade(launcher);
    l.ipc_retry = Some(glib::timeout_add_local_once(IPC_RETRY_DELAY, move || {
        let Some(launcher) = weak.upgrade() else { return };
        // One-shot source has already fired; clear it without calling SourceId::remove().
        launcher.borrow_mut().ipc_retry = None;
        apply_pause(&launcher);
    }));
}

/// Owns `io.github.terminus_star.NormandyWallpaper` and receives the KWin script's `UpdateWindows(payload)` pushes on it.
fn own_report_name(launcher: &Rc<RefCell<Launcher>>) {
    let weak = Rc::downgrade(launcher);
    let owner = gio::bus_own_name(
        gio::BusType::Session,
        REPORT_NAME,
        gio::BusNameOwnerFlags::DO_NOT_QUEUE,
        move |connection, _name| {
            let xml = format!(
                r#"<node><interface name="{REPORT_IFACE}"><method name="UpdateWindows"><arg type="s" name="payload" direction="in"/></method></interface></node>"#
            );
            let Ok(node) = gio::DBusNodeInfo::for_xml(&xml) else { return };
            let Some(interface) = node.lookup_interface(REPORT_IFACE) else { return };
            let weak = weak.clone();
            let result = connection
                .register_object(REPORT_PATH, &interface)
                .method_call(move |_conn, _sender, _path, _iface, method, params, invocation| {
                    if method != "UpdateWindows" {
                        invocation.return_error(gio::DBusError::UnknownMethod, "only UpdateWindows is implemented");
                        return;
                    }
                    let (payload,): (String,) = params.get().unwrap_or_default();
                    if let Some(launcher) = weak.upgrade() {
                        launcher.borrow_mut().report = payload;
                        apply_pause(&launcher);
                    }
                    invocation.return_value(None);
                })
                .build();
            if let Err(e) = result {
                eprintln!("normandy-wallpaper: could not register the window-report object: {e}");
            }
        },
        |_connection, _name| {},
        |_connection, name| eprintln!("normandy-wallpaper: could not own {name}; windows will not pause the video"),
    );
    launcher.borrow_mut().report_owner = Some(owner);
}

/// Reads UPower's DisplayDevice once and again on every PropertiesChanged (no polling). Without UPower or a battery
/// the rule never fires.
fn watch_battery(launcher: &Rc<RefCell<Launcher>>) {
    let weak = Rc::downgrade(launcher);
    gio::DBusProxy::for_bus(
        gio::BusType::System,
        gio::DBusProxyFlags::NONE,
        None,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower/devices/DisplayDevice",
        "org.freedesktop.UPower.Device",
        gio::Cancellable::NONE,
        move |proxy| {
            let Some(launcher) = weak.upgrade() else { return };
            let proxy = match proxy {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("normandy-wallpaper: no UPower ({e}); the battery rule is off");
                    return;
                }
            };
            let weak = Rc::downgrade(&launcher);
            // connect_local: the typed connect_g_properties_changed demands Send + Sync, our state is main-thread only
            proxy.connect_local("g-properties-changed", false, move |args| {
                let p = args.first()?.get::<gio::DBusProxy>().ok()?;
                let launcher = weak.upgrade()?;
                launcher.borrow_mut().battery = read_battery(&p);
                apply_pause(&launcher);
                None
            });
            {
                let mut l = launcher.borrow_mut();
                l.battery = read_battery(&proxy);
                l.upower = Some(proxy);
            }
            apply_pause(&launcher);
        },
    );
}

/// The cached UPower properties as a `Battery`: `IsPresent`, `Percentage` (double), `State` (2 = discharging).
fn read_battery(proxy: &gio::DBusProxy) -> Option<Battery> {
    if !proxy.cached_property("IsPresent")?.get::<bool>()? {
        return None;
    }
    Some(Battery {
        percent: proxy.cached_property("Percentage")?.get::<f64>()?,
        discharging: proxy.cached_property("State")?.get::<u32>()? == 2,
    })
}
