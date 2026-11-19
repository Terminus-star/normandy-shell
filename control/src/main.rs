//! `normandy`: see and switch the Normandy desktop components (HUD, panel, tab bar, or the all-in-one host).
//!
//! The decisions live in `logic.rs` (pure, unit tested). This file is the thin I/O around them: scanning /proc for
//! the programs, asking the session bus (through `busctl`) who owns a guard name, running `systemctl --user`, and
//! sending SIGTERM / starting programs detached.

mod logic;

use logic::{
    parse_args, parse_busctl_bool, parse_busctl_pid, parse_private_kb, parse_unit_show, plan_component, plan_mode,
    Action, Command, Component, Observed, ALL, USAGE,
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
