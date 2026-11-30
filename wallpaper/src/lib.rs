//! Wallpaper launcher, pure parts: the config file, the read-only import from Plasma's appletsrc, the mpvpaper
//! command lines and the plan (which output gets which command). No process is started here; `main.rs` does that.
//!
//! The config (`~/.config/normandy-shell/wallpaper.conf`) is a small INI file, documented in `wallpaper/README.md`:
//! `[default]` holds the settings every output inherits, `[<connector>]` (e.g. `[DP-2]`) overrides them per output.

pub mod pause;

use pause::PauseMode;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// How the video fills the output (mpv: panscan / keepaspect).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Cover the whole output, cropping the overflow (panscan=1).
    Fill,
    /// Whole video visible, black bars if the shapes differ (panscan=0).
    Fit,
    /// Stretch to the output, ignoring the aspect ratio.
    Stretch,
}

/// Where a cropped / letterboxed video sits (mpv: video-align-x / video-align-y).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

/// Plasma's default for `battery_pause_below` (PauseBatteryLevel).
pub const DEFAULT_BATTERY_PAUSE_BELOW: u8 = 10;

/// One section's keys; `None` = not set here (inherit from `[default]`, then the built-in default).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub file: Option<String>,
    pub fit: Option<Fit>,
    pub position: Option<Position>,
    pub mute: Option<bool>,
    pub looping: Option<bool>,
    pub hwdec: Option<String>,
    pub pause: Option<PauseMode>,
    pub battery_pause_below: Option<u8>,
    pub mpv_options: Option<String>,
}

