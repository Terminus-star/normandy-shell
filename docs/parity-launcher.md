# Launcher feature parity: normandy-launcher vs Tettegouche, vs Plasma (Kickoff / KRunner / shell)

Written 2026-11-22. Research only; no code was run or built.

## How to read this

**Method.** Our side was read from `launcher/src/*.rs` while another agent was editing it, so every line number below is
approximate and is cited with the function name; re-grep the name if a number has drifted. A grep for the in-progress work
(tab cycling, sort, size levels, zoom) found NO such code in the tree at read time, so those rows are "in progress" by the
owner's word only. Other sources: `docs/roadmap.md`, `docs/learning-notes.md`, `docs/research-kickoff.md` (Kickoff 6.8
source, `file:line` there are into `scratch/kickoff-src/`), `docs/research-context-menus.md` (not re-read in full; the menu
rows rest on `launcher/src/menu.rs`), `scratch/tettegouche-shots/layout-spec.md` (cited "T §n"; its §6 is colours, the
keyboard map is **§5**; the folder holds only one screenshot, `search.png`), and `ls` of the installed KRunner plugins.

**Ours column codes.** D = done, P = partial, IP = in progress (counts as 0 today), M = missing, DECL = declined by the owner.
**Reference columns.** Y / N, with the source. "(unv)" = I infer it and did not verify it.

**Scoring rule (rough, my own).** D = 1, P = 0.5, IP = 0, M = 0, divided by the number of rows the reference actually has
(Y in its column). Rows that are unverified, depend on Tettegouche's own external services (Notes, People, Helpers/Ask), or
are by-design differences (our ME1 look instead of following the system theme) are left out of the score, and DECL rows
are shown both ways. The row set is my selection, so treat the percentages as "which way and how far", not as a measurement.
A second figure assumes the in-progress work lands completely.

**Two corrections to common assumptions (they change the gap lists).**
1. Tettegouche and Kickoff do NOT get their calculator, unit converter, date/time, settings, recent-documents, shell, web
   shortcuts, spell check and so on from D-Bus. Those are **in-process C++ runners**
   (`/usr/lib/qt6/plugins/kf6/krunner`: calculator, unitconverter, org.kde.datetime, systemsettings, recentdocuments,
   services, shell, webshortcuts, spellcheck, charrunner, colors, dictionary, bookmarks, places, locations, kill, sessions,
   powerdevil, konsoleprofiles, katesessions, keys, kwin, plasma-desktop, appstream, helprunner = 25). Our launcher only ever
   spoke to the **5 D-Bus runners** (`/usr/share/krunner/dbusplugins`: baloosearch, kwin-runner-windows, browserhistory,
   browsertabs, activities; see `search.rs discover_runners`, roadmap.md:55-60). So turning KRunner off lost four D-Bus
   runners (windows, browser tabs, browser history, activities) plus Baloo; it never had the 20+ in-process ones. They return
   only through a C++ RunnerManager helper (roadmap.md:59-60, "later, only if missed") or by writing them ourselves.
2. `krunner = fallback` is not "KRunner on": it asks the runners only when Amalgam's socket is absent (roadmap.md:166-171).
   So even the four D-Bus runners are effectively gone while Amalgam answers.

---------------------------------------------------------------------------------------------------------------------

## 1. Parity tables

### 1.1 Opening and animation

