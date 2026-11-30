# Video wallpaper backend after plasmashell is off (2026-11-30)

Question: which backend should `wallpaper/` use? Read-only research: READMEs and code via `gh api`, pacman queries.
Copies of what I read: `scratch/wallpaper-research/` (private, never `git add`). Tags: source = file:line or URL,
docs = a project's own README, measured = by us, unverified = guess or not checked. Stars and push dates: `gh api` on 2026-11-30.

## Answer

1. **Keep mpvpaper, add mpv's JSON IPC.** Drop `-p`/`-a`; our launcher sends `pause`/`resume` itself. Smallest change,
   baseline already measured (docs/research-video-wallpaper.md:19-22).
2. **Later, as an experiment: own in-process GStreamer player** (`vah264dec` + `gtk4paintablesink` in a layer-shell window).
   Best control, no extra process. New crates and one package; nothing measured yet.
3. Everything else loses on KWin fit, missing pause interface, licence or maturity (table below).

## What KWin allows (source: docs/research-shell-dependencies.md:105-107, :194)

KWin has `zwlr_layer_shell_v1`. It lacks `zwlr_foreign_toplevel_manager_v1`, `ext_workspace_manager_v1` and
`ext_session_lock_manager_v1`. So the core of a backend (layer surface) is fine; any pause logic that binds
foreign-toplevel is dead on this KWin. Our own KWin window report replaces it.

## Candidates

| Backend | Decode / render | VAAPI | KWin fit | Pause / control | Multi-output, hot-plug | Licence | Last push, stars | Packaged |
|---|---|---|---|---|---|---|---|---|
| mpvpaper 1.9 | libmpv, EGL render API (source: mpvpaper.main.c:74, :161-200) | yes via mpv `hwdec` (measured: 226 MB, 2.5 % CPU) | ok: binds only layer-shell; foreign-toplevel bound only if `-a` given (source: main.c:1064-1072) | mpv JSON IPC `input-ipc-server` (docs: README) | one process per output or `ALL`; output removal handled (source: main.c:1078-1082) | GPL-3 | 2026-08-29, 1670 | `cachyos` repo, not Arch `extra` (pacman -Si) |
| gSlapper | GStreamer `playbin` + `appsink`, RGBA system-memory caps, `glTexSubImage2D` (source: gslapper.main.c:3192-3236, :592) | possible via `vah264dec`, but frames are copied to CPU as RGBA (code read; inference) | ok: only layer-shell proto in tree (source: tree, `proto/`) | Unix-socket IPC: pause, resume, change wallpaper (docs: README) | `'*'` or per output (docs: multi-monitor.md) | GPL-3 | 2026-11-21, 85 | not in repos; README says AUR (docs) |
| phonto | `uridecodebin3 ! glupload ! glcolorconvert ! appsink` GL memory (source: decoder.rs:228-269) | yes, README requires `gst-plugin-va` (docs) | ok: layer-shell + xdg-output only (source: wayland/mod.rs:30-31) | **none from outside.** Only battery pause, polled every 10 s (source: mod.rs:82, :432-449); window pause is macOS only (docs: README:1008, :1059) | per-display `--display ID PATH`, hot-plug (docs: README:187-269) | GPL-3 | 2026-11-28, 453 | AUR only (docs); not in pacman |
| Fresco | wraps mpvpaper; on Plasma a plasmashell plugin (docs: README:130) | via mpv | Plasma path needs plasmashell: useless to us | mpv JSON IPC client in Rust (source: fresco.mpvpaper.rs:877, :1122, :1170) | per display (docs) | GPL-3+ | 2026-11-29, 134 | `fresco-bin` AUR (docs) |
| murale | libmpv + EGL, Rust (docs: README) | `hwdec=auto` default (docs) | layer-shell only; tested on Hyprland only (docs) | mpv IPC only with `--no-recycle`; pauses only on output loss (docs: README) | one process per `--output` (docs) | MIT | 2026-10-17, 13 | no |
| waywe-rs | ffmpeg VAAPI decode, wgpu/Vulkan render (source: hardware.rs:18-44, Cargo.toml:87,97) | yes | README says "wlroots-based compositor", tested Fedora only (docs: README); KWin unverified | own bincode IPC: `Pause {monitor, mode}` on/off/toggle (source: waywe-ipc/src/command.rs:20-52) | `--monitor NAME` (docs) | MIT | 2026-11-19, 46 | no |
| Kaleidux | GStreamer + wgpu | "CPU-RGBA roundtrip, zero-copy planned" (docs: README:179) | unverified | `kldctl pause/resume` (docs) | per monitor queues (docs) | **AGPL-3** | 2026-11-29, 43 | AUR `kaleidux-git` (docs) |
| Vaela | **not a wallpaper tool.** A Vivaldi-style desktop on KWin internals, pinned to KWin 6.8.2 (docs: README:62-66) | Qt Multimedia + FFmpeg | its backgrounds are a Plasma wallpaper plugin: need plasmashell | D-Bus `org.vaela.Shell` (docs: README:261) | per workspace | GPL-2.0 | 2026-11-16, 17 | `.pkg.tar.zst` on its releases page |
| linux-wallpaperengine | libmpv for video, own GL for scenes (docs) | `--hwdec auto|nvdec-copy|no` (docs) | layer-shell ok; its fullscreen pause uses `wlr-foreign-toplevel` (source: `WaylandFullScreenDetector.cpp`, tree) | `--fps`, `--silent`; no IPC found | `--screen-root` per output (docs) | GPL-3 | 2026-10-30, 4755 | AUR (docs) |
| hidamari | GNOME-focused, mpv/VLC (docs) | unverified | auto-pause X11 only (docs: README:46) | GUI | n/a | GPL-3 | 2026-07-09, 2157 | Flatpak |
| wpaperd 1.3.0 | images only (no video in README) | no | works on KDE per its README (docs: README:11-13) | `wpaperctl pause` stops image cycling only (docs) | per output | GPL-3+ | 2026-08-10, 630 | **`extra`** (pacman -Si) |

