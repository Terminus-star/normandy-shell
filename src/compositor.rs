//! Bringing a window to the front: the one part of "show me this player" that only the
//! compositor can do reliably.
//!
//! MPRIS has a standard `Raise()` that asks the *player* to bring itself forward, and that part
//! works the same everywhere (see `media::Media::raise_selected`). But on Wayland a window cannot
//! demand focus for itself without an activation token, and MPRIS has no way to pass one, so
//! `Raise()` often only makes the taskbar entry flash. The compositor, on the other hand, can
//! always focus a window it manages. There is no protocol every compositor offers for that
//! (KWin does not implement `wlr-foreign-toplevel-management`, which wlroots-style compositors
//! do), so there is one small backend per compositor, picked from the environment:
//!
//! - **KDE Plasma**: KWin's windows runner on D-Bus (`org.kde.krunner1` at `/WindowsRunner`):
//!   `Match(query)` lists windows whose title or class matches, `Run(id)` activates one.
//! - **Hyprland**: its IPC socket (`$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock`),
//!   the same thing `hyprctl` talks to: `/clients` to find the window, then
//!   `/dispatch focuswindow address:0x...` (or `pid:` / `class:` when it can't be found).
//!
//! Everything is fire-and-forget and runs off the main thread's critical path: the D-Bus calls
//! are async on the GLib loop, the socket one is a short-lived thread.
//! The Hyprland backend is written from Hyprland's documented IPC; it has not been run on a
//! Hyprland session yet (this machine runs KDE).

use gtk::gio::{self, prelude::*};
use gtk::glib;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CALL_TIMEOUT_MS: i32 = 2000;
const KWIN: &str = "org.kde.KWin";
const RUNNER_PATH: &str = "/WindowsRunner";
const RUNNER_IFACE: &str = "org.kde.krunner1";
const SOCKET_TIMEOUT: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Kde,
    Hyprland,
}

/// What is known about the window to focus. All of it is a hint: none of it is guaranteed to be
/// set, and the backends use whatever matches.
#[derive(Clone, Debug, Default)]
pub struct WindowHint {
    /// PID of the process that owns the window (a browser's main process, not a helper).
    pub pid: Option<u32>,
    /// Desktop-file id of the app ("brave-browser"): usually also the window's class / app id.
    pub app_id: String,
    /// Human name of the app ("Brave"), a last-resort search term.
    pub identity: String,
    /// What is playing: with several windows of one app it picks the one showing this title.
    pub title: String,
}

/// Which backend applies to the current session, from the environment.
pub fn detect() -> Option<Backend> {
    detect_from(
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE"),
        &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
    )
}

fn detect_from(hypr_signature: Option<OsString>, current_desktop: &str) -> Option<Backend> {
    if hypr_signature.is_some_and(|s| !s.is_empty()) {
        return Some(Backend::Hyprland);
    }
    // XDG_CURRENT_DESKTOP is a colon-separated list ("KDE", "ubuntu:GNOME").
    current_desktop.split(':').any(|d| d.eq_ignore_ascii_case("KDE")).then_some(Backend::Kde)
}

/// Asks the compositor to focus the window described by `hint`. Does nothing (and says so on
/// stderr) on a desktop without a backend.
pub fn focus(connection: &gio::DBusConnection, hint: WindowHint) {
    match detect() {
        Some(Backend::Kde) => {
            let connection = connection.clone();
            glib::spawn_future_local(async move { focus_kde(&connection, &hint).await });
        }
        Some(Backend::Hyprland) => {
            std::thread::spawn(move || focus_hyprland(&hint));
        }
        None => eprintln!("normandy-hud: no compositor backend for this desktop; only MPRIS Raise was sent"),
    }
}

// ------------------------------------------------------------------------------------- KDE

fn push_unique(list: &mut Vec<String>, term: &str) {
    let term = term.trim().to_lowercase();
    if !term.is_empty() && !list.contains(&term) {
        list.push(term);
    }
}

/// Search terms for the windows runner, best first. It matches a term against a window's title
/// and class, so the desktop id usually hits ("brave-browser"); a reverse-DNS id
/// ("org.mozilla.firefox") is also tried by its last segment, then the app's display name.
fn kde_queries(hint: &WindowHint) -> Vec<String> {
    let mut queries = Vec::new();
    push_unique(&mut queries, &hint.app_id);
    if let Some(last) = hint.app_id.rsplit('.').next() {
        push_unique(&mut queries, last);
    }
    if let Some(first) = hint.identity.split_whitespace().next() {
        push_unique(&mut queries, first);
    }
    queries
}

