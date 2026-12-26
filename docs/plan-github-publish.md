# Plan: commits for the GitHub publish

Drafted 2026-12-29 from `git status --porcelain`, `git diff HEAD`, the diary (`docs/learning-notes.md`) and the 22 unpushed
commits (`git log github/master..master`). Read-only work: nothing was staged, committed or built. Anything marked
**(guess)** was not verified. Commit messages: imperative title, then why; NO AI trailers, NO Co-Authored-By. All times +0300.
Line numbers are `docs/learning-notes.md` lines as of today.

## 0. Read this first

1. **HEAD itself does not build.** It declares `pub mod anim;` in `common/src/lib.rs` but `common/src/anim.rs` is untracked;
   `launcher/src/search.rs` (tracked) calls `audio::tie_to_parent`, which exists only in the modified `audio.rs`; the workspace
   lists members `desktop` and `notify` that have no tracked files. So `cargo build --workspace` cannot pass on any commit
   before the series has added `common` (#3), `notify` (#5) and `desktop` (#6) (static reasoning, not a build). The
   22 old commits cannot be fixed without rewriting them. Recommended check after the series is made, once per commit:
   `git rebase --exec "<build script>" 8ee4cb7` with a script in `scripts/`; expect failures for #1-#5 (workspace invalid
   until #6) and judge from #6 on.
2. **Publish blocker: `host/Cargo.toml` depends on `../../amalgam-search` (a path outside this repo).** A GitHub clone cannot
   build `normandy-host`, so `cargo build --workspace` fails for everyone else. Options (your call): publish amalgam-search
   first and pin a git rev; or make the dependency optional. Not decided here. `Cargo.lock` also lists it.
3. `Cargo.lock` (+771 lines) is one file for all crates: it goes whole into #19 (the package commit). Earlier commits build
   only without `--locked` (cargo rewrites the lock). Same for `Cargo.toml` (root): split by hunk, see section 3.
4. **Stray files.** `0` (repo root): output of a `wc`-style listing (lines `0 83`, `1 417047` ... `70`), junk, exclude and delete.
   `SYNC-WORKTREES.sh`: a one-off script for the OLD `mass-effect-hud` repo (pushes worktree branches to gitea and github); it
   uses git worktrees, which you ban, and its job is done. Junk: exclude it, do not publish. (Deleting is yours:
   `rm ~/Projects/normandy-shell/0` and `rm ~/Projects/normandy-shell/SYNC-WORKTREES.sh`; irreversible; both untracked.)

## 1. Commit table (chronological)

Date rule: the date of the LAST diary entry the feature covers. Where a dependency forces a different order I say so.
Features whose only entries are older than 8ee4cb7 (18:44 on 11-29) ride along with a later commit instead of being backdated.

| # | Date time | Title | Diary entries it is dated from | Paths | Why |
|---|---|---|---|---|---|
| 1 | 2026-11-29 19:00 | `build: ignore scratch, references, shots, build trees and the Kwi clone` | 11-29 "staging plan for the uncommitted work" (6401): "add ignore rules before the first git add" | `.gitignore` | Must be first, so later `git add -- dir` skips private/generated paths. Rules in section 5. |
| 2 | 2026-11-30 08:40 | `scripts: agy-run.sh, a fenced Gemini runner, and the worktree/clone helpers` | 11-30 "Gemini Neon (agy) can now build and test" (6990) | `scripts/agy-run.sh`, `scripts/cargo-in-clone.sh` (guess), `scripts/check-worktrees.sh` (guess), `scripts/install-sound-theme.sh` (11-21 sound theme, no later entry), `docs/research-design-prompting.md`, `docs/research-gemini-routing.md` | Dev tooling, no build dependency. (guess on the three marked: no diary line names them) |
| 3 | 2026-11-30 09:00 | `common: shared tray, task view, screens, clock, text, theme and files client` | 11-30 D4 (7038), D5 (7050), D8-D12 files client (7097); earlier: 11-22 A0 clock (5169), C1/C2 tray (5195), A2 tasks (5218), S2b spring (5295), A1 palette (5310); 11-29 A3 screens (6434) | all of `common/` (see section 2), `docs/protocols/kde-output-order-v1.xml` | Foundation: every Rust crate below uses it. Contains two riders from later entries (section 3). |
| 4 | 2026-11-30 09:20 | `normandy-menu: notification engine, applet popups, dbusmenu, OSD host, clipboard and files helper` | 11-29 spike (6520); 11-30 popups/OSD spike (7073), D8-D12 files helper (7097) | all of `menu/` listed in section 2, `docs/research-context-menus.md` (guess), `docs/research-osd-takeover.md` (guess) | The C++ helper is independent of Rust; `menu/CMakeLists.txt` names every new source, so it must be one commit. cmake build only. |
| 5 | 2026-11-30 09:40 | `normandy-notify: notification server with cards, history, DND, jobs and the Plasma-engine route` | 11-22 S1a-S6 (5033-5436), 11-24 S8/bell (5543-5672), 11-25 Pango (5723), 11-29 sounds N12 (6412), E2 D-Bus backend (6878), 11-30 plasma route (7011), diagonal text (7230), Cairo cards (7242) | `notify/`, `plasmoid/io.github.terminus_star.normandy.notifications/`, `scripts/notify-giveback.sh`, `scripts/notify-private-bus.sh`, `scripts/notify-takeover.sh`, `docs/plan-notifications.md`, `docs/plan-notify-engine.md`, `docs/research-kde-notifications.md`, `docs/research-me-notifications.md` | Whole crate; uses `common::{spring,text,dnd_menu,hud_art,draw,kde_settings}` from #3. |
| 6 | 2026-11-30 10:00 | `normandy-desktop: desktop icon layer with the files helper client` | 11-21 D1 (4688), 11-30 D3 (6893), D4-D7 (7038-7062), D8-D12 (7097), D13 (7177) | `desktop/`, `docs/plan-desktop-layer.md`, `docs/plan-d3-thumbnails.md`, `docs/research-desktop-icons.md`, `docs/research-desktop-icon-implementations.md` | Whole crate. After #5 the workspace members all exist again. |
| 7 | 2026-11-30 10:20 | `normandy-wallpaper: one mpvpaper per output, paused by window state` | 11-30 "mpvpaper wallpaper launcher" (7025), "wallpaper started paused" (7215) | `wallpaper/`, `packaging/mpvpaper-normandy/`, `scripts/wallpaper-videos-local.sh`, `docs/research-video-wallpaper.md`, `docs/research-wallpaper-backends.md`; **hunk** of `Cargo.toml` (`members += "wallpaper"`) | Needs `common::kwin_report::windows_of` (#3). Root `Cargo.toml`: only the members hunk here. |
| 8 | 2026-11-30 10:40 | `normandy-panel: generic panels with auto-hide, widgets, task manager, tray and shell mode` | 11-22 A1 (5310); 11-29 A3, A4 (6434, 6455), A6a-c (6796, 6825, 6868); 11-30 A5a-c (6906-6938), A7-A10 (6949-6980), C7 (7167), link order (7204), shell mode (7242) | `panel/` (all: modified `Cargo.toml`, `src/*`, new `build.rs`, `examples/`, new `src/*.rs`), `docs/plan-panels-tray.md`, `docs/plan-a5-visibility.md`, `docs/plan-a6-widgets.md`, `docs/research-tray-backends.md`, `docs/research-plasma-integration.md` (guess), `docs/research-plasma-popups-osd.md`, `docs/research-dissect-components.md` (guess), `docs/research-window-decorations.md` (guess) | One commit because `panel/src/lib.rs` and `bar.rs` mix all steps (section 3). `panel/normandy-panel-toggle.sh` goes to #19. |
| 9 | 2026-11-30 11:00 | `control: notify route, wallpaper, desktop and shell switch; user units for each` | 11-24 S8 (5543), 11-30 plasma route (7011), wallpaper (7025), D13 shell switch (7177) | `control/` (README, `src/logic.rs`, `src/main.rs`), `systemd/normandy-{desktop,hud,launcher,notify,notify-engine,notify-frontend,panel,shell-menu,shell-panel,tabbar,wallpaper}.service`, `systemd/normandy-standalone.target`, `docs/plan-shell-switch.md`, `docs/research-shell-dependencies.md` (guess), `docs/research-shells-footprint.md` (guess) | Pure Rust, no dependency on other new code. |
| 10 | 2026-11-30 11:20 | `normandy-host: run HUD, tab bar, launcher and the ams daemon; the panel leaves the host` | 11-30 "normandy-host = HUD + tab bar + launcher + the ams daemon" (7302) | `host/Cargo.toml`, `host/src/main.rs`, `host/build.rs`, `systemd/normandy-host.service` is in #19; **plus `launcher/Cargo.toml`** | `launcher/Cargo.toml` (rusqlite 0.37 to 0.43) must ride here: host links amalgam-search and launcher, two rusqlite versions both link libsqlite3 and cargo refuses. Blocked by section 0 item 2. |
| 11 | 2026-12-12 09:00 | `steam-gs: Steam and non-Steam games as launcher entries that start in gamescope` | 12-12 "steam-gs joins normandy-shell" (7540) | `steam-gs/` | Independent. |
| 12 | 2026-12-12 09:20 | `launcher: panel click-through, pre-rendered sheet, shared ME1 art, own systemd scope, nested desktop ids` | 11-29 (5909-6364 panel handling; 6656 pre-render; 6671 text fix; 6809 own panels), 11-30 D4 (7038), 12-12 .desktop edits (7423), scope (7468), Add to Desktop (7520), nested folders (7531) | `launcher/src/data.rs`, `lib.rs`, `menu.rs`, `view.rs` | Whole files. Needs `common::{me_art,icons,draw::wrap_lines,audio::tie_to_parent}` from #3. `launcher/Cargo.toml` is in #10, the toggle script in #19. |
| 13 | 2026-12-12 09:40 | `packaging: reload the launcher and desktop icons after pacman` | 12-12 "Reload the launcher and desktop after pacman" (7562) | `packaging/normandy-launcher/`, `systemd/normandy-launcher-reload.path`, `systemd/normandy-launcher-reload.service` | Small and self-contained. |
| 14 | 2026-12-12 10:00 | `plasmoid: Normandy Desktop, a Folder View fork with free placement and Refresh Desktop` | 11-30 fork steps 1-2 (7269, 7280), 12-12 Refresh (7581, 7591, 7601, 7614) | `plasmoid/io.github.terminus_star.normandy.desktop/` | GPL fork (has its own `LICENSE`); QML only. |
| 15 | 2026-12-13 10:00 | `HUD: cheaper storage and GPU reads, panel slide, free RAM, touchpad scroll, 2% volume step, edge hover` | 11-29 (6541, 6558, 6715, 6761, 6854), 11-30 (7002, 7292), 12-13 "Media widget volume step 2%" (7622) | `src/lib.rs`, `src/media.rs`, `src/popup.rs`, `README.md`, `tab-indicator/kwin-script/watch.js`; **hunk** of root `Cargo.toml` (`features = ["v4_8"]`) | `watch.js` also carries the wallpaper's 5th field (#7) and the top-right EdgeHover; whole file here. |
| 16 | 2026-12-13 11:00 | `kwi: normandy patch series 0001-0019, PKGBUILD and the wallpaper QML plugin` | 11-21 Kwi entries (4409-4470), 12-10/11 bidi (7345-7377), 12-13 upstream plan (7629) | `packaging/kwi-normandy-git/` (patches, `PKGBUILD`, `README.md` only), `theme/kwi-wallpaper/`, `docs/plan-kwi-upstream.md`, `docs/research-kwi-capabilities.md`, `docs/research-kwi-upstream-2026-11-30.md`, `docs/research-ghostty-vs-kwi.md` | Independent. Leave out the tarballs and the `kwi/` bare clone. |
| 17 | 2026-12-15 10:00 | `packaging: one updater for our app forks (ytm-rs, Handy) and the torrent-handler check` | 12-10 (7321), 12-15 steps 1 and 2 (7664, 7676) | `packaging/forks/`, `scripts/fork-update.sh`, `scripts/ytm-rs-auto.sh`, `scripts/ytm-rs-update.sh`, `scripts/ytm-rs-isolated-run.sh`, `scripts/torrent-handler-check.sh`, `systemd/normandy-fork-update.service`, `systemd/ytm-rs-normandy-update.service`, `systemd/torrent-handler-check.path`, `systemd/torrent-handler-check.service` | Shell/systemd only. |
| 18 | 2026-12-22 10:00 | `packaging: ytm-rs-normandy 0.5.0 (Aeri) with the local-library patches` | 11-25 (5700-5837), 12-12 (7455), 12-22 (7692, 7711) | `packaging/ytm-rs-normandy/` | Recipe and 4 patches. |
| 19 | 2026-12-23 10:00 | `packaging: normandy-shell pacman package, toggle scripts that prefer the units, installed-asset paths` | 12-23 (7740, 7756, 7780) | `packaging/normandy-shell/`, `scripts/shell-package.sh`, `systemd/README.md`, `systemd/normandy-host.service`, `normandy-hud-toggle.sh`, `host/normandy-host-toggle.sh`, `launcher/normandy-launcher-toggle.sh`, `panel/normandy-panel-toggle.sh`, `tab-indicator/normandy-tabbar-toggle.sh`, `tab-indicator/src/lib.rs`, `tab-indicator/src/main.rs`, `Cargo.lock` | The `source_path` plumbing in the two tab-indicator files is only used here. Toggle scripts are mixed (section 3), whole file. |
| 20 | 2026-12-26 17:00 | `theme: shell palette docs, fastfetch config, link to the YAMIS-Citadel icon repo` | 11-22 A1 shared palette (5310) for the README hunk; 12-26 icon entries only for the link | `theme/README.md` (**hunks** `## Shell palette: theme.conf` only, plus the new link paragraph), `theme/fastfetch/` (guess: no diary line) | The icon packs themselves live in YAMIS-Citadel (section 6). |
| 21 | 2026-12-26 17:20 | `docs: learning notes, roadmap, handoff and the safe-to-delete list` | the diary itself | `docs/learning-notes.md`, `docs/roadmap.md`, `docs/handoff-normandy.md`, `docs/audit-replaceable-parts.md`, `docs/safe-to-delete.md` | One docs commit (see section 3, learning-notes). |
| 22 | 2026-12-26 18:00 | `SDDM: Mass Effect login theme (pending review)` | no diary entries after 8ee4cb7; its own `SDDM/app/docs/learning-notes.md` | section 4 | **Pending your image review. Do not make it until reviewed.** |

Not in the table: nothing else; every path is placed in section 2, 5 or 6.

## 2. Every path and the commit that takes it

Modified (`M`) files:

- #3: `common/Cargo.toml`, `common/src/audio.rs`, `common/src/bin/print_tasks.rs`, `common/src/draw.rs`, `common/src/kde_settings.rs`, `common/src/kwin_report.rs`, `common/src/lib.rs`, `common/src/tasks/group.rs`, `common/src/tasks/kde.rs`, `common/src/tasks/mod.rs`, `common/src/tasks/registry.rs`
- #4: `menu/CMakeLists.txt`, `menu/README.md`, `menu/src/main.cpp`
- #7 (hunk) and #15 (hunk): `Cargo.toml`
- #8: `panel/Cargo.toml`, `panel/src/bar.rs`, `panel/src/icons.rs`, `panel/src/lib.rs`, `panel/src/main.rs`, `panel/src/menus.rs`, `panel/src/paint.rs`
- #9: `control/README.md`, `control/src/logic.rs`, `control/src/main.rs`
- #10: `host/Cargo.toml`, `host/src/main.rs`, `launcher/Cargo.toml`
- #12: `launcher/src/data.rs`, `launcher/src/lib.rs`, `launcher/src/menu.rs`, `launcher/src/view.rs`
- #15: `README.md`, `src/lib.rs`, `src/media.rs`, `src/popup.rs`, `tab-indicator/kwin-script/watch.js`
- #19: `Cargo.lock`, `normandy-hud-toggle.sh`, `host/normandy-host-toggle.sh`, `launcher/normandy-launcher-toggle.sh`, `panel/normandy-panel-toggle.sh`, `tab-indicator/normandy-tabbar-toggle.sh`, `tab-indicator/src/lib.rs`, `tab-indicator/src/main.rs`
- #20 (hunks): `theme/README.md`; the other hunks of it go to YAMIS-Citadel
- #21: `docs/learning-notes.md`
- YAMIS-Citadel (section 6): `theme/gen_icons.py`, `theme/icon-additions/apps/scalable/youtube.svg`, `theme/icon-additions/apps/scalable/solstice-google-youtube.svg`, `scripts/icon-green-scan.sh`

Untracked (`??`) paths:

- Excluded (section 5): `0`, `CraftAnything/`, `SYNC-WORKTREES.sh`, `references/`, `scratch/`, `shots/`, `theme/__pycache__/`; `SDDM/` parts excluded in section 4
- #3: `common/src/activities.rs`, `anim.rs`, `bin/print_screens.rs`, `bin/print_tray.rs`, `clock.rs`, `dnd_menu.rs`, `files/`, `hud_art.rs`, `icons.rs`, `kglobalaccel.rs`, `me_art.rs`, `screens.rs`, `spring.rs`, `tasks/cells.rs`, `tasks/cells/`, `tasks/view.rs`, `text.rs`, `theme.rs`, `tray/` (all under `common/src/`); `docs/protocols/`
- #2: `scripts/agy-run.sh`, `scripts/cargo-in-clone.sh`, `scripts/check-worktrees.sh`, `scripts/install-sound-theme.sh`, `docs/research-design-prompting.md`, `docs/research-gemini-routing.md`
- #4: `menu/dbus/org.kde.osdService.xml`, `io.github.terminus_star.NormandyApplets.xml`, `io.github.terminus_star.NormandyDBusMenu.xml`, `io.github.terminus_star.NormandyNotifications.xml`, `menu/io.github.terminus_star.NormandyFiles.service.in`, `menu/src/applet_placement.h`, `applet_popup.{cpp,h}`, `clipboard_host.{cpp,h}`, `dbusmenu_host.{cpp,h}`, `files/` (folder.cpp/h, main.cpp, menus.cpp, ops.cpp), `notify_engine.{cpp,h}`, `notify_spike.cpp`, `osd_host.{cpp,h}`, `osd_icons.h`, `menu/tests/tst_applet_placement.cpp`, `tst_osd_icons.cpp`, `docs/research-context-menus.md`, `docs/research-osd-takeover.md`
- #5: `notify/`, `plasmoid/io.github.terminus_star.normandy.notifications/`, `scripts/notify-giveback.sh`, `notify-private-bus.sh`, `notify-takeover.sh`, `docs/plan-notifications.md`, `plan-notify-engine.md`, `research-kde-notifications.md`, `research-me-notifications.md`
- #6: `desktop/`, `docs/plan-desktop-layer.md`, `plan-d3-thumbnails.md`, `research-desktop-icons.md`, `research-desktop-icon-implementations.md`
- #7: `wallpaper/`, `packaging/mpvpaper-normandy/`, `scripts/wallpaper-videos-local.sh`, `docs/research-video-wallpaper.md`, `docs/research-wallpaper-backends.md`
- #8: `panel/build.rs`, `panel/examples/`, `panel/src/applet_actions.rs`, `clockcfg.rs`, `config.rs`, `defs.rs`, `edge.rs`, `hide.rs`, `layout.rs`, `overflow.rs`, `panel.rs`, `shortcuts.rs`, `state.rs`, `strip.rs`, `taskmenu.rs`, `tasks_widget.rs`, `titlebar.rs`, `tray_widget.rs`, `visibility.rs`, `widgets.rs`; `docs/plan-panels-tray.md`, `plan-a5-visibility.md`, `plan-a6-widgets.md`, `research-tray-backends.md`, `research-plasma-integration.md`, `research-plasma-popups-osd.md`, `research-dissect-components.md`, `research-window-decorations.md`
- #9: `systemd/` units listed in the table row, `docs/plan-shell-switch.md`, `docs/research-shell-dependencies.md`, `docs/research-shells-footprint.md`
- #10: `host/build.rs`
- #11: `steam-gs/`
- #13: `packaging/normandy-launcher/`, `systemd/normandy-launcher-reload.path`, `.service`
- #14: `plasmoid/io.github.terminus_star.normandy.desktop/`
- #16: `packaging/kwi-normandy-git/` (19 patches, `PKGBUILD`, `README.md`), `theme/kwi-wallpaper/`, `docs/plan-kwi-upstream.md`, `research-kwi-capabilities.md`, `research-kwi-upstream-2026-11-30.md`, `research-ghostty-vs-kwi.md`
- #17: `packaging/forks/`, `scripts/fork-update.sh`, `ytm-rs-auto.sh`, `ytm-rs-update.sh`, `ytm-rs-isolated-run.sh`, `torrent-handler-check.sh`, `systemd/normandy-fork-update.service`, `ytm-rs-normandy-update.service`, `torrent-handler-check.path`, `torrent-handler-check.service`
- #18: `packaging/ytm-rs-normandy/`
- #19: `packaging/normandy-shell/`, `scripts/shell-package.sh`, `systemd/README.md`, `systemd/normandy-host.service`
- #20: `theme/fastfetch/`
- #21: `docs/audit-replaceable-parts.md`, `docs/handoff-normandy.md`, `docs/roadmap.md`, `docs/safe-to-delete.md`
- #22 / excluded: `SDDM/` (section 4); SDDM-only scripts `scripts/gen_login_designs.py`, `preview_sddm_themes.sh`, `screenshot_sddm_theme.sh`, `selftest_sddm_theme.sh` go to #22
- YAMIS-Citadel (section 6): `theme/gen_color_icons.py`, `theme/gen_kde_pack.py`, all `theme/icon-additions/**` new files, `scripts/install-hhd-icon.sh`, `install-kwi-icon.sh`, `install-youtube-icons.sh`, `render-youtube-compare.sh`
- `packaging/` top level is split: `forks`, `kwi-normandy-git`, `mpvpaper-normandy`, `normandy-launcher`, `normandy-shell`, `ytm-rs-normandy` as above.
- `plasmoid/` top level is split between #5 and #14. `systemd/` is split between #9, #13, #17, #19.

## 3. Mixed files and build-order risks

Rule used: whole file with the commit that needs it; `git add -p` only where whole-file would break a build or a date.

- `common/src/lib.rs`: module list (#3) plus `source_path` (12-23 packaging). Whole file in #3: `source_path` is a harmless helper that #12, #15, #19 call later. Rider.
- `common/src/draw.rs`: D4 `wrap_lines`/`blit` (11-30), scaled-surface cache (11-29), `asset_dir` via `source_path` (12-23). Whole in #3, two riders.
- `common/src/audio.rs`: `tie_to_parent` (11-21; tracked `launcher/src/search.rs` already calls it, so #3 must have it) plus the 2% step (12-13). Whole in #3; the STEP line rides early. Alternative: `git add -p` and give the STEP hunk to #15.
- `common/src/tasks/*`, `kde_settings.rs`, `kwin_report.rs`: several plan steps (A2, A7, A3, A9, D5, wallpaper's `windows_of`); whole in #3, no split possible without breaking `tasks/mod.rs`.
- `Cargo.toml` (root): hunk 1 (`v4_8`, HUD scroll, #15) and hunk 2 (`members` adds `wallpaper`, #7). Use `git add -p`. Whole-file would break #7 (no `v4_8` need there but the HUD needs it in #15; if put whole in #7 the HUD lines compile fine, so **fallback: whole file in #7**, harmless).
- `Cargo.lock`: all crates, whole in #19. Earlier commits need the lock rewritten (no `--locked`).
- `launcher/Cargo.toml`: 1 line, goes with #10 (rusqlite link clash), not with #12.
- `launcher/src/lib.rs`, `view.rs`: 11-29 panel handling, pre-render, text fix, D4 moves (view.rs shrinks by ~1000 lines because code moved to `common/`), 12-12 scope, `source_path`. Whole in #12; it requires #3 (`me_art`, `icons`, `wrap_lines`, `tie_to_parent`, `source_path`). `launcher/src/lib.rs` also exports `SetOwnPanels`, which `panel/src/lib.rs` (#8) calls over D-Bus: runtime only, no build link.
- `panel/src/bar.rs`, `lib.rs`: A1 through A10, tray, shell mode, source of `OWN_PANELS` sender. Only one commit is possible (`lib.rs` lists every module).
- `src/lib.rs` (HUD): storage/GPU/memory/scroll/panel-slide/volume comment/`asset_dir`; whole in #15. `tab-indicator/kwin-script/watch.js`: wallpaper field (#7), HUD EdgeHover (#15); whole in #15 (later of the two).
- Toggle scripts (`normandy-hud-toggle.sh` has the 11-29 GSK renderer hunk plus the 12-23 unit-first order; the others only 12-23): whole in #19.
- `systemd/README.md`: new file, content from 11-30 to 12-23 (lines 27-32 are the 12-23 `amalgam-search` note): whole in #19, even though most units are in #9. `systemd/normandy-host.service`: host (11-30) and the 12-23 fix; whole in #19.
- `theme/README.md`: icon-pack sections (YAMIS Citadel Iridescent/Pearl variants, `--pearl-only`, etc.; hunks at about lines 466-507, 651+, 784+) go to YAMIS-Citadel; the `## Shell palette: theme.conf` hunk (about 60 lines, ends the file) stays here (#20). Needs `git add -p`.
- `docs/learning-notes.md`: HEAD holds only the first ~230 lines (media widget); the diary from 2026-11-16 on is uncommitted (+7614 lines). Simplest consistent option: ONE docs commit (#21) with the whole file. Per-feature hunks would mean cutting 7600 lines into ~20 pieces with interleaved dates for no gain; no commit refers to the diary. Entries before 11-29 have no commit of their own.
- Build order that must hold: #3 before #4-#8, #10, #12, #15; #5 and #6 before the workspace is valid again; #7 before the `Cargo.toml` members hunk matters; #10 before #12 does not matter except `launcher/Cargo.toml`; #19 last among Rust (its hunks need `source_path` from #3).
- #9 (`control`) does not compile against #5/#8 code; the units it names exist as text only.
- Risk: #10 and `Cargo.lock` need `../../amalgam-search` (section 0).
- Risk: `common/Cargo.toml` adds `pangocairo` for #5 only; it sits in #3 (rides early).
- Risk (guess): `menu/CMakeLists.txt` links Plasma and KIO libraries (`PW::LibNotificationManager`, `KF6::KIO*`, `dbusmenu-lxqt`, `LayerShellQt`); builds only where those dev packages exist. Options `-DNORMANDY_NOTIFY_ENGINE=OFF` etc. exist.

## 4. SDDM (#22, pending review) and its exclusions

Excluded from #22 (game-derived renders or session state), each needs a `.gitignore` rule in #1:
`SDDM/app/build/`, `SDDM/app/sddm/theme/assets/`, `SDDM/reference/`, `SDDM/app/shots/`, `SDDM/checks/`,
`SDDM/app/sddm/variants/*/preview.png`, `SDDM/app/target/`, `SDDM/app/tools/pcc-unpack/target/`, `SDDM/app/tools/__pycache__/`,
and the Craft Anything files as they are actually named: `SDDM/investigation.cany/`, `SDDM/craft.json`, `SDDM/feed.json`,
`SDDM/inbox/` (holds `notes`), `SDDM/build-activity.log`, `SDDM/usage.json`, `SDDM/capture/` (its README is a Craft Anything report
naming the game folder and evidence ids), `SDDM/pinned/` (`play.log`, session state).

What remains for #22:
- `SDDM/app/{Cargo.toml,Cargo.lock,README.md,CREDITS.md,MECHANICS.md,mechanics.json}`; review `mechanics.json` and `MECHANICS.md` for game-extracted data (guess: they may be)
- `SDDM/app/docs/{learning-notes.md,safe-to-delete.md}`
- `SDDM/app/src/{lib.rs,main.rs,pad.rs,bin/me-pad-bridge.rs}`
- `SDDM/app/scripts/` (install.sh, me-pad-bridge.service, pam-empty-password-guard.sh, pam-guard-test.{c,sh})
- `SDDM/app/sddm/theme/Main.qml`, `SDDM/app/sddm/theme/components/*.qml` (11 files), `SDDM/app/sddm/variants/{me1,me3}/{metadata.desktop,theme.conf}`
- `SDDM/app/tools/{import_assets.sh,swf_*.py,tlk.py}`, `SDDM/app/tools/pcc-unpack/{Cargo.toml,Cargo.lock,src/main.rs}` (they unpack the game: source only)
- `SDDM/gaze-ir/{gaze-ir-sync.sh,ir-camera-sync.conf}` (IR camera login helper; not game-derived)
- `scripts/gen_login_designs.py`, `scripts/preview_sddm_themes.sh`, `scripts/screenshot_sddm_theme.sh`, `scripts/selftest_sddm_theme.sh`

`scripts/icon-green-scan.sh` runs `SDDM/app/tools/pcc-unpack` on the game files to find the Systems Alliance emblem for the green
icon variant. It serves the icon pack but needs the SDDM tool; I list it under YAMIS-Citadel (section 6), alternatively keep it with #22.

## 5. Excluded from every commit, and the .gitignore rules for #1

Rules: `/scratch/`, `/references/`, `/shots/`, `/tab-indicator/shots/`, `/theme/__pycache__/`, `/0`, `/CraftAnything/`,
`/SYNC-WORKTREES.sh`, `/packaging/kwi-normandy-git/*.tar.gz`, `/packaging/kwi-normandy-git/kwi/` (a bare git clone with packs, found in
the untracked listing; NOT in your list, please confirm), `__pycache__/`, plus the SDDM rules of section 4.
`.show-your-work/` has its own `.gitignore` and does not appear in `git status`. Note `tab-indicator/shots/` is already tracked
by commit f6646b9 (screenshots of your desktop); ignoring it does not remove them from history (guess: you may want to
`git rm --cached` them in #1, your decision).

## 6. Goes to YAMIS-Citadel (not committed here)

Repo: https://github.com/Terminus-star/YAMIS-Citadel (holds the BUILT pack only; so the generators and sources below may not belong
there either: your call where scripts live).
- `theme/icon-additions/**`: 36 new files (Prism, Handy, hhd-ui, Kwi, Office 2000 x7, RetroDECK, steamdeck-gaming-return, ComfyUI,
  SillyTavern, sdcpp-webui, swarmui.png, brave, YouTube reversed x2) and the modified `youtube.svg`, `solstice-google-youtube.svg`
- `theme/gen_icons.py` (modified), `theme/gen_color_icons.py`, `theme/gen_kde_pack.py`
- `theme/README.md`: all hunks except `## Shell palette: theme.conf` (mixed file, see section 3)
- `scripts/install-hhd-icon.sh`, `install-kwi-icon.sh`, `install-youtube-icons.sh`: copy built icons from `scratch/` into the installed packs; icon-pack only
- `scripts/render-youtube-compare.sh`: renders before/after YouTube icons; icon-pack only
- `scripts/icon-green-scan.sh`: see section 4 (icon pack plus game data)
Diary entries covered (nothing committed here): 11-21 YouTube/Citadel packs (4270, 4470-4507), 12-11 Prism (7390), 12-12 (7414, 7480-7511, 7549, 7574), 12-15 Handy (7641), 12-25 (7793), 12-26 (7809-7831).
Because the packs are not committed here, #20 adds only the link: a short paragraph in `theme/README.md` ("Icon packs: https://github.com/Terminus-star/YAMIS-Citadel").
`scripts/install-sound-theme.sh` is NOT icon-related (sound theme) and stays in #2.

## 7. Diary entries that map to no commit

- 11-29 whole-repo audit (6387), staging plan (6401, dates #1 only), usage audit (6492), fork-or-own (6504), HUD wakeups (6574), launcher heap profile (6598; trim already built), launcher hitch / Kickoff cache / texture reuse analyses (6620, 6632, 6642), launcher day cost (6688), HUD cost analysis (6696), H2b/strace measurements (6729, 6747), rendering investigation (6777).
- 11-30 ytm-rs RAM analysis (6916), Rust drawing inside Qt spike (7253), popups/OSD spike (7073, folded into #4/#8 docs), why the first takeover showed a window (7204: fix is in `panel/build.rs`, inside #8).
- 12-10 video wallpaper decoding (7333, research only, docs in #7), 12-11 Kwi contributions and KDE's AI rules (7402), 12-12 "Icon theme Cosmic" (7480, in `gen_icons.py`, YAMIS), 12-12 ytm-rs update stops (7433, 7444, in #17/#18), 12-23 host did not start (7780, a `disable` command plus `systemd/README.md`, in #19).
- All icon entries: YAMIS-Citadel.
- All 11-19 to 11-26 entries (lines 3639-5909): their code is partly committed already (launcher, panel split, HUD) and partly in #4-#6 above; no separate commit.

## 8. Unverified

No build or test was run. Dates of features whose files I could not tie to a diary line are marked (guess). Dependency claims come from
`grep` of `normandy_common::` uses and from the `HEAD` file list, not from compiling.

## 9. Owner's decisions (2026-12-29) and the order of work

Decisions:
- **Repo:** flip the existing private `Terminus-star/normandy-shell` to public (no new repo). Push `master` only.
- **Email:** keep `saif.elden.hatim@gmail.com` on all commits.
- **Granularity:** one commit per finished feature, as in section 1; both `GIT_AUTHOR_DATE` and `GIT_COMMITTER_DATE` set.
- **Ask before pushing:** make the commits locally, build-check each, show `git log`, then ask once more.
- **Icon packs:** not committed here; built pack goes to YAMIS-Citadel from a git folder at
  `~/.local/share/normandy-shell/YAMIS-Citadel` fed by the build (gen_icons `--install` wipes `~/.local/share/icons/*`).
  Held until the SwarmUI icon task is finished.
- **SDDM:** source only, after the owner's image review (#22). `SDDM/app/sddm/variants/me1/theme.conf` now says
  `faceLogin=true` (matches the installed theme); that edit rides in #22.
- **`docs/safe-to-delete.md`:** stays local, ignored in #1. `docs/plan-github-publish.md` (this file) goes in #21.
- **History rewrite before the series** (git filter-repo, in a separate clone; the working tree is never reset):
  strip the `Co-Authored-By: Claude…` / `Claude-Session:` trailers from the 46 commits that have them (first: `4cfcda4`,
  2026-09-06); purge `tab-indicator/shots/`, `assets/Slider.TTF` and `tab-indicator/assets/Slider.TTF` from every commit.
  Every hash from `4cfcda4` on changes; gitea and GitHub `master` then need a force-push (owner confirms at push time).
- **Slider font:** its own name table says "Copyright (c)1992 W.S.I. All Rights Reserved. Redistribution strictly
  prohibited." Not shipped; README tells users to install it themselves; `packaging/normandy-shell/PKGBUILD:94` must stop
  expecting the two files.
- **Kwi patch 0013** carries an AI trailer: strip it from the patch file before #16.
- **amalgam-search first:** `host/Cargo.toml:17` needs its `activity` feature, which exists only in amalgam-search's
  uncommitted work (its last commit `e444e39` has no such feature). amalgam-search gets its own dated-commit plan, audit
  and publish; then the host is pinned to it by git rev, with the local path kept in an ignored `.cargo/config.toml`.
- **Branches:** all 12 remote branches are fully merged into `master`; local `worktree-agent-ad41e3be4ff10f303` is a
  superseded 2026-09-30 snapshot. The owner deletes them (commands in the chat and in `docs/safe-to-delete.md`).

Order: (1) amalgam-search plan, commits, audit, publish; (2) normandy-shell history rewrite; (3) the 22 commits with the
amalgam git pin in #10; (4) per-commit build check in a clone under `scratch/`; (5) show the log, ask, push, flip.