Notes on the table:
- gSlapper's README says frames "reach the GPU without copies". The code asks `appsink` for `video/x-raw,format=RGBA` and maps
  the buffer for reading (source: gslapper.main.c:3229-3232, :1905). That is a CPU copy. Its audio flag is on by default
  (:3220). Its own pause/stop deadman is the same frame-callback design as mpvpaper (:1807-1830). Believe its "lower RAM" claim only after measuring.
- phonto has the right pipeline (GL memory) but no way for us to say "pause now". Adding one means patching a Rust project
  we would then carry. Its `--pause-below N` covers only the battery rule.
- Fresco's mpv socket client is a working example of what we need; read it before writing ours.

## mpvpaper details that matter here

- `-p` is a deadman thread: every 2 s it clears `frame_ready`, and if no frame callback arrived it pauses mpv, then spins
  with `usleep(10000)` until a callback arrives (source: main.c:367-389). That is polling, and it guesses "hidden" from
  missing callbacks. Plasma's desktop window starves the layer surface of callbacks, which is why it starts paused.
- Without `-p`/`-s`/lists those threads are never created (source: main.c:455-480).
- **But one thread always runs:** `handle_mpv_events` calls `mpv_wait_event(mpv, 0)` (non-blocking) then `usleep(10000)`
  in a loop (source: main.c:430, :445). That is ~100 wakeups/s even while paused. Small CPU, but it breaks "zero work
  when paused". Measure it (checklist step 2); a one-line upstream or local patch (blocking wait) would fix it.
- `-a FULL|MAX|ACTIVE` needs `zwlr_foreign_toplevel_manager_v1`; on KWin the global is absent, so the bind is skipped
  silently and the mode does nothing (source: main.c:1067-1072; absence: docs/research-shell-dependencies.md:105).
- `pauselist`/`stoplist` run `system("pidof X")` once a second (source: main.c:314-324, :329-347). Do not use.
- Battery: mpvpaper has none; its `scripts/bat-probe.sh` polls upower every 5 s over the IPC socket (source: scripts/bat-probe.sh).
  We read UPower once over D-Bus instead (the shell already does).
- Upstream issues #101 and #117 (memory growth, 28 GB after 12 h) are cited by murale's README (docs, not checked by us).
  Watch RSS over a long run.
- IPC pause contract (docs: mpv manual): send `{"command":["set_property","pause",true]}\n` on the socket. Reply is one JSON line.

## In-process option

Installed now (pacman -Q): `gstreamer 1.28.9`, `gst-plugins-bad`, `gst-plugins-good`, `gst-libav`, `gst-plugin-va 1.28.9`,
`mpv 0.42.0` (provides `libmpv.so=2-64`), `gtk4 4.24.1`. `gst-inspect-1.0 vah264dec` works and names the Radeon 8060S (measured).
**Missing**: `gst-plugin-gtk4` (`gtk4paintablesink` not found, measured; package is in `extra`, 0.15.4, MPL-2.0, pacman -Si).
GStreamer and libmpv Rust crates are not in `Cargo.lock` (measured, grep).

