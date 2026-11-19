//! Hyprland backend for the tab bar: on Hyprland the bar is a "skin" for hy3's tab groups.
//!
//! hy3 (the i3-style tiling plugin) keeps its tab groups to itself: `hyprctl` has no command
//! for them. What a client CAN see, measured on a nested Hyprland 0.57.1 with hy3 r473
//! (CraftAnything/app/shots/hy3/): the inactive tabs of a group are windows with
//! `hidden: 1` that sit inside the rectangle of the one visible tab (`hidden: 0`), and
//! `grouped` stays 0 because hy3 does not use Hyprland's native groups. So a tab group is
//! inferred as "a visible window plus the hidden windows lying (mostly) inside it, on the
//! same workspace and monitor". The bar shows only for a group of two or more, and shows that
//! group's windows as its tabs (the visible one is the active tab).
//!
//! Same IPC as the KWin side does with a script, but over Hyprland's two sockets under
//! `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/`: `.socket.sock` answers one command
//! per connection (`monitors`, `clients`, `dispatch ...`) and `.socket2.sock` streams one
//! `event>>data` line per change. The text layouts parsed here are the ones measured on
//! Hyprland 0.57.1 (see the unit tests, which use real replies).

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const SOCKET_TIMEOUT: Duration = Duration::from_millis(500);

/// A hidden window is a tab of a visible one when at least this share of its area lies
/// inside the visible window's rectangle. Measured: hidden tabs of a hy3 group lie 100 %
/// inside the visible tab; 0.7 leaves room for hy3's tab-bar strip and gaps.
const TAB_OVERLAP: f64 = 0.7;

/// One tab of the chosen group on one monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabRecord {
    /// Hyprland's window address with its 0x prefix, as `dispatch` wants it.
    pub address: String,
    pub title: String,
    /// The visible tab of the group.
    pub active: bool,
    /// The monitor connector ("eDP-1"): the same string GDK's Monitor::connector() gives.
    pub output: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Monitors whose current workspace has a fullscreen window (the bar hides there).
    pub fullscreen_outputs: HashSet<String>,
    /// The tabs to show, for every monitor that has a tab group of two or more.
    pub tabs: Vec<TabRecord>,
}

#[derive(Clone, Debug)]
pub struct Hypr {
    dir: PathBuf,
}

impl Hypr {
    /// The running Hyprland, if this process was started inside one.
    pub fn detect() -> Option<Hypr> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
        let signature = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        let dir = PathBuf::from(runtime).join("hypr").join(signature);
        dir.join(".socket.sock").exists().then_some(Hypr { dir })
    }

    pub fn snapshot(&self) -> Snapshot {
        let socket = self.dir.join(".socket.sock");
        let monitors = request(&socket, "monitors").unwrap_or_default();
        let clients = request(&socket, "clients").unwrap_or_default();
        build_snapshot(&parse_monitors(&monitors), &parse_clients(&clients))
    }

    /// Focuses a window (for a hidden hy3 tab: makes it the visible tab, if hy3 follows the
    /// focus; see the nested test). Lua form first (Hyprland 0.57's `dispatch X` runs X as a Lua
    /// dispatcher), the legacy form as a fallback for older versions (untested).
    pub fn activate(&self, address: &str) {
        let Some((lua, legacy)) = focus_command(address) else {
            eprintln!("warning: refusing to focus window with unexpected address {address:?}");
            return;
        };
        let socket = self.dir.join(".socket.sock");
        for command in [&lua, &legacy] {
            match request(&socket, command) {
                Ok(reply) if reply.trim() == "ok" => return,
                Ok(reply) => eprintln!("warning: Hyprland said {:?} to {command}", reply.trim()),
                Err(err) => {
                    eprintln!("warning: Hyprland socket: {err}");
                    return;
                }
            }
        }
    }

    /// Starts a thread that sets `dirty` whenever the compositor reports a change the bar
    /// cares about, and `switched` when the change is a workspace or monitor switch (the
    /// bar's "just switched" hint). The GLib main loop polls the flags, so no channel crate
    /// is needed. Reconnects after 2 s if the socket closes. Setting `stop` ends the thread; it
    /// notices on the next event or reconnect (a blocked read cannot be interrupted).
    pub fn watch(&self, dirty: Arc<AtomicBool>, switched: Arc<AtomicBool>, stop: Arc<AtomicBool>) {
        let socket = self.dir.join(".socket2.sock");
        std::thread::spawn(move || loop {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            if let Ok(stream) = UnixStream::connect(&socket) {
                for line in BufReader::new(stream).lines() {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(line) = line else { break };
                    let name = line.split(">>").next().unwrap_or("");
                    if is_relevant_event(name) {
                        if matches!(name, "workspace" | "workspacev2" | "focusedmon" | "focusedmonv2") {
                            switched.store(true, Ordering::SeqCst);
                        }
                        dirty.store(true, Ordering::SeqCst);
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        });
    }
}

/// Sends `text` unchanged to Hyprland's command socket (for `--hypr-request` in the tests).
pub fn raw_request(text: &str) -> Result<String, String> {
    let hypr = Hypr::detect().ok_or("no Hyprland socket found")?;
    request(&hypr.dir.join(".socket.sock"), text).map_err(|e| e.to_string())
}

/// One request/response on the command socket (a new connection per command; the compositor
/// closes it after answering, which ends the read).
fn request(socket: &Path, command: &str) -> std::io::Result<String> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(SOCKET_TIMEOUT))?;
    stream.set_write_timeout(Some(SOCKET_TIMEOUT))?;
    stream.write_all(command.as_bytes())?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply)
}

