# normandy-tabbar

A full-width top bar, one per monitor, that shows one tab per real app window on that
monitor's current virtual desktop, with the focused one highlighted — an i3/sway-style
tab bar, minus the window management. It's only as tall as its text (16px). Click a tab
to activate that window. The tabs split the width left over by a reserved clock slot at
the top-right (2 windows = half each, 3 = a third each, ...). With 2+ windows a bar
reserves its own space like a normal panel, so maximized windows sit below it. With one
window or fewer it stays hidden — except for a 0.5s overlay when you switch to a desktop
that has exactly one window (on that monitor), or when Alt+Tab opens a switcher there, shown
WITHOUT reserving space so nothing gets resized under it. Styled to match `normandy-hud` (same Slider font, blue/orange
palette), with a fallback font for Arabic and CJK window titles Slider can't render.

**Backends: KWin (Plasma 6, Wayland) and Hyprland.** On Hyprland the bar is a *skin for hy3's
tab groups* (see "Hyprland (hy3)" below): it shows only for a tab group of two or more windows.

## How it works

- The Rust binary owns a D-Bus service (`io.github.terminus_star.NormandyTabbarService`) and draws one
  `gtk4-layer-shell` surface per real monitor (`Layer::Overlay`, anchored Top+Left+Right,
  no keyboard input, exclusive zone = the bar height), each bound to its own output via
  `set_monitor()`. It has to be `Overlay`, not `Top`: measured on KWin, a `Top` bar
  disappears when a window goes fullscreen, and only `Overlay` sits above fullscreen
  windows. Measured with a maximized Konsole: it starts at y=16 with the bar shown
  (KWin's MaximizeArea starts at y=16 too) and at y=0 without it.
- Each window is tagged with its own output connector name (KWin's `w.output.name`,
  confirmed to match GDK's `Monitor.connector()` exactly — both report "eDP-1" and
  "HDMI-A-1" for the same two outputs on this machine) and each bar only shows the
  windows whose tag matches its own monitor, so e.g. 2 windows on one screen and 1 on
  another (same virtual desktop) show as a 2-tab bar and a hidden bar, never a false
  3-tab merge. Each bar's persistent/flash/hidden state is independent, so one monitor
  can be a steady 2-tab bar while another briefly flashes or stays hidden.
- Clicking a tab activates that window by loading a tiny, single-purpose KWin script
  (the target window's id baked directly into its source, validated as a real KWin
  internalId shape first) that finds it and sets it active, then unloading that script —
  the same loadScript/run/unloadScript machinery watch.js itself is started and stopped
  with, just fired per click. This is the only viable channel: KWin scripts can't receive
  anything from outside once running (no signal subscription, no setTimeout to poll
  with — both confirmed empirically), so watch.js itself can't be turned into a
  bidirectional bridge.
- Once it owns its D-Bus name, the binary loads `kwin-script/watch.js` into KWin at
  runtime through `org.kde.kwin.Scripting` — nothing is installed into KWin's permanent
  scripts or enabled in System Settings — and unloads it on exit.
- The script listens for window add/remove/activate, desktop switches, per-window
  desktop/caption/output changes, recomputes the current desktop's windows (across every
  monitor) from scratch, and pushes them out with `callDBus()`. KWin scripts have no
  inbound RPC, so this is a one-way push.
- Wire format is ASCII unit/record separators (0x1F/0x1E) instead of JSON, so no
  string escaping and no serde dependency.
- "Real app window" = `normalWindow && !skipTaskbar && !skipSwitcher && !minimized`, and
  not an identity-less internal window (`pid < 0` with an empty class): KWin's own
  virtual-desktop-switch OSD passes every other check and appears on each switch, which
  used to make the bar flip to a persistent 2-tab bar for a moment and then vanish.
  (`normalWindow` alone is not enough: Plasma's own surfaces and layer-shell panels
  report `true`.)
