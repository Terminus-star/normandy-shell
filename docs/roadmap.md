# normandy-shell roadmap

The plan for replacing plasmashell on KDE Plasma 6 (KWin stays). Written 2026-11-19; update it as items land.
Order inside a section is the agreed order. "Reference" means a project we learn features and behaviour from;
we never copy its code (those below are GPL-2.0-or-later, normandy-shell is Apache-2.0), we write our own in Rust.

## Principle: replaceable parts (owner, 2026-11-22)
"Try not to hardcode as much as possible so that every separate part of the shell is replaceable, and can be integrated
individually into other tools and frontends, not just locked into ours." So every part (notification server, task
service, tray host, clock tick, launcher, desktop layer, OSD host, HUD, panel):
- **Backend and frontend are separate.** A service exposes a documented, stable interface (D-Bus XML kept in the repo,
  or a library API); our UI is only one client of it, and no UI reaches into another part's internals.
- **Standards first:** freedesktop / KDE interfaces where they exist; our own `io.github.terminus_star.*` only for what none covers,
  every method, signal and property documented.
- **No hardcoding:** paths, panel / applet ids, colours, sizes, timings, app ids and user specifics come from config
  (with documented defaults), run-time discovery (XDG dirs, D-Bus activation, KDE settings) or overridable presets.
- **Open data:** history, state and pin files use documented formats in XDG locations, readable by other tools.
- **Standalone:** each part runs as its own program (own unit) and can also be hosted in `normandy-host`; none needs
  another of ours to be running, and each degrades cleanly when a peer is absent.

## Done
- Workspace: HUD, normandy-panel, tab bar as modules on `common/`; separate programs or one `normandy-host`.
- `normandy` control command (status / mode / start-stop-restart), systemd units (not installed yet), menu entries.
- Panel: Plasma-aligned layout, pager, Plasma's battery tooltip, right-click menus opening KDE settings pages,
  follows KDE font / icons / 12-24 h, Kvantum-style glass menus.
- Tab bar: "Normandy Tab Bar" KWin task switcher, with no pop-up. Alt+Tab follows the tab bar's order on the screen in
  use, or the top panel's when docked (`switcher_order`), with the pending tab highlighted on the bar (2026-11-22;
  built, not yet tried with the layout selected; tab-indicator/README.md).

## Next: panel features (in this order)
1. **Task manager**: open windows as icons, active highlighted, click to raise / minimize / restore. Source: KDE's
   window-management Wayland protocol (check KWin lets us bind it); fallback: the shared KWin script. Also gives
   KWin the icon geometry for the minimize animation.
2. **Tray**: our own gio host on kded's StatusNotifierWatcher, dbusmenu menus in our style, overflow drop-down;
   built-in applets' middle-click actions (mute, Bluetooth, Night Light, block sleep, Airplane Mode).
   See docs/research-tray-backends.md.
   - From **Temperance** (reference): each tray entry can be placed in the bar, in the popup, or hidden.
3. **Dragging**: reorder tasks and tray icons, tray <-> overflow, drop files on a task.

