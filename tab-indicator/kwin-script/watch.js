// Loaded/unloaded at runtime by the Rust binary itself (via the org.kde.kwin.Scripting
// D-Bus interface's loadScript/unloadScript) — this file is never installed into KWin's
// permanent scripts directory or enabled through System Settings. That keeps the whole
// tool self-contained: no persistent KWin configuration to remember to undo.
//
// KWin scripts have no inbound RPC surface of their own (confirmed empirically: a
// loaded script's D-Bus object at /Scripting/ScriptN exposes only run()/stop(), nothing
// that reaches back into the script's variables or functions) — so this is a one-way
// push, not a request/response bridge. Every time something relevant changes, this
// recomputes the full window list for the current desktop from scratch and pushes it to
// the Rust binary's own D-Bus service via callDBus(), the one thing KWin scripts CAN do
// outbound. The Rust binary must already own that D-Bus name before this script runs a
// single push, or the very first call silently goes nowhere.

// SERVICE is deliberately NOT "io.github.terminus_star.NormandyTabbar" (the Rust binary's own
// application_id) — GTK's own Application machinery already owns that name for its
// single-instance handling, confirmed empirically when the Rust side's own
// bus_own_name lost that race. This must match DBUS_NAME in main.rs exactly.
const SERVICE = "io.github.terminus_star.NormandyTabbarService";
const PATH = "/io/github/terminus_star/NormandyTabbar";
const IFACE = "io.github.terminus_star.NormandyTabbar";

// The Normandy HUD also listens (see pushState). Its GTK application owns this bus name; the
// object below is registered on the same connection by the HUD (src/main.rs, `watch_kwin_windows`).
const HUD_SERVICE = "io.github.terminus_star.NormandyHud";
const HUD_PATH = "/io/github/terminus_star/NormandyHud/Windows";
const HUD_IFACE = "io.github.terminus_star.NormandyHud.Windows";

// The panel (panel/, a start/stop module also run as its own program) listens too, for its transparent mode.
// SHELL_SERVICE is the module's guard name (NormandyPanelService, not its GTK application id), owned by whichever copy runs.
const SHELL_SERVICE = "io.github.terminus_star.NormandyPanelService";
const SHELL_PATH = "/io/github/terminus_star/NormandyPanel/Windows";
const SHELL_IFACE = "io.github.terminus_star.NormandyPanel.Windows";

// Field separator within one window record, and record separator between windows —
// ASCII Unit/Record Separator (0x1F/0x1E) rather than JSON. Window captions can contain
// arbitrary text (quotes, unicode, anything), but essentially never these two control
// bytes, so this sidesteps string-escaping entirely instead of hand-rolling it — same
// "small self-controlled wire format beats a generic parser for a fixed schema"
// reasoning normandy-hud already uses for /proc parsing.
const US = "\u001F";
const RS = "\u001E";

// Same filter verified empirically against this machine's real 15-window session:
// normalWindow alone does NOT exclude this tool's own panels or Plasma's own popup
// surfaces (both report normalWindow=true) — skipTaskbar/skipSwitcher is what a real
// panel/indicator/dock actually sets, and did correctly exclude every non-app window
// observed (plasmashell surfaces, xwaylandvideobridge, and this tool's own future
// window once it exists).
//
// One more, found later: KWin's own desktop-switch OSD is an INTERNAL window that passes
// every check above (normalWindow=true, skipTaskbar=false, skipSwitcher=false) — it
// appears on every virtual-desktop switch, on all desktops, 392x189, and is what made
// the bar flip to a persistent 2-tab bar for a moment and then vanish. What gives it
// away is having no identity at all: pid == -1 (no client process) and an empty
// resourceClass. A real app always has one or the other, so both must be missing.
function isRealAppWindow(w) {
    if (w.pid < 0 && !w.resourceClass) return false;
    return w.normalWindow && !w.skipTaskbar && !w.skipSwitcher && !w.minimized;
}

// onAllDesktops windows report desktops.length === 0 (confirmed empirically) — checking
// onAllDesktops first and short-circuiting is required, not just tidy, since the
// fallback .some() over an empty array would otherwise silently read as "not on any
// desktop" for a window that's actually on all of them.
function isOnCurrentDesktop(w, currentId) {
    if (w.onAllDesktops) return true;
    return w.desktops && w.desktops.some(function (d) { return d.id === currentId; });
}

