# normandy-wallpaper

Video or image wallpaper for when plasmashell is switched off: one `mpvpaper` (a runtime tool we call, GPL-3, not linked)
per output. Standalone part: it needs `mpvpaper` and a config file. The window pause rules additionally need something that pushes the
KWin window report to its D-Bus name (below; in this repo the tab indicator's KWin script does); without a report the video
just plays, and the battery rule needs UPower.

Why mpvpaper and the measured costs: `docs/research-video-wallpaper.md` (VAAPI decode, 1080p, `-refs 1 -bf 0` is the
cheapest), `docs/research-wallpaper-backends.md` (why mpvpaper now, GStreamer later). On Plasma, mpvpaper's layer surface
sits behind Plasma's desktop window; with plasmashell stopped that layer is gone.

Pausing is done by this launcher, not by mpvpaper (`-p`, `-s`, `-a` are not used: `-a` needs `wlr-foreign-toplevel`, which KWin
lacks, and `-p` is a polling thread). Install `mpvpaper-normandy` (`packaging/mpvpaper-normandy/`, the same mpvpaper 1.9 with a
patch that makes its two loops block instead of waking 100 times a second); stock mpvpaper works too, it only wakes more.

## Interface

```
normandy-wallpaper run    [--config FILE]                  the launcher (what systemd/normandy-wallpaper.service runs)
normandy-wallpaper plan   [--config FILE] [--outputs A,B]  print the mpvpaper commands that would run; starts nothing
normandy-wallpaper import --screens A,B [--appletsrc FILE] [--out FILE]
                                                           suggest a config from Plasma's wallpapers (read-only)
normandy wallpaper on|off|status [--dry-run]               start / stop / show the systemd unit (control/)
```

* `run` is event-driven on a GLib main loop (zero idle work, no polling):
  - **Outputs**: watches GTK/GDK's `gdk::Display::default().monitors()` (`items-changed`). Plug in a monitor: its
    mpvpaper starts immediately; unplug it: its mpvpaper is stopped.
  - **Config**: watches the config file's directory with `gio::FileMonitor` (inotify; even if the file or folder does
    not exist yet, watching the deepest existing ancestor to avoid GIO stat polling) and reconciles after a 200 ms
    one-shot debounce. Edit the config: changed outputs restart. A broken or missing config keeps what runs and prints
    the error once.
  - **Child exits**: watches each spawned mpvpaper with `glib::child_watch_add_local`. An mpvpaper that exits (or fails
    to start) is retried once after 10 s (cancelled immediately if the output is unplugged or reconfigured).
* **Pause** (event-driven, see the next section): the launcher owns the D-Bus name `io.github.terminus_star.NormandyWallpaper`, UPower
  signals battery changes, and when an output's result flips it sends one line to that output's mpv socket.
* Children die with the launcher: GLib's unix signal source (`g_unix_signal_add` for SIGTERM/SIGINT) quits the loop and
  stops all of them, `PR_SET_PDEATHSIG` (SIGTERM) on each child covers a crash or SIGKILL of the launcher, and under
  systemd the control-group kill covers mpvpaper's own helper.
* `import` needs the connectors in Plasma's screen order (`cargo run --release -p normandy-common --bin print_screens`
  prints `screen N: CONNECTOR`). It reads each containment's `wallpaperplugin`, `lastScreen`, and the plugin's file
  (`org.kde.image` -> `Image=`; the smart-video plugin -> `LastVideo=`, else the first looping entry of `VideoUrls`).
  Notes (skipped containments) go to stderr. It never writes to the live config path; the owner copies a suggestion.
  Not imported: Plasma's pause-on-fullscreen/battery settings (not stored in the appletsrc unless changed from the
  plugin defaults) and the plugin's intro-then-loop playlist; only one file per output.

## Config: `~/.config/normandy-shell/wallpaper.conf`

INI. `[default]` applies to every output; `[CONNECTOR]` (e.g. `[DP-2]`) overrides it for that output. `#` starts a comment
line. An output with no `file` (own or default) gets no wallpaper.