- Which push gets marked as "just switched desktops" (the thing that decides whether a
  one-window desktop flashes or just quietly stays hidden) is worked out by the script
  comparing `workspace.currentDesktop.id` against what it was on the previous push, not
  by which signal happened to trigger the call. Confirmed necessary, not just tidier: the
  first push to observe a real switch's new window count reliably comes from some OTHER
  signal (almost certainly `windowActivated`, as KWin refocuses a window on the new
  desktop) firing before `currentDesktopChanged`'s own handler does — tagging only the
  exact push that signal fires produced a hide-then-flash flicker on every switch.
- A bar hides unconditionally (cancelling any pending flash) when its own monitor has a
  fullscreen window on the current desktop — checked ahead of persistent/flash/hidden,
  overriding all of them. This is the script's own job, not the compositor's: `Overlay`
  was chosen specifically so the bar stays above fullscreen windows (see above), so
  nothing hides it automatically the way `Layer::Top` would. The fullscreen check scans
  every window on the desktop, not just the ones that pass the "real app window" filter —
  a fullscreen game or video player commonly sets `skipTaskbar` once it goes fullscreen,
  which would otherwise hide it from the check entirely (backwards, since staying up over
  a fullscreen game is the one case this exists to prevent). Verified live: made Dolphin
  fullscreen via a KWin script while it and a second window were on the same monitor's
  persistent 2-tab bar — the bar vanished immediately, and reappeared immediately on
  exiting fullscreen.
- Tab captions are drawn one Unicode-script run at a time, each in whichever font
  actually has its glyphs (Slider for Latin, Noto Sans Arabic / Noto Sans CJK JP for
  everything else) — Cairo's toy font API used throughout this file picks one face for a
  whole string and doesn't fall back per-glyph, so without this a caption with Japanese
  or Arabic text renders as empty "tofu" boxes for anything Slider doesn't cover (seen
  directly on this machine's own live YouTube tab title). Bidi reordering and Arabic
  contextual shaping are NOT done (that needs Pango/HarfBuzz, not the toy API): Arabic
  renders with the right glyph shapes but in logical rather than visual order.

## Task switcher: Alt+Tab in the tab bar's order (KWin)

`kwin-switcher/io.github.terminus_star.normandy.tabbar/` is a KWin task-switcher package ("Normandy Tab Bar", Apache-2.0) with
**no pop-up**. KWin still runs Alt+Tab (keyboard grab, Tab / Shift+Tab, activation on Alt release); the package only
steers which window is selected, so that each step goes to the next / previous tab **of the screen in use**, left to
right, wrapping. While Alt is held, the tab bar highlights the tab that would be chosen, in place, in the active tab's
style (no strip, no space reserved). With the bar hidden (one window) nothing is highlighted; Alt+Tab there shows the
one-window flash described below instead.