## Then: making plasmashell optional
- **Gridless desktop icons** (replaces Plasma's desktop Folder View; plan `docs/plan-desktop-layer.md`, crate `desktop/`). Done: D1
  (the crate: gio backend, store, grid), D2 (surfaces per output; live check with the owner 2026-11-22: clicks reach our icons, empty
  space still Plasma's, no focus stolen, namespace stays `normandy-desktop`). **Remaining, in the plan's order (stop after each):**
  - D3 (M) thumbnails: reimplemented validation, cache watch, URI-form check of the real cache.
  - D4 (M) the launcher's shared art and icons moved into `common/` (launcher pixel-identical afterwards).
  - D5 (M/L) settings: `desktop.conf`, read-only appletsrc import, Plasma's cell metrics, sorted flow, fill order.
  - D6 (M) ME1 drawing of cells, labels, overlays, rubber band; render tests.
  - D7 (L) input: selection, single / double click, keyboard, drag-move (free placement, optional snap), rubber band, inline rename.
  - D8 (M) `normandy-files` skeleton: shared overlay sources, listing and thumbnails, `source/kio.rs`.
  - D9 (L) menus: icon and empty-space menus through normandy-menu's `PopupMenu` (KFileItemActions, KNewFileMenu).
  - D10 (L) file operations with Dolphin: open, trash, delete, rename, undo, clipboard, paste, properties (its progress uses the
    notification engine's job service once that runs).
  - D11 (M) drag and drop with Dolphin (out: uri-list; in: `KIO::drop`).
  - D12 (M) screens and activities: Plasma screen index (reuses the panels' A3 output order, built 2026-11-29), per-(activity,
    screen) profiles, the current activity, hot-plug.
  - D13 (S) switch-over: control / systemd integration, docs, the full live checklist.
  - D14 (M, owner 2026-11-29) the desktop also as a `normandy-host` module, sharing one GTK base and one icon cache (D4 makes `Icons`
    one per process); measured before and after. The launcher stays its own process.
- **Notifications** (2026-11-30: the route is Plasma's own engine, libnotificationmanager inside normandy-menu, with our cards, history
  panel and bell in front; built, tested on private buses, switch-over tools `normandy notify on|off`, awaiting the owner's live
  check; T0b open; `docs/plan-notify-engine.md`) server, with history (Temperance: an app's notifications grouped with their own actions such as
  reply; critical alerts as larger banners kept until dismissed; a count on a bell). Also file-copy progress
  (kuiserver jobs).
- **Control Center** popup (Temperance): volume, brightness, connections, keep awake, power profiles; sleep /
  restart / shut down in its header; each control shown, behind "More", or hidden; missing hardware left out.
- **Clock calendar** (Temperance): month view with holidays, optional read-only iCal calendars, next event in the bar.
- **On-screen displays**: volume / brightness / keyboard layout / KZones messages, likely by providing
  plasmashell's OSD service (Temperance also shows them briefly in the bar).
- Plasmashell's shortcuts (Meta, Meta+1..9), Plasma's per-applet options, clipboard history, wallpaper. (Meta, while
  plasmashell runs: reaches our launcher through the Normandy Launcher panel widget, see "Kickoff in Plasma's panel" below.)
- Weather: optional and off by default (Temperance's choice; any online lookup only when turned on).

## Approved: normandy-launcher (Tettegouche as the base, approved 2026-11-19)
Owner: "a good base to start with ... not reuse it verbatim, it will be rewritten completely in rust, based on our
visuals". So: Tettegouche is the feature and behaviour reference only; every line is our own Rust (GTK4 +
layer-shell, `common/` drawing, the SDDM glass look), nothing translated from its C++/QML (GPL vs our Apache-2.0).
Settles the open launcher choice (no Walker / rofi).
- **Search**: apps, files from KDE's Baloo index, KDE settings pages, sums / unit conversions, recent files; an
  already-open app is raised instead of started again. Stays local; web search only when asked.
- **App grid**: A to Z / most used / newest, folders made by dropping one app on another.
- **Activity islands** (assumed part of the approval; say if not): small live chips in the panel or HUD for file
  transfers, new downloads, a plugged-in drive (tap opens it), screen sharing with Stop, an app waiting on you.
- **Not** its file browser: Dolphin stays (Files mode = recent files, later amalgam results).
- Works with touch, pointer and keyboard from the start (see Touch mode).

### Launcher design (decided 2026-11-19, revised the same day)
- **Search started 2026-11-20**: the owner lifted the hold. It runs through KRunner's D-Bus runners
  (`org.kde.krunner1`), with Amalgam Search as the file backend (Baloo only if krunnerrc enables it); applications are
  matched in memory, after KRunner's services runner.
- **Backend facts**: Tettegouche searches only through KDE's KRunner library (its C++ runners loaded in-process:
  `services` apps, `baloosearch` files, `recentdocuments`, `systemsettings`, `calculator`, `unitconverter`,
  `datetime`), re-ranked (apps, then files, then settings); its app grid uses KDE activity statistics.
- **KRunner plugins: accepted.** Installed here: 28 in-process C++ runners (/usr/lib/qt6/plugins/kf6/krunner) and
  5 out-of-process D-Bus runners (/usr/share/krunner/dbusplugins: Baloo files, KWin windows, browser history,
  browser tabs, activities). Decided: call the **D-Bus runners now** from Rust (interface org.kde.krunner1:
  Match(s) -> a(sssida{sv}), Run(ss), Actions; e.g. Baloo = org.kde.runners.baloo /runner), which also covers
  third-party runners and a future amalgam runner; a small **C++ helper hosting KDE's RunnerManager later**, only
  if the in-process runners are missed.
- **Order: amalgam-search first.** Its engine (CLI contract, `es`-style with `--json`, and its index; see
  ~/Projects/amalgam-search/search-amalgam-handoff.md sections 12 and 14) comes before the launcher's search, which
  then uses amalgam for files; Baloo (via its D-Bus runner) only as a fallback.
- **No standalone krunner replacement** (owner: not necessary). KDE's krunner keeps Alt+Space / Alt+F2.
- **Menus** (as Tettegouche, confirmed from its docs/INPUT.md): one window, three modes switched by a mode row:
  **Search** (`Meta`), **Apps** (`Meta+G`, grid: A to Z / most used / newest, folders), **Files** (`Meta+E`).
  Search's empty state is the **start menu**: pinned apps only (owner, 2026-11-19: no recent files there yet), with the two bottom buttons as power
  actions (Sleep / Shut down); once typing, they become the result's secondary / primary action.
- **Pins = Plasma's own favourites** (KDE activity database, agent org.kde.plasma.favorites.applications, changed
  through kactivitymanagerd's D-Bus API, never by writing the SQLite file): the owner's existing 20+ Kickoff pins
  appear at once and stay in sync both ways. **Pinning from Dolphin**: a right-click "Pin to Start" (KIO service
  menu) for apps (.desktop files) and for any file or folder; plus dragging an app or file onto the open launcher's
  pinned area.
- **Look**: the "Recovered Items" art (~/Pictures/Screenshots/Screenshot_20261109_165918.png) re-laid for
  Tettegouche's landscape space (840 px wide, centred, growing downward; field-only 640 px):
  header plate = search field (shows the mode when empty); left ~60 % item cards (category top-left, name
  centre, source/path bottom-right); right ~40 % detail pane for the selected item; bottom bar across the width
  (count / filters); the two buttons as above.

- **Look, revised 2026-11-19**: rebuilt from measurements of the reference art (scratch/launcher-art/measurements.md:
  colours, gradients, rims, chamfers, proportions; art x scaled 1.2 into the 840 px sheet); fonts: Biomass (titles,
  buttons) and Myriad Pro (item text) per the game files, owner provides licensed copies, bundled font as fallback;
  extraction of the original Scaleform art from the owner's ME LE install in progress (scratch/me-ui-extract/).
- **Step 1 decisions (2026-11-19)**: build step 1 (window, art frame, mode tabs, title plate as an inert field,
  Search's resting view = pinned apps only, Sleep / Shut down); **pinned apps as a tile row like Tettegouche's Recent apps** (8 per row,
  wrapping); **Files mode = recent files now, amalgam file results later** (no browser; folders open in Dolphin);
  pins listed by reading KDE's activity database read-only with the **rusqlite** crate (approved), changed only
  through kactivitymanagerd's D-Bus; recent files from ~/.local/share/recently-used.xbel via gtk::RecentManager.
- **Later, optional (owner, 2026-11-19): press-and-hold on the panel's launcher button** opens the mode pills
  (Apps, Files) in the panel itself, animated out of the button, as Tettegouche's dot does; choosing one opens the
  launcher in that mode. Logged to incorporate later, not part of the first launcher steps.
- **Reference screenshots** of Tettegouche's three modes (owner's, 2026-11-19) and a layout spec from its QML:
  scratch/tettegouche-shots/layout-spec.md (sheet 840x704 logical, mode row y 24-64, field y 80-124, content from
  y 148; Search resting = 8 recent-app tiles + 2x4 recent-file cards; Apps = control row + 6-column grid; Files = a
  full browser with places rail, breadcrumbs, sort/size, icon grid).
- **Kickoff port (owner, 2026-11-20):** port Kickoff 6.8's features verbatim (research: docs/research-kickoff.md):
  the app list built like Kickoff's (visibility rules, sort, KMenuEdit), pins in the order of the Kickoff on the
  main panel (read and written), the full right-click menu per item type, then History / Frequently used, A-Z jump,
  drag and drop and the "New!" badge. The right-click menu must be the SYSTEM's Kvantum-styled Qt menu, shared by
  every part of the shell (launcher, panel, the upcoming gridless desktop icons).
- **Shell-wide right-click menus (owner, 2026-11-20; research: docs/research-context-menus.md):** every GTK part
  shows the SYSTEM's Kvantum-styled Qt menu through normandy-menu (menu/, C++/Qt6 + LayerShellQt), with the Plasma
  6.8 entries minus plasmashell-only ones. Order: panel menus corrected to 6.8 (via common::menu_client), the tab bar
  (KWin's own window menu through a KWin script), the HUD media widget (Media Player menu over MPRIS), tray app
  menus (com.canonical.dbusmenu through libdbusmenu-lxqt, LGPL-2.0-or-later, owner-approved; owner installs it with
  pacman). Later: task manager items, desktop icons (KF6 KIO, needs approval), desktop background.
- **More panels + task manager (owner, 2026-11-20):** recreate Plasma panels 421 (laptop right dock), 515 (2nd-screen
  right dock) as ONE right-dock definition rendered on each screen, 473 (2nd-screen top bar) and 424 (laptop bottom
  clock), each off by default until the matching Plasma panel is hidden. Widgets: task manager, launcher button,
  Application Title Bar, Pin Panel, separators (not KdeControlStation). Task backend "C": KDE's libtaskmanager
  (LGPL) inside the normandy-menu Qt process, exported as io.github.terminus_star.NormandyTasks; our own Rust backend on
  wlroots compositors (zwlr_foreign_toplevel_management_v1; ext_foreign_toplevel_list_v1 read-only), behind one
  model in common/src/tasks/. Step 1 = task source; Step 2 = the panels and widgets; Step 3 = live checks.
  Step 1 done 2026-11-21 (KDE backend live). The wlroots backend stays PLANNED, NOT DONE (owner): only a stub +
  design note in common/src/tasks/mod.rs; the app_id matching it needs is already shared.
- **Launcher spawn animation (owner, 2026-11-21):** unfold vertically in place from the start button's height with a
  spring bounce (~280 ms), from the screen's bottom centre for Meta+Space, close = reverse at ~2x speed; the panel's
  start button opens it (ToggleFrom). Blur default OFF for now.
- **Kickoff in Plasma's panel: replaced by our widget (built 2026-11-22, owner installs; plasmoid/io.github.terminus_star.normandy.launcher/README.md).**
  The Kickoff blocker "Meta still opens Kickoff" is solved by the widget: it declares X-Plasma-Provides
  org.kde.plasma.launchermenu, so plasmashell's Meta (activateLauncherMenu) reaches it and it calls ToggleFrom; a click
  starts the launcher by D-Bus activation when it is not running. Pin order then follows the widget's own instance
  (seeded once from the highest-numbered Kickoff instance). Still open: Meta on screen 1 reaches Kickoff 474 (and the
  dock's Kickoff 522 stays) until those are swapped too; a first click right after login waits for the launcher to
  come up (the launcher takes its app name before its Control object exists; a fix in main.rs would remove the wait).
- **Search is apps only unless asked for files (owner, 2026-11-22; built):** launcher.conf `search_files = prompt|always` (prompt default) and `files_prefix = /`; a query starting with the prefix searches files only, the bar says "Files: …".
- **Files-only pop-up on Alt+Space (owner, 2026-11-24; built):** `ShowFileSearch(s output, s activation_token)` / `ToggleFileSearch(s output, s activation_token)` on the launcher's Control interface open a folded title/search bar that slides down from `filesearch_from = top|bottom` (top default), unfolds on the first character, shows only Files results, and folds again when emptied; `launcher/normandy-launcher-files.desktop` + `scripts/install-launcher-filesearch.sh` bind it to a shortcut.
- **ME1 window decorations (researched 2026-11-21, docs/research-window-decorations.md):** recommended phase 1 = a
  generated Aurorae SVG theme (v2 QPainter path), phase 2 only if needed = native KDecoration3 plugin. Waiting on
  the owner's answers to the doc's open questions.
- **From Ulauncher (owner picked, 2026-11-20; ideas only, our own code - Ulauncher is GPL-3.0-or-later):**
  usage-decay ranking (each launch +1, all other scores shrink slightly, so old habits fade) as a tie-breaker after
  KRunner-style text scoring; keyword shortcuts (`g`, `yt`, `wiki` ... web searches and script shortcuts,
  configurable); later, an extensions bridge that runs Ulauncher extensions (Python processes, JSON over a socket)
  and exposes them as a KRunner D-Bus runner, so KRunner and the launcher both get them.

## Approved, partial and different: card window management (Kadunce as a loose reference, 2026-11-19)
Owner: the current Kadunce "is dissatisfactory"; it is "to be partially reimplemented and differently". Kadunce is
disabled (its disable.sh, 2026-11-19), which also gave KDE's Overview its keys back (Meta+G Grid View, Meta+W,
the top-left corner, swipes: Kadunce unloads Overview while it runs).
- Our own Rust + a KWin script (no compiled KWin plugin, so nothing to rebuild per KWin update); pick only the
  parts worth keeping (to decide: e.g. a card Spread, Stacks, side-by-side layouts).
- Keep KWin's own workspace count and rows (System Settings), no fixed 4x4 grid; never take Overview's keys away.

## Touch mode (planned; this device has a touchscreen, the same kind of device Shuffle targets)
- Larger hit targets and spacing in the panel, menus and HUD when touch is used.
- Edge gestures (e.g. swipe up for an overview, pull down for workspaces), tap-and-hold as right-click.
- **Three-finger vertical swipe, inspired by Kadunce** (owner, 2026-11-19: "somewhat better"). What Kadunce does
  (its docs/INPUT.md): three fingers down on the touchscreen (four on a touchpad) opens its window row, the active
  window shrinking into the row *under the fingers*; three fingers up brings the workspaces down from the top, past
  halfway it commits, the same gesture again closes it. What to take: the view follows the fingers 1:1 while
  swiping, commits past halfway or on a quick flick, springs back otherwise, and opens on the display being touched.
  Open question (unverified): whether KWin lets a script or our own program receive these gestures, or whether
  this needs KWin's built-in gesture actions; check before designing it.
- Tettegouche and Kadunce are the touch references; Shuffle's input docs (docs/INPUT.md in each repo) list gestures.

## ME1 art pass (decided 2026-11-20)
Original ME1 UI values extracted from the owner's game (scratch/me-ui-extract/, private; survey.md). Decisions: apply
to Kvantum, Plasma style + colour scheme, normandy-panel + launcher, and the HUD; fills game-exact, only failing TEXT
colours lightened to 4.5:1; orange = hover/focus, pale cyan = selected; themes as NEW "-ME1" variants (current ones
kept, owner installs); the HUD as a NEW selectable version so the current (Rainmeter-derived) look is not lost; the
game's fonts installed privately (~/.local/share/fonts/normandy-me1: Biomass_jpn titles, Tigensu_jpn body,
Myriad Pro+DFGGothicP-W5 dialogs), never committed.
Status (2026-11-20): Kvantum MassEffectCitadel-ME1 / -ME1-KvFlat and Plasma style MassEffectCitadel-ME1 + colour
scheme MassEffectCitadelME1 generated (not installed); panel + launcher updated in place; HUD style `me1` selectable
via `style = me1` in ~/.config/normandy-shell/popup.conf (classic default).

## Later
- Settings TUI (ratatui + crossterm, approved in principle; ask again before adding).
- Re-measure host vs standalone RAM after equal runtime.

- **Launcher search backends (owner, 2026-11-21):** KRunner is deprecated for our use. Primary = our own app matching
  + Amalgam Search over its Unix socket (`search.sock`, docs in ~/Projects/amalgam-search/docs/socket-protocol.md:
  every request carries query, sort "Relevance", descending, limit, offset; optional mode exact|fuzzy|both, session
  "launcher", id, details, recent), with an Exact | Fuzzy | Both toggle at the right end of the title plate and match
  highlighting from `ranges`. Every KRunner D-Bus runner is deprecated for our use, **Amalgam's own krunner1
  interface included** (owner, same day): a secondary backup only, **disabled by default**. `launcher.conf`
  `krunner = off | fallback` (default **off** = never asked; `fallback` = asked only when Amalgam's socket is absent,
  Amalgam's krunner1 then gets a per-plain-word `fuzzy:` prefix, Both → Exact). Consequences: window / browser-tab /
  history / activity runners no longer show in searches unless `fallback` is set; with the default `off` and no socket
  (Amalgam's window, TUI or daemon not running) file search is unavailable, and the toggle says so. **Owner: the
  launcher starts Amalgam's daemon on demand** (first search when no socket exists), as its own child tied to it with
  PR_SET_PDEATHSIG, so it can never outlive the launcher; an already-running socket (window/TUI/daemon) is used as is.
  Contract from the Amalgam session (2026-11-21): argv `["~/.local/bin/ams", "daemon"]` (foreground, no
  fork, so PDEATHSIG holds; never pass `--root`, it overwrites the saved folders; stdout/stderr to /dev/null); wait
  until search.sock *accepts a connection* (a stale file may linger), ~40 ms, time out at 2 s; stop it cleanly by
  sending `{"command":"shutdown"}` on the socket (saves, removes the socket), PDEATHSIG only as the crash fallback
  (SIGTERM has no handler: recent batched changes are lost, re-found on next start); a second `ams daemon` exits 2,
  so never start one while the socket answers. Idle RSS **~291 MB** with the 4.7M-entry index (Amalgam's own
  `index.unload_after_idle_seconds` can drop it while idle; 0 = off now). Known catch: Amalgam's window/TUI attaches
  to the launcher's server and shows "Index service disconnected" if the launcher exits (fix belongs to Amalgam).
  **Owner (same day): the server runs only while the launcher is open**: started when the launcher starts showing
  (in parallel with the unfold, so it is usually ready before the third letter), stopped with `{"command":"shutdown"}`
  when the launcher has finished hiding, and only if the launcher started it (a window/TUI/daemon socket that was
  already there is never shut down). So no ~291 MB while hidden; the cost moves to each open: ~40 ms to first answer
  plus Amalgam's ~1.7 s background change check (disk reads) per start. A search typed before the socket answers
  waits for it (2 s limit). **Amalgam update (same day, installed):** SIGTERM / SIGINT / SIGHUP now stop it cleanly
  (saved, socket removed, exit 0 in ~9 ms), so PR_SET_PDEATHSIG is a clean stop too and the socket `shutdown` on hide
  is the tidy path, not the only safe one; a first search right after spawn waits for the index (~50 ms with results,
  no empty first answer); `--exit-when-idle SECONDS` exits by itself after that long without requests (an attached
  window's watch counts as use); and an Amalgam window attached to the launcher's server now takes over (own index and
  socket) when that server stops, so shutting ours down on hide no longer strands the window. Plan: spawn
  `["~/.local/bin/ams", "daemon", "--exit-when-idle", "120"]` as a safety net (should the launcher ever
  miss the hide), still `shutdown` on hide. Protocol unchanged. Built after the launcher reload-leak fix.
  **Superseded (owner, 2026-11-22, in the Amalgam session): `amalgam-search.service` runs ALWAYS** (enabled at boot),
  because starting `ams daemon` on every launcher open cost ~1.3 CPU-s and a ~619 MB peak per open (felt as CPU
  temperature spikes). The launcher finds that socket and uses it, and never shuts down a server it didn't start, so
  its on-demand start / shutdown path now only runs if the service is stopped. Measured idle: ~319 MiB PSS, ~0.02% CPU,
  1.4 GB peak at boot. Known gap (Amalgam): the systemd user PATH lacks ~/.local/bin, so an app whose TryExec/Exec
  names a program only there would be missing from search_apps (none today: 236 = 236).
  Exact typo tolerance (ours, ported faithfully to Amalgam): any window of the name within one edit matches, so
  "sttng" finds "(tes)ting" before "Settings"; changing it means changing both sides together.
  **KRunner retired (owner, 2026-11-22):** the daemon can't be uninstalled (it is part of plasma-workspace, which all
  of Plasma depends on), so it is masked; the owner runs it: `systemctl --user mask --now plasma-krunner.service`
  (undo: `systemctl --user unmask plasma-krunner.service`). Its D-Bus activation goes through that unit
  (`SystemdService=`), so nothing can start it then. Measured before: 465 MiB PSS idle, woken at 12:10 by an unknown
  caller, and it started Amalgam's KRunner plugin. Lost while masked: KRunner's own search bar (Alt+Space/Alt+F2) and
  plasmashell's / KWin's calls to `org.kde.krunner` (strings found in both; exact features unverified). Kickoff's and
  Overview's search are believed to run the runners in-process (unverified).

- **Amalgam app search (agreed contract, 2026-11-22; Amalgam builds it after the owner's OK on its file plan):** one
  search engine for apps and files. Socket command `search_apps` {query, mode exact|fuzzy|both, sort
  relevance|name|most_used|newest, descending (false = natural order: best / A→Z / most used / newest first), limit,
  offset, actions, activity, details, session, id}; empty query = every shown app. Items: id, path, name, name_plain,
  generic_name, comment, keywords, categories, exec, raw icon, startup_wm_class, actions, installed, used, action hit,
  detail {score, tier, field, ranges}. Exact = a straight port of our score_app / score_action / rank_items; fuzzy =
  letters in order; both = exact first. Index: XDG applications/ dirs (user wins), Hidden / NoDisplay / TryExec /
  OnlyShowIn / NotShowIn, **our KMenuEdit `.hidden` rule** (data.rs kmenuedit_hidden), inotify on applications/ and
  ~/.config/menus only, in memory. Sessions: the launcher uses `launcher-apps` and `launcher-files` (cancellation is
  per session string, so app and file searches never cancel each other). A request before the app index is read
  waits (status.apps.phase). Amalgam does NOT launch, keep pins, or resolve icons. When installed, the launcher's own
  app matcher (kept behind one narrow function) is swapped for this call.

## Replaceable-parts fixes (from docs/audit-replaceable-parts.md, owner 2026-11-22)
The audit (73 fixes: P1 23, P2 32, P3 18; full lists per part in its sections 1-14, ranked in 16, convention in 17)
turned into work. Each item is its own reviewed step. Owner's scheduling:
- **Now (quick P1s):** HUD-1 drive order to config; LCH-1 the `ams` path from config / `PATH`; SCR-2 the udev rule's
  USB ids as a template; the `/mnt/PortableSSD/...` path in `scripts/icon-green-scan.sh` as an argument.
  **Status 2026-11-22: all four done** (HUD-1: `drive_order =` in popup.conf, `src/lib.rs` `parse_drive_order`; LCH-1:
  launcher.conf `ams =`, else `ams` on `PATH`, else `~/.local/bin/ams`, `launcher/src/search.rs` `resolve_ams`; SCR-2:
  `scripts/70-normandy-usb-smart.rules.in` + `scripts/make-usb-smart-rule.sh`; icon-green-scan.sh takes the Game folder
  as its argument). Open: the HUD still reads `popup.conf` (audit 17.2 names it `hud.conf`; a rename needs a migration).
- **Folded into the panel work (A1 / A4, docs/plan-panels-tray.md):** PNL-1 `panel.conf` (height, applets, order,
  icons); X-6 one palette / theme preset (`theme.conf`) instead of six copies; X-3 / TAB-2 the window report as a
  documented interface with a broadcast signal (watch.js pushes to one place; HUD, panel and third parties subscribe);
  X-5 / HOST-1 one `Module` trait and component registry for `normandy-host`, the HUD and `normandy`.
- **Later, in audit order:**
  1. X-1 / PKG-1 [L]: an install step with a prefix; every `.desktop`, `.service` and unit generated from templates;
     no absolute checkout paths (12 today).
  2. X-2 [M]: runtime lookup of assets, the font and `watch.js` (`$NORMANDY_DATA_DIR`, `$XDG_DATA_DIRS`, the prefix,
     then the checkout); no `CARGO_MANIFEST_DIR` in non-test code.
  3. X-4 [M]: interface XML files in `dbus/` (Rust `include_str!`, Qt exported), plus `docs/interfaces.md`.
  4. LCH-2 [L]: launcher pins behind a trait with our own documented store; Plasma's files become an optional backend.
  5. NTF-1 [M]: the notification history interface and file format documented (started in notifications S2).
  6. DSK-1 [M]: `desktop.conf` with documented defaults.
  7. X-7 [M]: the config convention: one KConfig-style `<part>.conf` per part, system + user + drop-ins, every key
     documented.
  8. COM-2 [M]: split `common` into pure, GTK and D-Bus-client crates (third parties can take tasks / tray /
     kde_settings without GTK drawing).
  9. X-8 [S]: one naming scheme for guard names vs app ids, and one `common::names` constants module.
  10. X-9 [S]: remove the legacy-name compatibility (`LEGACY_CONFIG_DIRS`, the old wrappers) after migration.
  11. The remaining P2 / P3 items, per part, from the audit's sections 1-14.

## RAM comparison (measured 2026-11-22)
Measurement-only session, no source changed. Machine: the dev laptop, Plasma Wayland, release builds. Scripts and raw output:
`scratch/ram-compare/` (`setup.sh`, `measure.sh`, `launcher-mode.sh`, `cold-start.sh`, `*.txt`). Method: each setup started
fresh by absolute path, measured at 5 min old with `scratch/launcher-live/idle_cost.py 60` (PSS = proportional set size:
shared pages are divided among the processes sharing them, so PSS sums add up; "own" = RssAnon, private anonymous memory).

**Part 1: HUD + tab bar + panel, standalone vs one `normandy-host` (5 min old, idle)**

| Process | PSS MiB | own MiB | CPU idle (60 s) |
|---|---|---|---|
| normandy-hud | 43 | 30 | 1.4 % |
| normandy-tabbar | 33 | 25 | 0.03 % |
| normandy-panel | 52 | 42 | 0.5 % |
| **standalone sum (3 processes)** | **128** | **97** | 1.9 % |
| **normandy-host (1 process, same 3 modules)** | **63** | **46** | 1.5 % |
| plasmashell (reference, same minutes) | 444 / 452 | 353 / 361 | 2.2 / 1.7 % |

- Host saves 65 MiB PSS (51 %) and 51 MiB own. Per-process GTK baseline = (128 - 63) / 2 = **about 32 MiB PSS (about 25 MiB
  own) per extra GTK process**; the tab bar, which does almost nothing, costs 33 MiB all by itself, which confirms it.
  What is left in the host (63) is one baseline (~33) plus the modules' real content (~30: panel ~19, HUD ~10, tab bar ~0).
- No CPU penalty for the host (1.5 % vs 1.9 % summed). Trade-off not measured here: one crash takes all three down.
- plasmashell varies by 25 MiB within 10 minutes (419 at login+11 min, 444, 452), so quote a range.

**Part 2: launcher `idle = resident|trim` (PSS MiB / own MiB; one show+hide per mode)**

| Mode | after start (never shown) | after 1 show+hide (+5 s) | +2 min after hide |
|---|---|---|---|
| resident | 69 / 53 | 98 / 84 | 98 / 84 |
| trim | 69 / 53 | 58 / 44 | 57 / 43 |

- The first show costs +29 MiB in resident (icon cache, texture, search results) and never gives it back; trim drops it to
  below the never-shown size (peak was 164 MiB RSS, trim returned 41 MiB PSS in 5.0 ms of work). No growth over 2 min in either mode.
- Trim's price (not measured now): the next show re-reads icons; the first frame of the measured show was 12.4 ms (trim,
  first show) vs 9.7 ms (resident, first show), so the visible cost is small, but a second show after a trim was not timed.
- **Cold start (what an "exit when hidden" mode would cost; the mode does not exist):** process start to first frame
  **about 0.84 s** (single run; window built after 0.26 s, then Show served; the launcher's own show-to-frame is only 10 ms).
  Not instant, so "exit when hidden" would need the D-Bus activation + a ~1 s open delay, versus trim at +10 ms and 57 MiB.

**Part 2b: `idle = trim` with the icon drop + decode during the slide (2026-11-22, later; launcher/src/warm.rs)**
Trim now drops only pixels (`Icons::drop_pixels`: the decoded icons, their scaled surfaces, every texture) and KEEPS the
icon theme's index; the next show draws the rolled-up sheet without the tile icons and decodes the visible ones (37 pins
here) a few per frame (4 ms budget), all at once if the unfold would start first. Script and raw output:
`scratch/icon-drop/` (`measure.sh`, `results.txt`, `trim-run.log`).

| Mode | after start | after show 1 + hide (+5 s) | +2 min | after show 2 (first after a trim) + hide |
|---|---|---|---|---|
| trim, pixels only (new) | 70 / 53 | 70 / 55 | 75 / 56 (*) | 73 / 56 |
| trim, old (index dropped too, from Part 2) | 69 / 53 | 58 / 44 | 57 / 43 | not measured |

(*) an outside show (not the script's; who is not in the log) came during the 2-minute wait (260 icons decoded: the Apps
tab), so this cell and the last one are not clean; only "after show 1 + hide" is.
- **Why pixels only:** reading the theme index again (what the old trim made the next show do) is ONE step of 150 - 230 ms
  (`warm_costs` test: no icon-theme.cache for YAMIS-Citadel / Papirus-Dark), which no per-frame budget can hide: the slide
  would freeze for that long (derived from the headless test, not seen live). The pixels themselves are only ~3 MiB; the
  index is ~14 - 15 MiB headless (reload -17..-18 MiB vs pixels -3 MiB), ~12 MiB live (70 vs 58). So: new trim ~70 MiB
  with no index freeze, old trim ~58 MiB with a ~0.2 s freeze on the next opening. To switch back, call `reload` instead
  of `drop_pixels` in `Running::trim` (the decoding during the slide works with either). To get both, the themes would
  need an icon-theme.cache (`gtk4-update-icon-cache` on them; untested, the owner's call, not done).
- **Timings of the two post-trim openings** (the first was the owner's own): icons ready at t+252.7 ms (progress 0.447,
  just before the unfold at 0.45) and t+195.9 ms (progress 0.355); 37 icons in 19 / 18 frames; then one re-render of the
  sheet texture (11.7 / 9.8 ms). The unfold started at t+271 / t+250 ms with the icons there.
- **Not met yet:** the longest frame was 22.6 / 28.8 ms, not ~4 ms. Most likely (not proven) one indivisible decode:
  gdk-pixbuf's sandboxed glycin loader (`bwrap … glycin-svg`, a child of the launcher) starting again after it exited
  while idle; a fresh one appeared during show 2, and the loaders the restarted launcher started at its launch were gone
  a few minutes later (observed: they do exit when idle). The log now prints the slowest single decode to confirm it.
- Both runs' first frame was at t+38 - 40 ms (this run's prewarmed show 1: 14 ms; resident in Part 2: 9.7 ms): the first
  batch ran before the first paint, and it IS the long frame (38.0 - 14.1 texture - 0.7 = ~23 ms; 40.1 - 10.0 - 0.6 = ~29).
  After the run the batches wait for the first paint, which MOVES that long step into the first frame of the slide
  instead of before the first frame; it does not remove it. Not re-measured (two shows were allowed), so the table above
  is the build before that change. The margin to the unfold was ~0 once (0.447 vs 0.45): expect the "all at once" flush
  to fire sometimes. Not exercised live: KDE animations off, and `power = rows|both` (the named power icons are dropped
  too, so the first frame decodes them).

**Projection: plasmashell (419-452 MiB) vs our replacement set** (launcher, panel, desktop, notify, OSD host, wallpaper)
Measured: GTK baseline 33, panel 52, launcher 98 (resident) / 57 (trim). NOT measured, estimates = baseline 33 + a guessed
module content: desktop ~45 (icons), notify ~38, OSD host ~38, wallpaper ~40 excluding any video decoder (a video
wallpaper would add its own player memory, unknown).

| Layout | Estimate PSS MiB |
|---|---|
| separate programs, launcher resident | 98 + 52 + 45 + 38 + 38 + 40 = **~311** |
| separate programs, launcher trim | **~270** |
| one host with everything, launcher resident (saves 5 baselines = 5 x 33) | ~311 - 165 = **~146** |
| one host with everything, launcher trim | **~105** |
| launcher kept separate (own process, resident), the other five in one host | 98 + (33 + 19 + 12 + 5 + 5 + 7 = 81) = **~179** |

Even the separate layout is about 25-40 % below plasmashell, the single host about 65-75 % below. Caveats: plasmashell also
does the tray, task manager, widgets and notifications we have not rebuilt yet; the 5 unmeasured parts are guesses (only
the 33 MiB baseline is solid); KWin, kded and other Plasma helpers are not in either number.

**Deviations / findings:** (1) HUD and tab bar were restarted for the standalone run so all three had equal age (the originals were
26 min old); the end state is HUD + tab bar only, restarted. (2) `scratch/launcher-live/safe-restart.sh` refuses to start once the
old launcher is gone: its `grep NormandyLauncher` also matches the ACTIVATABLE entry that
`~/.local/share/dbus-1/services/io.github.terminus_star.NormandyLauncher.service` creates (`busctl list` shows `- activatable`). Also, anything that
calls the launcher's name while it is down D-Bus-starts a second copy (this happened once). The scratch script
`scratch/ram-compare/restart-launcher.sh` waits for an owner PID instead; the real script is unchanged (needs a fix, owner's call).
(3) Cold start measured once (the show limit); +-0.1 s noise likely.
