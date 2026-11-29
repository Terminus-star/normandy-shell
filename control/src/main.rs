//! `normandy`: see and switch the Normandy desktop components (HUD, panel, tab bar, or the all-in-one host).
//!
//! The decisions live in `logic.rs` (pure, unit tested). This file is the thin I/O around them: scanning /proc for
//! the programs, asking the session bus (through `busctl`) who owns a guard name, running `systemctl --user`, and
//! sending SIGTERM / starting programs detached.

mod logic;

use logic::{
    all_owned, describe_owner, describe_queued, describe_unit, parse_args, parse_busctl_bool, parse_busctl_pid,
    parse_gdbus_strings, parse_gdbus_u32, parse_private_kb, parse_unit_show, parse_unit_states, plan_component,
    plan_mode, plan_notify_off, plan_notify_on, poll_verdict, run_notify_steps, Action, Command, Component, NotifyStep,
    NotifyVerb, Observed, Poll, ALL, FDO_NAME, FREE_TIMEOUT_MS, NOTIFY_POLL_MS, NOTIFY_UNIT, PLASMA_TIMEOUT_MS,
    PLASMA_UNIT, REPORTED_NAMES, TAKEN_NAMES, TAKEN_TIMEOUT_MS, USAGE,
};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

/// How long to wait for names to be released after SIGTERM, and for a started program to take its name.
const WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);

fn main() {
    // Behave like ordinary command-line tools when the output is piped into something that stops reading early
    // (`normandy status | head`): Rust ignores SIGPIPE, so every later print would panic with "Broken pipe";
    // with the default action the process just ends quietly.
    // SAFETY: setting a signal's disposition to the default at start-up, before any threads exist.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match parse_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("normandy: {e}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    let code = match run(cmd) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("normandy: {e}");
            1
        }
    };
    std::process::exit(code);
}

fn run(cmd: Command) -> Result<(), String> {
    match cmd {
        Command::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Command::Status => {
            status();
            Ok(())
        }
        Command::Mode(m) => {
            let plan = plan_mode(m, &scan(), units_installed());
            execute(&plan)
        }
        Command::Component(verb, c) => {
            let plan = plan_component(verb, c, &scan(), units_installed());
            execute(&plan)
        }
        Command::Notify(verb) => match verb {
            NotifyVerb::Status => {
                notify_status();
                Ok(())
            }
            NotifyVerb::On => notify_on(),
            NotifyVerb::Off => notify_off(),
        },
    }
}

// ---------------------------------------------------------------- observing

/// The folder of this binary: the programs are expected next to it (<workspace>/target/release).
fn bin_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find my own path: {e}"))?;
    let dir = exe.parent().ok_or("my own path has no folder")?;
    dir.canonicalize().map_err(|e| format!("cannot resolve {}: {e}", dir.display()))
}

/// Scans /proc/<pid>/exe for the components' binaries.
fn scan() -> Observed {
    let mut found = Observed::new();
    let Ok(dir) = std::fs::read_dir("/proc") else { return found };
    for entry in dir.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        // Other users' processes (or ones that just exited) fail here; they are not ours anyway.
        let Ok(exe) = std::fs::read_link(entry.path().join("exe")) else { continue };
        if let Some(c) = logic::match_exe(&exe.to_string_lossy()) {
            found.add(c, pid);
        }
    }
    found
}

/// Runs a program and returns (success, stdout); `None` when it cannot be started.
fn capture(program: &str, args: &[&str]) -> Option<(bool, String)> {
    let out = std::process::Command::new(program).args(args).stdin(Stdio::null()).output().ok()?;
    Some((out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned()))
}

fn units_installed() -> bool {
    matches!(capture("systemctl", &["--user", "cat", Component::Host.unit()]), Some((true, _)))
}

fn busctl_call(method: &str, name: &str) -> Option<String> {
    let (ok, out) = capture(
        "busctl",
        &[
            "--user",
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            method,
            "s",
            name,
        ],
    )?;
    ok.then_some(out)
}