impl Settings {
    /// `self` where set, else `base`.
    fn over(&self, base: &Settings) -> Settings {
        Settings {
            file: self.file.clone().or_else(|| base.file.clone()),
            fit: self.fit.or(base.fit),
            position: self.position.or(base.position),
            mute: self.mute.or(base.mute),
            looping: self.looping.or(base.looping),
            hwdec: self.hwdec.clone().or_else(|| base.hwdec.clone()),
            pause: self.pause.or(base.pause),
            battery_pause_below: self.battery_pause_below.or(base.battery_pause_below),
            mpv_options: self.mpv_options.clone().or_else(|| base.mpv_options.clone()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub default: Settings,
    /// Connector name -> its overrides, in file order.
    pub outputs: Vec<(String, Settings)>,
}

fn parse_bool(v: &str) -> Result<bool, String> {
    match v {
        "yes" | "true" | "on" | "1" => Ok(true),
        "no" | "false" | "off" | "0" => Ok(false),
        _ => Err(format!("'{v}' is not yes or no")),
    }
}

fn set_key(s: &mut Settings, key: &str, v: &str) -> Result<(), String> {
    match key {
        "file" => s.file = Some(v.to_string()),
        "fit" => {
            s.fit = Some(match v {
                "fill" => Fit::Fill,
                "fit" => Fit::Fit,
                "stretch" => Fit::Stretch,
                _ => return Err(format!("fit: '{v}' is not fill, fit or stretch")),
            })
        }
        "position" => {
            s.position = Some(match v {
                "center" => Position::Center,
                "left" => Position::Left,
                "right" => Position::Right,
                "top" => Position::Top,
                "bottom" => Position::Bottom,
                _ => return Err(format!("position: '{v}' is not center, left, right, top or bottom")),
            })
        }
        "mute" => s.mute = Some(parse_bool(v).map_err(|e| format!("mute: {e}"))?),
        "loop" => s.looping = Some(parse_bool(v).map_err(|e| format!("loop: {e}"))?),
        "hwdec" => s.hwdec = Some(v.to_string()),
        "pause" => s.pause = Some(PauseMode::parse(v)?),
        "battery_pause_below" => {
            s.battery_pause_below = Some(match v.parse::<u8>() {
                Ok(n) if n <= 100 => n,
                _ => return Err(format!("battery_pause_below: '{v}' is not a percentage from 0 to 100")),
            })
        }
        "mpv_options" => s.mpv_options = Some(v.to_string()),
        _ => return Err(format!("unknown key '{key}'")),
    }
    Ok(())
}

/// Parses the config text. Lines starting with `#` and empty lines are ignored; errors carry the line number.
pub fn parse_config(text: &str) -> Result<Config, String> {
    let mut cfg = Config::default();
    // None = before the first section; Some(None) = [default]; Some(Some(i)) = cfg.outputs[i]
    let mut current: Option<Option<usize>> = None;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let at = |e: String| format!("line {}: {e}", n + 1);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let name = name.trim();
            if name.is_empty() {
                return Err(at("empty section name".into()));
            }
            current = Some(if name == "default" {
                None
            } else {
                // a repeated section adds to the first one
                let i = cfg.outputs.iter().position(|(o, _)| o == name).unwrap_or_else(|| {
                    cfg.outputs.push((name.to_string(), Settings::default()));
                    cfg.outputs.len() - 1
                });
                Some(i)
            });
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { return Err(at(format!("'{line}' is not key = value"))) };
        let target = match current {
            None => return Err(at("a key before any [section]".into())),
            Some(None) => &mut cfg.default,
            Some(Some(i)) => &mut cfg.outputs[i].1,
        };
        set_key(target, key.trim(), value.trim()).map_err(at)?;
    }
    Ok(cfg)
}

fn is_image(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "webp", "bmp", "gif"].iter().any(|e| lower.ends_with(&format!(".{e}")))
}

/// The mpvpaper arguments for one output: `["-o", "<mpv options>", output, file]`. No `-p`/`-s`/`-a`: pausing is done by
/// the launcher over mpv's JSON IPC socket (`socket`, see `pause.rs`). `Err` when there is no `file`.
pub fn mpvpaper_args(output: &str, s: &Settings, socket: &Path) -> Result<Vec<String>, String> {
    let file = s.file.as_deref().ok_or_else(|| format!("{output}: no file set"))?;
    let mut args: Vec<String> = Vec::new();
    // config=no: the owner's own mpv.conf / scripts must not reach the wallpaper (a `pause=yes` there started it paused);
    // resume-playback / save-position: mpv's watch-later would otherwise restore the last position and pause state
    let mut mpv: Vec<String> = vec![
        format!("input-ipc-server={}", socket.display()),
        "config=no".into(),
        "resume-playback=no".into(),
        "save-position-on-quit=no".into(),
    ];
    if is_image(file) {
        mpv.push("image-display-duration=inf".into());
    } else {
        let hwdec = s.hwdec.as_deref().unwrap_or("vaapi");
        mpv.push(format!("hwdec={}", if hwdec == "none" { "no" } else { hwdec }));
        if s.looping.unwrap_or(true) {
            mpv.push("loop=inf".into());
        }
    }
    if s.mute.unwrap_or(true) {
        mpv.push("no-audio".into());
    }
    match s.fit.unwrap_or(Fit::Fill) {
        Fit::Fill => mpv.push("panscan=1.0".into()),
        Fit::Fit => mpv.push("panscan=0".into()),
        Fit::Stretch => mpv.push("keepaspect=no".into()),
    }
    match s.position.unwrap_or(Position::Center) {
        Position::Center => {}
        Position::Left => mpv.push("video-align-x=-1".into()),
        Position::Right => mpv.push("video-align-x=1".into()),
        Position::Top => mpv.push("video-align-y=-1".into()),
        Position::Bottom => mpv.push("video-align-y=1".into()),
    }
    if let Some(extra) = &s.mpv_options {
        mpv.push(extra.clone());
    }
    args.extend(["-o".into(), mpv.join(" "), output.to_string(), file.to_string()]);
    Ok(args)
}

/// The settings of one output: its own section over `[default]`.
fn settings_for(cfg: &Config, output: &str) -> Settings {
    let own = cfg.outputs.iter().find(|(o, _)| o == output).map(|(_, s)| s.clone()).unwrap_or_default();
    own.over(&cfg.default)
}

/// The pause rule of one output: mode (default maximized) and battery level (default 10, 0 = off).
pub fn pause_rule(cfg: &Config, output: &str) -> (PauseMode, u8) {
    let s = settings_for(cfg, output);
    (s.pause.unwrap_or(PauseMode::Maximized), s.battery_pause_below.unwrap_or(DEFAULT_BATTERY_PAUSE_BELOW))
}

/// What to run for the outputs that exist right now: `(output, mpvpaper arguments)`, in the order of `present`.
/// An output with neither its own nor a default `file` gets nothing (it is listed in the second value).
pub fn plan(cfg: &Config, present: &[String], runtime_dir: &Path) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let (mut run, mut skipped) = (Vec::new(), Vec::new());
    for out in present {
        match mpvpaper_args(out, &settings_for(cfg, out), &pause::socket_path(runtime_dir, out)) {
            Ok(args) => run.push((out.clone(), args)),
            Err(_) => skipped.push(out.clone()),
        }
    }
    (run, skipped)
}