| Feature | Ours | Tettegouche | Kickoff / Plasma |
|---|---|---|---|
| Open animation | D: vertical scroll-unfold with a spring bounce, from the panel button (`anim.rs`, `sheet_area.rs`; learning-notes "Launcher open/close animation", "scroll unfold") | Y: fade + rise 180 ms (T §5) | Y: popup fade/slide (basic; K §2.1) |
| Close animation | D: same movements reversed, shorter (`anim.rs`) | Y: shrink 0.96 + fade 190 ms on launch (T §5) | Y |
| Obeys KDE animation speed | D: `common/src/anim.rs` `ms()`, 0 = instant | Y (T §5) | Y |
| Resizable sheet | D: drag the rail edges, `width`/`height` saved in launcher.conf (`lib.rs width_from_conf`, `view.rs`) | N: fixed 840 x 704 (T §1) | Y: popup resizable and remembered (research-kickoff 2.8) |
| Expand to nearly the whole work area | M | Y (T §1 rule 4) | N |
| Pop out into its own window | M | Y, Files/Notes (T §2.1) | N |
| Click outside closes | D: backdrop press and focus loss (`lib.rs` click handler near "click released on the backdrop") | Y (T §1) | Y |
| Esc: clear text, then close | D (`search.rs esc_action`; wheel has its own back levels) | Y, multi-level (T §5) | Y, field-clear on Esc (unv, K §2.4) |
| Reset on close (text, selection, scroll) | P: `browsing` flag and selection reset on show/hide (learning-notes "arrow keys over every list"); full reset not checked (unv) | Y (T §2.3) | Y (K §2.1) |
| Startup notification / activation token on launch | D: `lib.rs launch()` uses the display's launch context | not in spec | Y (KIO job) |
| Opens on the panel button's output | D: `ToggleFrom(x, y, output)` (`lib.rs`, `panel/src/bar.rs toggle_launcher`) | N | Y |
| "Keep open" pin | M | N | Y (K §2.7) |

### 1.2 Search

| Feature | Ours | Tettegouche | Kickoff / KRunner |
|---|---|---|---|
| Apps by name / generic name / keywords, typo-tolerant, weighted | D: `search.rs score_app`, `rank_items` (Levenshtein, weights modelled on the services runner), min 2 chars, 70 ms debounce | Y (services runner, re-ranked: apps first, T §2.4) | Y (K §2.3: 10 ms, no minimum) |
| App jump-list actions as results | D: `rank_items(.., actions=true)`, `app_hits` ("Action" cards) | Y, as child rows under the app (T §2.4) | Y (services runner, from 3 letters) |
| Children rows under a result, entered with Right | P: actions are separate cards, no Right-arrow entry | Y (T §2.4, §5) | N |
| Files by name, whole disk | D: Amalgam socket, `search.rs ams_hits`, `ServerLife` starts/stops the daemon | Y (Baloo, T §2.4) | Y (Baloo runner; only what Baloo indexes) |
| Files by content ("words inside") | unverified: depends on Amalgam's index, not read here | Y (T §2.4) | Y (Baloo) |
| Exact / Fuzzy / Both toggle + matched-letter highlight | D: `search.rs AmsMode`, `view.rs` highlight | N | N |
| Calculator | M | Y (roadmap.md:52-54; T spec silent) | Y (krunner calculator.so) |
| Unit conversion | M | Y (roadmap.md:52-54) | Y (unitconverter.so) |
| Date / time | M | Y (roadmap.md:52-54) | Y (org.kde.datetime.so) |
| Recent documents in search | M | Y (roadmap.md:52-54) | Y (recentdocuments.so) |
| System Settings pages | M | Y (T §2.4, systemsettings runner) | Y (systemsettings.so) |
| Open windows / raise an already-open app | M (needs the KWin windows D-Bus runner, which is off by default; roadmap.md:41 plans "raise instead of start") | Y: "OPEN" tag on running apps (T §2.4) | Y via KRunner windows runner; Kickoff itself N |
| Browser tabs / history / bookmarks | M (D-Bus runners exist but only under `fallback`) | N | Y (browsertabs, browserhistory, bookmarks) |
| Activities | M (same) | N | Y (activities runner) |
| Web fallback line ("Search the web for ...") | M | Y (T §2.4) | Y (webshortcuts.so; keywords like `gg:`) |
| Shell command / run | M | N | Y (shell.so) |
| Other KRunner runners (spell check, characters, colours, dictionary, kill, sessions, power, Konsole profiles, ...) | M | N | Y (plugin list above) |
| Quick actions (reminder, note, DND switches) | M | Y (T §2.4) | N |
| Our own extras: keyword shortcuts, usage-decay ranking, Ulauncher bridge | M, planned (roadmap.md:122-127) | N | N |

### 1.3 Modes and tabs