// windowRemoved fires while the doomed window is STILL in workspace.windowList() (with
// its caption already blanked) — confirmed empirically: closing kcalc left the bar
// showing a stale, text-less second tab and never hid, because the recompute still
// counted the dying window. windowRemoved hands us the window, so its id goes in this
// set and pushState() skips it from then on (including later captionChanged/
// desktopsChanged signals the dying window may still emit). internalIds are unique per
// window and never reused, so entries never need to be cleared.
var removedIds = {};

// `switched` marks the push the bar should treat as "just switched to a new virtual
// desktop" (so it flashes instead of hiding, on a one-window desktop). It is NOT simply
// "was this push triggered by the currentDesktopChanged signal" — confirmed empirically,
// switching from a 2-window desktop to a 1-window one, that the FIRST push to arrive
// after a real switch already has the correct new window count but comes from some OTHER
// signal (almost certainly windowActivated, as KWin refocuses a window on the new
// desktop) firing before currentDesktopChanged's own handler does. Tagging only the
// exact push that signal fires meant that first push took the hide branch, and the real
// "S" push arriving a moment later took the flash branch — a hide-then-flash flicker on
// every switch, not the clean flash-or-resize the tab count alone should produce.
// Comparing workspace.currentDesktop.id against what it was on the PREVIOUS push instead
// fixes this at the source: whichever push is first to observe the new id (no matter
// which signal drove it) correctly gets "S", and every push after it on that same
// desktop correctly does not, with no dependency on signal firing order at all.
var lastDesktopId = workspace.currentDesktop.id;

function pushState() {
    var currentId = workspace.currentDesktop.id;
    var switched = currentId !== lastDesktopId;
    lastDesktopId = currentId;

    var all = workspace.windowList();
    var records = [];
    // Which outputs currently have a fullscreen window on this desktop — checked
    // against EVERY window on the desktop, not just the ones that pass
    // isRealAppWindow below: a fullscreen game or video player commonly sets
    // skipTaskbar once it goes fullscreen, which would otherwise hide it from this
    // check entirely — exactly backwards, since staying up over a fullscreen game is
    // the one case this exists to prevent.
    var fullscreenOutputs = {};
    for (var i = 0; i < all.length; i++) {
        var w = all[i];
        if (removedIds[w.internalId]) continue;
        if (!isOnCurrentDesktop(w, currentId)) continue;
        // A minimized fullscreen window covers nothing (the HUD minimizes a key-paused mpv), so it does not count.
        if (w.fullScreen && !w.minimized && w.output) fullscreenOutputs[w.output.name] = true;
        if (!isRealAppWindow(w)) continue;
        // w.output.name is the connector string ("eDP-1", "HDMI-A-1", ...) — confirmed
        // empirically to match GDK's own Monitor.connector() exactly, which is how the
        // Rust side pairs each window up with the gtk4-layer-shell bar for that output.
        // 5th field (added for the wallpaper): maximized in both directions (KWin MaximizeMode 3 = MaximizeFull).
        records.push([w.internalId, w.caption, w.active ? "1" : "0", w.output.name, w.maximizeMode === 3 ? "1" : "0"].join(US));
    }
    var fsList = Object.keys(fullscreenOutputs).join(US);
    var payload = [switched ? "S" : "-", fsList].concat(records).join(RS);
    callDBus(SERVICE, PATH, IFACE, "UpdateWindows", payload, function () {
        // No-op: this is a fire-and-forget push, not a request/response call. The
        // callback only exists because callDBus requires one; there's nothing to do
        // with an empty reply.
    });
    // The same push goes to the Normandy HUD, which reads only the fullscreen-outputs
    // field: it keeps its media pop-up off a monitor where a fullscreen mpv is on the
    // CURRENT desktop. Fire-and-forget like the call above; when the HUD is not running the
    // call simply fails and nothing else happens.
    callDBus(HUD_SERVICE, HUD_PATH, HUD_IFACE, "UpdateWindows", payload, function () {});
    callDBus(SHELL_SERVICE, SHELL_PATH, SHELL_IFACE, "UpdateWindows", payload, function () {});
    // normandy-wallpaper (wallpaper/) pauses its video per output from this report; fails silently when it is not running.
    callDBus("io.github.terminus_star.NormandyWallpaper", "/io/github/terminus_star/NormandyWallpaper/Windows", "io.github.terminus_star.NormandyWallpaper.Windows", "UpdateWindows", payload, function () {});
    // normandy-notify (notify/dbus/io.github.terminus_star.NormandyNotify.xml, UpdateWindows) keeps its popups off a fullscreen output.
    // No .service file exists for the name, so the call cannot start anything; when it is absent the call just fails.
    callDBus("io.github.terminus_star.NormandyNotify", "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify", "UpdateWindows", payload, function () {});
    // Its do-not-disturb trigger is KDE's "the FOCUSED window is fullscreen" (global, not per output), which the
    // payload above cannot say (fullscreen skipTaskbar windows have no record), so it gets that one flag on its own.
    var aw = workspace.activeWindow;
    var focusedFullscreen = !!(aw && aw.fullScreen && !aw.minimized && !removedIds[aw.internalId]);
    callDBus("io.github.terminus_star.NormandyNotify", "/io/github/terminus_star/NormandyNotify", "io.github.terminus_star.NormandyNotify", "UpdateFocus", focusedFullscreen, function () {});
}