/// The connectors in `mpvpaper --help-output`: lines like `[*] Output: eDP-1  Identifier: Built-in Screen`.
pub fn parse_outputs(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split_once("Output:"))
        .filter_map(|(_, rest)| rest.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// Changes needed to bring running mpvpaper processes and pending retry timers in line with the current plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReconcileDiff {
    /// Running outputs to stop (unplugged, removed from config, or arguments changed).
    pub stop: Vec<String>,
    /// Pending retry timers to cancel (output no longer wanted, or wanted arguments changed).
    pub cancel_retry: Vec<String>,
    /// Outputs to start with their mpvpaper arguments (in `wanted` order).
    pub start: Vec<(String, Vec<String>)>,
}

/// Computes what to stop, which retry timers to cancel, and what to start so `running` matches `wanted`.
///
/// - `running`: currently running output -> arguments it was started with.
/// - `retrying`: output waiting on a 10 s retry timer -> arguments that failed.
/// - `wanted`: desired `(output, arguments)` pairs from `plan`.
pub fn reconcile_diff(
    running: &HashMap<String, Vec<String>>,
    retrying: &HashMap<String, Vec<String>>,
    wanted: &[(String, Vec<String>)],
) -> ReconcileDiff {
    let mut stop: Vec<String> = running
        .iter()
        .filter(|(out, args)| !wanted.iter().any(|(o, a)| o == *out && a == *args))
        .map(|(out, _)| out.clone())
        .collect();
    stop.sort();

    let mut cancel_retry: Vec<String> = retrying
        .iter()
        .filter(|(out, failed_args)| !wanted.iter().any(|(o, a)| o == *out && a == *failed_args))
        .map(|(out, _)| out.clone())
        .collect();
    cancel_retry.sort();

    let mut start: Vec<(String, Vec<String>)> = Vec::new();
    for (out, args) in wanted {
        let kept_running = running.get(out).is_some_and(|a| a == args);
        let still_retrying = retrying.get(out).is_some_and(|a| a == args);
        if !kept_running && !still_retrying && !start.iter().any(|(o, _)| o == out) {
            start.push((out.clone(), args.clone()));
        }
    }

    ReconcileDiff { stop, cancel_retry, start }
}

/// True when a directory-monitor event touches `target_name` (either directly or as the rename destination).
pub fn config_event_matches(target_name: &OsStr, file_name: Option<&OsStr>, other_name: Option<&OsStr>) -> bool {
    file_name == Some(target_name) || other_name == Some(target_name)
}

/// Deepest existing directory ancestor of `dir`, plus the immediate missing child path whose creation advances the watch.
/// Returns `None` when `dir` itself already exists or has no existing ancestor.
pub fn missing_watch_target(dir: &Path, is_dir: impl Fn(&Path) -> bool) -> Option<(PathBuf, PathBuf)> {
    if is_dir(dir) {
        return None;
    }
    let mut child = dir.to_path_buf();
    while let Some(parent) = child.parent() {
        if parent.as_os_str().is_empty() {
            return None;
        }
        if is_dir(parent) {
            return Some((parent.to_path_buf(), child));
        }
        child = parent.to_path_buf();
    }
    None
}

// ---------------------------------------------------------------- import from Plasma's appletsrc (read-only)

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && b.get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn url_to_path(url: &str) -> String {
    percent_decode(url.strip_prefix("file://").unwrap_or(url))
}

/// The video of the smart-video plugin: its `LastVideo`, else the first looping entry of `VideoUrls`, else the first.
fn pick_video(general: &HashMap<String, String>) -> Option<String> {
    if let Some(v) = general.get("LastVideo").filter(|v| !v.is_empty()) {
        return Some(url_to_path(v));
    }
    let list = general.get("VideoUrls")?;
    let entries: Vec<(&str, bool)> = list
        .split("{\"filename\":\"")
        .skip(1)
        .filter_map(|chunk| chunk.split_once('"').map(|(name, rest)| (name, rest.contains("\"loop\":true"))))
        .collect();
    entries.iter().find(|(_, l)| *l).or(entries.first()).map(|(n, _)| url_to_path(n))
}

