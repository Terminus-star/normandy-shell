//! `normandy`: see and switch the Normandy desktop components (HUD, panel, tab bar, or the all-in-one host).
//!
//! The decisions live in `logic.rs` (pure, unit tested). This file is the thin I/O around them: scanning /proc for
//! the programs, asking the session bus (through `busctl`) who owns a guard name, running `systemctl --user`, and
//! sending SIGTERM / starting programs detached.

mod logic;

use logic::{
    describe_shell_step, is_plasma_name, names_of, parse_desktop_enabled, plan_desktop_on, plan_shell_off, plan_shell_on, run_keep_going,
    run_shell_on, shell_mode, shell_units, ShellFacts, ShellStep, DESKTOP_NAME, DESKTOP_UNIT, LAUNCHER_NAME, PLASMA_NAME, SHELL_MENU_UNIT,
    SHELL_NAMES, SHELL_PANEL_UNIT, SNI_HOST_PREFIX,
    all_owned, describe_owner, describe_queued, describe_step, describe_unit, parse_args, parse_busctl_bool, parse_busctl_pid,
    parse_gdbus_strings, parse_gdbus_u32, parse_private_kb, parse_unit_show, parse_unit_states, plan_component,
    plan_mode, plan_notify_off, plan_notify_on, plan_plasma_off, plan_plasma_on, poll_verdict, run_notify_steps, Action, Command, Component, NotifyOpts, NotifyRefusal, NotifyStep, NotifyVerb,
    Observed, Poll, Route, ALL, CONTROL_NAME, ENGINE_NAME, ENGINE_UNIT, FDO_NAME, FREE_TIMEOUT_MS, FRONTEND_UNIT,
    NOTIFY_POLL_MS, NOTIFY_UNIT, PLASMA_TIMEOUT_MS, PLASMA_UNIT, PORTAL_NAME, REPORTED_NAMES,
    TAKEN_NAMES, TAKEN_TIMEOUT_MS, USAGE, WALLPAPER_UNIT,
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
        Command::Notify(verb, opts) => match verb {
            NotifyVerb::Status => {
                notify_status();
                Ok(())
            }
            NotifyVerb::On => notify_on(opts),
            NotifyVerb::Off => notify_off(opts),
        },
        Command::Wallpaper(verb, dry_run) => wallpaper(verb, dry_run),
        Command::Desktop(verb, dry_run) => desktop(verb, dry_run),
        Command::Shell(verb, dry_run) => shell(verb, dry_run),
    }
}

/// `systemctl --user is-active <unit>`: "active", "inactive", "failed"... (`unknown` when systemctl cannot run).
fn unit_active(unit: &str) -> String {
    capture("systemctl", &["--user", "is-active", unit]).map(|(_, out)| out.trim().to_string()).unwrap_or_else(|| "unknown".into())
}

/// `normandy wallpaper status|on|off [--dry-run]`: starts or stops the wallpaper unit, which owns the mpvpaper children.
/// It never touches plasmashell: with plasmashell running, its desktop window hides the wallpaper (wallpaper/README.md).
fn wallpaper(verb: NotifyVerb, dry_run: bool) -> Result<(), String> {
    let plasma = unit_active(PLASMA_UNIT);
    match verb {
        NotifyVerb::Status => {
            println!("{WALLPAPER_UNIT}: {}", unit_active(WALLPAPER_UNIT));
            println!("{PLASMA_UNIT}: {plasma}");
            Ok(())
        }
        NotifyVerb::On => {
            let installed = capture("systemctl", &["--user", "show", "-p", "LoadState", "--value", WALLPAPER_UNIT]).is_some_and(|(_, o)| o.trim() == "loaded");
            if plasma == "active" {
                println!("note: {PLASMA_UNIT} is running; its desktop window covers the wallpaper until plasmashell is stopped");
            }
            if dry_run {
                println!("dry run of `wallpaper on`: nothing is executed\n  systemctl --user start {WALLPAPER_UNIT}  (unit {})", if installed { "is installed" } else { "is NOT installed yet" });
                return Ok(());
            }
            if !installed {
                return Err(format!("{WALLPAPER_UNIT} is not installed (see systemd/README.md)"));
            }
            systemctl("start", WALLPAPER_UNIT)
        }
        NotifyVerb::Off => {
            if dry_run {
                println!("dry run of `wallpaper off`: nothing is executed\n  systemctl --user stop {WALLPAPER_UNIT}  (its mpvpaper children stop with it)");
                return Ok(());
            }
            systemctl("stop", WALLPAPER_UNIT)
        }
    }
}