fn is_relevant_event(name: &str) -> bool {
    matches!(
        name,
        "workspace" | "workspacev2" | "focusedmon" | "focusedmonv2" | "activewindow" | "activewindowv2"
            | "openwindow" | "closewindow" | "movewindow" | "movewindowv2" | "windowtitle" | "windowtitlev2"
            | "monitoradded" | "monitoraddedv2" | "monitorremoved" | "changefloatingmode" | "fullscreen"
            | "minimized"
    )
}

/// The dispatch commands that focus a window (Lua form, legacy form), or None unless
/// `address` is `0x` plus hex digits only. Addresses come from Hyprland itself; this refuses
/// anything that could smuggle extra Lua or a second command into the line.
pub fn focus_command(address: &str) -> Option<(String, String)> {
    let hex = address.strip_prefix("0x")?;
    (!hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| {
        (
            format!("dispatch hl.dsp.focus({{ window = \"address:{address}\" }})"),
            format!("dispatch focuswindow address:{address}"),
        )
    })
}

// ----------------------------------------------------------------- parsing

#[derive(Debug, PartialEq)]
struct HyprMonitor {
    id: i64,
    name: String,
    workspace_id: i64,
}

#[derive(Debug, PartialEq)]
struct HyprClient {
    address: String,
    title: String,
    class: String,
    workspace_id: i64,
    monitor_id: i64,
    mapped: bool,
    hidden: bool,
    floating: bool,
    fullscreen: i64,
    focus_history: i64,
    /// x, y, width, height
    rect: (f64, f64, f64, f64),
}

/// "3 (3)" or "-98 (special:scratch)" -> 3.
fn parse_workspace_id(value: &str) -> i64 {
    value.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(i64::MIN)
}

/// "10,37" -> (10.0, 37.0).
fn parse_pair(value: &str) -> (f64, f64) {
    let mut parts = value.split(',').map(|p| p.trim().parse::<f64>().unwrap_or(0.0));
    (parts.next().unwrap_or(0.0), parts.next().unwrap_or(0.0))
}

/// `monitors`: a `Monitor <name> (ID <n>):` line, then indented `key: value` lines, among them
/// `active workspace: <id> (<name>)`.
fn parse_monitors(text: &str) -> Vec<HyprMonitor> {
    let mut out: Vec<HyprMonitor> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Monitor ") {
            let name = rest.split_whitespace().next().unwrap_or("").to_string();
            let id = rest
                .split_once("(ID ")
                .and_then(|(_, r)| r.split(')').next())
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(-1);
            out.push(HyprMonitor { id, name, workspace_id: i64::MIN });
        } else if let Some(m) = out.last_mut() {
            if let Some(value) = line.trim().strip_prefix("active workspace: ") {
                m.workspace_id = parse_workspace_id(value);
            }
        }
    }
    out
}

/// `clients`: a `Window <addr> -> <title>:` line, then indented `key: value` lines.
fn parse_clients(text: &str) -> Vec<HyprClient> {
    let mut out: Vec<HyprClient> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Window ") {
            let address = rest.split_whitespace().next().unwrap_or("");
            out.push(HyprClient {
                address: if address.is_empty() { String::new() } else { format!("0x{}", address.trim_start_matches("0x")) },
                title: String::new(),
                class: String::new(),
                workspace_id: i64::MIN,
                monitor_id: -1,
                mapped: true,
                hidden: false,
                floating: false,
                fullscreen: 0,
                focus_history: -1,
                rect: (0.0, 0.0, 0.0, 0.0),
            });
        } else if let Some(c) = out.last_mut() {
            let field = line.trim();
            let Some((key, value)) = field.split_once(": ").or_else(|| field.strip_suffix(':').map(|k| (k, ""))) else {
                continue;
            };
            match key {
                "title" => c.title = value.to_string(),
                "class" => c.class = value.to_string(),
                "workspace" => c.workspace_id = parse_workspace_id(value),
                "monitor" => c.monitor_id = value.trim().parse().unwrap_or(-1),
                "mapped" => c.mapped = value.trim() == "1",
                "hidden" => c.hidden = value.trim() == "1",
                "floating" => c.floating = value.trim() == "1",
                "fullscreen" => c.fullscreen = value.trim().parse().unwrap_or(0),
                "focusHistoryID" => c.focus_history = value.trim().parse().unwrap_or(-1),
                "at" => {
                    let (x, y) = parse_pair(value);
                    c.rect.0 = x;
                    c.rect.1 = y;
                }
                "size" => {
                    let (w, h) = parse_pair(value);
                    c.rect.2 = w;
                    c.rect.3 = h;
                }
                _ => {}
            }
        }
    }
    out.retain(|c| !c.address.is_empty());
    out
}

