//! Plasma-equivalent pause rule for the video wallpaper, pure parts: which output pauses given the KWin window report, the
//! battery and the config, plus the mpv JSON IPC line that does it. Plasma's smart-video wallpaper
//! (luisbocanegra.smart.video.wallpaper.reborn) pauses when `PauseMode` says so for the windows on the wallpaper's own
//! screen (its `CheckWindowsActiveScreen` default is true), or when the battery is discharging below `PauseBatteryLevel`.

use normandy_common::kwin_report;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Plasma's PauseMode (config key `pause`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseMode {
    /// A maximized or fullscreen window is on the output (Plasma: MaximizedOrFullScreen, its default).
    Maximized,
    /// The active (focused) window is on the output (Plasma: ActiveWindowPresent).
    Active,
    /// Any non-minimized window is on the output (Plasma: WindowVisible).
    Visible,
    /// Never because of windows (Plasma: Never).
    Never,
}

impl PauseMode {
    pub fn parse(v: &str) -> Result<Self, String> {
        match v {
            "maximized" => Ok(Self::Maximized),
            "active" => Ok(Self::Active),
            "visible" => Ok(Self::Visible),
            "never" => Ok(Self::Never),
            _ => Err(format!("pause: '{v}' is not maximized, active, visible or never")),
        }
    }
}

/// What the KWin report says about one output (current virtual desktop, minimized windows are not in the report).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutputWindows {
    /// Some window on the output is fullscreen.
    pub fullscreen: bool,
    /// Some window on the output is maximized.
    pub maximized: bool,
    /// The active window is on the output.
    pub active: bool,
    /// Some non-minimized application window is on the output.
    pub visible: bool,
}

/// The windows of `output` in a report payload (`common/src/kwin_report.rs` documents the format).
pub fn output_windows(payload: &str, output: &str) -> OutputWindows {
    let mut w = OutputWindows { fullscreen: kwin_report::fullscreen_outputs_of(payload).iter().any(|o| o == output), ..Default::default() };
    for win in kwin_report::windows_of(payload).iter().filter(|x| x.output == output) {
        w.visible = true;
        w.active |= win.active;
        w.maximized |= win.maximized;
    }
    w
}

/// UPower's DisplayDevice: percentage and whether it is discharging (state 2). `None` elsewhere = no battery.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: f64,
    pub discharging: bool,
}

/// True when the video on one output must be paused. `below` = 0 turns the battery rule off; Plasma's rule is
/// "discharging and percentage < level" (strictly below).
pub fn should_pause(mode: PauseMode, w: &OutputWindows, battery: Option<Battery>, below: u8) -> bool {
    let by_battery = below > 0 && battery.is_some_and(|b| b.discharging && b.percent < f64::from(below));
    let by_windows = match mode {
        PauseMode::Maximized => w.maximized || w.fullscreen,
        PauseMode::Active => w.active,
        PauseMode::Visible => w.visible,
        PauseMode::Never => false,
    };
    by_battery || by_windows
}

/// Where mpv's JSON IPC socket of one output lives (`input-ipc-server` in the mpvpaper `-o` string).
pub fn socket_path(runtime_dir: &Path, output: &str) -> PathBuf {
    runtime_dir.join(format!("normandy-wallpaper-{output}.sock"))
}

/// The mpv JSON IPC line that pauses or resumes (one JSON object and a newline).
pub fn pause_command(pause: bool) -> String {
    format!("{{\"command\":[\"set_property\",\"pause\",{pause}]}}\n")
}

