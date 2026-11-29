// Loaded and unloaded at runtime by normandy-launcher itself (org.kde.kwin.Scripting loadScript / unloadScript, as
// tab-indicator/kwin-script/watch.js is); never installed into KWin's script folders.
//
// Two jobs: (1) where the panels are (below), (2) when another window appears or takes over (`dismiss`, further down).
// First, what (1) does: it tells the launcher where the panels are. The launcher's surface covers the whole output (it is above the
// panels), and it closes on a click outside its sheet; so that a click on a panel reaches the panel, the launcher cuts the
// panels' rectangles out of its input region. KWin is the one place that knows them exactly (Plasma's panels are `dock`
// windows; layer-shell surfaces, the launcher's own included, are not, checked on this machine).
//
// One-way push, like watch.js: KWin scripts can call D-Bus but nothing can call into them. Whenever a panel appears,
// moves, changes size or output, or goes away, the full list is sent as a string to SetPanels on the launcher's Control
// interface (launcher/src/lib.rs CONTROL_XML), but only when it differs from what was sent last. With the launcher not
// running the call just fails.

const SERVICE = "io.github.terminus_star.NormandyLauncher";
const PATH = "/io/github/terminus_star/NormandyLauncher/Control";
const IFACE = "io.github.terminus_star.NormandyLauncher.Control";

// ASCII Unit / Record Separators (fields in a record, records), as in watch.js: no escaping needed for numbers and a
// connector name.
const US = "\u001F";
const RS = "\u001E";

// windowRemoved fires while the window is still in workspace.windowList() (watch.js found the same): its id goes here
// and the next push leaves it out. internalIds are never reused.
var removedIds = {};
var lastPayload = null;

function pushPanels() {
    var all = workspace.windowList();
    var records = [];
    for (var i = 0; i < all.length; i++) {
        var w = all[i];
        if (!w.dock || removedIds[w.internalId] || !w.output) continue;
        var g = w.frameGeometry;
        // global logical coordinates; the launcher subtracts its own output's origin
        records.push([w.output.name, Math.round(g.x), Math.round(g.y), Math.round(g.width), Math.round(g.height)].join(US));
    }
    var payload = records.join(RS);
    if (payload === lastPayload) return;
    lastPayload = payload;
    print("panels.js: pushing " + records.length + " panel(s)");
    callDBus(SERVICE, PATH, IFACE, "SetPanels", payload, function () {});
}

function hookWindow(w) {
    if (!w.dock) return;
    w.frameGeometryChanged.connect(pushPanels);
    w.outputChanged.connect(pushPanels);
}

// Second job: tell the launcher that something else now draws or takes over (a screenshot tool, a window opened from its
// result, a panel's context menu), so it hides: the launcher is on the overlay layer, above all of those, and would
// cover them. Not for what is expected to appear beside it: the panels, tooltips, notifications and on-screen displays,
// the desktop, KWin's own OSDs (no process, no class), and our own surfaces (normandy-launcher, normandy-menu for its
// right-click menu, the HUD, the notification cards ...: KWin lists them as ordinary windows). The launcher ignores the
// call for a moment after it opens (`Running::dismiss`).
function shouldDismiss(w) {
    if (!w) return false;
    if (w.dock || w.tooltip || w.notification || w.criticalNotification || w.onScreenDisplay || w.desktopWindow || w.dndIcon) return false;
    var cls = String(w.resourceClass || "");
    if (cls.toLowerCase().indexOf("normandy") >= 0) return false;
    if (w.pid < 0 && !cls) return false;
    return true;
}

// A popup of plasmashell whose parent is a panel (its context menu, a tray or applet popup). KWin closes a popup when the
// launcher, the active window (it holds the keyboard), is unmapped (a probe: 0.5 ms after). Making the panel the active
// window first does not work: KWin refuses to activate a panel (tried: `activeWindow` stayed the launcher). So the launcher
// is parked (tiny, invisible, still mapped) until `PopupClosed`, which is sent when this popup is removed (`popupId`).
function isPanelPopup(w) {
    return String(w.resourceClass || "") === "plasmashell" && !!(w.popupWindow || w.popupMenu || w.menu || w.dropdownMenu || w.appletPopup)
        && !!w.transientFor && !!w.transientFor.dock;
}

var popupId = null;

function dismiss(w) {
    if (!shouldDismiss(w)) return;
    var popup = isPanelPopup(w);
    if (popup) popupId = String(w.internalId);
    callDBus(SERVICE, PATH, IFACE, "Dismiss", String(w.resourceClass || "?") + " " + String(w.caption || ""), popup, function () {});
}

// The launcher's own window appearing (every show) sends the list again, whether or not it changed. The first push, when
// this script loads, can reach the launcher before it is ready to take it, and "only when changed" would then never send
// it again: the launcher had no panels at the next show and took a click on a panel as its own (found 2026-11-29).
function launcherShown(w) {
    if (w && String(w.resourceClass || "").toLowerCase().indexOf("normandy-launcher") >= 0) {
        lastPayload = null;
        pushPanels();
    }
}

workspace.windowAdded.connect(function (w) {
    hookWindow(w);
    pushPanels();
    launcherShown(w);
    dismiss(w);
});
workspace.windowActivated.connect(function (w) {
    launcherShown(w);
    dismiss(w);
});
workspace.windowRemoved.connect(function (w) {
    removedIds[w.internalId] = true;
    pushPanels();
    if (popupId !== null && popupId === String(w.internalId)) {
        popupId = null;
        callDBus(SERVICE, PATH, IFACE, "PopupClosed", function () {});
    }
});

var initial =workspace.windowList();
for (var i = 0; i < initial.length; i++) {
    hookWindow(initial[i]);
}
pushPanels();
