# wm-tab-indicator

A full-width top bar, one per monitor, that shows one tab per real app window on that
monitor's current virtual desktop, with the focused one highlighted — an i3/sway-style
tab bar, minus the window management. It's only as tall as its text (16px). Click a tab
to activate that window. The tabs split the width left over by a reserved clock slot at
the top-right (2 windows = half each, 3 = a third each, ...). With 2+ windows a bar
reserves its own space like a normal panel, so maximized windows sit below it. With one
window or fewer it stays hidden — except for a 0.5s overlay when you switch to a desktop
that has exactly one window (on that monitor), shown WITHOUT reserving space so nothing
gets resized under it. Styled to match `mass-effect-hud` (same Slider font, blue/orange
palette), with a fallback font for Arabic and CJK window titles Slider can't render.

**KWin (Plasma 6, Wayland) only for now.**

## How it works

- The Rust binary owns a D-Bus service (`io.github.terminus_star.WmTabIndicatorService`) and draws one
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

## Build & run

```bash
sudo pacman -S rust gtk4 gtk4-layer-shell fontconfig noto-fonts noto-fonts-cjk noto-fonts-extra pkgconf   # Arch-family
cargo build --release
./target/release/wm-tab-indicator
```

Stop it with `kill` or Ctrl+C — SIGTERM/SIGINT are handled so the KWin script is
unloaded cleanly.

## Start menu entry

`wm-tab-indicator-toggle.sh` starts the indicator if it isn't running and stops it if it
is (it runs the already-built `target/release/wm-tab-indicator`, so build first).
`wm-tab-indicator.desktop` is a launcher for it; to get it in the start menu:

```bash
cp wm-tab-indicator.desktop ~/.local/share/applications/
```

The `Exec=` and `Icon=` paths in that file are absolute (`~/Projects/wm-tab-indicator/...`),
so edit them if the repo lives somewhere else.

## Known limitations

- KWin only. Hyprland/Sway would need their own backends (`hyprctl`, sway IPC).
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