/// Sends the pause command to mpv's socket and waits (at most 500 ms) for its reply. mpv interleaves events with
/// replies, so lines are read until one carries a `request_id` (events never do). Local socket, so this does not stall the main loop.
pub fn send_pause(socket: &Path, pause: bool) -> Result<(), String> {
    let t = Some(Duration::from_millis(500));
    let mut stream = UnixStream::connect(socket).map_err(|e| format!("connect {}: {e}", socket.display()))?;
    stream.set_read_timeout(t).and_then(|_| stream.set_write_timeout(t)).map_err(|e| e.to_string())?;
    stream.write_all(pause_command(pause).as_bytes()).map_err(|e| format!("write: {e}"))?;
    for line in BufReader::new(stream).lines() {
        let line = line.map_err(|e| format!("read reply: {e}"))?;
        if line.contains("\"request_id\"") {
            return if line.contains("\"error\":\"success\"") { Ok(()) } else { Err(format!("mpv answered {line}")) };
        }
    }
    Err("mpv closed the socket without a reply".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RS: char = '\u{1E}';
    const US: char = '\u{1F}';

    fn on(f: impl Fn(&mut OutputWindows)) -> OutputWindows {
        let mut w = OutputWindows::default();
        f(&mut w);
        w
    }

    #[test]
    fn maximized_mode_pauses_for_a_maximized_or_fullscreen_window_only() {
        let m = PauseMode::Maximized;
        assert!(!should_pause(m, &OutputWindows::default(), None, 10));
        assert!(!should_pause(m, &on(|w| { w.visible = true; w.active = true; }), None, 10), "a normal window does not pause");
        assert!(should_pause(m, &on(|w| w.maximized = true), None, 10));
        assert!(should_pause(m, &on(|w| w.fullscreen = true), None, 10));
    }

    #[test]
    fn active_mode_follows_the_active_window_visible_mode_any_window() {
        let normal = on(|w| w.visible = true);
        assert!(!should_pause(PauseMode::Active, &normal, None, 0), "a window that is not active");
        assert!(should_pause(PauseMode::Active, &on(|w| { w.visible = true; w.active = true; }), None, 0));
        assert!(should_pause(PauseMode::Visible, &normal, None, 0));
        assert!(!should_pause(PauseMode::Visible, &OutputWindows::default(), None, 0));
        assert!(!should_pause(PauseMode::Active, &on(|w| w.maximized = true), None, 0), "maximized does not matter here");
    }

    #[test]
    fn never_ignores_every_window() {
        let all = OutputWindows { fullscreen: true, maximized: true, active: true, visible: true };
        assert!(!should_pause(PauseMode::Never, &all, None, 10));
    }

    #[test]
    fn battery_rule_is_discharging_and_strictly_below_the_level() {
        let none = OutputWindows::default();
        let b = |percent, discharging| Some(Battery { percent, discharging });
        assert!(should_pause(PauseMode::Never, &none, b(9.0, true), 10));
        assert!(!should_pause(PauseMode::Never, &none, b(10.0, true), 10), "exactly at the level is not below");
        assert!(!should_pause(PauseMode::Never, &none, b(5.0, false), 10), "charging or full never pauses");
        assert!(!should_pause(PauseMode::Never, &none, b(5.0, true), 0), "0 turns the rule off");
        assert!(!should_pause(PauseMode::Never, &none, None, 10), "no battery");
        assert!(should_pause(PauseMode::Visible, &on(|w| w.visible = true), b(90.0, true), 10), "windows still count on a full battery");
    }

    #[test]
    fn the_report_is_read_per_output() {
        // DP-2 has a fullscreen window (field 1); eDP-1 a focused maximized one; HDMI-A-1 an ordinary one
        let p = format!("-{RS}DP-2{RS}a{US}Term{US}1{US}eDP-1{US}1{RS}b{US}Web{US}0{US}HDMI-A-1{US}0");
        let edp = output_windows(&p, "eDP-1");
        assert!(edp.maximized && edp.active && edp.visible && !edp.fullscreen);
        let hdmi = output_windows(&p, "HDMI-A-1");
        assert!(hdmi.visible && !hdmi.maximized && !hdmi.active);
        let dp2 = output_windows(&p, "DP-2");
        assert!(dp2.fullscreen && !dp2.visible, "a fullscreen window with no record (skipTaskbar) still counts");
        assert_eq!(output_windows(&p, "DP-9"), OutputWindows::default());
        assert!(should_pause(PauseMode::Maximized, &dp2, None, 0));
        assert_eq!(output_windows("", "eDP-1"), OutputWindows::default());
    }

    #[test]
    fn socket_and_command_text() {
        assert_eq!(socket_path(Path::new("/run/user/1000"), "DP-2"), Path::new("/run/user/1000/normandy-wallpaper-DP-2.sock"));
        assert_eq!(pause_command(true), "{\"command\":[\"set_property\",\"pause\",true]}\n");
        assert_eq!(pause_command(false), "{\"command\":[\"set_property\",\"pause\",false]}\n");
    }

    #[test]
    fn send_pause_talks_to_a_fake_mpv_and_skips_its_events() {
        // unit tests get no CARGO_TARGET_TMPDIR; target/tmp is inside the project
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/tmp");
        std::fs::create_dir_all(&dir).unwrap();
        // a fresh name per run (bind fails on an existing path); the socket file stays in target/tmp
        let sock = dir.join(format!("pause-test-{}.sock", std::process::id()));
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = String::new();
            BufReader::new(s.try_clone().unwrap()).read_line(&mut got).unwrap();
            s.write_all(b"{\"event\":\"end-file\",\"reason\":\"error\"}\n{\"request_id\":0,\"error\":\"success\"}\n").unwrap();
            got
        });
        send_pause(&sock, true).unwrap();
        assert_eq!(server.join().unwrap(), pause_command(true));
        assert!(send_pause(&dir.join("no-such.sock"), true).is_err(), "no socket: an error, not a panic");
    }
}
