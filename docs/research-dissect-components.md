# Where the takeover's weight is, and which parts other shells do lighter (2026-11-30)

Live numbers are from the owner's session in Normandy mode (plasmashell stopped), measured by the main session with
`scratch/progress/footprint.sh`, `gpu-mem-of.sh`, `thread-wakeups.sh` and a private headless KWin
(`scratch/tray-agent/applet-test-inner.sh`). Other shells' figures come from `docs/research-shells-footprint.md` (search
snippets, unverified). Tags: **M** measured here, **R** reported elsewhere, **E** estimate (how is said).

## 1. Our shell now, per part

| Part | PSS | GPU (VRAM+GTT) | CPU / wakeups | Notes |
|---|---|---|---|---|
| normandy-menu (Qt helper) | **323 MiB** (M) | **216 MiB** (M) | 0.9 % / **~210/s on the main thread** (M) | holds: menus, keys, task model, notification engine, OSD host, clipboard, applet popups |
| mpvpaper (video wallpaper) | 118 MiB (M) | 208 MiB (M) | 2.9 % / 143/s (M) | 1080p25 VAAPI loop |
| normandy-panel | 64 MiB (M) | 14 MiB (M) | 1.1 % / 17/s (M) | GTK4, Cairo |
| normandy-launcher (resident) | 49 MiB (M) | - | 0 % / 0/s (M) | |
| normandy-notify (frontend) | 35 MiB (M) | 7 MiB (M) | 0.1 % / 3/s (M) | |
| normandy-hud | 26 MiB (M) | - | 1.3 % / 17/s (M) | |
| normandy-wallpaper (launcher) | 9 MiB (M) | - | 0 % (M) | |

Replacing plasmashell (menu + notify + panel + wallpaper) costs about **560 MiB PSS + 445 MiB GPU** against plasmashell's
**277-452 MiB PSS + ~404 MiB GPU** (M, earlier, same laptop). The HUD and launcher ran before the switch too.

### normandy-menu, taken apart (headless, same flags as the live unit, M)