// ----------------------------------------------------------------- tab groups

/// Share of `inner`'s area that lies inside `outer` (rectangles are x, y, w, h).
fn overlap_share(inner: (f64, f64, f64, f64), outer: (f64, f64, f64, f64)) -> f64 {
    let area = inner.2 * inner.3;
    if area <= 0.0 {
        return 0.0;
    }
    let w = (inner.0 + inner.2).min(outer.0 + outer.2) - inner.0.max(outer.0);
    let h = (inner.1 + inner.3).min(outer.1 + outer.3) - inner.1.max(outer.1);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    w * h / area
}

/// The tab groups among one workspace's windows: each is a visible window and the indices of
/// the hidden windows lying mostly inside it. Only groups with at least one hidden window.
fn tab_groups(windows: &[&HyprClient]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (v, visible) in windows.iter().enumerate() {
        if visible.hidden || visible.floating {
            continue;
        }
        let members: Vec<usize> = windows
            .iter()
            .enumerate()
            .filter(|(_, h)| h.hidden && !h.floating && overlap_share(h.rect, visible.rect) >= TAB_OVERLAP)
            .map(|(i, _)| i)
            .collect();
        if !members.is_empty() {
            let mut group = vec![v];
            group.extend(members);
            groups.push(group);
        }
    }
    groups
}

