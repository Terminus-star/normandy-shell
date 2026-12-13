# Kwi capabilities vs Konsole, Ghostty and Kitty (as of 2026-11-21)

Question: what can upstream Kwi do now, what is still to come, compared with Konsole (the owner's terminal), Ghostty and Kitty.
Features we added ourselves are excluded from every table (see "Our fork adds").

## Method and sources

- Upstream Kwi = `origin/master` of `scratch/kwi-src` (352a3c1, version 0.1.80, 2026-11-21; first release 0.1.0 on 2026-11-20 per `data/org.kde.kwi.metainfo.xml.in`). Read with `git show`/`git grep`, never the `normandy` branch.
  Paths below are relative to that tree. Ex: `src/settings/TerminalPreferences.kcfg` = settings schema, `src/declarative/ActionDefinitions.qml` = all actions.
- GitLab API (project 29125): open issues #3, #17-#23; open MRs !8, !9, !11, !17; 11 merged MRs; 16 closed issues (read 2026-11-21).
  Links: `https://invent.kde.org/utilities/kwi/-/work_items/N`, `https://invent.kde.org/utilities/kwi/-/merge_requests/N`.
- Ghostty: https://ghostty.org/docs/features (fetched). Kitty: https://sw.kovidgoyal.net/kitty/overview/ (fetched). Konsole: https://docs.kde.org/stable_kf6/en/konsole/konsole/index.html (fetched, the TOC only names sections) plus the Konsole source notes already in `packaging/kwi-normandy-git/README.md`.
- "unverified" = from my general knowledge or not provable from the source I read. Konsole/Ghostty/Kitty cells are mostly from general knowledge unless a link is given; treat them as "believed true", not tested.
- Important caveat: Kwi is 1 day past its first release, with 2 weeks of history. The issue tracker is the only roadmap (no TODO/ROADMAP file exists in the repo; `README.md` lists none).
- I wrote one scratch file by mistake: `scratch/kwi-issues-open.json` (raw API dump, 14 KB). Safe to delete: `rm scratch/kwi-issues-open.json` (run from the project dir; regenerable).

Legend: Y = yes, P = partial, N = no, ? = unverified.

## 1. Rendering and fonts

| Item | Kwi upstream (evidence) | Konsole | Ghostty | Kitty | Planned upstream |
|---|---|---|---|---|---|
| GPU renderer | Y, Qt Quick scene graph, glyph atlas, own shader (`libs/ghostty-qt-quick/src/shaders/terminal.frag`) | N (QPainter, CPU) | Y (Metal/OpenGL) | Y (OpenGL) | n/a |
| Font family/size, system font | Y (`UseSystemFont`, `FontFamily`, `FontPointSize` in kcfg) | Y | Y | Y | n/a |
| Font weight/named style | N upstream (we added `FontStyle`) | Y | Y | Y | #21 "Advanced typography options" (empty body: "E.g. font options") https://invent.kde.org/utilities/kwi/-/work_items/21 |
| Ligatures | Y, via Qt shaping, `GridShaper.cpp` handles split ligatures; no on/off switch in kcfg | P (no; Konsole does not shape ligatures, unverified) | Y, per-font feature toggles (Ghostty docs) | Y | #21 (font options) |
| Font features (`calt`, `ss01`...) | N (no setting) | N | Y | Y | #21 |
| Fallback fonts / emoji | Y ("Honor monospace font fallback rules", 658001d; fallback glyphs kept in cells, fe1dd2b) | Y | Y | Y | n/a |
| Nerd Font icon fitting | Y (c588996) | ? | Y | Y | n/a |
| Box-drawing/Powerline procedural glyphs | Y (`Symbols.cpp`, several commits) | Y (own box drawing) | Y | Y | n/a |
| Underline styles (curly, dotted) | Y (ca3b48a, 7d8b9ce) | Y (curly, unverified) | Y | Y | n/a |
| Subpixel/greyscale AA | Y (`GlyphImage::Format::Subpixel`, TerminalNode.cpp) | Y | Y | partial | n/a |
| Fractional scale / HiDPI | Y (several fixes 4847fe3, bd505b7) | Y | Y | Y | n/a |
| Grapheme clustering | Y, enabled in `Terminal.cpp` (mode 2027 default) | P | Y | Y | n/a |
| RTL/BiDi | N | P (Konsole has "Complex text layout" section in its docs) | N (docs: only LTR) | N | #23 "RTL/BiDi support" (empty body) https://invent.kde.org/utilities/kwi/-/work_items/23 |
| Line-height / cell-size adjust | N | Y (line spacing) | Y | Y | not planned (no issue) |
| Custom shaders | N | N | Y (custom shaders; not on the features page I fetched, unverified) | N (background image only, unverified) | not planned |

## 2. Colours, themes, transparency

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| Colour schemes | Y: 14 stock Konsole-format `.colorscheme` files (`libs/kwi-terminal/data/color-schemes/`, incl. Breeze, DarkPastels, Solarized) + editor (`ColorSchemeEditor.qml`), imports Konsole schemes | Y | Y hundreds of built-in themes, auto dark/light | Y (theme kitten) | n/a |
| System colours / follow Plasma | Y (`ColorScheme=system` default) | Y | N | N | n/a |
| Window colour scheme (UI) | Y (74ea353 "window color scheme selection", `WindowColorSchemes.cpp`) | Y | n/a | n/a | n/a |
| Background opacity | Y (`BackgroundOpacity`, slider; also applied to scrollbar 1c12eb1) | Y | Y | Y | n/a |
| Background blur | Y (`BackgroundBlur`, `KWindowEffects::enableBlurBehind`, `WindowManager.cpp:70`) | Y | Y | Y (on KDE) | n/a |
| Background image / wallpaper | N upstream (ours) | Y (scheme `Wallpaper=`) | N (unverified) | Y (`background_image`) | none |
| Bold = bright / faint colours | P (bold only recolours default fg; faint = halved alpha; ours fixes) | Y (Intense/Faint entries) | Y | Y | none |
| 24-bit colour | Y (`COLORTERM=truecolor`, `ProcessLaunch.cpp:28`) | Y | Y | Y | n/a |
| OSC 10/11/4 colour set/query, OSC 2031 dark/light notify | Y via libghostty; 2031 answered (`Terminal.cpp:872,1102`) | P (OSC 4/10/11 yes; 2031 no, unverified) | Y | Y (2031 no, unverified) | n/a |
| Cell-bg cursor colour | Y (f054583 "Use cell background color for cursor") | Y | Y | Y | n/a |
| Custom cursor colour | N | Y | Y | Y | MR !8 "Add a custom cursor color setting" (open) https://invent.kde.org/utilities/kwi/-/merge_requests/8 |

## 3. Cursor

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| Shape block/beam/underline | Y (`CursorStyle` string) | Y | Y | Y | n/a |
| Blink | Y (`CursorBlinking`, default false) | Y | Y | Y | n/a |
| Animated cursor (smear) | N upstream (ours; Konsole's animated cursor) | Y | N (not documented, unverified) | Y (trail effect, unverified) | none |
| Unfocused hollow block | ? (our patch 0009 touches the unfocused block, so something exists) | Y | Y | Y | n/a |
| Custom colour | see above | Y | Y | Y | MR !8 |

## 4. Tabs, splits, windows

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| Tabs | Y (`TerminalTabs.qml`; new/close/rename, move left/right, last-used Ctrl+Tab, Alt+1..9, Ctrl+Shift+O tab search, wheel switching, spring-load on drag-over 800 ms) | Y | Y | Y | n/a |
| Tab bar position top/bottom, auto-hide | Y (`TabBarPosition`, `AutoHideTabBar`; hide only for single tab c427e7b) | Y (top/bottom) | Y | Y | n/a |
| Tab activity/silence monitor | Y (`monitor_activity`, `monitor_silence`, `SilenceSeconds`) | Y | N | N | n/a |
| Tab status icons, progress (OSC 9;4) | Y (`ShowTabStatusIcons`, `Session::progressState`) | P (unverified) | Y | N | n/a |
| Split panes/views | N | Y | Y | Y (layouts) | #18 "Split Panes / Views" - tree semantics, per-pane header, DnD with drop zones, detach/merge, keyboard, scripting from within terminal https://invent.kde.org/utilities/kwi/-/work_items/18 |
| Drag tab out (tear-off) | P: "Detach Tab" action (`detach_tab`, no shortcut) and merge back; no mouse tear-off | Y (drag tab out) | Y | N (unverified) | #19 and closed dup #12 https://invent.kde.org/utilities/kwi/-/work_items/19 |
| Multiple windows | Y (`new_window`, shared QML engine ceed03f) | Y | Y | Y (OS windows) | n/a |
| Fullscreen, initial window size | Y (`fullscreen`, `UseCustomWindowSize`, `WindowColumns/Rows`) | Y | Y | Y | n/a |
| Session save/restore | N | P (Konsole restores via KDE session, unverified) | P (macOS, unverified) | Y (sessions files) | #22 "Session saving/restore support" (empty body) https://invent.kde.org/utilities/kwi/-/work_items/22 |
| Quick/drop-down terminal | N (only `Ctrl+Alt+T` global shortcut, !10) | N (Yakuake is separate) | macOS only (docs) | Y (quick-access-terminal kitten, unverified) | none |
| Keep crashed session open | Y (d7a3ac7 "Keep crashed sessions open") | ? | ? | ? | n/a |
| Single-instance D-Bus | Y (`KDBusService::Unique`, `main.cpp`; `--new-tab`, `--workdir`, `-e`, `--hold`, `-T`, `--preset`, `--fullscreen`) | Y (own D-Bus API: Konsole sessions/windows scriptable) | N | Y (remote control) | n/a |
| D-Bus scripting of sessions | N (only `activateRequested`) | Y | N | Y | none; #18 mentions "script it from within the terminal" for splits only |

## 5. Scrollback and search

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| Scrollback | Y, default unlimited (`ScrollbackLines=-1`) | Y (unlimited mode) | Y (byte-limited) | Y (lines) | n/a |
| Scroll shortcuts | Y (Shift+Up/Down/PgUp/PgDn, configurable) | Y | Y | Y | n/a |
| Clear scrollback / reset | Y (`clear_history`, `reset_terminal` Ctrl+Shift+K) | Y | Y | Y | n/a |
| Search | Y (`TerminalSearch`, libghostty search; async with status "N matches", themed feedback; next/prev) | Y (case, regex, highlight all) | Y (search added recently, unverified) | Y (scrollback in pager only) | none |
| Search options (regex, case, whole word) | N (only a needle is set, `ghostty-qt/src/Search.cpp:52`) | Y | ? | ? | none |
| Previous/next prompt jump | Y (`previous_prompt`, `next_prompt`; needs OSC 133) | Y (semantic integration) | Y | Y | n/a |
| Save output to file | Y (`save_output`, `OutputSaveJob`) | Y | N | Y (pager/ launch) | n/a |
| Open scrollback in editor/pager | N | N | N | Y (`show_scrollback`) | none |
| Copy last command output | Y (`copy_command_output`, needs OSC 133) | N (unverified) | N | Y (last_cmd_output) | n/a |

## 6. Selection and clipboard

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| Word/line selection, shift-click extend | Y (c5c6e9b; gesture engine from libghostty) | Y | Y | Y | n/a |
| Rectangular selection | Y (Ctrl+Alt+drag, `TerminalView.cpp:1693`) | Y | Y | Y | n/a |
| Keyboard selection mode | Y (`selection_mode` Ctrl+Shift+D) | N (unverified) | N | Y (hints, no vi mode) | n/a |
| Copy on select | Y (`CopyOnSelect`, default off) | Y | Y | Y | n/a |
| Middle-click paste | Y: pastes PRIMARY selection (fixed behaviour; ours adds clipboard variant) | Y, configurable | Y | Y | none |
| Multi-line paste confirm | Y (`ConfirmMultilinePaste`) | Y (huge-text warning) | Y | Y | n/a |
| Bracketed paste | Y (`Mode::BracketedPaste`) | Y | Y | Y | n/a |
| OSC 52 clipboard write | Y (`Terminal.cpp:922`, `Session.cpp:57`, no prompt) | P (needs enabling, unverified) | Y (ask/allow/deny) | Y | n/a |
| OSC 52 clipboard read | N (no read callback in `Terminal.cpp`, unverified: could be inside libghostty) | N | Y (config) | Y | none |
| Drag text/files in | Y (`dropEvent`, URL paste; window-level DropArea in `Main.qml:951`) | Y | Y | Y | n/a |
| Drag selection out as text | Y (`copyDrag`, `TerminalView.cpp:72`) | Y | ? | ? | n/a |

## 7. Links and hints

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| URL detection, Ctrl+click | Y (`RequireCtrlForLinks`, robust detector 848c45c + tests) | Y | Y | Y | n/a |
| OSC 8 hyperlinks | Y (`Terminal.cpp:1625` `ghostty_grid_ref_hyperlink_uri`) | Y | Y | Y | n/a |
| File path detection and open | Y (absolute, `~/`, relative-if-exists; 6e1ced1) | Y (Konsole "UnderlineFiles") | Y | Y | n/a |
| Open via KIO (default app) | Y (`KIO::OpenUrlJob`, `DesktopIntegration.cpp:267`) | Y | N (xdg-open) | N | n/a |
| Link menu: copy/open/web shortcuts | Y (`Main.qml:1423`, `KUriFilterSearchProviderActions`) | Y | N | N | n/a |
| Hover decoration and link tooltip | Y (0a56b5e; tooltip removed e51eb56) | Y | Y | Y | #4 (closed) tooltip improvement |
| Keyboard "open link" chooser | Y (`open_link_chooser`) | N | N | Y (hints kitten) | n/a |
| Numbered URL hints on Ctrl (Konsole's `UrlHintsModifiers`) | N (not feasible in a small patch, per our README) | Y | N | Y (hints kitten) | none |
| "Open current directory" | Y (`open_directory`) | Y | N | N | n/a |

## 8. Shell integration and prompts

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| OSC 133 semantic prompts parsed | Y (libghostty cell semantic content; `Terminal.cpp:1593`) | Y | Y | Y | n/a |
| Auto-injected shell integration scripts | N (no injection: grep for ZDOTDIR/BASH_ENV finds only tests; docs say "Requires prompt markers from shell integration", `Session.h:474`) | N (user sources script; Konsole 22+ ships none by default, unverified) | Y (auto for bash/zsh/fish/elvish) | Y (auto) | none |
| Click-in-prompt moves cursor | N upstream (ours: `SemanticInputClick`) | Y | Y (alt-click, unverified) | Y (unverified) | none |
| cwd tracking (OSC 7) | Y (`workingDirectoryChanged`; also reads /proc via process scripts) | Y | Y | Y | n/a |
| Title: foreground process, SSH host | Y (`TitleFormat`, `SshMetadataResolver`; "Preserve SSH aliases" 16119e0) | Y | Y | Y | n/a |
| Confirm close when command running | Y (`ConfirmCloseRunning`, `RunningCommandCheck.cpp`) | Y | Y | Y | n/a |
| systemd scope per session | Y (eb385cd, memory pressure monitoring 96195bf) | N | N | N | n/a |
| Container/Flatpak host awareness | Y (flatpak host process helpers `libs/kwi-terminal/data/process/*.sh`) | Y ("Container awareness" in docs) | N | N | MR !9 "New shell container support" (open, by mcxian) https://invent.kde.org/utilities/kwi/-/merge_requests/9 |

## 9. Protocols (graphics, keyboard, OSC)

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| Kitty graphics protocol | Y (rendered: placements, layers below/above text, animation tick, Unicode placeholders; `Terminal.cpp:385-715`, `TerminalNode.cpp:923`). Limits: direct transmission only - file/temp-file/shared-memory media denied (`Terminal.cpp:954-956`), 64 MiB storage cap | N (Sixel only; Konsole has no Kitty graphics, unverified, check) | Y (docs) | Y (origin) | n/a |
| Sixel | ? (no reference found in the source I grepped) | Y (Sixel since 22.x, unverified) | N (unverified) | N | none |
| Kitty keyboard protocol | Y via libghostty key encoder (`ghostty_key_encoder_*` `Terminal.cpp:1704`; release-event handling `TerminalView.cpp:1467`) | N | Y (docs) | Y (origin) | n/a |
| Synchronized output (mode 2026) | Y (`Mode::SynchronizedOutput`, 150 ms hold timer, `Terminal.cpp:261`) | N | Y | Y | n/a |
| Advertise capabilities via terminfo | N: `TERM=xterm-256color`; apps are not told about sync updates etc. (`ProcessLaunch.cpp:27`) | xterm-256color | xterm-ghostty | xterm-kitty | #17 https://invent.kde.org/utilities/kwi/-/work_items/17 + MR !17 (draft, adds terminfo + flatpak) https://invent.kde.org/utilities/kwi/-/merge_requests/17 |
| Mouse reporting (SGR, wheel, 11 buttons) | Y (`GhosttyMouseEncoder`) | Y | Y | Y | n/a |
| Mouse cursor shapes (OSC 22) | Y (`Terminal.cpp:1869`) | N | Y | Y | n/a |
| Bracketed paste, focus events | Y | Y | Y | Y | n/a |
| Desktop notification (OSC 9/777, 99?) | Y (OSC 9/777 via callback `Terminal.cpp:840`, KNotifications; OSC 99 unverified) | Y (some) | Y | Y (OSC 99 origin) | n/a |
| Progress bar (OSC 9;4) | Y | N (unverified) | Y | N | n/a |
| Bell | P: visual + notification when unfocused; no audible beep | Y (4 modes) | Y | Y | none |
| Glyph protocol / DA queries | glyph queries disabled by design (`Terminal.cpp:950`); DA reports VT220 | VT102+ | VT-ish | ? | n/a |
| Remote control API (kitten @) | N | P (D-Bus, `konsoleprofile`) | N | Y | none |

## 10. Profiles and settings

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| Config model | KConfig `kwiterminalrc` (kcfg above) + Settings dialog (Appearance, Behavior, Keyboard, Presets) + shortcut editor | Many profiles, each with 80+ keys | text config, reload | text config, reload | n/a |
| Profiles | P: "launch presets" (command, directory mode, env?, `TerminalPresets`, `--preset`, one default) - only the launch parameters; appearance is global | Y (appearance + behaviour per profile, per tab) | N (one config) | N (sessions) | none |
| Per-tab appearance | N (settings global; zoom per session) | Y | N | Y (via remote control) | none |
| Configurable shortcuts | Y (Kirigami ActionCollectionManager, `KeyboardSettings.qml`) | Y | Y | Y | #3 duplication of action defs (cleanup) |
| Konsole key bindings compat | P (many Konsole defaults copied: !5, 483d718, a465ed0) | native | N | N | n/a |
| Title format variables | Y (`TitleFormat`, `RemoteTitleFormat`, `WindowTitleFromApplication`) | Y | Y | Y | n/a |
| Environment: TERM, COLORTERM, TERM_PROGRAM | Y (xterm-256color, truecolor, kwi) | Y | Y | Y | #17 |
| Import Konsole colour schemes | Y (same file format; ids like `konsole:DarkPastels.colorscheme`) | native | N | N | n/a |
| Import Konsole profiles | N | native | N | N | none |
| Scriptable/bookmarks/SSH manager | N | Y (bookmarks, SSH manager plugin, unverified) | N | Y (ssh kitten) | none |
| Triggers/ regex actions | N | N | N | Y (kitty `watchers`, unverified) | none |
| Default terminal KPart | Y (KPart plugin `src/kpart/`, used in Dolphin-style embedding) | Y | N | N | #20 stable API to pick the default terminal's KPart https://invent.kde.org/utilities/kwi/-/work_items/20 |

## 11. KDE integration

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| KPart for Dolphin/Kate terminal panel | Y (`src/kpart/Part.cpp`, `kwipart.json.in`) | Y | N | N | #20 |
| Dolphin "Open Terminal Here" | Y (via `--workdir`; bug #16 fixed 2026-11-15) | Y | n/a | n/a | n/a |
| KIO URL opening | Y (`KIO::OpenUrlJob`) | Y | N | N | n/a |
| Web shortcuts in context menu | Y (`WebShortcutModel`, `kcmshell6 webshortcuts`) | Y | N | N | n/a |
| Global menu | Y (ca2fdea) | Y | N | N | n/a |
| KGlobalAccel / `Ctrl+Alt+T` | Y (`X-KDE-Shortcuts=Ctrl+Alt+T` in `.desktop`, !10) | Y | N | N | n/a |
| Notifications (KNotifications, notifyrc) | Y (`data/kwi.notifyrc`, bell/finish/activity events) | Y | N | N | n/a |
| Desktop actions (New Window / New Tab) | Y (`org.kde.kwi.desktop.in`) | Y | n/a | n/a | n/a |
| Service menus ("Open in Konsole" on folders) | N (no service-menu file in tree) | Y (Dolphin service menu via KIO plugin, unverified) | N | N | none |
| Activities, Plasma session restore | N (no activity code found) | Y (unverified) | N | N | #22 (session restore) |
| Kirigami/Union styling, KDE colour schemes | Y (Union, Kirigami; union tab-close variants) | Y (QtWidgets) | N | N | n/a |
| Flatpak, Flathub, nightly | Y (`.flatpak-manifest.json`, README) | Y | N | N | n/a |
| Embeddable QML component | Y (`org.kde.kwi.terminal` QML module, LGPL) | N | libghostty C lib | N | n/a |
| Touch / virtual keyboard | Y (5bc03c4) | P | N | N | n/a |

## 12. Accessibility, input

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| Screen-reader (AT-SPI/Orca) | Y (`TerminalAccessible.cpp`, tests, Orca fix e5726ff) | P (limited, unverified) | N (unverified) | N | n/a |
| IME / pre-edit | Y (`PreeditLayout.cpp`, `imetest.cpp`) | Y | Y | Y | n/a |
| Read-only terminal | Y (`read_only` action) | Y | N | N | n/a |
| Keyboard-only selection | Y (`selection_mode`) | N | N | P | n/a |

## 13. Performance

| Item | Kwi upstream | Konsole | Ghostty | Kitty | Planned |
|---|---|---|---|---|---|
| GPU, glyph atlas, damage tracking | Y (`TerminalNode.cpp`; recent commits "Reduce repeated glyph and color work during redraws" 352a3c1, "Reduce allocations in frame capture", "Reduce copying when pasting") | CPU raster | Y | Y | ongoing |
| Resize coalescing | Y (efeb9b2) | ? | Y | Y | n/a |
| Flicker with redraw-heavy CLIs | P: open reports - #8 (closed) flatpak progress flicker, also on Kitty; #14 key input with Zellij 0.44.1 wrong https://invent.kde.org/utilities/kwi/-/work_items/14 (closed; fixed by updating Zellij) | n/a | n/a | n/a | MR !11 "visible hint for size change" (draft) |
| Engine | libghostty-vt 1.0.1 (Zig, built by Flatpak/AUR; Arch has no package) - risk raised in closed #2 | own | libghostty | own | n/a |

## Our fork adds (NOT upstream; `packaging/kwi-normandy-git/`)

Source: `packaging/kwi-normandy-git/README.md`, patches 0001-0011. Excluded from every count above.

| Patch | Adds |
|---|---|
| 0001 | Terminal wallpaper (`WallpaperPath`, opacity, fill mode, anchor) |
| 0002 | `FontStyle` (named face like Medium) |
| 0003 | Text badge (`BadgeText`, font, size, colour, transparency, text-only) |
| 0004 | `TabColor` |
| 0005 | `MiddleClickPastesClipboard` |
| 0006 | `SemanticInputClick` |
| 0007 | tests for 0005/0006 |
| 0008 | `AnimatingCursor` (Konsole's cursor smear) |
| 0009 | `KonsoleCursorWidth` |
| 0010 | Scrollbar strip filled with wallpaper and scheme colour |
| 0011 | `KonsoleIntensity` (bold/faint scheme colours) |

## Kwi can't do yet that you use in Konsole (from `Profile 1.profile`, read-only)

Your profile keys and what stock Kwi does:

1. Wallpaper (`Wallpaper=` in DarkPastels scheme): not upstream; ours (0001, 0010). No issue upstream.
2. Badge `N7` (`BadgeEnabled/Text/FontFamily/TextOnly`): not upstream; ours (0003).
3. Animated cursor (`AnimatingCursorEnabled`): not upstream; ours (0008, 0009).
4. Font weight 500 + style Medium: not upstream (no weight/style key); ours (0002). Upstream: #21 "Advanced typography options" (open, no detail).
5. `SemanticInputClick`: not upstream; ours (0006).
6. `MiddleClickPasteMode=1`: upstream fixed to PRIMARY; ours (0005).
7. Bold/faint scheme colours: not upstream; ours (0011).
8. `UrlHintsModifiers` / `LineNumbers` (Ctrl numbers every URL): N, no issue; not implemented even in our fork (judged not feasible in a small patch).
9. `Command=/bin/bash` per profile: P - Kwi has launch presets (`--preset`, `DefaultPreset`), not full profiles.
10. `ColorScheme=DarkPastels` bare name: P - ids differ (`konsole:DarkPastels.colorscheme`), a bare name silently falls back to the desktop palette (our README).
11. `BellMode=0` (audible beep): P - visual + notification only.
12. `HistoryMode=2`, `AutoCopySelectedText`, `UnderlineFiles`, `DimWhenInactive=false`, `AntiAliasFonts`, `CursorShape`/blink: Y upstream (see tables).
13. konsolerc `FocusFollowsMouse` between splits: N, Kwi has no splits (#18).
14. Not in your profile but you will notice: search options (regex/case) N, no D-Bus scripting N, per-tab profile appearance N, no session restore N (#22), bookmarks/SSH manager N.

## Planned / in progress upstream (the issue tracker is the only roadmap)

| Item | Status | Link |
|---|---|---|
| Split panes/views (trees, headers, DnD, detach/merge, keyboard, scripting) | open issue, no MR yet | https://invent.kde.org/utilities/kwi/-/work_items/18 |
| Tab tear-off by mouse (Detach action + merge already exist) | open issue | https://invent.kde.org/utilities/kwi/-/work_items/19 |
| Session saving/restore | open issue, empty body | https://invent.kde.org/utilities/kwi/-/work_items/22 |
| RTL/BiDi | open issue, empty body | https://invent.kde.org/utilities/kwi/-/work_items/23 |
| Advanced typography / font options | open issue, empty body | https://invent.kde.org/utilities/kwi/-/work_items/21 |
| Own terminfo entry (so apps learn sync updates etc.), later upstream into ncurses | open issue + draft MR | https://invent.kde.org/utilities/kwi/-/work_items/17 , https://invent.kde.org/utilities/kwi/-/merge_requests/17 |
| Upstream a stable way to choose the default terminal KPart (prototype exists) | open issue | https://invent.kde.org/utilities/kwi/-/work_items/20 |
| Custom cursor colour setting | open MR by jdotinc | https://invent.kde.org/utilities/kwi/-/merge_requests/8 |
| Shell container support | open MR by mcxian | https://invent.kde.org/utilities/kwi/-/merge_requests/9 |
| Visible hint when terminal size changes | draft MR by olib | https://invent.kde.org/utilities/kwi/-/merge_requests/11 |
| Dedupe ActionDefinitions.qml / Part.cpp | open cleanup issue | https://invent.kde.org/utilities/kwi/-/work_items/3 |
| KDE Review (incubation checklist) | closed #10 (2026-11-19) | https://invent.kde.org/utilities/kwi/-/work_items/10 |

Cadence: 11 merged MRs and ~170 commits in 3 weeks; the maintainer (Eike Hein) commits daily. The closed issues show quick fixes (tab bar, hide-for-single-tab, Dolphin cwd bug, search on tab switch).

## Not planned / unknown

- No issue or MR (so "unknown", not "refused"): wallpaper/background image, animated cursor, badges, URL hints, search regex/case, ligature toggle and font features, bell beep modes, per-profile appearance, Konsole profile import, D-Bus/remote-control API, bookmarks/SSH manager, service menus, Sixel, OSC 52 read, auto shell-integration injection, custom shaders, quick/drop-down terminal.
- Explicitly rejected/closed: closed #2 (ghostty written in Zig is a risk) - content of replies not read, unverified whether maintainers answered; #1 (name collides with KWin) - closed.
- Engine-inherited, so not Kwi's to plan: kitty graphics/keyboard protocols, OSC 8/52/133, sync output are libghostty-vt features that Kwi wires up in `libs/ghostty-qt/src/Terminal.cpp`.

## Where Kwi is already ahead of Konsole (believed, verify before relying on it)

- Kitty graphics protocol rendering (Unicode placeholders, animations), kitty keyboard protocol, synchronized output, grapheme clustering, OSC 9;4 progress shown on tab, colour-scheme change notifications.
- GPU rendering with Qt Quick; Nerd Font icon fitting and procedural box/Powerline glyphs.
- Per-session systemd scopes, ssh-host-aware titles, crashed sessions stay open.
- Embeddable `org.kde.kwi.terminal` QML module and KPart.
- Detach tab and merge back; async search with match count.

## Unverified items to check if you rely on them

OSC 52 read; Sixel support; Konsole's Kitty-graphics support; ghostty search/shaders; whether Konsole shows OSC 9;4 progress; Kwi's hollow unfocused cursor; the exact set of Konsole service menus; kitty's quick-access terminal. Konsole/Ghostty/Kitty cells beyond the fetched feature pages are from general knowledge.