| key | values | default | becomes |
|---|---|---|---|
| `file` | path to a video or an image (png jpg jpeg webp bmp gif) | none | the file argument; images get `image-display-duration=inf` |
| `fit` | `fill` (cover, crop), `fit` (letterbox), `stretch` | `fill` | `panscan=1.0` / `panscan=0` / `keepaspect=no` |
| `position` | `center` `left` `right` `top` `bottom` | `center` | `video-align-x/y` (where a cropped or letterboxed video sits) |
| `mute` | yes/no | yes | `no-audio` |
| `loop` | yes/no | yes | `loop=inf` (videos only) |
| `hwdec` | any mpv value, `none` | `vaapi` | `hwdec=...` (videos only) |
| `pause` | `maximized` `active` `visible` `never` | `maximized` | when the launcher pauses this output, see below |
| `battery_pause_below` | 0 to 100 | `10` | pause while the battery discharges below this percentage; `0` = off |
| `mpv_options` | free text | none | appended to the `-o` string (no spaces inside a value: mpvpaper splits on spaces) |

Example: `scratch/wallpaper-agent/wallpaper.conf.suggested` (made by `import` from the owner's appletsrc).

The old values `pause = none|covered|fullscreen` and the key `stop` are gone and now an error with the line number.

## Pause rules (same as Plasma's smart video wallpaper, `luisbocanegra.smart.video.wallpaper.reborn`)

Per output, windows on that output only (Plasma's `CheckWindowsActiveScreen`, default on), on the current virtual desktop,
minimized windows do not count:

| `pause` | Plasma name | the output's video pauses when |
|---|---|---|
| `maximized` | MaximizedOrFullScreen (default, PauseMode 0) | a window on it is maximized (both directions) or fullscreen |
| `active` | ActiveWindowPresent | the active (focused) window is on it |
| `visible` | WindowVisible | any non-minimized application window is on it |
| `never` | Never | never because of windows |

Battery (Plasma's `BatteryPausesVideo`, `PauseBatteryLevel` = 10): UPower's DisplayDevice is discharging (State 2) and its
percentage is strictly below `battery_pause_below`. Any one reason pauses; the video resumes when none is left. Desktop PCs
(no battery, or no UPower) just never trigger the battery rule.

The decision is the pure function `should_pause(mode, windows_of_output, battery, level)` in `src/pause.rs` (unit-tested for
all four modes and the battery rule).

## Interfaces other programs can use

* **Window report in** (D-Bus session bus): name `io.github.terminus_star.NormandyWallpaper`, object `/io/github/terminus_star/NormandyWallpaper/Windows`,
  interface `io.github.terminus_star.NormandyWallpaper.Windows`, method `UpdateWindows(s payload)`. The payload is the tab indicator's KWin
  script report (format: `common/src/kwin_report.rs`: records split by 0x1E; record 0 `S`/`-`, record 1 the fullscreen
  connectors split by 0x1F, then one record per window `id US caption US active US output US maximized`). Another KWin
  script or a test can call it: `busctl --user call io.github.terminus_star.NormandyWallpaper /io/github/terminus_star/NormandyWallpaper/Windows
  io.github.terminus_star.NormandyWallpaper.Windows UpdateWindows s "-"` (an empty desktop). `tab-indicator/kwin-script/watch.js` pushes
  to it on every window change (one more receiver, the others are unchanged). The launcher only knows what the script last
  said: unloading the script leaves the last state in place.
* **mpv socket out**: each mpvpaper starts with `input-ipc-server=$XDG_RUNTIME_DIR/normandy-wallpaper-<CONNECTOR>.sock`
  (for example `/run/user/1000/normandy-wallpaper-DP-2.sock`). Any program can talk to it (`socat`, mpv's JSON IPC);
  the launcher itself sends only `{"command":["set_property","pause",true]}` / `false` and reads the one-line reply.
  A new mpvpaper plays, so nothing is sent unless the rule says paused; the report is empty (every output plays)
  until the first push after the launcher starts; if the socket is not open yet the launcher retries
  every 300 ms, at most 30 times (a bounded start-up retry, not a poll).
  If you also pause by hand with the same socket, the launcher's next state change overrides it.

## Not covered / limits

* Activities: the report knows virtual desktops only, so Plasma's per-activity window filter is not reproduced.
* The screen locking / screen off pauses of Plasma's plugin are not reproduced.
* The pause is a pause: mpv keeps its memory (no `stop` mode any more; mpvpaper's `-s` needs frame callbacks).
* The mpvpaper patch changes only idle wakeups. Frame callbacks while playing are unchanged.
* The socket path is built from the runtime directory; a path with spaces would break mpvpaper's option string.
