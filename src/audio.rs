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
const STEP: &str = "5%";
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

    #[test]
    fn only_sink_and_server_events_are_relevant() {
        assert!(is_relevant_event("Event 'change' on sink #53"));
        assert!(is_relevant_event("Event 'change' on server #0"));
        assert!(!is_relevant_event("Event 'new' on sink-input #112"));
        assert!(!is_relevant_event("Event 'change' on source #54"));
    }
}