| Route | New packages | New crates (need OK) | How it would work | Licence |
|---|---|---|---|---|
| A. GStreamer + gtk4paintablesink | `gst-plugin-gtk4` | `gstreamer` 0.24 (+ `gstreamer-video`; murale/phonto use 0.24, source: phonto Cargo.toml:27-31) | per output a layer-shell window (`gtk4-layer-shell`, already used) holding `gtk::Picture` fed by `filesrc ! qtdemux ! h264parse ! vah264dec ! gtk4paintablesink`; pause = `set_state(Paused)`; loop = segment seek on EOS; no audio branch = muted | GStreamer LGPL (docs); plugin MPL-2.0 |
| B. libmpv render API in `GtkGLArea` | none | `libmpv2` (murale vendors a patched copy, source: murale tree `vendor/libmpv2`) or hand-written FFI | one mpv handle per output, `pause` property for control; GL context shared with GTK | libmpv is GPL unless built LGPL (docs: mpv manual); linking would make our binary GPL. `wallpaper/Cargo.toml` says Apache-2.0: a licence question for you |
| C. `gtk::MediaFile` | none | none | GTK's built-in video; but `/usr/lib/gtk-4.0/4.0/media` does not exist here, so a GStreamer media backend is probably absent (measured: dir missing; consequence unverified) | n/a |

- Route A's DMABuf import needs the plugin built with feature `dmabuf` and GTK 4.14+ (docs: gst-plugins-rs `video/gtk4/README.md`).
  Whether Arch's 0.15.4 build enables it: unverified. Without it frames go through GL upload, which may cost RAM.
- Both routes need the monitor list, hot-plug and child handling we already have in `wallpaper/src/main.rs` (GDK monitors,
  `child_watch`); they would replace "spawn mpvpaper" with "create window". Process death handling gets simpler (no children).
- Estimates in docs/research-video-wallpaper.md:26 ("150-300 MB, 2-4 %") are estimates, not measurements.

## Ranked for our requirements

| Rank | Choice | Why | Main risk |
|---|---|---|---|
| 1 | mpvpaper + mpv IPC | works on KWin, measured baseline, in `cachyos` repo, external pause is one JSON line, images already handled | memory growth on long runs (upstream claim); one mpv+EGL context per output |
| 2 | Own GStreamer player (route A) | no wlroots-only protocols, no child process, we own pause/loop/fit/images | new crates + package, GTK GL memory unknown, we maintain the player |
| 3 | Own libmpv player (route B) | same decoder as the baseline | licence question, more FFI |
| 4 | gSlapper | has pause IPC | CPU copy per frame in code; small project; AUR only |
| 5 | phonto | best pipeline | no outside pause; would need a patch we carry |
| 6 | waywe-rs, murale | MIT, Rust | wlroots/Hyprland tested only; murale has no pause API |
| no | Kaleidux (AGPL, CPU copy), Vaela (not a wallpaper tool), Fresco (needs plasmashell plugin or just wraps mpvpaper), hidamari (GNOME), wpaperd (images only; fine as an image-only helper), linux-wallpaperengine (only for Wallpaper Engine scenes; needs Steam assets) | | |

## Cost of switching (route 1 vs 2)

Route 1, small:
- `wallpaper/src/lib.rs`: add `input-ipc-server=<runtime dir>/normandy-wallpaper-<OUT>.sock` to the `-o` string, remove the `pause`
  and `stop` keys (or keep them as "unsupported on KWin"). Update `wallpaper/README.md` limits section.
- New small module: a Unix-socket client (`std::os::unix::net`, no new crate) that sends `set_property pause`.
- A caller that maps our KWin window report to the four Plasma modes (MaximizedOrFullScreen, ActiveWindowPresent,
  WindowVisible, Never) plus battery < N %. This is needed by every route; no backend gives it to us on KWin.
- Child still dies with launcher via the existing `PR_SET_PDEATHSIG` (source: wallpaper/src/main.rs:467).

Route 2, medium to large: new crates, a window per output, loop and fit modes, image path, tests. Do it only if route 1
measures badly on idle RAM or long-run growth.