/// Reads Plasma's `plasma-org.kde.plasma.desktop-appletsrc` text and returns the suggested `wallpaper.conf` text plus notes
/// for the owner. `screens[i]` is the connector of Plasma screen `i` (`print_screens` prints that list).
pub fn import_appletsrc(text: &str, screens: &[String]) -> (String, Vec<String>) {
    // section ("Containments][358][Wallpaper][org.kde.image][General") -> its keys
    let mut sections: Vec<(String, HashMap<String, String>)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.to_string(), HashMap::new()));
        } else if let (Some((k, v)), Some(last)) = (line.split_once('='), sections.last_mut()) {
            last.1.insert(k.to_string(), v.to_string());
        }
    }
    let find = |name: &str| sections.iter().find(|(n, _)| n == name).map(|(_, m)| m);
    let mut notes = Vec::new();
    let mut found: Vec<(String, String)> = Vec::new(); // (connector, file)
    for (name, keys) in &sections {
        let parts: Vec<&str> = name.split("][").collect();
        if parts.len() != 2 || parts[0] != "Containments" {
            continue;
        }
        let (Some(plugin), Some(screen)) = (keys.get("wallpaperplugin"), keys.get("lastScreen").and_then(|s| s.parse::<usize>().ok())) else { continue };
        let Some(general) = find(&format!("Containments][{}][Wallpaper][{plugin}][General", parts[1])) else { continue };
        let file = match plugin.as_str() {
            "org.kde.image" => general.get("Image").map(|i| url_to_path(i)),
            p if p.contains("smart.video.wallpaper") => pick_video(general),
            p => {
                notes.push(format!("containment {}: wallpaper plugin {p} is not understood, skipped", parts[1]));
                continue;
            }
        };
        let Some(file) = file.filter(|f| !f.is_empty() && !f.ends_with('/')) else {
            notes.push(format!("containment {}: no single file for {plugin} (a folder or empty), skipped", parts[1]));
            continue;
        };
        let Some(connector) = screens.get(screen) else {
            notes.push(format!("containment {}: Plasma screen {screen} is not in --screens, skipped", parts[1]));
            continue;
        };
        if found.iter().any(|(c, _)| c == connector) {
            notes.push(format!("containment {}: {connector} already has a wallpaper (another activity?), skipped", parts[1]));
            continue;
        }
        found.push((connector.clone(), file));
    }
    let mut conf = String::from(
        "# Suggested by `normandy-wallpaper import` from Plasma's appletsrc; review, then copy to\n\
         # ~/.config/normandy-shell/wallpaper.conf. Plasma's pause settings are not in the appletsrc: its defaults below.\n\
         [default]\nfit = fill\nmute = yes\nloop = yes\nhwdec = vaapi\npause = maximized\nbattery_pause_below = 10\n",
    );
    for (connector, file) in &found {
        conf.push_str(&format!("\n[{connector}]\nfile = {file}\n"));
    }
    (conf, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| x.to_string()).collect()
    }

    const RT: &str = "/run/u";

    const CONF: &str = "# c\n[default]\nfit = fit\nmute = yes\n\n[DP-2]\nfile = /v/a b.mp4\npause = active\nbattery_pause_below = 20\n\n[eDP-1]\nfile = /v/p.png\nposition = left\nmpv_options = volume=0\n";

    #[test]
    fn parses_sections_and_overrides() {
        let c = parse_config(CONF).unwrap();
        assert_eq!(c.default.fit, Some(Fit::Fit));
        assert_eq!(c.outputs.len(), 2);
        assert_eq!(c.outputs[0].1.pause, Some(PauseMode::Active));
        assert_eq!(c.outputs[1].1.position, Some(Position::Left));
    }

    #[test]
    fn config_errors_name_the_line() {
        assert_eq!(parse_config("[default]\nfit = wide").unwrap_err(), "line 2: fit: 'wide' is not fill, fit or stretch");
        assert_eq!(parse_config("fit = fill").unwrap_err(), "line 1: a key before any [section]");
        assert!(parse_config("[default]\nbogus = 1").unwrap_err().contains("unknown key 'bogus'"));
        assert!(parse_config("[default]\nmute = maybe").is_err());
        assert!(parse_config("[default]\nnonsense").is_err());
    }

    #[test]
    fn video_args_use_defaults_and_overrides() {
        let c = parse_config(CONF).unwrap();
        let (run, skipped) = plan(&c, &s(&["DP-2", "HDMI-A-1"]), Path::new(RT));
        assert!(skipped == s(&["HDMI-A-1"]));
        // no -p / -s / -a: the pause goes over the socket named in input-ipc-server
        assert_eq!(
            run[0].1,
            s(&["-o", "input-ipc-server=/run/u/normandy-wallpaper-DP-2.sock config=no resume-playback=no save-position-on-quit=no hwdec=vaapi loop=inf no-audio panscan=0", "DP-2", "/v/a b.mp4"])
        );
    }

    #[test]
    fn image_args_have_no_video_options() {
        let c = parse_config(CONF).unwrap();
        let (run, _) = plan(&c, &s(&["eDP-1"]), Path::new(RT));
        assert_eq!(
            run[0].1,
            s(&["-o", "input-ipc-server=/run/u/normandy-wallpaper-eDP-1.sock config=no resume-playback=no save-position-on-quit=no image-display-duration=inf no-audio panscan=0 video-align-x=-1 volume=0", "eDP-1", "/v/p.png"])
        );
    }

    #[test]
    fn default_file_covers_unlisted_outputs() {
        let c = parse_config("[default]\nfile = /v/x.mp4\nhwdec = none\nloop = no\nmute = no\nfit = stretch\n").unwrap();
        let (run, _) = plan(&c, &s(&["DP-1"]), Path::new(RT));
        assert_eq!(run[0].1, s(&["-o", "input-ipc-server=/run/u/normandy-wallpaper-DP-1.sock config=no resume-playback=no save-position-on-quit=no hwdec=no keepaspect=no", "DP-1", "/v/x.mp4"]));
    }

    #[test]
    fn pause_rule_defaults_to_plasmas_and_is_overridable_per_output() {
        let c = parse_config(CONF).unwrap();
        assert_eq!(pause_rule(&c, "DP-2"), (PauseMode::Active, 20));
        assert_eq!(pause_rule(&c, "eDP-1"), (PauseMode::Maximized, 10), "nothing set: maximized, 10 %");
        let c = parse_config("[default]\npause = visible\nbattery_pause_below = 0\n[DP-1]\npause = never\n").unwrap();
        assert_eq!(pause_rule(&c, "DP-1"), (PauseMode::Never, 0), "own pause, inherited battery level");
        assert_eq!(pause_rule(&c, "DP-9"), (PauseMode::Visible, 0));
    }

    #[test]
    fn old_pause_values_and_bad_levels_are_errors() {
        assert!(parse_config("[default]\npause = covered").unwrap_err().contains("not maximized, active, visible or never"));
        assert!(parse_config("[default]\nstop = yes").unwrap_err().contains("unknown key 'stop'"));
        assert!(parse_config("[default]\nbattery_pause_below = 101").is_err());
        assert!(parse_config("[default]\nbattery_pause_below = ten").is_err());
    }

    #[test]
    fn lists_outputs() {
        assert_eq!(parse_outputs("[*] Output: eDP-1  Identifier: Built-in Screen\n[*] Output: DP-2  Identifier: Dell U2720Q\n"), s(&["eDP-1", "DP-2"]));
        assert!(parse_outputs("").is_empty());
    }

    const APPLETSRC: &str = "[Containments][358]\nlastScreen=0\nwallpaperplugin=luisbocanegra.smart.video.wallpaper.reborn\n\
[Containments][358][Wallpaper][luisbocanegra.smart.video.wallpaper.reborn][General]\nLastVideo=file:///home/u/My%20Videos/loop.mp4\n\
[Containments][358][Wallpaper][org.kde.image][General]\nImage=file:///old.png\n\
[Containments][359]\nformfactor=2\nlastScreen=0\nwallpaperplugin=org.kde.image\n\
[Containments][447]\nlastScreen=1\nwallpaperplugin=luisbocanegra.smart.video.wallpaper.reborn\n\
[Containments][447][Wallpaper][luisbocanegra.smart.video.wallpaper.reborn][General]\n\
VideoUrls=[{\"filename\":\"file:///v/intro.mp4\",\"loop\":false},{\"filename\":\"file:///v/main.mp4\",\"loop\":true}]\n\
[Containments][500]\nlastScreen=2\nwallpaperplugin=org.kde.image\n\
[Containments][500][Wallpaper][org.kde.image][General]\nImage=file:///p.png\n";

    #[test]
    fn imports_video_and_image_wallpapers() {
        let (conf, notes) = import_appletsrc(APPLETSRC, &s(&["DP-1", "eDP-1"]));
        assert!(conf.contains("[DP-1]\nfile = /home/u/My Videos/loop.mp4\n"));
        assert!(conf.contains("[eDP-1]\nfile = /v/main.mp4\n"));
        assert!(!conf.contains("old.png"));
        assert_eq!(notes.len(), 1); // screen 2 is not in --screens
        assert!(parse_config(&conf).is_ok());
    }

    #[test]
    fn reconcile_diff_stops_starts_and_restarts_as_needed() {
        let running = HashMap::from([
            ("eDP-1".into(), s(&["-p", "eDP-1", "/v/a.mp4"])),
            ("DP-2".into(), s(&["-p", "DP-2", "/v/old.mp4"])),
            ("HDMI-A-1".into(), s(&["-p", "HDMI-A-1", "/v/h.mp4"])),
        ]);
        let retrying = HashMap::new();
        let wanted = vec![
            ("eDP-1".into(), s(&["-p", "eDP-1", "/v/a.mp4"])), // unchanged
            ("DP-2".into(), s(&["-p", "DP-2", "/v/new.mp4"])), // reconfigured
            ("DP-3".into(), s(&["-p", "DP-3", "/v/p.png"])),   // newly plugged
        ];
        let diff = reconcile_diff(&running, &retrying, &wanted);
        assert_eq!(diff.stop, s(&["DP-2", "HDMI-A-1"]));
        assert!(diff.cancel_retry.is_empty());
        assert_eq!(
            diff.start,
            vec![
                ("DP-2".into(), s(&["-p", "DP-2", "/v/new.mp4"])),
                ("DP-3".into(), s(&["-p", "DP-3", "/v/p.png"])),
            ]
        );
    }

    #[test]
    fn reconcile_diff_respects_retry_cooldown_until_unplugged_or_reconfigured() {
        let running = HashMap::new();
        let retrying = HashMap::from([
            ("DP-1".into(), s(&["-p", "DP-1", "/v/bad.mp4"])),
            ("DP-2".into(), s(&["-p", "DP-2", "/v/old.mp4"])),
            ("DP-3".into(), s(&["-p", "DP-3", "/v/gone.mp4"])),
        ]);
        let wanted = vec![
            ("DP-1".into(), s(&["-p", "DP-1", "/v/bad.mp4"])), // same failed args: keep waiting
            ("DP-2".into(), s(&["-p", "DP-2", "/v/fix.mp4"])), // fixed config: cancel retry and start now
        ];
        let diff = reconcile_diff(&running, &retrying, &wanted);
        assert!(diff.stop.is_empty());
        assert_eq!(diff.cancel_retry, s(&["DP-2", "DP-3"]));
        assert_eq!(diff.start, vec![("DP-2".into(), s(&["-p", "DP-2", "/v/fix.mp4"]))]);
    }

    #[test]
    fn reconcile_diff_deduplicates_duplicate_wanted_outputs() {
        let running = HashMap::new();
        let retrying = HashMap::new();
        let wanted = vec![
            ("DP-1".into(), s(&["-p", "DP-1", "/v/a.mp4"])),
            ("DP-1".into(), s(&["-p", "DP-1", "/v/a.mp4"])),
        ];
        let diff = reconcile_diff(&running, &retrying, &wanted);
        assert_eq!(diff.start.len(), 1);
    }

    #[test]
    fn config_event_matches_direct_and_atomic_rename() {
        let target = OsStr::new("wallpaper.conf");
        assert!(config_event_matches(target, Some(OsStr::new("wallpaper.conf")), None));
        assert!(config_event_matches(target, Some(OsStr::new(".wallpaper.conf.tmp")), Some(OsStr::new("wallpaper.conf"))));
        assert!(!config_event_matches(target, Some(OsStr::new("panels.conf")), None));
        assert!(!config_event_matches(target, None, None));
    }

    #[test]
    fn missing_watch_target_finds_deepest_existing_ancestor() {
        let target = Path::new("/home/u/.config/normandy-shell/sub");
        // already exists -> None
        assert_eq!(missing_watch_target(target, |_| true), None);
        // /home/u/.config exists, normandy-shell does not
        let found = missing_watch_target(target, |p| p == Path::new("/home/u/.config") || p == Path::new("/home/u") || p == Path::new("/home") || p == Path::new("/"));
        assert_eq!(found, Some((PathBuf::from("/home/u/.config"), PathBuf::from("/home/u/.config/normandy-shell"))));
        // direct parent exists
        let found = missing_watch_target(Path::new("/home/u/.config/normandy-shell"), |p| p == Path::new("/home/u/.config"));
        assert_eq!(found, Some((PathBuf::from("/home/u/.config"), PathBuf::from("/home/u/.config/normandy-shell"))));
    }
}
