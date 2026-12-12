# Normandy Desktop (gridless fork of Plasma's desktop containment)

**Licence: GPL-2.0-or-later** (`LICENSE`), unlike the rest of this repository (Apache-2.0). Everything in this folder is a
fork of KDE's `org.kde.desktopcontainment` ("Desktop") from plasma-desktop **6.8.3** (copied from
`/usr/share/plasma/plasmoids/org.kde.desktopcontainment/` on 2026-11-30), and keeps the original copyright headers.
`contents/config/main.xml` carries no header upstream; it comes from the same package under the same licence.

## Why

Plasma's desktop places icons on a grid: a QML `GridView` fed by the C++ `Positioner` (blank rows are empty cells).
`FolderModel` (files, KIO, selection, drag, drop, menus, rename, run) does not know about cells, so this fork keeps Plasma's
installed C++ plugin (`org.kde.private.desktopcontainment.folder`) unchanged and replaces only the grid parts of the QML with
free placement. Plan and measurements: `docs/research-plasma-integration.md`.

## Status

1. **Step 1 (done): copy and rename.** Id `io.github.terminus_star.normandy.desktop`, name "Normandy Desktop". Plasma's "Desktop" and
   "Folder View" layouts are this same QML; `main.qml` shows the icons only for the Folder View id, so our id is added there
   (`main.qml:55`): the fork is Folder View, icons included.
2. **Step 2 (done): free placement.** The desktop root view is `ui/DesktopView.qml` (a copy of `FolderView.qml` with the
   `GridView` replaced by a `Flickable` + `Repeater`; `Positioner` kept but disabled). Positions: the `freePositions` config entry
   (`config/main.xml`), JSON `{"<W>x<H>": {"<shown name>": [x, y]}}`; Plasma's own `positions` is never touched. Placement logic:
   `ui/code/FreePlacement.js` (pure; tests in `scratch/desktop-fork-tests/`). Auto-arrange flows icons and stores nothing; the
   first drop switches to manual and keeps every icon where it is. A drop moves the selected icons (a drag always carries the
   selection). Folder popups still use the untouched `ui/FolderView.qml` and its grid.
3. Step 3: rubber band by item rectangles, arrow keys to the nearest item, drops placed where dropped.
4. Step 4: one-time import of the current grid positions as x/y.

## Install, use, remove (from the project root)

    kpackagetool6 --type Plasma/Applet --install plasmoid/io.github.terminus_star.normandy.desktop
    kpackagetool6 --type Plasma/Applet --upgrade plasmoid/io.github.terminus_star.normandy.desktop     # after a change

Then right-click the desktop > Desktop and Wallpaper > Layout: "Normandy Desktop". Back: choose "Folder View" there (your layout before). Plasma keeps
the positions of each layout separately, so switching back restores the old icons. Remove the package with
`kpackagetool6 --type Plasma/Applet --remove io.github.terminus_star.normandy.desktop` (switch the layout back first).

Test without touching the desktop: `plasmoidviewer -a io.github.terminus_star.normandy.desktop -f planar` (after installing).

## Keeping up with Plasma

After a Plasma update, compare `/usr/share/plasma/plasmoids/org.kde.desktopcontainment/contents/` with the step-1 copy
(`scratch/desktop-fork-base/contents/` until the fork is committed) and carry upstream changes over; `FolderView.qml` changes
must also be carried into `DesktopView.qml`, which started as a copy of it. `org.kde.private.desktopcontainment.folder` is a private
API: if a Plasma update changes it, the fork may stop loading until it is updated.