## Measure live (owner checklist, one mpvpaper per output, citadel-loop.mp4)

1. Start with the generated command minus `-p`, plus `input-ipc-server=...`. Confirm it plays (KWin delivers frame callbacks
   to a background layer surface; with plasmashell off nothing covers it).
2. Send `set_property pause true`. Check: CPU ~0 %, `powertop`/`perf` wakeups near 0 for the process, GPU decode engine idle
   (`radeontop` or `/sys/class/drm/card*/device/gpu_busy_percent`). Send `false`: resumes without a restart.
3. PSS (`smem`/`/proc/PID/smaps_rollup`) while playing and while paused. Does pause free anything? (mpv `stop` path is the lever if not.)
4. Both outputs at once (two processes): total PSS + GTT + VRAM vs 2 x 186-226 MB baseline.
5. Hot-plug the external monitor 5 times: process count, no leaked sockets under `$XDG_RUNTIME_DIR`, no crash (upstream #97 claim, via murale).
6. Run 2 h playing; compare RSS at start and end (upstream #101/#117 claims).
7. Open a maximized window, then pause via IPC from our report; check the wallpaper resumes within a frame when uncovered.
8. If trying route A: `pacman -S gst-plugin-gtk4` is a package install, so ask first; then
   `gst-launch-1.0 filesrc location=... ! qtdemux ! h264parse ! vah264dec ! gtk4paintablesink` and compare PSS and CPU with step 3.

## Not checked

- No candidate was run. No KWin behaviour (frame callbacks to occluded layer surfaces, hot-plug) was tested.
- gSlapper pause command names, waywe's real KWin behaviour, phonto's multi-output code and Kaleidux's code paths: README or partial code only.
- Stars and push dates are a snapshot from `gh api`.

## Status (2026-11-30, wallpaper agent round 2): route 1 built, nothing run live

- Built: pause rules `pause = maximized|active|visible|never` (default maximized) and `battery_pause_below = 10` in `wallpaper/`
  (`src/pause.rs` pure rule + mpv IPC client, `src/main.rs` D-Bus receiver `io.github.terminus_star.NormandyWallpaper`, UPower proxy, per-output
  socket `$XDG_RUNTIME_DIR/normandy-wallpaper-<CONNECTOR>.sock`); `-p/-s/-a` are no longer passed. `watch.js` has a 5th window
  field (maximized) and one more push target. Package `packaging/mpvpaper-normandy/` (1.9 + blocking-loops patch) built in
  `scratch/wallpaper-agent/makepkg/pkg/`, not installed. Tests: wallpaper 21, common 174, all green; build and clippy clean for my files.
- Plasma's rule was read from the installed plugin (`TasksModel.qml`, `main.qml`): per-screen windows, minimized excluded,
  battery = State "Discharging" and `PauseBatteryLevel > Percent`.
- Live checklist for the owner (in addition to steps 1-7 above, which still apply with the launcher in place of a hand-typed command):
  1. Wakeups BEFORE the patch (stock mpvpaper installed): start the launcher with a `wallpaper.conf`; maximize a window on the
     output so the video is paused (`journalctl --user -u normandy-wallpaper` shows "paused"); `pgrep -x mpvpaper`; then
     `grep ctxt /proc/PID/status` (the main thread) and `grep ctxt /proc/PID/task/*/status` (every thread, the event thread is separate),
     `sleep 10`, both again, subtract.
  2. `sudo pacman -U scratch/wallpaper-agent/makepkg/pkg/mpvpaper-normandy-1.9-1-x86_64.pkg.tar.zst` (answer yes to replacing mpvpaper),
     restart the launcher, repeat 1: the difference should be near 0. Also check `ls $XDG_RUNTIME_DIR/normandy-wallpaper-*.sock` (one per output; check whether they are gone after stopping the launcher: a SIGTERMed
     test mpv left its socket behind, mpvpaper's own exit path is unverified. A leftover is harmless, mpv replaces it on the next start).
  3. The KWin script must be reloaded to send the new field: restart the tab indicator (it loads `watch.js`), then maximize,
     unmaximize, fullscreen and minimize a window and watch the launcher log lines "paused"/"playing" (all four modes: change `pause` in the config).
  4. Battery: `battery_pause_below = 100` on a laptop on battery should pause at once; on AC it must play.
  5. Kill test: `kill -TERM` an mpvpaper by PID: it should exit at once (patch) and the launcher restarts it after 10 s.