/// (match id, window title) of every window the runner offers for `query`.
async fn kde_matches(connection: &gio::DBusConnection, query: &str) -> Vec<(String, String)> {
    let params = (query.to_string(),).to_variant();
    let Ok(reply) = connection
        .call_future(
            Some(KWIN),
            RUNNER_PATH,
            RUNNER_IFACE,
            "Match",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
        )
        .await
    else {
        return Vec::new();
    };
    // Reply: a(sssida{sv}) = (id, text, icon, type, relevance, properties). Only id and text
    // are used, read by position so the rest of the shape doesn't matter.
    let list = reply.child_value(0);
    (0..list.n_children())
        .filter_map(|i| {
            let entry = list.child_value(i);
            Some((entry.child_value(0).get::<String>()?, entry.child_value(1).get::<String>()?))
        })
        .collect()
}

/// The window to activate among the runner's matches: one whose title contains what is playing
/// (the active tab's title is the window title), else the best match.
fn pick_window<'a>(matches: &'a [(String, String)], title: &str) -> Option<&'a str> {
    let wanted = title.trim().to_lowercase();
    let by_title = if wanted.is_empty() {
        None
    } else {
        matches.iter().find(|(_, text)| text.to_lowercase().contains(&wanted))
    };
    by_title.or(matches.first()).map(|(id, _)| id.as_str())
}

async fn focus_kde(connection: &gio::DBusConnection, hint: &WindowHint) {
    for query in kde_queries(hint) {
        let matches = kde_matches(connection, &query).await;
        if let Some(id) = pick_window(&matches, &hint.title) {
            let params = (id.to_string(), String::new()).to_variant();
            let _ = connection
                .call_future(
                    Some(KWIN),
                    RUNNER_PATH,
                    RUNNER_IFACE,
                    "Run",
                    Some(&params),
                    None,
                    gio::DBusCallFlags::NONE,
                    CALL_TIMEOUT_MS,
                )
                .await;
            return;
        }
    }
    eprintln!("normandy-hud: KWin found no window for {hint:?}");
}

/// Minimizes the window of process `pid` (`minimized` true), or brings it back (false): un-minimized and made the
/// active window. KWin keeps the window's fullscreen / maximized state across minimizing, so it returns as it was.
/// KDE only; elsewhere it does nothing (Hyprland has no minimize).
///
/// KWin has no D-Bus call for this, so the same trick the tab indicator uses to focus a window is used: a tiny KWin
/// script is written to a file, loaded (`org.kde.kwin.Scripting.loadScript`), run once and unloaded. Each call needs a
/// fresh plugin name (a script that has run once does nothing when run again), hence the counter.
pub fn set_minimized(connection: &gio::DBusConnection, pid: u32, minimized: bool) {
    if detect() != Some(Backend::Kde) {
        return;
    }
    let connection = connection.clone();
    glib::spawn_future_local(async move { run_kwin_script(&connection, &kde_minimize_script(pid, minimized)).await });
}

/// The KWin script for `set_minimized`. Only `pid` (a number) is put into the text, so nothing needs escaping.
fn kde_minimize_script(pid: u32, minimized: bool) -> String {
    let action = if minimized {
        "w.minimized = true;"
    } else {
        "w.minimized = false; workspace.activeWindow = w;"
    };
    format!(
        "var all = workspace.windowList();\n\
         for (var i = 0; i < all.length; i++) {{\n\
         \x20   var w = all[i];\n\
         \x20   if (w.pid === {pid} && w.normalWindow) {{ {action} }}\n\
         }}\n"
    )
}

static SCRIPT_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Loads `script` into KWin, runs it once and unloads it again. The file lives in $XDG_RUNTIME_DIR (private to you,
/// cleared at logout) and is removed after the run.
async fn run_kwin_script(connection: &gio::DBusConnection, script: &str) {
    let n = SCRIPT_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = glib::user_runtime_dir().join(format!("normandy-hud-kwin-{}-{n}.js", std::process::id()));
    if let Err(e) = std::fs::write(&path, script) {
        eprintln!("normandy-hud: could not write a KWin script: {e}");
        return;
    }
    let plugin = format!("io.github.terminus_star.NormandyHud.Script{n}");
    let call = |object: String, iface: &'static str, method: &'static str, params: Option<glib::Variant>| {
        connection.call_future(Some(KWIN), &object, iface, method, params.as_ref(), None, gio::DBusCallFlags::NONE, CALL_TIMEOUT_MS)
    };
    let load = (path.to_string_lossy().to_string(), plugin.clone()).to_variant();
    match call("/Scripting".into(), "org.kde.kwin.Scripting", "loadScript", Some(load)).await {
        Ok(reply) => {
            if let Some((id,)) = reply.get::<(i32,)>() {
                // run() returns once the script's top-level code has finished (see the tab indicator's notes)
                if let Err(e) = call(format!("/Scripting/Script{id}"), "org.kde.kwin.Script", "run", None).await {
                    eprintln!("normandy-hud: KWin script run failed: {e}");
                }
            }
        }
        Err(e) => eprintln!("normandy-hud: KWin loadScript failed: {e}"),
    }
    let _ = std::fs::remove_file(&path);
    let _ = call("/Scripting".into(), "org.kde.kwin.Scripting", "unloadScript", Some((plugin,).to_variant())).await;
}

// -------------------------------------------------------------------------------- Hyprland

fn hypr_socket() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let signature = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    Some(PathBuf::from(runtime).join("hypr").join(signature).join(".socket.sock"))
}