| Step | PSS | GTT |
|---|---|---|
| bare (menus, keys, tasks, dbusmenu) | 26 MiB | 0 |
| + OSD host (`--osd-host`: Plasma's OSD QML) | 60 MiB (**+34**) | 4 MiB |
| + clipboard (`--clipboard`: the clipboard applet = libplasma corona + Klipper) | 79 MiB (**+19**) | 4 MiB |
| + notification engine (`--notify-engine --notify-takeover`) | 79 MiB (+0) | 4 MiB |
| + one applet popup opened (volume) | 103-115 MiB (**+35**) | 64 MiB (**+60**) |

Live it is 323 MiB: about **245 MiB more** than headless idle. What is known about it: every applet opened is kept with its
window for the life of the process (M, code), the task views of an exited panel are never closed (M, code + log: four views,
two panels), and the main thread wakes ~210 times a second, which the bus traffic does not explain (M: only ~15 bus messages/s:
`UpdateWindows` 4/s, `TasksChanged` 2/s with a `GetTasks` round trip each, `UpdateFocus` / `updateActiveWindow` /
`SetFullscreenFocused` 1/s). Not known: the exact split of the 245 MiB, and what wakes the main thread (ptrace is blocked;
needs `sudo perf`).

## 2. What the other shells do instead, part by part

| Our part | What it costs (M) | Other shells | Lighter replacement for us | Saving (E) | What we lose |
|---|---|---|---|---|---|
| **Applet popups** (libplasma inside the menu) | +35 MiB PSS and +60 MiB GTT per applet opened, kept forever | DMS, Caelestia, Noctalia, end-4 draw their own volume / battery / network / bluetooth popups natively; none load Plasma applets | native GTK/Cairo popups in the panel for **volume, brightness, battery, media** (we already read audio, battery, MPRIS); libplasma only for network and bluetooth, in a helper started on demand that exits when idle | most of the live 245 MiB and ~160-200 MiB GTT (E: per-applet cost x applets opened) | Plasma's own look and features of those four popups (per-app volume, device switching unless we build them) |
| **Clipboard** (Klipper via the clipboard applet) | +19 MiB idle, and it keeps the whole libplasma corona loaded from start | DMS, end-4, Caelestia: **cliphist** + `wl-paste --watch` (KWin has `ext_data_control_manager_v1`, M) | cliphist (Go, 2.4 MB installed, GPL-3, packaged); our Meta+V popup lists `cliphist list` | ~19 MiB, and no corona until a network/bluetooth popup opens (E) | Klipper's actions, QR codes, sync with Plasma's clipboard settings and history |
| **OSD** (Plasma's OSD QML in the menu) | +34 MiB | swayosd (Rust GTK4, own process), wob (C, 54 KiB) | draw the OSD in the panel process (already GTK, already has the art) and serve `org.kde.osdService` from there; wob as-is cannot take KDE's OSD calls and looks like a bare bar | ~34 MiB, no new process (E) | Plasma's OSD look (ours would be the ME style) |
| **Wallpaper** (mpvpaper) | 118 MiB + 208 MiB GPU, 2.9 % CPU, 143/s | most Quickshell / Noctalia setups use a still image (swww, hyprpaper) | keep mpvpaper; re-encode the loop lighter (lower bitrate or fps: decode work scales with them), pause under any window rather than only maximised ones, a still frame on battery | CPU and GPU, not much PSS (E); a still image would save ~100 MiB + ~200 MiB GPU | motion (still image), or motion while windows are open |
| **One process per part** (HUD, panel, notify, launcher, desktop) | ~32 MiB GTK baseline each (M, roadmap) | Quickshell shells and Noctalia run one process | the planned `normandy-host` (3 modules measured 63 MiB vs 128 split, M) | ~60-100 MiB for 4-5 parts (E: baseline x parts merged) | one crash takes every part down; restarts are all-or-nothing |
| **Launcher** resident | 49 MiB | Quickshell launchers live in the shell process | start on demand (bus activation), quit after hiding; or move into `normandy-host` | 49 MiB while closed (M size; E latency ~0.3-1 s first open) | instant first open |
| **Task views** | leaked views; 2 updates/s each answered with a full `GetTasks` | - | close views when their panel leaves the bus; send the changed rows instead of a full list | a few MiB and part of the wakeups (E) | nothing |

## 3. Order that buys the most

1. Find the 210 wakeups/s and the 245 MiB (owner runs `sudo perf top -p $(pgrep -x normandy-menu)` for 10 s; restart the
   menu and measure after each applet). Cheap, and it decides how much 2-4 are worth.
2. Native volume / brightness / battery / media popups in the panel; libplasma popups (network, bluetooth) in an on-demand
   helper. Biggest saving.
3. cliphist for the clipboard and the OSD in the panel: two small swaps, ~53 MiB, and the corona no longer loads at start.
4. Task view leak.
5. `normandy-host` and an on-demand launcher.
6. Wallpaper encode and pause rule.

Projection after 2-4 (E: headless bare menu 26 MiB + the measured costs that would go away): the plasmashell replacement at
roughly **230-300 MiB PSS and ~230 MiB GPU** (mostly the video wallpaper), against plasmashell's 277-452 + ~404.

## 4. The video wallpaper: bake the still parts, play only the change? (owner's question)

**What already happens:** H.264 is an "only encode what changes" format: after each keyframe, a frame stores motion vectors and
residuals, and an unchanged 16x16 block is a near-free "skip" block. The loop is 3.3 Mbit/s for 1080p25, which is already low
for that reason. What does not shrink with stillness: the decoder still outputs every full frame, mpv still renders and
presents every frame at 25 fps, and KWin recomposites the full-screen layer each time.

**What moves in citadel-loop.mp4** (`scratch/wallpaper-analysis/motion.py`, 316 frames 2 s apart + 100 consecutive, M):
over the whole loop 44.7 % of pixels change and **97 % of 64x64 blocks** do (sky colour, light shafts sweeping across the
structures, sparkle particles everywhere; `heatmap.png`), so a small cropped "moving patch" layer is not possible. Frame to
frame almost nothing changes: 0.20 brightness levels on average, 1.9 % of blocks above 3 levels. The change is slow and smooth.

**Measured on a 60 s sample, VAAPI decode** (`ffmpeg -benchmark`, M):

| | decoder time / min | CPU time / min | file / min |
|---|---|---|---|
| original 1920x1080 @ 25 fps | 0.80 s | 0.18 s | 26.0 MB |
| 960x540 @ 12 fps (libx264 crf 20) | 0.16 s | 0.08 s | 5.4 MB |

Decode is only ~0.3 % of mpvpaper's 2.9 % CPU: the rest is rendering and presenting frames, which scales with the frame rate.
The quarter-resolution layer on its own softens the static detail (hull panel lines, tower windows, small stars;
`q-orig.png` vs `q-light.png`).

**The engine-style split that fits this loop:**
1. a **detail plate**: the per-pixel median of the loop at full resolution (the structures never move), kept as its
   high-frequency part (plate minus a blurred plate), so it adds sharp edges and no colour;
2. the **moving layer**: the loop re-encoded at 960x540 and ~12 fps (sky, shafts, lighting are smooth and slow);
3. an mpv **GLSL user shader** (`--glsl-shaders`, the plate embedded as a `//!TEXTURE`) that adds 1 to the upscaled 2 on the GPU,
   one texture read per pixel per frame;
4. the sparkles, lost at 960x540: a tiny procedural twinkle in the same shader, or a 1280x720 moving layer instead.

Expected (E: from the table and from frame counts): decoder work about 1/5, presents and compositing about 1/2 (12 vs 25 fps),
CPU about half of today's 2.9 %, a smaller decode-surface pool in GTT (frames are 1/4 the size); sharpness of the still parts
kept. Simplest first step without any shader: the same file at 12 fps and full resolution (presents halve, nothing softens).
Risks: light shafts may look steppy at 12 fps (not checked on screen); the plate is a one-time computation per wallpaper
video, so a new video needs the same preparation step.
