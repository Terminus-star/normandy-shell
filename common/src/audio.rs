//! Default-output volume and mute via PipeWire/WirePlumber.
//!
//! Reads and writes go through `wpctl` (one short-lived process per action). Change
//! notifications come from one long-lived `pactl subscribe` child: PipeWire's pulse
//! compatibility layer reports sink/server events there, which lets the HUD learn about
//! volume changes made elsewhere (keyboard keys, Plasma's applet) without polling.
//!
//! Everything is asynchronous on the GLib main loop; nothing here blocks the UI.

use gtk::gio::{self, prelude::*};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::rc::Rc;

const SINK: &str = "@DEFAULT_AUDIO_SINK@";
const STEP: &str = "2%"; // per wheel notch on the media widget (owner, 2026-12-13; was 5%)
const RESUBSCRIBE_DELAY_SECS: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    /// 0.0 = silent, 1.0 = 100%. The cap in `change` keeps it from going above 1.0.
    pub level: f64,
    pub muted: bool,
}

/// Parses `wpctl get-volume` output: `Volume: 0.45` or `Volume: 0.45 [MUTED]`.
fn parse_volume(text: &str) -> Option<Volume> {
    let rest = text.trim().strip_prefix("Volume:")?;
    let level = rest.split_whitespace().next()?.parse::<f64>().ok()?;
    Some(Volume {
        level,
        muted: rest.contains("[MUTED]"),
    })
}

/// Only sink and server events can change the default output's volume; ignoring the rest
/// (every stream start/stop, card changes, ...) avoids a pointless `wpctl` per event.
fn is_relevant_event(line: &str) -> bool {
    line.contains(" on sink #") || line.contains(" on server")
}

pub struct Audio {
    volume: Cell<Option<Volume>>,
    on_change: Box<dyn Fn()>,
    /// A refresh is running; further requests just set `dirty` and are coalesced into one rerun.
    refreshing: Cell<bool>,
    dirty: Cell<bool>,
    watcher: RefCell<Option<gio::Subprocess>>,
    shut_down: Cell<bool>,
}

impl Audio {
    pub fn start(on_change: impl Fn() + 'static) -> Rc<Self> {
        let audio = Rc::new(Self {
            volume: Cell::new(None),
            on_change: Box::new(on_change),
            refreshing: Cell::new(false),
            dirty: Cell::new(false),
            watcher: RefCell::new(None),
            shut_down: Cell::new(false),
        });
        audio.refresh();
        audio.watch();
        audio
    }

    /// None until the first successful read, or when `wpctl` is missing / no sink exists.
    pub fn volume(&self) -> Option<Volume> {
        self.volume.get()
    }

    pub fn volume_up(self: &Rc<Self>) {
        self.run(&["set-volume", "-l", "1.0", SINK, &format!("{STEP}+")]);
    }

    pub fn volume_down(self: &Rc<Self>) {
        self.run(&["set-volume", "-l", "1.0", SINK, &format!("{STEP}-")]);
    }

    pub fn toggle_mute(self: &Rc<Self>) {
        self.run(&["set-mute", SINK, "toggle"]);
    }

    /// Stops the `pactl subscribe` child. Call when the application shuts down, otherwise it
    /// would be left running (it only exits by itself when the sound server goes away).
    pub fn shutdown(&self) {
        self.shut_down.set(true);
        if let Some(child) = self.watcher.borrow_mut().take() {
            child.force_exit();
        }
    }

    fn run(self: &Rc<Self>, args: &[&str]) {
        let mut argv: Vec<&OsStr> = vec![OsStr::new("wpctl")];
        argv.extend(args.iter().map(OsStr::new));
        let Ok(child) = gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDERR_SILENCE) else {
            return;
        };
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let _ = child.wait_future().await;
            // Refresh right away instead of waiting for the pactl event: the button then
            // reacts immediately, and still works if the subscription is down.
            this.refresh();
        });
    }

    fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            self.dirty.set(true);
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            loop {
                this.dirty.set(false);
                let volume = read_volume().await;
                if volume != this.volume.get() {
                    this.volume.set(volume);
                    (this.on_change)();
                }
                if !this.dirty.get() {
                    break;
                }
            }
            this.refreshing.set(false);
        });
    }

    /// Keeps a `pactl subscribe` child alive, restarting it if it dies (e.g. PipeWire restarts).
    fn watch(self: &Rc<Self>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            while !this.shut_down.get() {
                this.watch_once().await;
                glib::timeout_future_seconds(RESUBSCRIBE_DELAY_SECS).await;
            }
        });
    }

    async fn watch_once(self: &Rc<Self>) {
        // LC_ALL=C pins the event text to English; the line filter below depends on it.
        let launcher = gio::SubprocessLauncher::new(
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        );
        launcher.setenv("LC_ALL", "C", true);
        tie_to_parent(&launcher);
        let Ok(child) = launcher.spawn(&[OsStr::new("pactl"), OsStr::new("subscribe")]) else {
            return;
        };
        let Some(stdout) = child.stdout_pipe() else {
            return;
        };
        *self.watcher.borrow_mut() = Some(child.clone());
        // shutdown() may have run while we were spawning.
        if self.shut_down.get() {
            child.force_exit();
            return;
        }

        let reader = gio::DataInputStream::new(&stdout);
        // Err or None (EOF) both mean the child is gone.
        while let Ok(Some(line)) = reader.read_line_utf8_future(glib::Priority::DEFAULT).await {
            if is_relevant_event(&line) {
                self.refresh();
            }
        }
        *self.watcher.borrow_mut() = None;
        // The sound server may have restarted with a different volume.
        self.refresh();
    }
}