/// One request/response on Hyprland's command socket (a new connection per command; the
/// compositor closes it after answering, which ends the read).
fn hypr_request(socket: &Path, command: &str) -> std::io::Result<String> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(SOCKET_TIMEOUT))?;
    stream.set_write_timeout(Some(SOCKET_TIMEOUT))?;
    stream.write_all(command.as_bytes())?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply)
}

#[derive(Debug, PartialEq, Eq)]
struct HyprWindow {
    address: String,
    class: String,
    title: String,
    pid: Option<u32>,
}

/// Parses the plain-text answer of `/clients`: one block per window, a `Window <addr> -> <title>:`
/// line followed by indented `key: value` lines (`class`, `title`, `pid`, ...).
fn parse_hypr_clients(text: &str) -> Vec<HyprWindow> {
    let mut windows: Vec<HyprWindow> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Window ") {
            let address = rest.split_whitespace().next().unwrap_or("").trim_start_matches("0x").to_string();
            windows.push(HyprWindow { address, class: String::new(), title: String::new(), pid: None });
        } else if let Some(window) = windows.last_mut() {
            let field = line.trim();
            if let Some(value) = field.strip_prefix("class: ") {
                window.class = value.to_string();
            } else if let Some(value) = field.strip_prefix("title: ") {
                window.title = value.to_string();
            } else if let Some(value) = field.strip_prefix("pid: ") {
                window.pid = value.trim().parse().ok();
            }
        }
    }
    windows.retain(|w| !w.address.is_empty());
    windows
}

/// The window to focus: among those owned by the hinted PID or with the hinted class, one whose
/// title contains what is playing, else the first.
fn pick_hypr_window<'a>(windows: &'a [HyprWindow], hint: &WindowHint) -> Option<&'a HyprWindow> {
    let ours = |w: &&HyprWindow| {
        hint.pid.is_some() && w.pid == hint.pid
            || !hint.app_id.is_empty() && w.class.eq_ignore_ascii_case(&hint.app_id)
    };
    let wanted = hint.title.trim().to_lowercase();
    let by_title = if wanted.is_empty() {
        None
    } else {
        windows.iter().filter(ours).find(|w| w.title.to_lowercase().contains(&wanted))
    };
    by_title.or_else(|| windows.iter().find(ours))
}

/// Hyprland takes a regex for `class:`; escape everything that isn't a plain word character.
fn regex_escape(text: &str) -> String {
    text.chars()
        .flat_map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { vec![c] } else { vec!['\\', c] })
        .collect()
}

/// The dispatcher argument that selects the window: an exact address when the window list
/// could be read and a window matched, else the PID, else the class.
fn hypr_target(windows: &[HyprWindow], hint: &WindowHint) -> Option<String> {
    if let Some(window) = pick_hypr_window(windows, hint) {
        return Some(format!("address:0x{}", window.address));
    }
    if let Some(pid) = hint.pid {
        return Some(format!("pid:{pid}"));
    }
    (!hint.app_id.is_empty()).then(|| format!("class:^({})$", regex_escape(&hint.app_id)))
}