/// The PID of the process that owns a bus name, `None` when nobody does.
fn name_owner_pid(name: &str) -> Option<u32> {
    parse_busctl_pid(&busctl_call("GetConnectionUnixProcessID", name)?)
}

fn name_owned(name: &str) -> bool {
    busctl_call("NameHasOwner", name).and_then(|o| parse_busctl_bool(&o)).unwrap_or(false)
}

fn private_mb(pids: &[u32]) -> Option<f64> {
    let mut kb = 0;
    let mut any = false;
    for pid in pids {
        if let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) {
            kb += parse_private_kb(&text);
            any = true;
        }
    }
    any.then(|| kb as f64 / 1024.0)
}

fn proc_name(pid: u32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|s| s.trim().to_string()).unwrap_or_else(|_| "?".into())
}

// ---------------------------------------------------------------- status

fn status() {
    let st = scan();
    let units = units_installed();
    println!("setup: {}", st.setup().name());
    for c in ALL {
        let pids = st.pids(c);
        let mut line = format!("{:<7}", c.name());
        if pids.is_empty() {
            line += " not running";
        } else {
            let list: Vec<String> = pids.iter().map(|p| p.to_string()).collect();
            line += &format!(" running  pid {}", list.join(","));
            match private_mb(pids) {
                Some(mb) => line += &format!("  {mb:.1} MB private"),
                None => line += "  memory unreadable",
            }
        }
        match name_owner_pid(c.guard_name()) {
            Some(pid) => line += &format!("  | {} owned by pid {pid} ({})", c.guard_name(), proc_name(pid)),
            None => line += &format!("  | {} free", c.guard_name()),
        }
        if units {
            match capture("systemctl", &["--user", "show", "-p", "ActiveState,NRestarts", c.unit()]) {
                Some((true, out)) => {
                    let (state, restarts) = parse_unit_show(&out);
                    line += &format!(
                        "  | unit {} (restarts {})",
                        state.unwrap_or_else(|| "?".into()),
                        restarts.map_or("?".to_string(), |r| r.to_string())
                    );
                }
                _ => line += "  | unit ?",
            }
        }
        println!("{line}");
    }
    if !units {
        println!("(systemd units not installed: programs are started directly)");
    }
}

// ---------------------------------------------------------------- acting

fn execute(plan: &[Action]) -> Result<(), String> {
    for action in plan {
        match action {
            Action::Say(msg) => println!("{msg}"),
            Action::Systemctl { verb, unit } => {
                println!("systemctl --user {verb} {unit}");
                let status = std::process::Command::new("systemctl")
                    .args(["--user", verb, unit])
                    .status()
                    .map_err(|e| format!("cannot run systemctl: {e}"))?;
                if !status.success() {
                    return Err(format!("systemctl --user {verb} {unit} failed ({status})"));
                }
            }
            Action::Terminate(list) => terminate(list),
            Action::WaitReleased(list) => wait_released(list)?,
            Action::Spawn(list) => spawn(list)?,
        }
    }
    Ok(())
}

/// SIGTERM: the programs quit cleanly on it (the tab bar unloads its KWin script, every program releases its names).
fn terminate(list: &[Component]) {
    let st = scan();
    for c in list {
        for pid in st.pids(*c) {
            println!("stopping {} (pid {pid})", c.name());
            // SAFETY: kill(2) with a plain pid and signal number touches no memory.
            unsafe { libc::kill(*pid as libc::pid_t, libc::SIGTERM) };
        }
    }
}

/// Waits until the components' processes are gone and their guard names are free.
fn wait_released(list: &[Component]) -> Result<(), String> {
    let start = Instant::now();
    loop {
        let st = scan();
        let busy: Vec<&str> = list
            .iter()
            .filter(|c| st.running(**c) || name_owned(c.guard_name()))
            .map(|c| c.name())
            .collect();
        if busy.is_empty() {
            return Ok(());
        }
        if start.elapsed() > WAIT {
            return Err(format!("still running or holding their names after {} s: {}", WAIT.as_secs(), busy.join(", ")));
        }
        std::thread::sleep(POLL);
    }
}