/// Makes every child `launcher` spawns die with this process, however this process ends. `shutdown()` stops the
/// `pactl subscribe` child on a clean exit (SIGTERM / SIGINT reach it through the app's quit, `src/main.rs`), but a
/// SIGKILL, a crash or an abort skips it, and `pactl subscribe` only exits when the sound server goes away: every such
/// death of the HUD left one orphan behind (15 found after two days, 2026-11-21). The kernel's parent-death signal
/// (`PR_SET_PDEATHSIG`) closes that gap: it is set in the child between fork and exec, so the kernel sends the child
/// SIGTERM the moment the thread that spawned it exits (here the GTK main thread, i.e. the process).
pub fn tie_to_parent(launcher: &gio::SubprocessLauncher) {
    let parent = std::process::id();
    launcher.set_child_setup(move || {
        // Runs in the child after fork: only async-signal-safe calls (prctl, getppid, _exit).
        // SAFETY: plain syscalls with constant arguments; no allocation, no locks.
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            // The parent may already have died between fork and prctl: then the signal would never come.
            if libc::getppid() as u32 != parent {
                libc::_exit(0);
            }
        }
    });
}

async fn read_volume() -> Option<Volume> {
    let argv = [OsStr::new("wpctl"), OsStr::new("get-volume"), OsStr::new(SINK)];
    let child = gio::Subprocess::newv(
        &argv,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    )
    .ok()?;
    let (stdout, _) = child.communicate_utf8_future(None::<String>).await.ok()?;
    parse_volume(&stdout?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_muted_output() {
        assert_eq!(
            parse_volume("Volume: 0.45\n"),
            Some(Volume { level: 0.45, muted: false })
        );
        assert_eq!(
            parse_volume("Volume: 1.00 [MUTED]\n"),
            Some(Volume { level: 1.0, muted: true })
        );
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_volume(""), None);
        assert_eq!(parse_volume("Could not connect to PipeWire"), None);
        assert_eq!(parse_volume("Volume: loud"), None);
    }

    /// Not a test on its own: the body of `a_tied_child_dies_with_a_killed_parent`, run in a separate process (the test
    /// binary started again with `PDEATHSIG_HELPER` set). It spawns a long `sleep` through `tie_to_parent`, prints the
    /// child's pid, then ends abruptly with `_exit` (no destructors, no shutdown: like a crash or a SIGKILL).
    #[test]
    fn pdeathsig_helper() {
        if std::env::var_os("PDEATHSIG_HELPER").is_none() {
            return;
        }
        // No inherited stdout/stderr: otherwise the outer test's pipe would stay open until `sleep` ends by itself, and
        // the test would wait 30 s and then pass whether or not the child was tied to us.
        let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE);
        tie_to_parent(&launcher);
        let child = launcher.spawn(&[OsStr::new("sleep"), OsStr::new("30")]).expect("sleep");
        println!("CHILD_PID={}", child.identifier().expect("pid"));
        use std::io::Write;
        let _ = std::io::stdout().flush();
        // SAFETY: ends this helper process at once, on purpose.
        unsafe { libc::_exit(0) };
    }

    /// The leak this guards against: a parent that dies without running `shutdown()` used to leave its child behind.
    #[test]
    fn a_tied_child_dies_with_a_killed_parent() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "audio::tests::pdeathsig_helper", "--nocapture", "--test-threads", "1"])
            .env("PDEATHSIG_HELPER", "1")
            .output()
            .expect("helper run");
        let text = String::from_utf8_lossy(&out.stdout);
        let pid: u32 = text
            .lines()
            // the harness prints "test …pdeathsig_helper ... " on the same line, before our marker
            .find_map(|l| l.split("CHILD_PID=").nth(1))
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or_else(|| panic!("no child pid in the helper's output: {text}"));
        // gone (or only a zombie waiting for its new parent to reap it) within 2 s
        let alive = || {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .map(|s| s.rsplit(')').next().unwrap_or("").split_whitespace().next() != Some("Z"))
                .unwrap_or(false)
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while alive() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!alive(), "the child (pid {pid}) outlived its killed parent");
    }

    #[test]
    fn only_sink_and_server_events_are_relevant() {
        assert!(is_relevant_event("Event 'change' on sink #53"));
        assert!(is_relevant_event("Event 'change' on server #0"));
        assert!(!is_relevant_event("Event 'new' on sink-input #112"));
        assert!(!is_relevant_event("Event 'change' on source #54"));
    }
}