fn focus_hyprland(hint: &WindowHint) {
    let Some(socket) = hypr_socket() else { return };
    let windows = hypr_request(&socket, "/clients").map(|text| parse_hypr_clients(&text)).unwrap_or_default();
    let Some(target) = hypr_target(&windows, hint) else {
        eprintln!("normandy-hud: nothing to focus on Hyprland for {hint:?}");
        return;
    };
    // focuswindow also switches to the window's workspace, as hyprctl does.
    match hypr_request(&socket, &format!("/dispatch focuswindow {target}")) {
        Ok(reply) if reply.trim() == "ok" => {}
        Ok(reply) => eprintln!("normandy-hud: Hyprland said {:?} to focuswindow {target}", reply.trim()),
        Err(err) => eprintln!("normandy-hud: Hyprland socket: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(pid: Option<u32>, app_id: &str, title: &str) -> WindowHint {
        WindowHint { pid, app_id: app_id.to_string(), identity: String::new(), title: title.to_string() }
    }

    #[test]
    fn the_minimize_script_minimizes_or_restores_and_focuses_by_process() {
        let down = kde_minimize_script(4242, true);
        assert!(down.contains("w.pid === 4242") && down.contains("w.minimized = true;"));
        assert!(!down.contains("activeWindow"), "minimizing must not focus it");
        let up = kde_minimize_script(4242, false);
        assert!(up.contains("w.minimized = false;") && up.contains("workspace.activeWindow = w;"));
    }

    #[test]
    fn backend_comes_from_the_environment() {
        let sig = Some(OsString::from("abc123_1700000000_42"));
        assert_eq!(detect_from(sig.clone(), "KDE"), Some(Backend::Hyprland), "Hyprland wins when its socket exists");
        assert_eq!(detect_from(Some(OsString::new()), "KDE"), Some(Backend::Kde), "an empty signature is not Hyprland");
        assert_eq!(detect_from(None, "KDE"), Some(Backend::Kde));
        assert_eq!(detect_from(None, "ubuntu:KDE"), Some(Backend::Kde));
        assert_eq!(detect_from(None, "GNOME"), None);
        assert_eq!(detect_from(None, ""), None);
    }

    #[test]
    fn kde_queries_try_the_id_then_its_last_segment_then_the_name() {
        let h = WindowHint { app_id: "org.mozilla.firefox".into(), identity: "Firefox Web Browser".into(), ..Default::default() };
        assert_eq!(kde_queries(&h), ["org.mozilla.firefox", "firefox"]);
        let h = WindowHint { app_id: "brave-browser".into(), identity: "Brave".into(), ..Default::default() };
        assert_eq!(kde_queries(&h), ["brave-browser", "brave"]);
        assert!(kde_queries(&WindowHint::default()).is_empty());
    }

    #[test]
    fn the_runner_match_showing_the_playing_title_wins() {
        let matches = vec![("0_{a}".to_string(), "Docs - Brave".to_string()), ("0_{b}".to_string(), "Lofi Radio - YouTube".to_string())];
        assert_eq!(pick_window(&matches, "lofi radio"), Some("0_{b}"));
        assert_eq!(pick_window(&matches, "something else"), Some("0_{a}"), "no title match: the best match");
        assert_eq!(pick_window(&matches, ""), Some("0_{a}"));
        assert_eq!(pick_window(&[], "x"), None);
    }

    const CLIENTS: &str = "Window 5581f0a0c3f0 -> Docs - Brave:\n\tmapped: 1\n\tat: 10,10\n\tclass: brave-browser\n\ttitle: Docs - Brave\n\tinitialClass: brave-browser\n\tinitialTitle: Brave\n\tpid: 345513\n\nWindow 5581f0b11aa0 -> Lofi Radio - YouTube - Brave:\n\tclass: brave-browser\n\ttitle: Lofi Radio - YouTube - Brave\n\tpid: 345513\n\nWindow 5581f0c00000 -> Terminal:\n\tclass: kitty\n\ttitle: Terminal\n\tpid: 777\n";

    #[test]
    fn clients_text_parses_into_windows() {
        let windows = parse_hypr_clients(CLIENTS);
        assert_eq!(windows.len(), 3);
        assert_eq!(windows[1], HyprWindow {
            address: "5581f0b11aa0".into(),
            class: "brave-browser".into(),
            title: "Lofi Radio - YouTube - Brave".into(),
            pid: Some(345513),
        });
        assert_eq!(windows[0].class, "brave-browser", "initialClass must not overwrite class");
        assert!(parse_hypr_clients("").is_empty());
    }

    #[test]
    fn hyprland_picks_the_window_by_pid_then_title() {
        let windows = parse_hypr_clients(CLIENTS);
        let by_title = pick_hypr_window(&windows, &hint(Some(345513), "brave-browser", "Lofi Radio")).unwrap();
        assert_eq!(by_title.address, "5581f0b11aa0");
        let first = pick_hypr_window(&windows, &hint(Some(345513), "", "")).unwrap();
        assert_eq!(first.address, "5581f0a0c3f0", "no title: the first window of that process");
        let by_class = pick_hypr_window(&windows, &hint(None, "KITTY", "")).unwrap();
        assert_eq!(by_class.address, "5581f0c00000", "class matches case-insensitively");
        assert!(pick_hypr_window(&windows, &hint(Some(1), "nothing", "")).is_none());
    }

    #[test]
    fn hyprland_target_falls_back_from_address_to_pid_to_class() {
        let windows = parse_hypr_clients(CLIENTS);
        assert_eq!(hypr_target(&windows, &hint(Some(777), "", "")).as_deref(), Some("address:0x5581f0c00000"));
        assert_eq!(hypr_target(&[], &hint(Some(42), "x", "")).as_deref(), Some("pid:42"));
        assert_eq!(hypr_target(&[], &hint(None, "org.x.App", "")).as_deref(), Some("class:^(org\\.x\\.App)$"));
        assert_eq!(hypr_target(&[], &hint(None, "", "")), None);
    }
}