// windowAdded/windowRemoved/windowActivated/currentDesktopChanged cover the common
// cases; two more are hooked per-window (below, for windows that already exist at
// script-load time and for each new one as it's added):
// - desktopsChanged: a window MOVING to/from the current desktop without any of the
//   four events above firing (e.g. "move window to desktop" outside of activation).
// - captionChanged: NOT just for a window's title changing later (e.g. a browser tab
//   switch) — confirmed empirically necessary for the INITIAL push too. A freshly
//   opened window's caption is often still empty at the exact moment windowAdded
//   fires (observed directly: kcalc's tab showed blank text on first open, even
//   though workspace.windowList() moments later reported caption="KCalc" correctly —
//   the title gets set asynchronously, shortly after the window is added, not before).
// All of these connect straight to pushState now that it takes no argument and works
// out "switched" itself — the extra ignores-its-own-arguments wrapper this used to need
// (signals like windowActivated pass the window object, which would have been misread
// as a boolean under the old switched-parameter design) has nothing left to guard
// against.
function hookWindow(w) {
    w.desktopsChanged.connect(pushState);
    w.captionChanged.connect(pushState);
    // A window dragged to another monitor without a desktop switch or activation change —
    // same "confirmed present in the signal list" basis as the others above.
    w.outputChanged.connect(pushState);
    // Going fullscreen or leaving it — this is what the hide-for-fullscreen check in
    // pushState above reacts to; without this hook a game staying on the same output/
    // desktop the whole time (no add/remove/activate/switch) would never repush.
    w.fullScreenChanged.connect(pushState);
    // Minimizing or restoring a window changes both lists above (fullscreen check, isRealAppWindow).
    w.minimizedChanged.connect(pushState);
    // Maximizing or restoring (the wallpaper's "maximized" pause mode).
    w.maximizedChanged.connect(pushState);
}

workspace.windowAdded.connect(function (w) {
    hookWindow(w);
    pushState();
});
workspace.windowRemoved.connect(function (w) {
    removedIds[w.internalId] = true;
    pushState();
});
workspace.windowActivated.connect(pushState);
workspace.currentDesktopChanged.connect(pushState);

var initial = workspace.windowList();
for (var i = 0; i < initial.length; i++) {
    hookWindow(initial[i]);
}

// The top-right screen corner pops the HUD's media widget up (where the widget lies). KWin's own electric border:
// pushing the pointer into the corner fires the callback once, with KWin's activation delay and re-arm time, and the
// HUD decides what that means (nothing when it is not running or has no media widget). The number is KWin's
// ElectricBorder enum (0 top, 1 top-right, 2 right, 3 bottom-right, 4 bottom, 5 bottom-left, 6 left, 7 top-left),
// the same integers kwinrc's BorderActivate keys hold. The border belongs to this script until it is unloaded.
const TOP_RIGHT_BORDER = 1;
registerScreenEdge(TOP_RIGHT_BORDER, function () {
    callDBus(HUD_SERVICE, HUD_PATH, HUD_IFACE, "EdgeHover", function () {});
});

// Push once immediately on load so a freshly (re)started indicator has real state
// right away instead of waiting for the next window event.
pushState();