| Feature | Ours | Tettegouche | Kickoff / Plasma |
|---|---|---|---|
| Search / Apps / Files tabs on the title plate | D: `layout.rs Mode` (Search, Apps, Files), click or tap (`lib.rs activate Target::Tab`) | Y (T §2.1; plus Notes, People, Helpers) | P: Kickoff has Applications / Places tabs, a different split |
| Notes, People, Helpers / Ask modes | M, and they need Tettegouche's own services (T §8 does not specify them): not scored | Y | N |
| Category sidebar (Favorites, All Applications, categories) | M | N | Y (K §2.1, Footer/ApplicationsPage) |
| Places pages: Computer, History, Frequently Used | M (our Files mode shows recents only, see 1.6) | N | Y (K §2.1) |
| Tab cycling | IP (the in-progress item; scored under Keyboard) | Y (T §5) | Y, Ctrl+Tab (K §2.4) |

### 1.4 Apps grid

| Feature | Ours | Tettegouche | Kickoff |
|---|---|---|---|
| Grid of every installed app | D (`lib.rs`/`view.rs` Apps mode, `data.rs load_apps`) | Y (T §3) | Y (K §2.1) |
| Typing filters the grid live | D: `search.rs rank_data_apps` | Y (T §3) | Y (search view) |
| A-Z order with Kickoff's rules (`#`, `&`, locale collation) | D: `data.rs app_sort_key`, `app_group` | Y, plain A to Z (T §3) | Y (K §3.1 item 9) |
| Visibility like KDE (Hidden, NoDisplay, OnlyShowIn, KMenuEdit hides, checked against `kbuildsycoca6 --menutest`) | D: `data.rs desktop_entry_visible`, `kmenuedit_hidden` (learning-notes "Kickoff port Steps 1+2": 236 apps, none extra, 2 missing) | not in spec (it has its own hide + eye toggle) | Y |
| Sort: Most used / Newest installed | IP | Y (T §3) | N (no sort option; K §4) |
| Icon size levels + [-|+] pill | IP | Y, 4 levels (T §3) | N (compact mode only) |
| Section headers (letters, or by date) | M (no headers drawn; grep found none) | Y for Most used / Newest only (T §3) | Y, letters (K §2.2) |
| Alphabet jump grid | M | N | Y (K §2.10) |
| Folders (drop app on app, open in place, 9 looks, rename) | M | Y (T §3) | N |
| Hidden apps + eye toggle | M | Y (T §2.2, §3) | N |
| Category pages from the XDG menu tree | M | N | Y (K §3.1) |
| "New!" badge (3 days) | M | N | Y (K §2.6) |
| App name format (name / description) | M (we show name; result cards show Kickoff's second line) | N | Y (appNameFormat, K §2.2) |

### 1.5 Pins / favourites

| Feature | Ours | Tettegouche | Kickoff |
|---|---|---|---|
| Show Plasma's favourites, same order, both agents, every id form | D: `data.rs pin_items`, `pin_ordering`, `kickoff_client_id` (38 pins matched an independent recompute, learning-notes) | N: it has no pins, it has "Recent apps" (T §2.3) | Y |
| Add / remove favourite (D-Bus Link/Unlink + `ordering` write, never the SQLite file) | D: `menu.rs plan`, `link`, `unlink`, `set_stats_ordering` | N | Y (K §1.9) |
| "Show in Favorites" submenu with several activities | D, not tested live (unv): `menu.rs favourite_items`, `linked_activities` | N | Y |
| Reorder by drag / Ctrl+Shift+arrows | M | N | Y (K §2.4, §2.5) |
| Drop a file/URL on the pin area; drag a favourite out to remove | M | N | Y (K §2.5) |
| "Pin to Start" from Dolphin | M, planned (roadmap.md:70-72) | N | N |
| Recent apps tile row on the first screen | M (owner chose pins only, roadmap.md:66-68) | Y (T §2.3) | P: History page lists recent apps |

### 1.6 Recent files and history

| Feature | Ours | Tettegouche | Kickoff |
|---|---|---|---|
| Recent file cards (type, folder, "2 h ago") | D: `data.rs load_recent_files` (xbel, 60), `relative_time`; shown in the Files tab | Y, 8 cards (T §2.3) | P: per-activity, apps+folders+files, max 30 (K §2.1): ours is global and files only |
| Shown on the first screen | M (Search resting = pins only) | Y (T §2.3) | N |
| Thumbnails in cards | M (type icon only) | Y (T §2.3) | N |
| Per-activity History and Frequently Used (activity stats) | M | N | Y |
| Launch notifies activity stats (feeds Kickoff's Frequently Used) | D: `lib.rs register_app_use`, `menu.rs report_launch_call` | not in spec | Y |
| Forget file / app / all | D: `menu.rs recent_file_menu`, `recent_app_menu` | N | Y |
| Recent files of one app in its menu | D: `menu.rs recent_items` | N | Y |

### 1.7 Files browsing

Tettegouche's Files mode is a full file manager. The owner declined that ("Not its file browser: Dolphin stays",
roadmap.md:45), so the rows below are DECL, not gaps.

| Feature | Ours | Tettegouche | Kickoff |
|---|---|---|---|
| Places sidebar, breadcrumbs, tabs, tile grid with sort/size, selection actions, copy/paste progress, conflict dialog, drag to places/Trash, pop-out | DECL | Y (T §4) | N (places only as a list, see Places pages) |
| Open With / Properties for a file | D, on recent cards only: `menu.rs file_items` | Y (children rows, T §2.4) | Y (K §1.2, 1.4) |
| Places list (KFilePlaces) | M | Y (sidebar) | Y (Computer page, K §1.5) |

### 1.8 Context menus

| Feature | Ours | Tettegouche | Kickoff |
|---|---|---|---|
| The SYSTEM Kvantum-styled Qt menu | D: via `normandy-menu` (menu/, D-Bus), `lib.rs show_menu` | N: own pop menus (T §1) | Y: QMenu |
| Full application menu (jump list, favourite, Add to Desktop, Pin to Task Manager, recent files, extras, Edit Application, Uninstall) | D: `menu.rs app_menu` and helpers; Add to Desktop/Pin run through plasmashell `evaluateScript` (`menu.rs pin_script`) | P: Uninstall only via long-press sheet (T §2.4) | Y (K §1.1) |
| Favourite-file menu, recent app menu, recent file menu | D: `favourite_file_menu`, `recent_app_menu`, `recent_file_menu` | P: file children: Open With, Show in Folder, Copy Path, Move to Trash; ours lacks Copy Path and Trash | Y (K §1.2-1.4) |
| Menu on a KRunner result (runner actions) | D: `menu.rs runner_menu` | not specified | Y (K §1.7) |
| Menu on an Amalgam FILE result | M: `menu.rs pick_for` returns `Pick::None` for `HitSource::File`; only Shift+Enter shows it in its folder (`lib.rs run_hit`) | Y (T §2.4) | Y (runner actions) |
| Right-click on release, touch long-press, Menu key | D: `lib.rs` context_click, long_press, `open_menu_from_keyboard` | Y (T §5) | Y (K §1.0) |
| Folder menu (looks, rename, remove) | M | Y (T §3) | N |
| Sort menu from the emblems | IP | Y (T §3) | N |
| Menu on tabs/buttons/leave buttons | N/A | N/A | none (K §1.6, §4) |

### 1.9 Keyboard

| Feature | Ours | Tettegouche | Kickoff |
|---|---|---|---|
| Type anywhere goes to the query | D: `lib.rs` key handler (Capture phase); first 150 ms after show ignored (`ignore_key_after_show`) | Y (T §5) | Y |
| Arrows over pins, grid, cards, results, wrapping per row/column | D: `search.rs move_selection` | Y, no wrap (T §3) | Y (K §2.4) |
| Enter / Shift+Enter (secondary: show in folder) | D: `classify_key`, `run_hit` | Y | Y (Enter) |
| Menu key opens the menu | D | not in spec | Y |
| Home / End / PgUp / PgDn, Ctrl+J/K | M | not in spec | Y (K §2.4) |
| Ctrl+Shift+arrows moves a favourite | M | N | Y |
| Tab cycles modes / focus | IP | Y (T §5) | Y, Ctrl+Tab (K §2.4) |
| Ctrl +/- /0 sizes the tiles | IP | Y (T §5) | N |
| Right arrow enters a result's children | M | Y | N |
| Direct mode hotkeys (Meta+G Apps, Meta+E Files) | M, see 1.15 | Y | N |
| Text field editing (cursor, selection, paste, IME) | unverified: `lib.rs` key handler only pushes/pops characters (inferred gap vs both) | Y (QML field) | Y |
| Files keys (F2, Delete, Alt+arrows, Ctrl+L/T/W) | DECL | Y | N |

### 1.10 Touch and gestures

| Feature | Ours | Tettegouche | Kickoff |
|---|---|---|---|
| Touchscreen scroll 1:1 + flick, touchpad inertia | D: `lib.rs` GestureDrag / GestureSwipe, `anim::touchpad_change`, `inertia_to` | Y (T §5) | Y |
| Long-press = context menu | D: `lib.rs` GestureLongPress (touch only, opens on lift) | Y (0.5 s, T §5) | Y |
| Hover effects only for pointers, tap for touch | D: `lib.rs from_touch` (wheel opens on tap) | Y (T §5) | Y (hover block, K §2.4) |
| Hit sizes (Tettegouche: 44 px, visible shape smaller) | P: tab row is the return button's height, ~32 px at scale 0.75 (learning-notes "tabs as big as the return button") | Y (T §5) | Y (minor larger padding, K §2.12) |
| Pinch to resize tiles | IP | Y (T §5) | N |
| Touch drag to carry (0.5 s hold) / mouse drag | M (no DragSource/DropTarget anywhere in launcher/, panel/, common/) | Y (T §3) | Y (K §2.5) |
| Drag the header down to close | M | Y (T §5) | N |
| Drag-and-drop out to desktop, panel, task manager, Dolphin | M | Y | Y |
| On-screen keyboard handling | unverified: not found | Y (T §1 rule 5) | unv |
| Our extra: a finger on "Power and session" opens KDE's logout screen | D: `lib.rs show_logout_screen` (`promptAll`) | N | N (it is Plasma's Ctrl+Alt+Del screen) |