While Alt is held, the bar on that output shows an **active background** instead of its flat one: with two or more
windows, its background cross-fades into the shell's tutorial band — a vertical gradient `tip_band` (#020d44) at the
top and bottom to `tip_glow` (#6379d6) in the middle, with a 1 px `tip_line` (#a5d7de) along the top and bottom edges
(`common/src/theme.rs`, so `theme.conf` can override them as the panel does). The bar's alpha stays 0.85, exactly as
before, so nothing behind it changes; the fade follows KDE's animation speed (`common/src/anim.rs`; factor 0 = instant).
With one window, holding Alt does nothing; Alt+Tab on a one-window desktop instead reuses the existing 500 ms flash
(`FLASH_MS`) when the switcher opens. KWin 6.8's `TabBoxHandlerPrivate::show()` (tabboxhandler.cpp) has no client-count
guard and creates/shows the package's root item unconditionally, so the package's `onVisibleChanged` runs with one
client too; this was read from the source, not tried with the layout selected. Not in use, the bar is flat exactly as
before.

Two sources drive it:

- the KWin switcher package calls `SetSwitching(output, true)` when its switcher appears and `false` when it closes;
- normandy-menu's Alt watcher publishes `ModifierChanged("alt", pressed)` on `io.github.terminus_star.NormandyMenu`
  (`menu/dbus/io.github.terminus_star.NormandyKeys.xml`), and the bar asks `GetPressed` once at start (D-Bus auto-start allowed).
  Alt is screen-independent: it applies to the bar on the output of the active window (the same output the bar's
  active tab and the switcher's `KWin.Workspace.activeScreen` use). Without normandy-menu, Alt-hold does nothing (one
  log line); `SetSwitching` still works. `active_on_alt = false` turns the Alt source off.

The background is drawn **inside the bar**, not by making the surface taller: gtk4-layer-shell 0.8 has no input-region
call, so a transparent margin below a taller surface would swallow clicks meant for the window underneath. The surface
stays 16 px, its exclusive zone stays the bar height, and a hidden bar (one window or fewer) draws nothing.
`SetSwitching(false)` clears the switcher source at once, and `active_timeout_ms` clears both sources when no call
arrives for that long (a switcher or Alt watcher that dies without its closing call cannot leave the bar on).

- **Install / select:** `bash scripts/install-tabbar-switcher.sh` installs it and prints, without running them, the
  commands to select it (`kwriteconfig6 --file kwinrc --group TabBox --key LayoutName io.github.terminus_star.normandy.tabbar`,
  then `qdbus6 org.kde.KWin /KWin reconfigure`) and to undo that (`... --key LayoutName --delete`). Only the primary
  switcher (`[TabBox]`, Alt+Tab) changes. The alternative switcher (`[TabBoxAlternative]`, Meta+Tab, KWin's Thumbnail
  Grid) is KWin's own: kwin_wayland draws it itself, so it keeps working without plasmashell.
- **Interface** (`dbus/io.github.terminus_star.NormandyTabbar.xml`, loaded by `src/lib.rs` with `include_str!`):
  `GetOrder(s output) -> as window_ids` (leftmost first; `""` = the active window's output), the signal
  `OrderChanged(s output, as window_ids)`, `SetPending(s window_id)` (`""` clears), and `SetSwitching(s output, b on)`
  (`""` = the active window's output; the bar on that output shows the active background while `on`, or the one-window
  flash when it has exactly one window; see above). Any other front end can use them the same way.
- **Which order and the active background** (`~/.config/normandy-shell/tabbar.conf`, read at start, rules in `src/switcher.rs`):

  | key | values (default first) | meaning |
  |---|---|---|
  | `switcher_order` | `auto`, `tabbar`, `panel` | `auto`: a Plasma panel's task order on a built-in screen (connector `eDP-*`, `LVDS-*`, `DSI-*`) while two or more outputs are connected, the tab bar's order everywhere else. `tabbar` / `panel`: always that one. |
  | `switcher_panel_screen` | `1` | Plasma screen index (`lastScreen` in the appletsrc) of the panel to follow; 1 is the laptop's role when docked (docs/plan-panels-tray.md, C2) |
  | `switcher_panel_edge` | `top`, `bottom`, `left`, `right` | the edge of that panel (the docked laptop has the top bar 473 and the right dock 515 on screen 1) |
  | `active_on_alt` | `true` | whether holding Alt alone may turn the active background on (the switcher always does); `false` leaves only `SetSwitching` |
  | `active_timeout_ms` | `30000` | safety clear for both sources: milliseconds with no call after which an `on` background clears itself; `0` = no timeout. The old name `glow_timeout_ms` is still accepted. |

  `glow_width` and `glow_intensity` were removed with the edge band: the active background is the whole bar, always at
  the bar's existing 0.85 alpha.

  The panel's order comes from the task service (`io.github.terminus_star.NormandyTasks`, common/src/tasks): a view with that
  panel's launchers and desktop / activity filters, read from `plasma-org.kde.plasma.desktop-appletsrc`, always filtered
  to the output in question. That is libtaskmanager's own order, as Plasma's icontasks shows it, except for tasks you
  dragged by hand (those positions live only inside plasmashell). In panel mode nothing is highlighted (the panel is
  Plasma's). No such panel in the appletsrc, or no task service: the tab bar's order is used. The task service is only
  asked when some output needs a panel order.
- **Window ids** are KWin's window uuid, `{8-4-4-4-12 hex}` in lower case, on every side: watch.js sends
  `internalId` (the bar's tab ids), the switcher model's `windowId` role is the same `internalId` (KWin's
  `ClientModel` `WIdRole`), and the task service's rows are `w:` + the same uuid (checked live on 2026-11-22 for the
  bar, `KWin.Workspace.activeWindow.internalId` inside KWin's QML engine, and the task service).
- **How the steering works** (`contents/ui/order.js`, tested by `bash scripts/test-tabbar-switcher.sh`): KWin's list
  is in recency order. When the switcher opens, the package reads the active window and screen
  (`KWin.Workspace.activeWindow` / `activeScreen`, the screen KWin opens the switcher on), works out how many steps
  KWin has already taken (Alt+Tab is one forward, Alt+Shift+Tab one back), and moves KWin's selection to the tab that
  many steps away in the bar's order. After that, each move KWin makes from that row (+1 or -1) becomes one step in the
  bar's order. Windows KWin lists but the order does not (other screens, other desktops, minimized windows the bar
  leaves out) are skipped. Fewer than two windows to follow (the bar shows 0 or 1 tab, or the tab bar is not
  running): KWin's own order, still invisible, so Alt+Tab never breaks. The package keeps a copy of each output's
  order from `OrderChanged`, so it does not wait for a reply when Alt+Tab is pressed.
- **Limits:**
  - KWin waits `DelayTime` (90 ms by default) before it shows a switcher, and only then does the package run. An
    Alt+Tab tap released sooner is decided by KWin alone, in its recency order. The install script prints
    `kwriteconfig6 --file kwinrc --group TabBox --key DelayTime 0` for that. Not tried: it is your setting to change.
  - The first Alt+Tab after KWin starts has no copy of the order yet. It steers only if the `GetOrder` reply arrives
    while Alt is still held.
  - Holding Tab down (key repeat) stops at the ends of KWin's own list, because KWin does not wrap on repeat.
  - If KWin moves the selection by itself (the selected window closes), the package stops steering for that Alt+Tab.
  - KWin keeps a switcher's QML loaded once it has used it. After `--upgrade`, the new code may only load after KWin
    restarts (log out and in). This is a guess from how its QML engine caches files; it was not tested.
  - Not tested live: an actual Alt+Tab with this layout selected (that needs your layout changed), so the step
    mapping inside KWin and reading `windowId` through the `Instantiator` delegates rest on KWin's source and the
    tests; `auto` with a real second screen. What was tested (2026-11-22): the pure rules (cargo and
    qmltestrunner); the D-Bus members with busctl; `main.qml` loading in kwin_wayland's own QML engine with its imports
    resolved (`org.kde.kwin`, `org.kde.plasma.workspace.dbus`); a three-id `OrderChanged` arriving there as three
    strings; and panel mode, with a scratch `XDG_CONFIG_HOME` (`switcher_order = panel`): `GetOrder eDP-1` gave the task
    service's windows with the pinned app first.

## Hyprland (hy3)

Started inside Hyprland (it finds `$HYPRLAND_INSTANCE_SIGNATURE`), the program uses
Hyprland's two IPC sockets instead of the KWin script (`src/hypr.rs`):

- hy3 has no IPC for its tab groups, so a group is inferred from `hyprctl clients`: the inactive
  tabs are windows with `hidden: 1` lying (at least 70 %) inside the one visible tab. The bar
  shows that group's windows as tabs (the visible one highlighted), only for two or more, with
  no one-window flash (the bar is for tab groups, not for every workspace). With several groups
  on a screen it shows the one holding the most recently focused window.
- A click focuses the tab's window over the command socket (`hl.dsp.focus`); hy3 makes a hidden
  tab visible when it is focused (measured).
- It hides on a screen with a real fullscreen window (`fullscreen: 2`; `1` is only maximized, and
  hy3 gives its visible tab that).
- hy3's own tab bars are made invisible with `hypr/hy3-skin.lua` (load it from your Hyprland config
  after hy3: `dofile(os.getenv("HOME") .. "/Projects/normandy-shell/tab-indicator/hypr/hy3-skin.lua")`).
- The D-Bus service also has `IsVisible() -> b` and a signal `VisibilityChanged(b)` ("is any bar
  showing"), which the normandy shell uses to hide its clock-only panel while this bar (which
  has its own clock) is up.

Tested in a nested Hyprland 0.57.1 with hy3 r473 and a second virtual output standing in for an
external display (`bash scripts/hy3-bar-test.sh` from the repo root, after `cargo build`; results in
`shots/hy3/`): a 3-tab group gives a bar on its own screen only, a 2-tab group on the second screen
gives a second bar, the tab-click call switches the active tab, a fullscreen window removes only its
own screen's bar, and the visibility signal fires once. **Not verified:** a real pointer click
(the click handler is the same code path as the tested `--hypr-activate` call), the KWin path after
the refactor (it compiles; run it on KDE to confirm), nested tab groups, and hy3 versions other than
r473.

## Build & run

```bash
sudo pacman -S rust gtk4 gtk4-layer-shell fontconfig noto-fonts noto-fonts-cjk noto-fonts-extra pkgconf   # Arch-family
cargo build --release
./target/release/normandy-tabbar
```

Stop it with `kill` or Ctrl+C — SIGTERM/SIGINT are handled so the KWin script is
unloaded cleanly.

## Start menu entry

`normandy-tabbar-toggle.sh` starts the indicator if it isn't running and stops it if it
is (it runs the already-built `target/release/normandy-tabbar`, so build first).
`normandy-tabbar.desktop` is a launcher for it; to get it in the start menu:

```bash
../scripts/install-desktop-entries.sh tab-indicator/normandy-tabbar.desktop
```

The script fills this clone's folder into the `Exec=` and `Icon=` paths (the file itself says
`~/Projects/normandy-shell/tab-indicator/...`, which a menu entry cannot expand). The same two paths are in any autostart entry
(`~/.config/autostart/wm-tab-indicator.desktop`) you made from it: if the bar silently never starts,
check that the `Exec=` path exists and that `target/release/normandy-tabbar` has been built (this is
exactly what broke it once: the entries pointed at the old standalone folder, which had no build).
`WM_TAB_DEBUG=1 target/release/normandy-tabbar` prints every window list the bar receives and
whether each bar is shown (a bar shows only with two or more windows on the desktop, on its screen).

## Known limitations

- KWin and Hyprland (hy3) only. Sway would need its own backend (sway IPC).
- If no monitor reports a connector name (hasn't happened on this machine's real
  session — both outputs did), it falls back to one bar on whichever output the
  compositor picks, showing every window regardless of monitor.
- At most one bar per connector is built, even if the monitor list ever reports the
  same connector twice (e.g. a transient duplicate entry around a hotplug/reconnect) —
  guarded explicitly rather than trusted, since a bug once seen on this machine showed
  two bars on the same physical monitor with no bar on the other. Not reproduced live
  (would need an actual hotplug to force the duplicate), so this is a defensive
  invariant rather than a confirmed root-cause fix: it guarantees the symptom can't
  happen at the monitor-list level, but if the original bug's actual cause was
  something else (e.g. two full process instances both surviving a D-Bus session
  restart, outside this guard's reach), it could still recur. Monitor hotplug:
  bars are now kept in sync with GDK's live monitor list (`sync_monitors`, run at startup
  and on every `items-changed`), so a monitor connected or disconnected after startup
  gains or loses its bar, and a new bar replays the last KWin push instead of waiting
  for the next window event. The app also holds itself open (`app.hold()`, kept in
  `Shell`): `sync_monitors` can destroy every bar before the fallback bar is built when
  all monitors are unplugged, and `GtkApplication` would otherwise quit with its last
  window. It compiles (`cargo build --release`), but has NOT been tested against a real
  hot-plug yet.
- Tabs are equal-width and truncate long titles with an ellipsis; with many windows
  they just get narrower (no minimum width, no scrolling). Tested with 2 and 3 windows.
- A bar hides entirely while its own monitor has a fullscreen window on the current
  desktop, and reappears as soon as nothing on that monitor is fullscreen anymore.
- The clock is only visible while its bar is (it isn't an always-on clock): a bar hides
  on desktops with one window or fewer (on its own monitor).
- Font fallback covers Arabic and CJK/Hangul only, and without real bidi/shaping for
  Arabic (see above) — other scripts needing a non-Slider font (e.g. Thai, Devanagari)
  will still show as tofu boxes.
- Virtual-desktop switching works (checked by hand, not in a scripted test).
- Minimized windows are excluded from the tab list.