// ---------------------------------------------------------------- observing

/// The folder of this binary: the programs are expected next to it (<workspace>/target/release, or /usr/bin).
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
    for unit in [ENGINE_UNIT, FRONTEND_UNIT] {
        let (load, active, file_state) = match capture("systemctl", &["--user", "show", "-p", "LoadState,ActiveState,UnitFileState", unit]) {
            Some((true, out)) => parse_unit_states(&out),
            _ => (None, None, None),
        };
        println!("{unit}: {}", describe_unit(load.as_deref(), active.as_deref(), file_state.as_deref()));
    }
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

fn unit_installed(unit: &str) -> bool {
    match capture("systemctl", &["--user", "show", "-p", "LoadState", unit]) {
        Some((true, out)) => matches!(parse_unit_states(&out).0.as_deref(), Some(load) if load != "not-found"),
        _ => false,
    }
}

fn notify_unit_installed() -> bool {
    unit_installed(NOTIFY_UNIT)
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

fn stop_unit_if_installed(unit: &str) -> Result<(), String> {
    if unit_installed(unit) {
        systemctl("stop", unit)
    } else {
        println!("{unit} is not installed; nothing to stop");
        Ok(())
    }
}

/// The engine, the frontend and the Rust route's server: each is stopped whatever the others did (a failed stop must not leave
/// the engine running when plasmashell restarts); the first error is returned.
fn stop_everything_of_ours() -> Result<(), String> {
    let mut first = None;
    for unit in [ENGINE_UNIT, FRONTEND_UNIT, NOTIFY_UNIT] {
        if let Err(e) = stop_unit_if_installed(unit) {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

fn stop_our_notifier() -> Result<(), String> {
    stop_unit_if_installed(NOTIFY_UNIT)
}

/// The executable's file name behind a PID, ignoring the " (deleted)" suffix a rebuild leaves in /proc.
fn pid_exe_is(pid: u32, name: &str) -> bool {
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else { return false };
    let path = exe.to_string_lossy();
    path.strip_suffix(" (deleted)").unwrap_or(&path).rsplit('/').next() == Some(name)
}

/// Polls (100 ms) until every name in `names` is owned by a process called `exe`, up to 10 s.
fn wait_names_owned_by(exe: &str, names: &[&str], what: &str) -> Result<(), String> {
    let start = Instant::now();
    loop {
        let mut mine = Vec::new();
        let mut detail = Vec::new();
        for name in names {
            match dbus_owner(name) {
                Owner::Pid(pid) if pid_exe_is(pid, exe) => mine.push(true),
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
            Poll::TimedOut => return Err(format!("{what} did not take all its names within {} s: {}", TAKEN_TIMEOUT_MS / 1000, detail.join(", "))),
        }
    }
}

fn engine_names() -> Vec<&'static str> {
    TAKEN_NAMES.iter().copied().chain([ENGINE_NAME]).collect()
}

/// A normandy-menu process without `--notify-engine` on its command line: the plain one the owner runs.
fn plain_menu_pids() -> Vec<u32> {
    let Ok(dir) = std::fs::read_dir("/proc") else { return Vec::new() };
    dir.flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()))
        .filter(|pid| pid_exe_is(*pid, "normandy-menu"))
        .filter(|pid| std::fs::read(format!("/proc/{pid}/cmdline")).map(|c| !c.split(|b| *b == 0).any(|a| a == b"--notify-engine")).unwrap_or(false))
        .collect()
}

/// Stops the plain normandy-menu (SIGTERM) and waits up to 5 s for its name; the engine's normandy-menu takes its place.
fn stop_plain_menu() -> Result<(), String> {
    let pids = plain_menu_pids();
    if pids.is_empty() {
        println!("no plain normandy-menu is running");
        return Ok(());
    }
    for pid in &pids {
        println!("stopping the plain normandy-menu (pid {pid})");
        // SAFETY: kill(2) with a plain pid and signal number touches no memory.
        unsafe { libc::kill(*pid as libc::pid_t, libc::SIGTERM) };
    }
    let start = Instant::now();
    while name_owned("io.github.terminus_star.NormandyMenu") {
        if start.elapsed() > WAIT {
            return Err("io.github.terminus_star.NormandyMenu is still owned 5 s after SIGTERM".into());
        }
        std::thread::sleep(POLL);
    }
    Ok(())
}

/// A plain normandy-menu again, detached (as menu/normandy-menu-toggle.sh starts it): the one next to this binary
/// (/usr/bin from the package), else <workspace>/menu/build.
fn start_plain_menu() -> Result<(), String> {
    let next_to_me = bin_dir()?.join("normandy-menu");
    let root = bin_dir()?.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf()).ok_or("cannot find the workspace folder")?;
    let path = if next_to_me.is_file() { next_to_me } else { root.join("menu/build/normandy-menu") };
    if !path.is_file() {
        return Err(format!("{} not found; build it (cmake --build menu/build)", path.display()));
    }
    let child = std::process::Command::new(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", path.display()))?;
    println!("starting the plain normandy-menu (pid {})", child.id());
    let start = Instant::now();
    while !name_owned("io.github.terminus_star.NormandyMenu") {
        if start.elapsed() > WAIT {
            return Err("the plain normandy-menu did not take io.github.terminus_star.NormandyMenu within 5 s".into());
        }
        std::thread::sleep(POLL);
    }
    Ok(())
}

fn run_notify_step(step: NotifyStep) -> Result<(), String> {
    match step {
        NotifyStep::StopPlainMenu => stop_plain_menu(),
        NotifyStep::StartEngine => systemctl("start", ENGINE_UNIT),
        NotifyStep::WaitEngineNames => wait_names_owned_by("normandy-menu", &engine_names(), "normandy-menu"),
        NotifyStep::StartFrontend => systemctl("start", FRONTEND_UNIT),
        NotifyStep::WaitFrontendNames => wait_names_owned_by("normandy-notify", &[CONTROL_NAME, PORTAL_NAME], "normandy-notify"),
        NotifyStep::StopOurs => stop_everything_of_ours(),
        NotifyStep::StartPlainMenu => start_plain_menu(),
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
fn notify_on(opts: NotifyOpts) -> Result<(), String> {
    // There is no D-Bus method that lists the job views: JobViewServer only offers requestView, kuiserver's jobUrls
    // is a signal (only jobs with a destination URL appear) and registeredJobContacts is empty in KDE itself.
    // So we cannot refuse on a running copy; say so instead of pretending the check happened.
    let installed = match opts.route {
        Route::Rust => notify_unit_installed(),
        Route::Plasma => unit_installed(ENGINE_UNIT) && unit_installed(FRONTEND_UNIT),
    };
    if opts.dry_run && !installed {
        println!("note: the unit(s) of this route are not installed yet (systemd/README.md); a real `on` would refuse. The plan:");
    }
    // a dry run prints the plan whether or not the units are installed
    let planned = match opts.route {
        Route::Rust => plan_notify_on(None, installed || opts.dry_run),
        Route::Plasma => plan_plasma_on(None, installed || opts.dry_run),
    };
    if opts.dry_run {
        return dry_run("on", opts.route, planned);
    }
    let plan = planned.map_err(|refusal| refusal.message())?;
    println!(
        "warning: cannot tell whether a KIO job is running (JobViewServer has no method that lists its views); \
         check for a running file copy before switching"
    );
    let result = match opts.route {
        Route::Rust => run_notify_steps(&plan, run_notify_step, restart_plasma_after_on),
        Route::Plasma => run_notify_steps(&plan, run_notify_step, restart_plasma_after_plasma_on),
    };
    notify_status();
    result
}

/// `--dry-run`: the refusal, or the steps in words, in the order they would run; nothing is executed or written.
fn dry_run(verb: &str, route: Route, planned: Result<Vec<NotifyStep>, NotifyRefusal>) -> Result<(), String> {
    println!("dry run of `notify {verb}` ({} route): nothing is executed", if route == Route::Plasma { "plasma" } else { "rust" });
    let steps = match planned {
        Ok(steps) => steps,
        Err(refusal) => {
            println!("it would be refused: {}", refusal.message());
            return Ok(());
        }
    };
    let restart_in_plan = steps.contains(&NotifyStep::RestartPlasmashell);
    for (i, step) in steps.iter().enumerate() {
        println!("{:>2}. {}", i + 1, describe_step(*step));
    }
    if !restart_in_plan {
        println!("{:>2}. systemctl --user start {PLASMA_UNIT}  (always, also when a step above failed; then ours is stopped first unless it holds every name)", steps.len() + 1);
    }
    Ok(())
}

/// The plasma route's restart at the end of `notify on`. All or nothing, as the Rust route: unless the engine holds every
/// name and the frontend its two, both are stopped before plasmashell starts, so it takes
/// the names back; a plain normandy-menu then starts again.
fn restart_plasma_after_plasma_on() -> Result<(), String> {
    let engine_ok = engine_names().iter().all(|n| matches!(dbus_owner(n), Owner::Pid(pid) if pid_exe_is(pid, "normandy-menu")));
    // (PORTAL_NAME is our spare portal backend's name, owned by the frontend; the engine owns Plasma's own)
    let frontend_ok = [CONTROL_NAME, PORTAL_NAME].iter().all(|n| matches!(dbus_owner(n), Owner::Pid(pid) if pid_exe_is(pid, "normandy-notify")));
    let mut errors = Vec::new();
    let rolled_back = !(engine_ok && frontend_ok);
    if rolled_back {
        println!("the engine or normandy-notify does not hold all its names; stopping both so plasmashell takes the names back");
        if let Err(e) = stop_everything_of_ours() {
            errors.push(e);
        }
    }
    let started = systemctl("start", PLASMA_UNIT);
    if rolled_back {
        if let Err(e) = start_plain_menu() {
            errors.push(e);
        }
    }
    match (errors.is_empty(), started) {
        (true, started) => started,
        (false, Ok(())) => Err(format!("rolled back, but: {}; plasmashell was started", errors.join("; "))),
        (false, Err(s)) => Err(format!("{}; and {s}", errors.join("; "))),
    }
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
fn notify_off(opts: NotifyOpts) -> Result<(), String> {
    let plan = match opts.route {
        Route::Rust => plan_notify_off(),
        Route::Plasma => plan_plasma_off(),
    };
    if opts.dry_run {
        return dry_run("off", opts.route, Ok(plan));
    }
    let result = run_notify_steps(&plan, run_notify_step, || systemctl("restart", PLASMA_UNIT));
    notify_status();
    result
}

// ---------------------------------------------------------------- desktop and shell switch (docs/plan-shell-switch.md)

/// ~/.config (or $XDG_CONFIG_HOME): where desktop.conf lives.
fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default()
}

/// `[General] enabled` of ~/.config/normandy-shell/desktop.conf: `on`, `test` or `off` (also when the file is missing).
fn desktop_enabled() -> &'static str {
    parse_desktop_enabled(&std::fs::read_to_string(config_dir().join("normandy-shell/desktop.conf")).unwrap_or_default())
}

fn plasma_is_active() -> bool {
    unit_active(PLASMA_UNIT) == "active"
}

/// One line about a unit: installed, active, enabled.
fn unit_line(unit: &str) -> String {
    let (load, active, file_state) = match capture("systemctl", &["--user", "show", "-p", "LoadState,ActiveState,UnitFileState", unit]) {
        Some((true, out)) => parse_unit_states(&out),
        _ => (None, None, None),
    };
    format!("{unit}: {}", describe_unit(load.as_deref(), active.as_deref(), file_state.as_deref()))
}

fn owner_line(name: &str) -> String {
    match dbus_owner(name) {
        Owner::Pid(pid) => describe_owner(Some(pid), &proc_name(pid)),
        Owner::NoOwner => describe_owner(None, ""),
        Owner::Unknown => "unknown (gdbus failed)".into(),
    }
}

/// Every name on the session bus (`ListNames`), for the tray hosts whose names carry a pid.
fn bus_names() -> Vec<String> {
    let args = ["call", "--session", "--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.ListNames"];
    match capture("gdbus", &args) {
        Some((true, out)) => parse_gdbus_strings(&out),
        _ => Vec::new(),
    }
}

/// `normandy desktop status|on|off [--dry-run]`: the desktop-icon layer's unit. `on` never starts it while plasmashell draws the
/// real desktop (`shell on` does that in order); `off` just stops the unit (the icons' surfaces go with the process).
fn desktop(verb: NotifyVerb, dry_run: bool) -> Result<(), String> {
    match verb {
        NotifyVerb::Status => {
            println!("{}", unit_line(DESKTOP_UNIT));
            println!("desktop.conf [General] enabled = {}", desktop_enabled());
            println!("{PLASMA_UNIT}: {}", unit_active(PLASMA_UNIT));
            println!("{DESKTOP_NAME}: {}", owner_line(DESKTOP_NAME));
            let user_file = config_dir().parent().map(|p| p.join(".local/share/dbus-1/services/io.github.terminus_star.NormandyFiles.service")).unwrap_or_default();
            let package_file = std::path::Path::new("/usr/share/dbus-1/services/io.github.terminus_star.NormandyFiles.service");
            println!(
                "io.github.terminus_star.NormandyFiles: {}; D-Bus service file {}",
                owner_line("io.github.terminus_star.NormandyFiles"),
                if user_file.is_file() || package_file.is_file() { "installed" } else { "NOT installed (the icons use the gio fallback, no menus or file jobs)" }
            );
            Ok(())
        }
        NotifyVerb::On => {
            let installed = unit_installed(DESKTOP_UNIT);
            let verdict = plan_desktop_on(installed || dry_run, plasma_is_active(), desktop_enabled());
            if dry_run {
                println!("dry run of `desktop on`: nothing is executed");
                if !installed {
                    println!("note: {DESKTOP_UNIT} is not installed yet; a real `on` would refuse");
                }
                match verdict {
                    Ok(()) => println!("  systemctl --user start {DESKTOP_UNIT}\n  wait up to {} s until normandy-desktop owns {DESKTOP_NAME}", TAKEN_TIMEOUT_MS / 1000),
                    Err(r) => println!("it would be refused: {}", r.message()),
                }
                return Ok(());
            }
            verdict.map_err(|r| r.message())?;
            systemctl("start", DESKTOP_UNIT)?;
            let (exe, names) = names_of(logic::NamesOf::Desktop);
            wait_names_owned_by(exe, &names, exe).map_err(|e| format!("{e} (journalctl --user -u {DESKTOP_UNIT} -e)"))
        }
        NotifyVerb::Off => {
            if dry_run {
                println!("dry run of `desktop off`: nothing is executed\n  systemctl --user stop {DESKTOP_UNIT}  (the surfaces go with the program; our positions stay in desktop-state.conf)");
                return Ok(());
            }
            stop_unit_if_installed(DESKTOP_UNIT)
        }
    }
}

/// The plasma names plasmashell holds right now: `shell on` waits for exactly these to be freed (a name another program holds,
/// such as one of kded's, is not plasmashell's to release and must not make the wait fail).
static HELD_BY_PLASMA: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn plasma_held_names() -> Vec<String> {
    bus_names()
        .into_iter()
        .filter(|n| is_plasma_name(n))
        .filter(|n| matches!(dbus_owner(n), Owner::Pid(pid) if proc_name(pid) == "plasmashell"))
        .collect()
}

fn wait_plasma_names_free() -> Result<(), String> {
    let held = HELD_BY_PLASMA.lock().map(|h| h.clone()).unwrap_or_default();
    let start = Instant::now();
    loop {
        let mut busy = Vec::new();
        for name in &held {
            match dbus_owner(name) {
                Owner::NoOwner => {}
                Owner::Pid(pid) => busy.push(format!("{name} (pid {pid}, {})", proc_name(pid))),
                Owner::Unknown => return Err("cannot ask the session bus (gdbus failed)".into()),
            }
        }
        match poll_verdict(busy.is_empty(), elapsed_ms(start), FREE_TIMEOUT_MS) {
            Poll::Done => return Ok(()),
            Poll::Wait => std::thread::sleep(Duration::from_millis(NOTIFY_POLL_MS)),
            Poll::TimedOut => return Err(format!("still owned after {} s: {}", FREE_TIMEOUT_MS / 1000, busy.join(", "))),
        }
    }
}

/// Polls until plasmashell owns `org.kde.plasmashell` and the notification name again (up to 20 s).
fn wait_plasma_back() -> Result<(), String> {
    let start = Instant::now();
    loop {
        let back = [PLASMA_NAME, FDO_NAME].iter().all(|n| matches!(dbus_owner(n), Owner::Pid(pid) if proc_name(pid) == "plasmashell"));
        match poll_verdict(back, elapsed_ms(start), PLASMA_TIMEOUT_MS) {
            Poll::Done => return Ok(()),
            Poll::Wait => std::thread::sleep(Duration::from_millis(NOTIFY_POLL_MS)),
            Poll::TimedOut => return Err(format!("plasmashell did not take {PLASMA_NAME} and {FDO_NAME} back within {} s", PLASMA_TIMEOUT_MS / 1000)),
        }
    }
}

/// The plain panel (the unit, then any bare process) stops, so the shell panel can take the guard name.
fn stop_plain_panel() -> Result<(), String> {
    stop_unit_if_installed(Component::Panel.unit())?;
    terminate(&[Component::Panel]);
    wait_released(&[Component::Panel])
}

/// Starts the launcher through D-Bus activation (its service file runs normandy-launcher) unless it already owns its name.
fn start_launcher() -> Result<(), String> {
    if name_owned(LAUNCHER_NAME) {
        println!("{LAUNCHER_NAME} is already owned; the launcher runs");
        return Ok(());
    }
    let args = ["call", "--session", "--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.StartServiceByName", LAUNCHER_NAME, "0"];
    match capture("gdbus", &args) {
        Some((true, _)) => println!("started the launcher through D-Bus activation"),
        _ => return Err(format!("cannot start {LAUNCHER_NAME} through D-Bus activation (its service file is in ~/.local/share/dbus-1/services)")),
    }
    let start = Instant::now();
    while !name_owned(LAUNCHER_NAME) {
        if start.elapsed() > WAIT {
            return Err(format!("the launcher did not take {LAUNCHER_NAME} within {} s", WAIT.as_secs()));
        }
        std::thread::sleep(POLL);
    }
    Ok(())
}

fn run_shell_step(step: ShellStep) -> Result<(), String> {
    println!("-> {}", describe_shell_step(step));
    match step {
        ShellStep::StopPlasmashell => {
            let held = plasma_held_names();
            println!("plasmashell holds {} of the plasma names", held.len());
            if let Ok(mut h) = HELD_BY_PLASMA.lock() {
                *h = held;
            }
            systemctl("stop", PLASMA_UNIT)
        }
        ShellStep::WaitPlasmaNamesFree => wait_plasma_names_free(),
        ShellStep::StopPlainMenu => stop_plain_menu(),
        ShellStep::StopPlainPanel => stop_plain_panel(),
        ShellStep::StartUnit(u) => systemctl("start", u),
        ShellStep::WaitNames(who) => {
            let (exe, names) = names_of(who);
            wait_names_owned_by(exe, &names, exe)
        }
        ShellStep::CheckActive(u) => {
            std::thread::sleep(Duration::from_millis(1500));
            match unit_active(u).as_str() {
                "active" => Ok(()),
                other => Err(format!("{u} is {other} 1.5 s after its start (journalctl --user -u {u} -e)")),
            }
        }
        ShellStep::StartLauncher => start_launcher(),
        ShellStep::StopUnit(u) => stop_unit_if_installed(u),
        ShellStep::StartPlasmashell => systemctl("start", PLASMA_UNIT),
        ShellStep::StartPlainMenu => start_plain_menu(),
        ShellStep::StartPlainPanel => execute(&plan_component(logic::Verb::Start, Component::Panel, &scan(), units_installed())),
        ShellStep::WaitPlasmaBack => wait_plasma_back(),
    }
}

/// `normandy shell status|on|off [--dry-run]` (docs/plan-shell-switch.md).
fn shell(verb: NotifyVerb, dry_run: bool) -> Result<(), String> {
    match verb {
        NotifyVerb::Status => {
            shell_status();
            Ok(())
        }
        NotifyVerb::On => shell_on(dry_run),
        NotifyVerb::Off => {
            let plan = plan_shell_off();
            if dry_run {
                println!("dry run of `shell off`: nothing is executed (every step runs whatever the others did)");
                for (i, step) in plan.iter().enumerate() {
                    println!("{:>2}. {}", i + 1, describe_shell_step(*step));
                }
                return Ok(());
            }
            let result = run_keep_going(&plan, run_shell_step);
            shell_status();
            result
        }
    }
}

fn shell_on(dry_run: bool) -> Result<(), String> {
    let desktop_conf = desktop_enabled();
    let facts = ShellFacts {
        plasma_active: plasma_is_active(),
        kio_busy: None,
        host_running: scan().running(Component::Host),
        missing_units: shell_units(desktop_conf == "on").into_iter().filter(|u| !unit_installed(u)).collect(),
        desktop_conf,
    };
    let planned = plan_shell_on(&facts);
    if dry_run {
        println!("dry run of `shell on`: nothing is executed");
        if let Err(refusal) = &planned {
            println!("a real `on` would be refused now: {}\nthe plan, as if it were not:", refusal.message());
        }
        let shown = plan_shell_on(&ShellFacts { plasma_active: true, host_running: false, missing_units: vec![], ..facts });
        let (steps, notes) = shown.map_err(|r| r.message())?;
        for n in notes {
            println!("note: {n}");
        }
        for (i, step) in steps.iter().enumerate() {
            println!("{:>2}. {}", i + 1, describe_shell_step(*step));
        }
        println!("on any failure: the rollback runs `shell off`:");
        for step in plan_shell_off() {
            println!("    {}", describe_shell_step(step));
        }
        return Ok(());
    }
    let (steps, notes) = planned.map_err(|r| r.message())?;
    println!("warning: cannot tell whether a KIO job is running (no D-Bus method lists them); check for a running file copy first");
    for n in notes {
        println!("note: {n}");
    }
    let result = run_shell_on(&steps, run_shell_step, || run_keep_going(&plan_shell_off(), run_shell_step));
    shell_status();
    result
}

fn shell_status() {
    let plasma = plasma_is_active();
    let menu = unit_active(SHELL_MENU_UNIT) == "active";
    println!("shell: {}", shell_mode(plasma, menu));
    for unit in [PLASMA_UNIT, SHELL_MENU_UNIT, FRONTEND_UNIT, SHELL_PANEL_UNIT, Component::Panel.unit(), DESKTOP_UNIT, WALLPAPER_UNIT] {
        println!("{}", unit_line(unit));
    }
    println!("launcher: {LAUNCHER_NAME} {}", owner_line(LAUNCHER_NAME));
    let mut names: Vec<String> = SHELL_NAMES.iter().map(|n| n.to_string()).collect();
    names.extend(bus_names().into_iter().filter(|n| n.starts_with(SNI_HOST_PREFIX)));
    names.extend(REPORTED_NAMES.iter().map(|n| n.to_string()));
    names.extend([DESKTOP_NAME.to_string(), Component::Panel.guard_name().to_string()]);
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    for name in names {
        println!("{name}: {}", owner_line(&name));
    }
}