### 1.11 Power and session

Tettegouche's layout spec has no power section (roadmap.md:66-68 mentions two bottom buttons; they are not in T §1-5), so
the comparison is with Kickoff's Leave buttons (K §2.7) and the logout screen.

| Feature | Ours | Kickoff / Plasma |
|---|---|---|
| Lock | D: `lib.rs run_action` (ScreenSaver.Lock) | Y |
| Log Out, Restart, Shut Down through KDE's own prompt | D: `org.kde.LogoutPrompt` promptLogout/Reboot/ShutDown | Y (K §2.7; it falls back to `org.kde.Shutdown` when confirmation is off, which we do not) |
| Save Session | D: ksmserver `saveCurrentSession` (shown regardless of `loginMode`, unv) | Y, only shown when `loginMode=restoreSavedSession` |
| Switch User | D: lock then `SwitchToGreeter` | Y |
| Sleep / Hibernate | D: login1 Suspend/Hibernate with `interactive=false` (Kickoff passes true); Hibernate dimmed unless CanHibernate | Y |
| Availability checks (CanSuspend, CanReboot, CanPowerOff, lock/logout authorised, can switch user) | P: only CanHibernate (`lib.rs query_can_hibernate`) | Y (K §2.7 "Validity") |
| Which buttons are primary, captions, overflow | P: `power = wheel / rows / both` only | Y: primaryActions 0-3, captions, overflow (K §2.9) |
| Mass Effect dialogue wheel (hover or tap opens, arrows/Enter/Esc) | D: `wheel.rs`, `lib.rs choose_on_wheel` | N (plain buttons) |
| Touch goes to the logout screen | D | Y: Plasma's logout screen exists (Ctrl+Alt+Del) but Kickoff buttons do not open it |

