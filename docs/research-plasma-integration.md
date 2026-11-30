# Plasma integration stage: plasmoids and a gridless desktop (2026-11-30)

The owner returned to plasmashell; this stage integrates our parts into Plasma and leaves the full takeover for later.
Tags: **M** measured here, **E** estimate (how is said), **R** read in source.

## 1. Does a plasmoid share RAM with plasmashell? (the spike)

**Spike** (`scratch/plasmoid-spike/`): the HUD's own clock bar drawing (`normandy_hud::spike_draw_clock_bar`, a hidden entry
point) built into a C library, shown by a C++ `QQuickPaintedItem` in a QML module, run offscreen with `qml6`.

- **Rendering works** (M): the item paints the HUD's clock bar pixel for pixel (`scratch/plasmoid-spike/qt/clock-grab.png`);
  Rust renders into Qt's `ARGB32_Premultiplied` buffer (cairo `ARgb32`, same layout), result 0.
- **GLib runs under Qt's loop** (M): a GLib timer added from Rust ticked 6 times in 3 s at 500 ms. Qt links GLib and
  plasmashell does not set `QT_NO_GLIB` (M), so our gio / D-Bus code would run inside plasmashell unchanged.
- **gtk4-layer-shell is not loaded** (M, `ldd`): the linker dropped it. libgtk-4 still is, for one call
  (`gdk_cairo_set_source_pixbuf` in `draw_scaled_pixbuf`); a pixbuf-to-cairo copy in `common` would remove it.
- **Memory** (M, offscreen, software renderer):

| | PSS | Private dirty | Shared clean |
|---|---|---|---|
| bare Qt Quick window | 11 MiB | 6 MiB | 37 MiB |
| + the Rust clock item (all HUD assets loaded) | 28 MiB | 14 MiB | 62 MiB |
| normandy-hud today (all its panels, own process) | 28 MiB | 19 MiB | 29 MiB |
| plasmashell today (Plasma mode) | 540 MiB | 407 MiB | 168 MiB |

**What sharing buys:** inside plasmashell the Qt, Pango, Cairo and GLib pages are already there, so a widget adds mostly
its private memory: about **+8 MiB** for the clock with every HUD asset loaded (M: 14 - 6). Moving all four HUD widgets in and
dropping the HUD process saves roughly **10-20 MiB** (E: the HUD's 19 MiB private minus the assets and state that move along,
plus the GTK process overhead that goes). That is small next to plasmashell's 540 MiB.

**So plasmoids are worth it for integration, not for RAM:** placement in panels and on the desktop, Plasma's edit mode,
per-screen and per-activity setup, one less process to start. **The cost:** our code runs inside plasmashell, so a crash
(not a panic: panics are caught at the C boundary) takes the whole shell down; today the HUD crashes alone.

## 2. Can Plasma's desktop (Folder View) be made gridless, even as a fork?

**How it works** (R: `scratch/desktop-research/positioner.cpp`, installed QML of plasma-desktop 6.8.3):
`FolderModel` (C++, the files, KIO, selection, drag images, drop, context menus, run, rename) feeds `Positioner` (C++, a proxy
list where blank rows are empty grid cells, `perStripe` per row, positions saved as cells per resolution), which feeds a QML
`GridView` in `FolderView.qml`. The grid is the layout itself, not a setting.

**What a gridless fork has to replace** (M: counts in the installed QML):

| File | lines | `gridView.` | `GridView.` (attached) | `positioner` |
|---|---|---|---|---|
| FolderView.qml | 1399 | 144 | 7 | 45 |
| FolderItemDelegate.qml | 479 | 1 | 12 | 3 |
| FolderViewLayer.qml | 385 | 0 | 1 | 1 |

**Key finding:** `FolderModel`'s QML API (`run`, `rename`, `setSelected`, `updateSelection`, `addItemDragImage`,
`dragSelected`, `drop`, `openContextMenu`) works on rows and item rectangles, not cells (M: the installed `folderplugin.qmltypes`).
So the fork can be **QML only**: keep Plasma's installed `FolderModel` plugin, drop `Positioner`, and replace `GridView` with
items placed at stored x/y. Not a grid with tiny cells: a 8 px grid on this screen would be ~64,000 `GridView` cells, all visible.

**The fork, concretely** (E: from the counts above):
- a new containment package (`io.github.terminus_star.normandy.desktop`, GPL-2.0-or-later like its source) with forked `FolderView.qml`,
  `FolderItemDelegate.qml`, `FolderViewLayer.qml`, `main.qml`; chosen in Plasma's Desktop settings as the **Layout**, next to
  "Desktop" and "Folder View";
- free positions in its own config key (x/y per file per resolution, written by QML); new files take the first free spot;
- rewritten in QML: placement, rubber-band selection (item rectangles instead of `gridView.indexAt`), arrow keys (nearest item
  in that direction instead of `Positioner::nearestItem`), drop placement (x/y instead of `positioner.move`);
- unchanged: everything `FolderModel` does, desktop widgets, the wallpaper, previews, Dolphin/KIO menus, undo.

**Costs and risks:**
- **RAM: none extra**: it replaces Plasma's Folder View inside plasmashell (our Rust desktop would be another GTK process,
  ~30-40 MiB, E: the other GTK parts measure 26-64).
- **Upkeep:** `FolderView.qml` changes between Plasma releases, and `org.kde.private.desktopcontainment.folder` is a private
  API: a Plasma update can break the fork until it is rebased. Our Rust desktop has no such tie.
- **Full takeover later:** without plasmashell the fork needs a host for the containment (normandy-menu's libplasma corona
  could load it, as it loads applets), at QML cost.

## 3. Recommendation

Fork Folder View (QML only) for the desktop in this Plasma stage: it is the gridless desktop with Plasma's behaviour at no
extra RAM. Keep the Rust desktop as the takeover-stage fallback, not developed further for now. For the HUD widgets, plasmoids
buy integration, not RAM (~10-20 MiB); worth doing if the owner wants them placeable in Plasma, with the crash risk above.