/// Per monitor: the tabs of the tab group on its current workspace (the one holding the most
/// recently focused window, else the first), and whether it has a fullscreen window.
fn build_snapshot(monitors: &[HyprMonitor], clients: &[HyprClient]) -> Snapshot {
    let mut snapshot = Snapshot::default();
    for m in monitors {
        let on_workspace: Vec<&HyprClient> = clients
            .iter()
            .filter(|c| c.mapped && c.workspace_id == m.workspace_id && c.monitor_id == m.id)
            .collect();
        // `fullscreen: 1` is a MAXIMIZED window (hy3 gives its visible tab that state:
        // measured in shots/hy3/4-clients.txt), only 2 is a real fullscreen window.
        if on_workspace.iter().any(|c| !c.hidden && c.fullscreen >= 2) {
            snapshot.fullscreen_outputs.insert(m.name.clone());
        }
        let groups = tab_groups(&on_workspace);
        // The group that holds the most recently focused window of this monitor.
        let chosen = groups
            .iter()
            .min_by_key(|g| g.iter().map(|&i| on_workspace[i].focus_history).filter(|&f| f >= 0).min().unwrap_or(i64::MAX));
        let Some(group) = chosen else { continue };
        // Tabs in Hyprland's list order (the order the windows were opened).
        let mut members: Vec<usize> = group.clone();
        members.sort_unstable();
        for i in members {
            let c = on_workspace[i];
            snapshot.tabs.push(TabRecord {
                address: c.address.clone(),
                title: if c.title.is_empty() { c.class.clone() } else { c.title.clone() },
                active: !c.hidden,
                output: m.name.clone(),
            });
        }
    }
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real `clients` text from the nested Hyprland 0.57.1 + hy3 r473 probe (trimmed to the
    // fields the parser reads): Tab A and Tab B are the hidden tabs, Tab C the visible one.
    const CLIENTS: &str = "Window 562e978cc280 -> Tab A:
\tmapped: 1
\thidden: 1
\tat: 10,37
\tsize: 1260,673
\tworkspace: 1 (1)
\tfloating: 0
\tmonitor: 0
\tclass: kitty
\ttitle: Tab A
\tfullscreen: 0
\tfocusHistoryID: 2

Window 562e979db150 -> Tab B:
\tmapped: 1
\thidden: 1
\tat: 10,37
\tsize: 1260,673
\tworkspace: 1 (1)
\tfloating: 0
\tmonitor: 0
\tclass: kitty
\ttitle: Tab B
\tfullscreen: 0
\tfocusHistoryID: 1

Window 562e979fbf60 -> Tab C:
\tmapped: 1
\thidden: 0
\tat: 10,10
\tsize: 1260,700
\tworkspace: 1 (1)
\tfloating: 0
\tmonitor: 0
\tclass: kitty
\ttitle: Tab C
\tfullscreen: 0
\tfocusHistoryID: 0
";
    const MONITORS: &str = "Monitor WAYLAND-1 (ID 0):
\t1280x720@60.00000 at 0x0
\tactive workspace: 1 (1)
";

    #[test]
    fn a_real_hy3_tab_group_becomes_three_tabs_with_the_visible_one_active() {
        let snapshot = build_snapshot(&parse_monitors(MONITORS), &parse_clients(CLIENTS));
        let titles: Vec<&str> = snapshot.tabs.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Tab A", "Tab B", "Tab C"]);
        assert_eq!(snapshot.tabs.iter().filter(|t| t.active).map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Tab C"]);
        assert!(snapshot.tabs.iter().all(|t| t.output == "WAYLAND-1" && t.address.starts_with("0x")));
        assert!(snapshot.fullscreen_outputs.is_empty());
    }

    #[test]
    fn plain_tiled_windows_make_no_tabs() {
        // Two ordinary side-by-side windows: neither is hidden, so there is no tab group.
        let clients = CLIENTS.replace("hidden: 1", "hidden: 0");
        let snapshot = build_snapshot(&parse_monitors(MONITORS), &parse_clients(&clients));
        assert!(snapshot.tabs.is_empty());
    }

    #[test]
    fn a_hidden_window_elsewhere_is_not_a_tab() {
        // The visible window takes the left half; Tab A is hidden on the right half. It lies
        // outside the visible window, so it does not belong to its group.
        let moved = CLIENTS
            .replacen("at: 10,37", "at: 700,37", 1)
            .replacen("size: 1260,673", "size: 500,673", 1)
            .replace("size: 1260,673", "size: 580,673")
            .replace("size: 1260,700", "size: 600,700");
        let snapshot = build_snapshot(&parse_monitors(MONITORS), &parse_clients(&moved));
        let titles: Vec<&str> = snapshot.tabs.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Tab B", "Tab C"]);
    }

    #[test]
    fn other_workspaces_and_monitors_are_left_out() {
        let elsewhere = CLIENTS.replace("workspace: 1 (1)", "workspace: 2 (2)");
        assert!(build_snapshot(&parse_monitors(MONITORS), &parse_clients(&elsewhere)).tabs.is_empty());
        let other_monitor = CLIENTS.replace("monitor: 0", "monitor: 1");
        assert!(build_snapshot(&parse_monitors(MONITORS), &parse_clients(&other_monitor)).tabs.is_empty());
    }

    #[test]
    fn a_fullscreen_window_hides_that_monitors_bar() {
        let clients = CLIENTS.replacen("fullscreen: 0", "fullscreen: 2", 3);
        let snapshot = build_snapshot(&parse_monitors(MONITORS), &parse_clients(&clients));
        assert!(snapshot.fullscreen_outputs.contains("WAYLAND-1"));
    }

    #[test]
    fn a_maximized_window_does_not_hide_the_bar() {
        // hy3 reports `fullscreen: 1` (maximized) for the visible tab of a group.
        let clients = CLIENTS.replacen("fullscreen: 0", "fullscreen: 1", 3);
        let snapshot = build_snapshot(&parse_monitors(MONITORS), &parse_clients(&clients));
        assert!(snapshot.fullscreen_outputs.is_empty());
        assert_eq!(snapshot.tabs.len(), 3);
    }

    #[test]
    fn two_monitors_each_get_their_own_group() {
        let monitors = "Monitor eDP-1 (ID 0):\n\tactive workspace: 1 (1)\nMonitor HDMI-A-1 (ID 1):\n\tactive workspace: 2 (2)\n";
        let second = CLIENTS.replace("workspace: 1 (1)", "workspace: 2 (2)").replace("monitor: 0", "monitor: 1").replace("Tab ", "Ext ");
        let all = format!("{CLIENTS}\n{second}");
        let snapshot = build_snapshot(&parse_monitors(monitors), &parse_clients(&all));
        let on = |name: &str| snapshot.tabs.iter().filter(|t| t.output == name).count();
        assert_eq!((on("eDP-1"), on("HDMI-A-1")), (3, 3));
    }

    #[test]
    fn only_hex_addresses_are_dispatched() {
        assert!(focus_command("0x562e978cc280").is_some());
        assert!(focus_command("562e978cc280").is_none());
        assert!(focus_command("0x12\"}) os.execute(\"x").is_none());
        assert!(focus_command("0x").is_none());
    }
}