/// Starts the programs detached: no terminal streams, and their own process group so that closing the terminal (or
/// Ctrl+C here) does not reach them. The path is absolute (the HUD's own toggle script relies on that too).
fn spawn(list: &[Component]) -> Result<(), String> {
    let dir = bin_dir()?;
    let mut started = Vec::new();
    for c in list {
        let path = dir.join(c.binary());
        if !path.is_file() {
            return Err(format!("{} not found; run 'cargo build --release --workspace'", path.display()));
        }
        let child = std::process::Command::new(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", path.display()))?;
        println!("starting {} (pid {})", c.name(), child.id());
        started.push(*c);
        // The Child handle is dropped without waiting: the program keeps running on its own.
    }
    // Check that each one took its guard name (a copy that found the name taken quits at once).
    let start = Instant::now();
    let mut pending = started;
    while !pending.is_empty() && start.elapsed() <= WAIT {
        pending.retain(|c| !name_owned(c.guard_name()));
        if !pending.is_empty() {
            std::thread::sleep(POLL);
        }
    }
    if pending.is_empty() {
        Ok(())
    } else {
        let names: Vec<&str> = pending.iter().map(|c| c.name()).collect();
        Err(format!("{} did not take its D-Bus name within {} s", names.join(", "), WAIT.as_secs()))
    }
}

// ---------------------------------------------------------------- notifications

/// A bus name's owner as the session bus reports it. `Unknown` means we could not ask (gdbus did not run), which is
/// different from "nobody owns it": the waits must not mistake one for the other.
enum Owner {
    Pid(u32),
    NoOwner,
    Unknown,
}

/// One read-only call on `org.freedesktop.DBus`, through gio's command-line tool (no crate added to this small
/// binary; the rest of the file already shells out to busctl and systemctl).
fn gdbus_method(method: &str, name: &str) -> Option<(bool, String)> {
    let full = format!("org.freedesktop.DBus.{method}");
    capture(
        "gdbus",
        &[
            "call",
            "--session",
            "--dest",
            "org.freedesktop.DBus",
            "--object-path",
            "/org/freedesktop/DBus",
            "--method",
            &full,
            name,
        ],
    )
}

fn dbus_owner(name: &str) -> Owner {
    match gdbus_method("GetConnectionUnixProcessID", name) {
        Some((true, out)) => parse_gdbus_u32(&out).map_or(Owner::NoOwner, Owner::Pid),
        // NameHasNoOwner (or any refusal): nobody we can name.
        Some((false, _)) => Owner::NoOwner,
        None => Owner::Unknown,
    }
}

/// `ListQueuedOwners` on `org.freedesktop.Notifications`: the current owner comes first, so one entry is normal.
fn queued_owners(name: &str) -> Vec<String> {
    match gdbus_method("ListQueuedOwners", name) {
        Some((true, out)) => parse_gdbus_strings(&out),
        _ => Vec::new(),
    }
}

/// `normandy notify status`: read-only. The unit's state plus, for each name, its owner's PID and process name;
/// for `org.freedesktop.Notifications` also the queue.
fn notify_status() {
    let (load, active, file_state) = match capture(
        "systemctl",
        &["--user", "show", "-p", "LoadState,ActiveState,UnitFileState", NOTIFY_UNIT],
    ) {
        Some((true, out)) => parse_unit_states(&out),
        _ => (None, None, None),
    };
    println!("{NOTIFY_UNIT}: {}", describe_unit(load.as_deref(), active.as_deref(), file_state.as_deref()));
    for name in REPORTED_NAMES {
        let owner = match dbus_owner(name) {
            Owner::Pid(pid) => describe_owner(Some(pid), &proc_name(pid)),
            Owner::NoOwner => describe_owner(None, ""),
            Owner::Unknown => "unknown (gdbus failed)".into(),
        };
        let mut line = format!("{name}: {owner}");
        if name == FDO_NAME {
            line += &format!("; {}", describe_queued(&queued_owners(name)));
        }
        println!("{line}");
    }
}

fn notify_unit_installed() -> bool {
    match capture("systemctl", &["--user", "show", "-p", "LoadState", NOTIFY_UNIT]) {
        Some((true, out)) => matches!(parse_unit_states(&out).0.as_deref(), Some(load) if load != "not-found"),
        _ => false,
    }
}

fn systemctl(verb: &str, unit: &str) -> Result<(), String> {
    println!("systemctl --user {verb} {unit}");
    let status = std::process::Command::new("systemctl")
        .args(["--user", verb, unit])
        .status()
        .map_err(|e| format!("cannot run systemctl: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("systemctl --user {verb} {unit} failed ({status})"))
    }
}

fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

/// The executable's name, ignoring the " (deleted)" suffix a rebuild leaves in /proc.
fn pid_is_our_notifier(pid: u32) -> bool {
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else { return false };
    let path = exe.to_string_lossy();
    let path = path.strip_suffix(" (deleted)").unwrap_or(&path);
    path.rsplit('/').next() == Some("normandy-notify")
}

/// Polls (100 ms) until nobody owns `org.freedesktop.Notifications`, up to 45 s (plasmashell once took 40 s to quit).
fn wait_notifications_free() -> Result<(), String> {
    let start = Instant::now();
    loop {
        let owner = dbus_owner(FDO_NAME);
        if matches!(owner, Owner::Unknown) {
            return Err("cannot ask the session bus (gdbus failed)".into());
        }
        match poll_verdict(matches!(owner, Owner::NoOwner), elapsed_ms(start), FREE_TIMEOUT_MS) {
            Poll::Done => return Ok(()),
            Poll::Wait => std::thread::sleep(Duration::from_millis(NOTIFY_POLL_MS)),
            Poll::TimedOut => {
                return Err(format!(
                    "{FDO_NAME} is still owned after {} s; plasmashell did not let go",
                    FREE_TIMEOUT_MS / 1000
                ))
            }
        }
    }
}

/// Polls (100 ms) until `normandy-notify` holds all three takeover names, up to 10 s.
fn wait_notifier_names() -> Result<(), String> {
    let start = Instant::now();
    loop {
        let mut mine = Vec::new();
        let mut detail = Vec::new();
        for name in TAKEN_NAMES {
            match dbus_owner(name) {
                Owner::Pid(pid) if pid_is_our_notifier(pid) => mine.push(true),
                Owner::Pid(pid) => {
                    mine.push(false);
                    detail.push(format!("{name} held by pid {pid} ({})", proc_name(pid)));
                }
                Owner::NoOwner => {
                    mine.push(false);
                    detail.push(format!("{name} free"));
                }
                Owner::Unknown => return Err("cannot ask the session bus (gdbus failed)".into()),
            }
        }
        match poll_verdict(all_owned(&mine), elapsed_ms(start), TAKEN_TIMEOUT_MS) {
            Poll::Done => return Ok(()),
            Poll::Wait => std::thread::sleep(Duration::from_millis(NOTIFY_POLL_MS)),
            Poll::TimedOut => {
                return Err(format!(
                    "normandy-notify did not take all its names within {} s: {}",
                    TAKEN_TIMEOUT_MS / 1000,
                    detail.join(", ")
                ))
            }
        }
    }
}

/// Polls (100 ms) until plasmashell holds `org.freedesktop.Notifications` again, up to 20 s.
fn wait_plasma_notifications() -> Result<(), String> {
    let start = Instant::now();
    loop {
        let owner = dbus_owner(FDO_NAME);
        if matches!(owner, Owner::Unknown) {
            return Err("cannot ask the session bus (gdbus failed)".into());
        }
        let plasmas = matches!(owner, Owner::Pid(pid) if proc_name(pid) == "plasmashell");
        match poll_verdict(plasmas, elapsed_ms(start), PLASMA_TIMEOUT_MS) {
            Poll::Done => return Ok(()),
            Poll::Wait => std::thread::sleep(Duration::from_millis(NOTIFY_POLL_MS)),
            Poll::TimedOut => {
                return Err(format!(
                    "plasmashell did not take {FDO_NAME} back within {} s",
                    PLASMA_TIMEOUT_MS / 1000
                ))
            }
        }
    }
}

fn stop_our_notifier() -> Result<(), String> {
    if notify_unit_installed() {
        systemctl("stop", NOTIFY_UNIT)
    } else {
        println!("{NOTIFY_UNIT} is not installed; nothing to stop");
        Ok(())
    }
}

fn run_notify_step(step: NotifyStep) -> Result<(), String> {
    match step {
        NotifyStep::StopPlasmashell => systemctl("stop", PLASMA_UNIT),
        NotifyStep::WaitNotificationsFree => wait_notifications_free(),
        NotifyStep::StartNotifier => systemctl("start", NOTIFY_UNIT),
        NotifyStep::WaitNotifierNames => wait_notifier_names(),
        NotifyStep::StopNotifier => stop_our_notifier(),
        NotifyStep::WaitPlasmaNotifications => wait_plasma_notifications(),
        NotifyStep::RestartPlasmashell => unreachable!("run_notify_steps handles the restart itself"),
    }
}

/// `normandy notify on` (plan-notifications section 11): Plasma out, ours in, Plasma back. The restart is part of
/// `run_notify_steps`, so it happens even when an earlier step fails.
fn notify_on() -> Result<(), String> {
    // There is no D-Bus method that lists the job views: JobViewServer only offers requestView, kuiserver's jobUrls
    // is a signal (only jobs with a destination URL appear) and registeredJobContacts is empty in KDE itself.
    // So we cannot refuse on a running copy; say so instead of pretending the check happened.
    let plan = plan_notify_on(None, notify_unit_installed()).map_err(|refusal| refusal.message())?;
    println!(
        "warning: cannot tell whether a KIO job is running (JobViewServer has no method that lists its views); \
         check for a running file copy before switching"
    );
    let result = run_notify_steps(&plan, run_notify_step, restart_plasma_after_on);
    notify_status();
    result
}

/// Whether `normandy-notify` holds every takeover name right now (one look, no waiting).
fn notifier_owns_all() -> bool {
    TAKEN_NAMES.iter().all(|name| matches!(dbus_owner(name), Owner::Pid(pid) if pid_is_our_notifier(pid)))
}

/// The restart at the end of `notify on`. All or nothing: unless ours holds all three names, it is stopped first, so
/// plasmashell gets every name back instead of a split server (Plasma's popups with our jobs, or the other way round).
fn restart_plasma_after_on() -> Result<(), String> {
    let mut stop_error = None;
    if !notifier_owns_all() {
        println!("normandy-notify does not hold all its names; stopping it so plasmashell takes them all back");
        stop_error = stop_our_notifier().err();
    }
    // plasmashell starts in every case, even when stopping ours failed
    let started = systemctl("start", PLASMA_UNIT);
    match (stop_error, started) {
        (None, started) => started,
        (Some(e), Ok(())) => Err(format!("could not stop normandy-notify ({e}); plasmashell was started")),
        (Some(e), Err(s)) => Err(format!("could not stop normandy-notify ({e}); and {s}")),
    }
}

/// `normandy notify off`: ours stops, plasmashell restarts (it only registers its names at start), then wait.
fn notify_off() -> Result<(), String> {
    let plan = plan_notify_off();
    let result = run_notify_steps(&plan, run_notify_step, || systemctl("restart", PLASMA_UNIT));
    notify_status();
    result
}