### 1.12 Settings and configuration

| Feature | Ours | Tettegouche | Kickoff / Plasma |
|---|---|---|---|
| Config file keys (`scale`, `width`, `height`, `power`, `blur`, `backdrop`, `backing`, `idle`, `krunner`, `amalgam_mode`) | D: `~/.config/normandy-shell/launcher.conf`, `lib.rs load_conf` | Y (settings page, T §2.3 "can be switched off in settings") | Y (main.xml, K §2.9) |
| A settings window | M | Y | Y (K §2.9 dialog) |
| Show / hide the first-screen sections | M | Y | N |
| Folders to skip / search scope | M on our side (Amalgam's own config) | Y (T §2.4) | Y (kcm_plasmasearch) |
| Configure search plugins | M | N | Y |
| Appearance options (name format, compact list, sidebar side, grid/list) | M | N | Y |
| Remembered choices (size, mode of search, last sort) | P: `width`/`height`/`amalgam_mode` saved (`lib.rs save_text_setting`) | Y | Y (pin) |

### 1.13 Visual and theming

| Feature | Ours | Tettegouche | Kickoff |
|---|---|---|---|
| ME1 art-drawn look (Scaleform-measured plates, game fonts) | D (`layout.rs`, `view.rs`) | N | N |
| Follows KDE font size / DPI live | D: `common/src/kde_settings.rs watch` | Y | Y |
| Icons resolve like KIconLoader; reload on icon-theme change | D: `view.rs with_kde_fallbacks`, `iconChanged` subscription | Y (system theme) | Y |
| Thumbnails | M | Y | N |
| Follows the system light/dark theme and Kvantum | M by design (fixed ME1 art): not scored | Y | Y |
| Blur behind the sheet | D, opt-in (`blur = on`, ext-background-effect; default off in the latest decision, roadmap.md:117) | compositor's job (T §1) | Y |

### 1.14 Performance (numbers we have; none for the references)

| Metric | Ours | Tettegouche | Kickoff / Plasma |
|---|---|---|---|
| Show to first frame | ~22 ms with blur, ~21 ms without; floor is 60 Hz frame pacing (learning-notes "instant launcher") | no number found | no number found |
| Resident memory (hidden) | not a clean figure in the notes: after the leak fixes the reload test settled at ~52 -> 60 MiB RSS and ~47 MB heap in use (learning-notes "icon-reload leak"); `idle = trim` drops caches + `malloc_trim` 300 ms after hide; `scripts/launcher-memory-test.sh` measures PSS but I found no stored result | no number found | Kickoff lives inside plasmashell; no figure in our docs |
| File search cost | Amalgam daemon ~291 MB idle RSS with the 4.7M-entry index, only while the launcher is open; ~40 ms to first answer + ~1.7 s background change check per open (roadmap.md:174-188) | Baloo, in-process | Baloo |
| Icon reload | one IconTheme kept; was ~15 MB leaked per reload before the fix | n/a | n/a |

"Ahead on memory" is therefore **unverified**: we have our own numbers but nothing to compare them with. Counting Amalgam,
a search session costs us far more than the launcher's own ~50-60 MiB.

### 1.15 Integration

| Feature | Ours | Tettegouche | Kickoff / Plasma |
|---|---|---|---|
| Global shortcut | P: Meta+Space via kglobalaccel (`lib.rs register_shortcut`, near line 1682); a bare Meta tap is not bound (unv, depends on System Settings) | Y: Meta or Alt+F1 (T §5) | Y: Meta opens Kickoff (Plasma, K §2.12) |
| D-Bus control | D: `io.github.terminus_star.NormandyLauncher.Control` Toggle / Show / Hide / ToggleFrom / ShowFrom / ReloadIcons (`lib.rs CONTROL_XML`) | unknown | Y (plasmoid activation) |
| Open straight into a mode (Meta+G Apps, Meta+E Files) | M: Show/Toggle take no mode argument | Y (T §5) | N |
| Panel start button | D: `panel/src/bar.rs toggle_launcher` | N | Y |
| Press-and-hold the panel button for mode pills | M, planned (roadmap.md:89-91) | Y: the dot (T §2.1) | N |
| Pin to Task Manager / Add to Desktop from the menu | D: `menu.rs` plasmashell `evaluateScript`, `CopyToDesktop` | N | Y |
| KRunner on Alt+Space / Alt+F2 | DECL: KDE's krunner keeps these; "no standalone krunner replacement" (roadmap.md:64) | n/a | Y |
| Starts/stops its search backend with itself | D: `ServerLife`, PR_SET_PDEATHSIG + `{"command":"shutdown"}` on hide | N | N |
| Overview / Meta+W / desktop icons / task manager | not launcher features; Overview belongs to KWin (Kadunce is disabled so Overview has its keys back, roadmap.md:129-132), desktop icons and the task manager are separate planned parts | n/a | Y |

---------------------------------------------------------------------------------------------------------------------

## 2. Where we are ahead of both

- **ME1 look and the dialogue wheel.** Neither reference has anything like the art-measured plates (`layout.rs`/`view.rs`) or
  the power/session wheel with polar hit-testing on an ellipse (`wheel.rs`).
- **Amalgam search with Exact / Fuzzy / Both and highlighted matched letters** (`search.rs AmsMode`, `view.rs`): Baloo has no
  matching modes and no highlight ranges; KRunner's D-Bus reply cannot carry ranges (learning-notes, last entry).
- **Backend lifecycle.** The search daemon exists only while the launcher is open and cannot outlive it (`ServerLife`).
- **Unfold animation** that follows KDE's animation speed and anchors to the panel button's output (`anim.rs`, `ToggleFrom`).
- **Kickoff-exact data and menus in a standalone program:** same favourites, same order, same visibility rules, the full
  Kickoff 6.8 right-click table in the system's Kvantum menu, and launches that feed Kickoff's Frequently Used.
- **Touch to KDE's logout screen**; **resizable** sheet; **resource discipline** work (leak bisect, one malloc arena, `trim`),
  though with no reference numbers the "memory lead" itself is unverified.
- Not ahead, only different: no app folders, no sort, no categories. Do not count the look as functional parity.

---------------------------------------------------------------------------------------------------------------------

## 3. Biggest gaps

Effort letters are my guesses: S = under a day, M = a few days, L = a week or more.

### 3.1 Versus Tettegouche

1. **Search extras: calculator, unit conversion, date/time, System Settings pages, recent documents in search** (T §2.4,
   roadmap.md:52-54). Calculator S-M (own parser, or a small crate: owner approval needed), units M, date/time S, settings
   pages M (read the KCM list), recent documents S (we already read xbel).
2. **Apps drawer depth: folders, hidden apps with the eye, section headers** (T §3). L for folders (drop-to-make, open in
   place, persistence), S for the eye, S-M for headers.
3. **Drag and drop everywhere** (carry, drop on app to make a folder, drag out to desktop/panel/Dolphin; T §3, §5). L,
   and it also unlocks the Kickoff drag rows below.
4. **Result children + Right arrow, and a menu on file results** (T §2.4). S-M; the menu gap is a one-arm fix in
   `menu.rs pick_for` plus a file menu (Open With, Show in Folder, Copy Path, Trash).
5. **First-screen recents (apps row, file cards with thumbnails, "See all")** (T §2.3). M; the owner chose pins only, so
   this is a decision first.
6. **Expand to screen / pop-out window / mode hotkeys / Home dot** (T §1, §2.1, §5). M each; hotkeys are S (a `mode`
   argument on the D-Bus calls).
7. **Settings UI** (T §2.3). M.
8. (Declined, not a gap: the whole Files-mode file manager.)

### 3.2 Versus Plasma (Kickoff, KRunner, shell)

1. **KRunner's runners.** Lost by `krunner = off` (back only with `fallback`, only without Amalgam): Baloo, windows, browser
   tabs, browser history, activities. Never had: calculator, unit converter, date/time, system settings, recent documents,
   shell, web shortcuts, spell check, characters, colours, dictionary, bookmarks, places, kill, sessions, power, Konsole
   profiles, Kate sessions, keys, appstream, help. Cheapest path to most of them: the planned C++ RunnerManager helper (L,
   one helper covers 20+); or write the useful five ourselves (calculator, units, date/time, web shortcuts, shell: M-L together).
   The windows runner (raise a running app) matters most day to day: M through the existing KWin D-Bus runner or our task model.
2. **App categories, alphabet-jump grid, "New!" badge** (K §2.1, §2.10, §2.6). M together; the menu tree reader is partly
   there (`kmenuedit_hidden`), the category page is not.
3. **Places pages: Computer, History, Frequently Used, per-activity** (K §2.1). M.
4. **Favourites editing: drag reorder, Ctrl+Shift+arrows, drop a URL, drag out to remove** (K §2.4, §2.5). M (needs the drag
   work in 3.1 item 3).
5. **Settings dialog and options (name format, compact, sidebar side, grid/list, Keep open)** (K §2.9). M.
6. **Smaller:** a bare Meta tap (S, a shortcut binding), power availability checks and `primaryActions` (S-M), Home/End/PgUp/PgDn
   and Ctrl+J/K (S), `org.kde.Shutdown` fallback when confirmation is off (S), Save Session only when `loginMode` allows (S),
   pass `interactive = true` to login1 Suspend/Hibernate as Kickoff does (S, our `false` is a deliberate choice, check first).

---------------------------------------------------------------------------------------------------------------------

## 4. Parity score per group (rough; rule in "How to read this")

Done = 1, partial = 0.5, in progress / missing = 0. Unverified, by-design and not-ours (Notes/People/Helpers) rows excluded.
Each cell is `points / rows`.

| Group | vs Tettegouche | vs Kickoff / KRunner / Plasma |
|---|---|---|
| 1 Opening and animation | 4.5 / 7 = 64% | 7.5 / 9 = 83% |
| 2 Search | 3.5 / 12 = 29% | 4 / 15 = 27% |
| 3 Modes and tabs | 1 / 1 = 100% (only the three shared modes) | 0.5 / 3 = 17% |
| 4 Apps grid | 3 / 8 = 38% (-> 5/8 when sort and size land) | 4 / 9 = 44% |
| 5 Pins / favourites | 0 / 1 (T has no pins) | 3 / 5 = 60% |
| 6 Recent files | 2 / 4 = 50% | 3.5 / 5 = 70% |
| 7 Files browsing | 1 / 1 if DECL rows are left out; 1 / 8 = 12% if counted | 1 / 2 = 50% |
| 8 Context menus | 2.5 / 6 = 42% (-> 3.5/6 with the sort menu) | 6 / 7 = 86% |
| 9 Keyboard | 4 / 7 = 57% (-> 6/7 with Tab and Ctrl +/-) | 5 / 9 = 56% (-> 6/9 with Tab cycling) |
| 10 Touch and gestures | 3.5 / 8 = 44% (-> 4.5/8 with pinch) | 3.5 / 6 = 58% |
| 11 Power and session | no spec rows | 11 / 12 = 92% |
| 12 Settings and config | 1.5 / 5 = 30% | 1.5 / 5 = 30% |
| 13 Visual and theming | 2 / 3 = 67% | 4 / 4 = 100% |
| 14 Performance | not scored (no reference numbers) | not scored |
| 15 Integration | 1 / 3 = 33% | 4.5 / 5 = 90% |
| **Overall (sum of points / sum of rows)** | **29.5 / 66 = about 45%**; about 40% if the declined Files rows are counted; about 54% when the in-progress work lands | **59 / 96 = about 61%**; about 62% when Tab cycling lands |

Reading the numbers: we are close to Kickoff where we deliberately ported it (menus, power, pins, app list, integration) and
far from both references in search breadth, because the runners that give KRunner and Tettegouche their breadth are not
reachable from Rust over D-Bus. Against Tettegouche the gaps are mostly its richer Apps drawer and drag and drop. The
in-progress sort, size, Tab and pinch work moves the Tettegouche figure by roughly 9 points but does nothing for the search gap.

## 5. Open points and what I did not verify

- In-progress work was not in the tree when I looked; if some of it has landed since, re-run the greps for `Sort`, `Zoom`, `Tab`.
- Amalgam's content search and an app-search backend request are outside `launcher/src`; not scored.
- Several Tettegouche behaviours (raising a running app, on-screen keyboard, activity islands) come from the roadmap or the spec's
  description, not from running it; the spec itself lists what it could not resolve in its §8.
- `docs/research-context-menus.md` was not read for this document; the menu rows rest on `menu.rs` and `research-kickoff.md`.
- Kickoff's own search is the same KRunner plugin set as KRunner (research-kickoff 2.3, "UNCONFIRMED" for the empty allowed
  list), so the search table treats them as one column.
