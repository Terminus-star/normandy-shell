# Research: existing desktop-icon implementations vs. our "gridless desktop icon layer"

Written 2026-11-21. Research only: no code, no config, nothing installed, no candidate run. This is the survey companion to
`docs/research-desktop-icons.md` (call it **the base doc**: it analyses Plasma's Folder View and states the 4 requirements).
The 4 owner requirements, used as columns below:

- **R-set** respect the same settings as Plasma's desktop (per screen + activity, `[General]` keys).
- **R-menu** the same right-click menu where possible (`KFileItemActions` / `KNewFileMenu` / service menus).
- **R-icon** the same icons (KDE icon theme incl. KDE's dash fallback, `desktop:/` names, thumbnails).
- **R-kio** the Dolphin/KIO connection (`desktop:/`, KIO file ops with shared undo, DnD, cut/copy).
- plus the **Mass Effect look** (we must be able to draw it) and **gridless** (free pixel placement).

## 0. How to read this, sources, honesty notes

**Sources.** GitHub repos via `gh api` (raw files), GitLab via `curl` to the public API/raw (`smedius/desktop-icons-ng`,
`rastersoft/desktop-icons-ng`), crates.io API, and `pacman -Si` (Arch `extra` and the CachyOS mirror). Downloaded files are in
`scratch/desktop-impls/` (created by this research; untrusted data; never built or run; JSON read with `python3 -I`). Source
files are the **default-branch HEAD as fetched on 2026-11-21** (no commit SHAs were recorded; where a release tag matters it is
named). File names and line numbers below refer to those copies; they may drift by a few lines after upstream commits.

**Versions moved since the base doc.** The base doc cites plasma-desktop 6.8.2 / KIO 6.31.0. The machine now has
**plasma-desktop 6.8.3, kio 6.32.0, layer-shell-qt 6.8.3, kio-extras 26.08.3** (`pacman -Qi`, 2026-11-21). The Plasma sources
used here (`scratch/kde-menus-src/ws-desktopview.cpp`, `fv-*`) are from the **`Plasma/6.8` branch**, not a tag (base doc caveat).

**Labels.**
- **Verified** = read in the cited source file or `pacman` output today.
- **Inferred** = follows from protocol/library behaviour but **nothing was run**. Every statement "works on KWin" in this
  document is Inferred from protocol support (KWin implements `wlr-layer-shell`; Plasma itself uses it, section 2.1), never from a test.
- **UNVERIFIED** = not checked; stated as a question.

**Licences.** Per-file SPDX/headers beat package metadata. Package metadata is unreliable here: `pacman` lists plasma-desktop
as `LGPL-2.0-or-later`, but `foldermodel.cpp` and `positioner.cpp` carry `GPL-2.0-or-later` headers (verified). GitHub's licence field drops
`-only`/`-or-later`, and Caja shows `NOASSERTION` (its icon container header says "GNU Library General Public License ... version 2 or later",
i.e. LGPL-2.0-or-later, verified). Our repo has no declared licence yet. Four different situations are kept apart:

| situation | consequence (not legal advice) |
|---|---|
| **A. Run a separate program** next to our shell | no licence effect on our code |
| **B. Link/dynamically load an LGPL library** (KF6 KIO, libfm-qt) | allowed for any licence of ours; LGPL conditions for distribution (relinking, notices) |
| **C. Copy or link GPL code into our binary** (plasma-desktop, pcmanfm-qt, xfdesktop, DING, Nemo) | our combined work must then be GPL (v2-or-later sources can go to GPLv3; "GPL-2.0-only" and GPL-3.0 combine only in limited ways). Decide a licence **before** doing this |
| **D. Borrow an idea or an algorithm and write our own code** | no licence effect (no expression copied); cite the source in a comment if we port a specific algorithm |

Permissive sources (Apache-2.0 Budgie, MIT omarchy/gtk4-layer-shell) can be copied into any licence we pick, with notices.

## 1. Executive summary

1. **Nothing existing meets the 4 requirements on KDE + KWin.** Every candidate uses GIO/GVfs or its own file operations. **None** uses KIO,
   shares Dolphin's undo stack, or shows KDE service menus. Only Plasma's own Folder View does.
2. **Layer-shell is the common, proven mechanism.** pcmanfm-qt (LayerShellQt, Background), xfdesktop (gtk-layer-shell, Background),
   Caja (gtk-layer-shell, Background), Nemo (gtk-layer-shell, Bottom), COSMIC (sctk, Bottom), Budgie (gtk-layer-shell), ld-icons/dicons/omarchy/oh-my-desktop
   (layer-shell). GNOME's DING is the exception (a Mutter extension marks a normal window as the desktop).
3. **New finding that settles base-doc risk R2 (stacking).** Plasma 6.8's own desktop window is a layer-shell surface on
   **`LayerBackground`**, scope `"desktop"` (`ws-desktopview.cpp:46-50`, Plasma/6.8 branch). Protocol layer order is
   background < bottom < top < overlay, so a surface on **`Bottom`** is above plasmashell's desktop (and its Folder View icons)
   by protocol, not by creation order. Candidates that also use Background (pcmanfm-qt, xfdesktop, Caja) would compete with plasmashell **inside one layer**,
   whose order the protocol leaves to the compositor (Inferred; KWin behaviour **UNVERIFIED**).
4. **Doubled icons remain the real problem:** Plasma's Folder View keeps drawing its icons below ours (base doc Q5). Not solved by any candidate.
5. **pcmanfm-qt** is the only mature Qt desktop that runs on KWin as a layer surface (it uses KDE's own `layer-shell-qt`). As-is it fails: it paints an **opaque**
   wallpaper/colour (`desktopwindow.cpp:1377-1383`) that would hide the owner's video wallpaper or fight it, snaps saved positions to a grid on load (`alignToGrid`, :2402),
   has no KIO, no KDE menus, and no shared undo.
6. **Plasma's `FolderModel` / `Positioner` are not usable standalone as shipped.** They are in a *private* QML module (`org.kde.private.desktopcontainment.folder`),
   GPL-2.0-or-later, take a `Plasma::Applet*`, and `Positioner` dereferences `m_applet` unguarded (`positioner.cpp:150`, :1123). Only a QML-import experiment could use them (section 3.1); not recommended as the foundation.
7. **The library route (KDirModel/KDirLister + KFileItemActions + KIO jobs)** is the only way to satisfy R-menu, R-icon (names), R-kio together. It is LGPL, installed, and
   needs no existing desktop app. This is exactly the base doc's section 5.7 split (Rust surface + KF6 helper).
8. **Free placement is rare and mostly poorly solved for geometry changes.** The best design sources are DING's Layout Manager (`layouts.json`, monitor-identity profiles, "user vs baseline" authority),
   Caja/Nemo's `placement_grid`/`find_empty_location` (LGPL, free placement + optional "keep aligned"), Budgie's `LayoutOps.place` (Apache-2.0, claim-with-fallback), and pcmanfm-qt's per-screen position files.
9. **Rust-side inspiration:** COSMIC (`cosmic-files`, GPL-3.0-only) draws a *grid-flow* desktop (no stored positions) per output on a Bottom layer surface; useful for per-output surface lifecycle only.
10. **Recommendation: write our own layer** (Rust GTK4 + gtk4-layer-shell surface on `Bottom`, own pixel position store) on top of a **KF6 helper** for data and actions; borrow
    designs, not code (section 7).

## 2. Candidate survey

### 2.1 Plasma Folder View (plasma-desktop `containments/desktop`, the reference)

| item | finding |
|---|---|
| language / toolkit | QML (`FolderView.qml`, `FolderItemDelegate.qml`, `FolderViewLayer.qml`) + C++ module (`FolderModel`, `Positioner`, `ScreenMapper`, `ViewPropertiesMenu`, `RemoveAction`). Installed: `/usr/lib/qt6/qml/org/kde/private/desktopcontainment/folder/libfolderplugin.so` |
| licence | `GPL-2.0-or-later` per file (`foldermodel.cpp` header lists Faure, Höglund, Fernandez, Martin, Hein; `positioner.cpp` Hein). Arch metadata says LGPL: **ignore** |
| maintenance | active; plasma-desktop **6.8.3** installed (build 2026-11-16) |
| Wayland | the desktop window is a layer-shell surface: `LayerShellQt::Window::get(this)`, `setLayer(LayerBackground)`, `setScope("desktop")`, `setExclusiveZone(-1)`, `KeyboardInteractivityOnDemand` (`ws-desktopview.cpp:46-50`, verified) |
| placement | grid cells per resolution in appletsrc `[General] positions` JSON string (base doc 1.3); `sortMode=-1` = manual |
| multi-monitor | per-containment, plus `[ScreenMapping]` item -> screen -> activity (base doc 1.4) |
| icons | `KDirModel` `DecorationRole` -> `KFileItem::iconName()` -> `QIcon::fromTheme` -> KIconLoader (KDE fallbacks); `KFilePreviewGenerator` thumbnails (base doc 3.1) |
| ops | KIO jobs, shared `FileUndoManager`, `KIO::drop`, clipboard `x-kde-cutselection` (base doc 5) |
| menu | `KFileItemActions`, `KNewFileMenu`, service menus (base doc 4) |
| theming | QML delegate, label hard-coded white + shadow; we could not reuse the look anyway |
| settings | `plasma-org.kde.plasma.desktop-appletsrc` (+ `kdeglobals`, `kiorc`, `trashrc`) |

**Could it run outside plasmashell (standalone QML host)? Findings:**

- The folder UI (`FolderView.qml`, `main.qml`) uses `Plasmoid.*` attached properties heavily (`Plasmoid.configuration`, `Plasmoid.containment`, `Plasmoid.contextualActions`,
  `Plasmoid.isContainment`, `Plasmoid.formFactor`, `Plasmoid.immutable`, ...; counted in `fv-main.qml` and `fv-FolderViewLayer.qml`). Those need a libplasma `Applet`/`Containment`/`Corona`.
- The C++ side: `FolderModel::setApplet(Plasma::Applet*)` connects to `containment()->corona()` for screen added/removed and to `Containment::screenChanged`
  (`fv-foldermodel.cpp:2236-2271`); `FolderModel::usedByContainment` switches on the `ScreenMapper` (:393, :465, ...). `Positioner` reads/writes the applet's config group `General`
  (`positions`, `lastResolution`, `changedPositions`; `positioner.cpp:1114-1123`, :1073) and some call sites are unguarded: line 150 `m_applet->config()...deleteEntry`, line 1123 `m_applet->config()` (null deref without an applet).
- The package is registered as `org.kde.plasma.folder` (`metadata.json`: `Id` `org.kde.plasma.folder`, `KPackageStructure` `Plasma/Applet`, `X-Plasma-ContainmentType: Desktop`) and a second package `org.kde.desktopcontainment` (id `org.kde.desktopcontainment`, `Plasma/Applet`). Either needs a `Corona`.
- The QML module is `org.kde.private.desktopcontainment.folder` (`qmldir`: `depends org.kde.plasma.core`, `optional plugin folderplugin`). "private" = no stability promise; headers are not installed, so only a QML import (meta-object access) is possible, never a C++ link.
- `FolderModel` alone exposes much of what a desktop needs as QML-callable API (`qmltypes`, verified): `url`, `sortMode`, `previews`, `previewPlugins`, `filterMode`, `showHiddenFiles`, `newMenu`, `openContextMenu(visualParent, modifiers, openAtPointer)`, `openPropertiesDialog`, `paste`, `drop`, `dragSelected`, `rename`, `run`, selection API, `undoTextChanged`. It is therefore *conceivable* to host `FolderModel` in our own QML window with our own delegates and our own positions, ignoring `Positioner`. **UNVERIFIED**: whether `FolderModel` works with a null `applet` (several `m_applet` uses are guarded, e.g. :351, but not proven for the whole API), and whether `plasmawindowed org.kde.plasma.folder` can host the package as a window (only the applet-type hosting is known to exist; not tested).

**Verdict: (c) design reference, (b) only through the experimental QML-import route, with GPL cost; not (a).**

### 2.2 pcmanfm-qt `--desktop` (LXQt 2.5) and libfm-qt

| item | finding |
|---|---|
| language / toolkit | C++ / Qt6 Widgets (`QListView` subclass `Fm::FolderView`), **LayerShellQt** (`LayerShellQtInterface` in `pcmanfm/CMakeLists.txt`) |
| licence | pcmanfm-qt: **GPL-2.0-or-later** (`pacman`; file header "version 2 of the License, or (at your option) any later version"). libfm-qt: **LGPL-2.1-or-later** (`pacman`; GitHub `LGPL-2.1`) |
| maintenance | very active: pcmanfm-qt **2.5.0 (2026-11-05)**, 2.4.1 (2026-08-26) "Set desktop screen explicitly on Wayland", 2.4.0 "Consistent visibility of multi-screen desktop items on Wayland"; libfm-qt 2.5.0 (2026-11-03), pushed 2026-11-17; both in Arch `extra` (2.5.0-1). libfm-qt needs Qt >= 6.10 (CMake) |
| Wayland how | `LayerShellQt::Window` `LayerBackground`, anchors all 4 edges, `KeyboardInteractivityOnDemand`, `setExclusiveZone(-1)`, scope `"desktop"`, `setScreen`/`setWantsToBeOnActiveScreen`; `WA_TranslucentBackground` (`desktopwindow.cpp:210-235`, verified). One desktop window **per screen** under Wayland (`desktopwindow.cpp:723`, :1303: "separate desktops are created for avoiding problems"). KWin: Inferred OK (same library Plasma uses), **UNVERIFIED by running** |
| free vs grid | custom positions stored as pixel `QPoint` per file name, **but** `retrieveCustomPos()` (:1580-1620) drops positions outside the work area, **snaps to the grid** (`alignToGrid`, :2402), then de-duplicates by pushing occupied cells down/right. So: positions are free to *store*, effectively grid-snapped on every load. Per-item "stick to current position" action (`onStickToCurrentPos`, :1650) and an `allSticky` setting (`relayoutItems`, :1446-1520). Comment above `relayoutItems`: "QListView does item layout in a very inflexible way, so let's do our custom layout again" (:1444) |
| position storage | `<profileDir>/desktop-items-<screenName>.conf` (INI, `QSettings`), group per file name, key `pos`; under X11 `<screenNum>` instead (`loadItemPositions`/`saveItemPositions`, :1561-1645). Names that no longer exist in the desktop dir are dropped (:1590-1596) |
| multi-monitor | per-screen window; changelog 2.3.0/2.4.0 fixed multi-screen item visibility and a crash after removing a Wayland screen |
| icons | `Fm::IconInfo` from `GIcon` (themed names); `IconInfo::qiconsFromNames` -> `QIcon::fromTheme(name)` (`iconinfo.cpp:76-81`). Under plasma-integration, `createIconEngine` returns `new KIconEngine(iconName, KIconLoader::global())` (`plasma-integration qt6/src/platformtheme/kdeplatformtheme.cpp:174-176`, verified) so **theme lookups go through KIconLoader and honour KDE's dash fallback** (Inferred for libfm-qt's path; the engine class is verified). But names come from GIO content types, not `KFileItem::iconName()`: no `.directory` icon, no XDG-folder icon, no `desktop:/` display names, no emblem composition identical to KDE (`IconInfo` composes GIO emblems) |
| thumbnails | libfm-qt's own `ThumbnailJob` (`core/thumbnailjob.cpp`): freedesktop cache `~/.cache/thumbnails/{large,normal,failed}`, md5-of-URI PNG names, `Thumb::URI`/`Thumb::MTime` chunks (:76-117, :152, :256-259), embedded JPEG EXIF thumbs, external `*.thumbnailer` files (`core/thumbnailer.cpp:92-93`). Not KDE's `KIO::PreviewJob` plugins, but shares the same cache directory/format |
| file ops | GIO jobs in libfm-qt (`core/filetransferjob.cpp`, `deletejob.cpp`, `trashjob.cpp`, `untrashjob.cpp`) with its own progress dialog (`fileoperationdialog`). **No KIO.** **No undo**: a search of libfm-qt for "undo" returns only `pathedit.cpp` and `folderitemdelegate.cpp` (text-edit undo), so no shared undo stack with Dolphin (queries: `gh api search/code repo:lxqt/libfm-qt undo`) |
| clipboard | `utilities.cpp` writes `x-special/gnome-copied-files` + `text/uri-list` for copy (:123-126) and, for cut, adds `application/x-kde-cutselection = 1` (:137-140); reads both (:76-100). **Best Dolphin interop of all candidates** |
| DnD | `Fm::DndDest` and `dndactionmenu.cpp` (own Copy/Move/Link menu); X11 `xdndworkaround.cpp` |
| menu | `Fm::FileMenu` / `FolderMenu` / `CreateNewMenu`; custom actions are **freedesktop "file manager actions"** (`core/../customactions/fileaction.*`, `FileMenu::addCustomActionItem`, :386-410), not KDE service menus / `KAbstractFileItemActionPlugin`. Our menu requirement (R-menu) is **not met**; though `FileMenu` returns a plain `QMenu`, so Kvantum-styled |
| theming | Qt Widgets, `FolderItemDelegate` (shadow/fg/bg colours settable: `setForeground`, `setShadow`, :486-496). We could not draw a Mass Effect look without replacing the delegate; possible since it is a Qt model/view |
| settings | `~/.config/pcmanfm-qt/<profile>/settings.conf` (LXQt), not Plasma's |
| opaque backdrop | **yes**: `paintEvent` fills `bgColor_` or draws `wallpaperPixmap_` (:1377-1383); an alpha `bgColor` might leave it transparent (**UNVERIFIED**). A Background-layer surface painting an opaque colour would cover/fight plasmashell's wallpaper; if drawn transparent, still same layer as plasmashell (order undefined) |

**Special attention 1: could its desktop widget run on KWin as a layer surface and use KIO?**
- Layer surface on KWin: **Inferred yes** (same `LayerShellQt` as plasmashell and `layer-shell-qt 6.8.3` is installed).
- KIO: **no**. `libfm-qt`'s model is `Fm::FolderModel` over `Fm::Folder` over GIO (`DirListJob`, `FileMonitor`). Replacing it with `KDirModel` means rewriting the data layer: you would keep only the view (`FolderView`/`FolderItemDelegate`/`DesktopWindow` layout) which is exactly the part that is grid-bound (QListView).
- If linked as a **library** (LGPL-2.1+, route B in section 0): reusable pieces without KIO are small and mostly Widgets: `utilities.cpp` clipboard MIME handling (reimplement in 20 lines), `ThumbnailJob` logic (cache spec; we may prefer KIO's `PreviewJob`). Not worth a dependency: it pulls Qt >= 6.10 widgets, `lxqt-menu-data`, libexif, and a GIO file-op stack that conflicts with the "KIO" goal.

**Verdict: (a) not usable as-is** (opaque, grid-snap, no KIO/undo/KDE menus, other settings store), **(c) design inspiration** (per-screen windows on Wayland, per-screen position files, drop-vanished-names, `utilities.cpp` clipboard formats, layer-shell setup). **(b) library: no.**

### 2.3 GNOME Desktop Icons NG, original DING (rastersoft) and "Gtk4 Desktop Icons NG" (smedius, "Adw-DING")

| item | finding |
|---|---|
| language / toolkit | GJS (JavaScript), Gtk4 (+ libadwaita for smedius); a small **GNOME Shell extension** plus a separate Gtk4 program |
| licence | GPL-3.0 (GitHub forks list `GPL-3.0`; smedius README states WebCoLa MIT is "compatible with Adw-DING's GPL license"); per-file headers not read |
| maintenance | rastersoft/desktop-icons-ng: tags **51.4.0 (2026-11-08)**, 51.2.0, 51.1.1; last activity 2026-11-14. smedius/desktop-icons-ng ("Adw-DING", extensions.gnome.org id 5263): **Gtk4-100.31 (2026-11-18)**, 100.30 (2026-10-19); last activity 2026-11-20. Developed independently since a merge was not possible (README) |
| Wayland how | **not layer-shell.** The Gtk4 program is a normal toplevel; the extension (`extension.js`, `visibleArea.js`, `windowTypeManager.js`/`emulateX11WindowType.js`) identifies its windows by UUID and makes Mutter treat them as desktop windows (README: "paramount in Wayland systems"). Requires GNOME Shell 49/50/51 (smedius README). **Cannot work on KWin** (no equivalent hook) |
| free vs grid | **both**: "Icons can be placed freely or snapped to a grid"; free positioning skips grid assignment (`Layout_Manager_Design.md`) |
| position storage | app-owned `layouts.json` under `com.desktop.ding` (replaces per-icon GVfs metadata). Profile key = desktop folder namespace + each logical monitor's sorted physical identifiers (connector, vendor, product, serial) + logical width/height; excludes monitor X/Y, primary flag, margins. Record per icon: `{monitor:'m0', x, y, authority:'user'|'baseline'}`, monitor-local coordinates |
| geometry change handling | stages chosen once: restore saved profile -> affine map old usable area to new -> **WebCoLa** (MIT, constraint layout, overlap avoidance) refinement -> **Hungarian assignment** to distinct grid cells -> sequential placement for leftover conflicts; solver failure keeps preceding positions. Principle: "the positions the user chose matter more than positions calculated to accommodate a temporary change" |
| multi-monitor | yes; matching rules for returning monitors (serial/connector/vendor/product, reject conflicts) |
| icons | Gio `FileInfo` icons through GTK4's `IconTheme`; **no KIO**, `desktop:/` rules absent. Under KDE the GTK icon theme name differs from KDE's; KDE's dash fallback not applied (Inferred) |
| thumbnails | own `app/thumbnails.js` (GNOME thumbnail factory cache; not read in detail) |
| file ops / clipboard | Gio plus GNOME conventions; `clipboardManager.js` uses `x-special/gnome-copied-files` (and `x-special/nautilus-clipboard`), `text/uri-list`; a grep for `x-kde` found nothing, so **cut from DING is a plain copy in Dolphin** (grep on the downloaded `ding-clipboardManager.js`). Drag from Nautilus supports Alt = ask Copy/Move/Link |
| menu | own `desktopMenu.js` / `fileItemMenu.js`, GNOME Files integration; no KDE actions |
| theming | libadwaita/GTK4 CSS; could be re-themed but ties to the extension |
| settings | GSettings (`schemas/`), `prefs.js` |
| extras | HTML desktop widget layer (WebKit), per-monitor layers |

**Verdict: (a) no (GNOME-only); (b) no (GPL-3.0, GJS, extension-coupled); (c) YES, the best design reference for geometry changes:**
profile-by-monitor-identity, `authority: user|baseline` per position, "never overwrite a user choice with a computed position", write only the settled layout (not intermediate moves), single FIFO async queue for all desktop mutations (README "Architecture").

### 2.4 xfdesktop (Xfce 4.20, 4.21.x)

| item | finding |
|---|---|
| language / toolkit | C / GTK3 (+ libxfce4windowing, gtk-layer-shell, libyaml, Thunar for file ops) |
| licence | GPL-2.0-or-later (`pacman`; GitHub `GPL-2.0`); per-file headers not read |
| maintenance | active. Arch has 4.20.2 (2026-03); development tags **4.21.1 (2026-10-10)**, 4.21.0 (2026-06-21); mirror pushed 2026-11-21 (the mirror says PRs are not watched; Xfce GitLab is upstream). NEWS: "Add preliminary Wayland support using libxfce4windowing" (4.19.0, 2023-01-10); "Fix desktop window positioning on multi-monitor Wayland" (4.19.2) |
| Wayland how | **gtk-layer-shell**, `GTK_LAYER_SHELL_LAYER_BACKGROUND`, namespace `"desktop"`, anchors top+left, margins 0, `exclusive_zone -1`, `gtk_layer_set_monitor` per `XfwMonitor` (`src/xfce-desktop.c:645, 850-859`, verified) |
| free vs grid | **grid**: positions are `row`/`col` (`XfdesktopIconPosition { row; col; last_seen }`) in a YAML file written by `xfdesktop-icon-position-configs.c`, organised in configs by "level" tied to the monitor set (`config_to_monitor`, `monitors` with geometry) |
| multi-monitor | one `XfceDesktop` per monitor; per-monitor icon sets chosen via `xfdesktop-monitor-chooser-ui.glade` |
| icons | GTK/GIO icon theme (`xfdesktop-file-icon*.c`); not KDE |
| file ops | via **Thunar over D-Bus** (`xfdesktop-thunar-dbus.xml`, `xfdesktop-file-manager-dbus.xml`, `xfdesktop-file-manager-fdo-dbus.xml`); own clipboard manager (`xfdesktop-clipboard-manager.c`) |
| menu | own (`menu.c`, `windowlist.c`), Thunar/Garcon-based |
| opaque backdrop | **yes**: it also *is* the wallpaper manager (`xfdesktop-backdrop-*`, optional GStreamer video backdrop `ENABLE_VIDEO_BACKDROP`); competes with plasmashell's wallpaper |
| theming | GTK3 CSS + custom cell renderer (`xfdesktop-cell-renderer-icon-label.c`) |
| settings | xfconf |

**Verdict: (a) no** (wallpaper-owning, grid, Thunar/Xfce stack, depends on libxfce4windowing). **(c)** layer-shell setup lines, the monitor-set-keyed position configs
(`XfdesktopIconPositionConfigs`, `last_seen` timestamps to prune stale entries), "Preserve positions when reloading model" (4.21.1 NEWS).

### 2.5 Nemo desktop (Cinnamon) and Caja desktop (MATE)

**Cinnamon** has no separate desktop-icons program: `nemo-desktop` is the desktop (Cinnamon's compositor Muffin is not KWin). Nemo is **GTK3**, C.

| item | Nemo (Cinnamon) | Caja (MATE) |
|---|---|---|
| licence | `GPL-3.0-or-later AND LGPL-2.1-or-later` (Arch 6.8.4-3); icon container `nemo-icon-container.c` header: LGPL 2+ ("GNU Library General Public License ... version 2 ... or later") | `NOASSERTION` on GitHub; `caja-icon-container.c` header = LGPL-2.0-or-later (verified); rest not read |
| maintenance | master.mint27 2026-11-20 (pushed 2026-11-20) | tags v1.29.1 / v1.28.1; pushed 2026-11-19 |
| Wayland how | **gtk-layer-shell**: `nemo_desktop_utils_configure_layer_shell` (`libnemo-private/nemo-desktop-utils.c:192-213`): only when `eel_check_is_wayland()`, `GTK_LAYER_SHELL_LAYER_BOTTOM`, namespace `"nemo-desktop"`, keyboard `ON_DEMAND` or `NONE`, `exclusive_zone 0`, 4 anchors, `gtk_layer_set_monitor`. Arch `nemo` depends on `gtk-layer-shell` | **gtk-layer-shell**, `LAYER_BACKGROUND`, namespace `"desktop"`, 4 anchors, keyboard `ON_DEMAND` (`src/caja-desktop-window.c:233-258`); NEWS mentions "wayland: set desktop layer as background not bottom" and a Wayland background dialog (`fm-desktop-wayland-bg-dialog.c`) |
| free vs grid | **both**: classic free-placement icon container (`nemo-icon-container.c`, `keep_aligned`, `schedule_align_icons`) **and** a newer `nemo-desktop-icon-grid-view.c` + `nemo-icon-view-grid-container.c` (files present on master.mint22) | free placement with `placement_grid_new/_mark/_position_is_free`, `find_empty_location`, `align_icons`, `keep_aligned` (`caja-icon-container.c:1815-2081, 8723-8773`) |
| position storage | GVfs metadata keys `nemo-icon-position`, `nemo-icon-position-timestamp`, `nemo-icon-view-keep-aligned` (`libnemo-private/nemo-metadata.h:46,71-72`) | GVfs metadata (same lineage; key names not read) |
| icons / ops / menus | GTK/GIO, GVfs, own file ops (`nemo-file-operations`), own menus + Python extensions | same lineage (`caja-file-operations.c`) |
| opaque backdrop | Nemo draws no wallpaper under Cinnamon (Muffin does); Caja desktop draws the background (`eel-background.c`; "Drawing the desktop background from here gives a black background in wayland", `caja-desktop-window.c:422`) | |
| multi-monitor | per monitor desktop windows (`nemo-blank-desktop-window.c` for non-primary monitors, name only; behaviour not read) | |

**Verdict: (a) no** (GTK3 + GVfs; Nemo's desktop is part of Cinnamon, Caja's paints the background). **(c) YES for free placement:**
the Nautilus-lineage icon container is the original "gridless with optional keep-aligned" implementation; its `placement_grid` (a coarse occupancy bitmap used only to find an empty spot for *new/colliding* icons) is a compact, proven answer to "overlaps". **(b)** code: LGPL-2+ icon container is tied to the `EelCanvas`/GtkLayout GTK3 canvas; port the algorithm, do not link.

### 2.6 budgie-desktop-view (Budgie 10.10)

| item | finding |
|---|---|
| language / toolkit | Vala / GTK3 / gtk-layer-shell / libxfce4windowing |
| licence | **Apache-2.0** (per-file header verified). Copyable into any licence we choose, with notices |
| maintenance | v10.10.3 (2026-09-27), v10.10.2 (2026-03-07); pushed 2026-09-30 |
| Wayland how | gtk-layer-shell (Arch dependency; `src/` layer code not read) |
| free vs grid | **grid**. `LayoutProfile` = positions for one grid size `<cols>x<rows>`; `LayoutOps.place` claims saved cells first (saved positions win), new items fill gaps in auto-arrange order, items past capacity are hidden (`src/layout/layout_ops.vala`, `layout_profile.vala`, `layout_grid.vala`, `grid_pos.vala`, `legacy_positions.vala`) |
| scope | "not designed to replace your file manager": Open / Open in Terminal, DnD copies files and symlinks directories, delete key trashes; "usage outside of Budgie is not supported" (README) |
| icons / ops | GIO; no KIO |

**Verdict: (a) no** (grid, Budgie-scoped, GTK3, no KIO). **(c)/(b-for-ideas, Apache): `LayoutOps.place`** (claim-first, then fill, then hide/overflow) and per-grid-size profile keys are small, clean, and the licence is compatible with anything.

### 2.7 COSMIC (cosmic-files desktop mode, Rust / libcosmic / iced)

| item | finding |
|---|---|
| language / toolkit | Rust, libcosmic (iced fork with sctk), `cosmic-config` |
| licence | **GPL-3.0-only** (`LICENSE`, `pacman`, per-file `SPDX-License-Identifier: GPL-3.0-only` in `mime_icon.rs`). Copying code into a project we later want permissive is **not** possible |
| maintenance | very active: pushed 2026-11-19; `epoch-1.11.0`; Arch `cosmic-files 1:1.11.0-1` (built 2026-10-31); `cosmic-files-applet` crate 1.11.0 |
| status of the desktop | exists and shipped: `Mode::Desktop` (`src/app.rs:116, 1171, 2332`), `Location::Desktop(path, output, DesktopConfig)`, `src/scan/desktop.rs` (desktop folder + optional mounted drives + optional Trash); **feature-gated** (`desktop-applet` + `wayland`; `cosmic-files-applet/Cargo.toml`) |
| Wayland how | per `OutputEvent::Created` a new **sctk layer surface** `Layer::Bottom`, `KeyboardInteractivity::OnDemand`, all 4 anchors, namespace `"cosmic-files-applet"`, `exclusive_zone: 0` (`src/app.rs:5226-5260`); removes it on `OutputEvent::Removed`. Also uses the COSMIC-specific `overlap_notify` protocol (`zcosmic_overlap_notify`) to avoid panels/docks: **not available on KWin**. Code comment: `//TODO: would it be better to make this a layer surface?` (`app.rs:3055`) and `//TODO: organize desktop items based on display` (`scan/desktop.rs:11`) |
| free vs grid | **neither stored**: the desktop is the normal grid view (`tab.rs::grid_view`, :3370-3440: columns/rows computed from the window size, `grid_spacing`, no per-item positions). `DesktopConfig { grid_spacing, icon_size, show_content, show_mounted_drives, show_trash }` (`config.rs:284-302`) |
| multi-monitor | one surface per output, same items on each (TODO to organise per display) |
| icons | `mime_icon.rs`: `xdg_mime::SharedMimeInfo::lookup_icon_names`, `icon::from_name(...).prefer_svg().fallback(Names(...))`; COSMIC icon theme via libcosmic. **Not KDE's** lookup. Thumbnails: own `item/thumbnail.rs`, `thumbnail_cacher.rs`, `thumbnailer.rs` |
| file ops | own (`src/operation/*`), GVfs mounter (`mounter/gvfs.rs`), own trash (`trash/`); **no KIO**, no undo shared with Dolphin |
| clipboard | `x-special/gnome-copied-files` + `text/uri-list` only (`src/clipboard.rs:31-32, 100-101, 116-117, 143-150`); **no `application/x-kde-cutselection`**, so a COSMIC cut is a copy in Dolphin |
| menu | `src/menu.rs`, `context_action.rs` (own libcosmic menus) |
| theming | libcosmic widgets; not themable to Mass Effect without forking |

**Verdict: (a) no** (needs the COSMIC compositor protocols and libcosmic, grid-flow only). **(c)** for the Rust side (special attention 4):
per-output surface lifecycle (`OutputEvent::Created/Removed` -> create/destroy a surface keyed by output; our shell already does this for the panel),
the `DesktopConfig` knobs (`grid_spacing`, `icon_size`, show drives/trash) as settings vocabulary, `scan_desktop` composition of desktop folder + drives + trash.

### 2.8 Hyprland / wlroots-world desktop-icon daemons (GitHub search)

Queries (2026-11-21, GitHub repo search): `desktop icons layer-shell`; `wayland desktop icons in:name,description,readme` (returned unrelated top-star repos);
`wlroots desktop icons`; `desktop icons gtk4 layer shell in:readme`; `desktop icons hyprland`; `desktop-icons-ng`; `desktop-icons`/`xdg-desktop-icons language:Rust`;
`desktop icons quickshell`; `KDirModel desktop icons layer-shell` and `plasma folder view standalone ...` (**no results**: nobody has published a KIO/KDE-based layer-shell desktop).

| project | stack, licence, last push | how it works | free/grid | KDE fidelity |
|---|---|---|---|---|
| `Geronymos/desktop-icons` ("dicons") | C, GTK3 + gtk-layer-shell, GPL-3.0, 2025-10-04 (stale) | GTK ListStore of the XDG desktop dir, Open/DnD/multi-monitor; **no** thumbnails, sort, create-new menu (README checklist) | grid | none |
| `Nightshade-DE/ld-icons` (`ThomasFunk/ld-icons`) | Python 3.10+ Wayland client, GPL-3.0, 2026-03-21 | layer-shell surface, rubber band, context menu (Open/Edit/Rename/Delete/Properties), image thumbnails, positions in `icon_positions.json`, **`snap_to_grid` + `snap_avoid_overlap`**, config `layer = background|bottom|top|overlay`; README: "File drag-and-drop between desktop and other applications (Wayland data-device DnD)" is **unchecked** | grid-snap optional | none |
| `janszafranski/omarchy-desktop-icons` | QML (Quickshell), MIT, 2026-10-24 | app launcher grid on `bottom` layer sharing the layer with other wallpaper clients ("within a layer Hyprland stacks by creation order"); `cell [col,row]` per item in `config.json`; **one monitor only**; own context menu surface; README says drag-to-add "not verified at all" | grid | none |
| `EduuG/oh-my-desktop` | C++17, Qt6 + **LayerShellQt**, `QGraphicsScene`, no licence file seen, 2026-04-13 | desktop icon manager for Hyprland (needs Hyprland IPC), DnD, keyboard nav, multi-monitor, file watching | not read | none |
| `knuxyl/qdi` ("Quickshell Desktop Icons") | QML, no licence, 2026-07-24 | "Grid and Freeform placement", percentage-based sizing and positioning, z-axis for freeform, per-profile settings hashed from all monitor names + desktop path; lists missing: DnD across file managers, Open With, `.desktop` icon loading; README says "All coding was done by AI." | **both** | none |
| `Anabilsarker/HyprIcons` | Rust, GPL-2.0, 2026-08-05 | **README not found/empty via the API; not read** | unknown | unknown |
| `EduuG` / others from `desktop icons hyprland` | mt-verdant-icons, dotfiles etc. | unrelated (icon *themes*/dotfiles) | n/a | n/a |

**Verdict:** **(d) not relevant as products** (no KDE integration, young, small; dicons stale). **(c)** the *failure lists* are instructive: DnD with other apps, `.desktop` icon loading and Open With are the unfinished items everywhere.
The qdi **percentage-based positions** idea and the ld-icons **overlap-avoiding snap** option are small design points. omarchy's point that two surfaces on `bottom` share order by creation does not help us (we want a layer above, and Plasma is on `background`).

### 2.9 Rust crates and other building blocks

| crate / project | what | licence, version, date | use for us |
|---|---|---|---|
| `freedesktop-icons` | icon lookup with theme inheritance | MIT, 0.4.0, 2025-04-16 (~4.98M downloads) | **not needed**: our launcher already has `with_kde_fallbacks` over GTK's `IconTheme` (base doc 3.2). Would not apply KDE's dash fallback by itself |
| `tux-icons`, `linicon`, `freedesktop-icon(-lookup)`, `geticons` | icon lookup variants | various; stale or tiny | not needed |
| `rclip-uri-list` (repo `fschutt/rich-clipboard`) | `text/uri-list` RFC 2483 plus "GNOME/KDE cut-vs-copy clipboard conventions" | 0.1.0, 2026-08-24 | **possible helper** for the clipboard formats (`x-kde-cutselection`, `x-special/gnome-copied-files`); tiny and unproven. We can write ~30 lines instead. UNVERIFIED code quality |
| `krateio` | Plasma notification-area job progress via KDE `JobView` D-Bus (repo on dev.blossomos.org) | 1.0.0, 2026-06-24 | relevant to base-doc R6 (job UI when plasmashell is gone). Not read; name only |
| `guth` | "Native Rust desktop file manager" | 0.2.314, 2026-11-17 | a file manager, not a desktop layer; not read |
| `rusty-desktop-icons` | Rust/Python controller that moves **Windows** desktop icons | Apache-2.0, 2026-09-26; badge "platform: Windows" | **not relevant** |
| `kio` (crates.io) | an unrelated async I/O crate | 0.6.4 | not KIO. **No Rust binding of KDE KIO exists** (crates.io searches: `desktop icons`, `icon grid`, `freedesktop icon`, `kio`) |
| `gtk4-layer-shell` | the layer-shell binding we already use | MIT; Arch 1.3.0-1.1 installed | in use |

**There is no Rust crate for a desktop-icon grid/free layout.** We would write it with GTK4 widgets (e.g. a `gtk::Fixed`/custom layout) ourselves.

### 2.10 Others considered

- **GNOME**: Nautilus no longer draws a desktop (since 3.28); DING is the replacement (2.3).
- **Budgie / Cinnamon / MATE / Xfce / LXQt / COSMIC** done above. **Cinnamon** = Nemo (2.5).
- **KDE**: Folder View is the only KDE implementation (2.1). Dolphin has no desktop mode. No third-party KIO-based desktop found (see 2.8 queries).

## 3. The three "library routes" in detail

### 3.1 Plasma's `FolderModel`/`Positioner` inside our Qt helper (special attention 2)

| option | what | cost |
|---|---|---|
| **Copy the sources** | build `foldermodel.cpp` etc. in our helper | **GPL-2.0-or-later, case C (section 0)**; and they include `<Plasma/Applet>`, `<Plasma/Corona>`, `ScreenMapper`, `KActivities`: you inherit libplasma + Corona assumptions. Rejected |
| **QML-import the installed private plugin** | `import org.kde.private.desktopcontainment.folder` in our own QML window (needs `QML_IMPORT_PATH` to `/usr/lib/qt6/qml` which is the default) and use `FolderModel` with our own delegates; ignore `Positioner` | dynamic use of a **private, unstable** module (any 6.x update can change properties; the installed `qmltypes` is from 6.8.3). Null-applet behaviour **UNVERIFIED**. Our visuals would be QML, not GTK4 (the base doc wanted Rust for pixels). Distribution/licence: we would load a GPL-2.0+ plugin at runtime; dynamic linking is generally treated as a combined work by the FSF; ask before shipping |
| **Reuse only as a reference** | read `foldermodel.cpp` behaviours (`openContextMenu`, `drop`, `setUnsortedModeOnDrop`, `m_dropTargetPositions`) and reimplement with public KIO API | what the base doc already plans; no licence cost (case D) |

What `FolderModel` does that a plain `KDirModel` does not (all reimplementable with public KIO API, per base doc sections 4-5): sort/filter proxies,
selection model, `m_dropTargetPositions` bookkeeping, `KFileItemActions` + context menu assembly, `KNewFileMenu` ownership, undo/paste actions.

### 3.2 KF6 KIO "library route" (special attention 3)

Public, LGPL-2.0-only OR LGPL-3.0-only (Arch `kio 6.32.0`: `LGPL-2.0-only LGPL-3.0-only`), installed, ABI-stable under the KF6 promise:

| need | API (see base doc sections 3-5 for line cites) |
|---|---|
| live listing of `desktop:/` incl. display names, TryExec hiding | `KDirLister` / `KDirModel` + the plasma-workspace `desktop:/` worker (we only talk to it) |
| icon name + overlays | `KFileItem::iconName()`, `KFileItem::overlays()` (we resolve the name in GTK with `with_kde_fallbacks`) |
| thumbnails | `KIO::PreviewJob` (+ cache path in `~/.cache/thumbnails`) or `KFilePreviewGenerator` |
| menu | `KFileItemActions::insertOpenWithActionsTo/addActionsTo`, `KNewFileMenu`, `KPropertiesDialog` |
| ops/undo/DnD/clipboard | `KIO::paste`, `KIO::drop` (DropJob), `KIO::DeleteOrTrashJob`, `KIO::FileUndoManager` (D-Bus-shared), `KUrlMimeData`, `KIO::setClipboardDataCut` |

This route is already the base doc's recommendation; this survey found nothing that replaces it. It is the **only** route that meets R-menu + R-kio at all.

## 4. Free placement: how the implementations handle overlaps, resolution changes, multi-monitor (special attention 5)

| implementation | storage | overlap | resolution/geometry change | multi-monitor |
|---|---|---|---|---|
| **Plasma Folder View** | cells per resolution (`positions` JSON) + `changedPositions` replay (base doc 1.3) | impossible (cells) | per-resolution entries; `changedPositions` replays user-set positions on a new resolution | `[ScreenMapping]` item -> screen -> activity |
| **DING (Adw)** | `layouts.json` profile per monitor-set identity; pixels, monitor-local; `authority user/baseline` | WebCoLa separation constraints, Hungarian distinct cells, sequential placement fallback | affine map, then refinements, user positions win over computed ones; restores a familiar profile when it returns | monitor identity by connector/vendor/product/serial; unmatched -> preferred desktop for icons |
| **Nemo / Caja** | GVfs metadata pixel position per file; optional keep-aligned | `placement_grid`: occupancy bitmap, `find_empty_location` for new/colliding icons only | **UNVERIFIED** (not read) | per-monitor window (Nemo) |
| **pcmanfm-qt** | `desktop-items-<screen>.conf`, pixel `pos`, reloaded then **grid-snapped** | de-duplicate by pushing to the next cell | positions outside the work area are *skipped*; remembered in `customPosStorage_` so "temporary" geometry changes do not overwrite saved ones (comment at :1555-1560) | one window and file per screen name on Wayland |
| **xfdesktop** | YAML `row/col` per monitor-set "level" with `last_seen` | cells | configs keyed by monitor set; 4.21.1 "Preserve positions when reloading model" | per monitor |
| **Budgie** | `cols x rows` profile per grid size | `LayoutOps.place`: saved cell claimed first, collisions fall to the first free cell, overflow hidden | a new grid size gets a derived profile (kept in memory until the user changes it) | not read |
| **ld-icons** | JSON pixel positions, optional snap | `snap_avoid_overlap` | not described | per-monitor (README "Multi-Monitor Support") |
| **qdi** | percentage-based | not described | percentages scale | profiles hashed from monitor names + path |
| **omarchy** | `[col,row]` cells | cells | cells count from an anchored corner | one monitor only |
| **COSMIC** | none stored (flow) | n/a | reflow | same items on each output |

Take-away for a **truly gridless** layer: store **pixel offsets relative to an output + anchor (and optionally a fraction)**, keyed by item URL, per output *identity* (not index);
keep "user" positions separate from "computed" ones; on geometry change keep the saved profile and only *adapt a copy*; resolve collisions with a small occupancy map (Caja style) instead of heavy solvers;
write only settled layouts. DING shows what the heavy end costs (its own doc: "far more code and complexity than I had anticipated").

## 5. Comparison table

Legend: Y = yes, N = no, P = partial, ? = unverified, KDE = matches KDE's behaviour. "Layer" = Wayland surface layer used.

| candidate | lang/toolkit | licence | last release / push | Wayland mechanism | Layer | free vs grid | positions stored in | opaque bg | icons (KDE theme/fallback) | file ops / undo with Dolphin | menu (KDE actions?) | cut/copy MIME | verdict |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Plasma Folder View 6.8.3 | QML + C++ (private plugin) | GPL-2.0+ | 6.8.3, 2026-11-16 | layer-shell via LayerShellQt | Background | grid | appletsrc JSON | wallpaper plugin below | KDE | KIO, shared undo | KDE | KDE | reference (c); (b) only experimental |
| pcmanfm-qt 2.5.0 | C++ Qt6 Widgets | GPL-2.0+ | 2026-11-05 | LayerShellQt | Background | free store, grid-snapped load | `desktop-items-<screen>.conf` | **Y** (fills colour/wallpaper) | via QIcon::fromTheme -> KIconEngine (Inferred); GIO names | GIO, no undo | libfm-qt menus; no KDE actions | gnome-copied + kde-cutselection | (a) N, (c) Y |
| libfm-qt 2.5.0 | C++ Qt6 | LGPL-2.1+ | 2026-11-03 | n/a | n/a | n/a | n/a | n/a | as above | GIO | `FileMenu` | as above | (b) N (c) Y |
| DING (rastersoft) 51.4.0 | GJS Gtk4 | GPL-3.0 | 2026-11-08 | Mutter extension (not layer-shell) | n/a | grid | GVfs metadata (not re-read here) | no | GTK | Gio | own | gnome-copied | (a) N, (c) partial |
| Adw-DING 100.31 | GJS Gtk4 + libadwaita | GPL-3.0 | 2026-11-18 | Mutter extension | n/a | **both** | `layouts.json` | no | GTK | Gio; no x-kde-cutselection | own | gnome-copied/nautilus | (a) N, **(c) best** |
| xfdesktop 4.21.1 | C GTK3 | GPL-2.0+ | 2026-10-10 | gtk-layer-shell | Background | grid | YAML row/col | **Y** (owns wallpaper) | GTK | Thunar D-Bus | own | own | (a) N, (c) |
| Nemo desktop 6.8.4 | C GTK3 | GPL-3.0+ / LGPL-2.1+ | 2026-11-20 | gtk-layer-shell | Bottom | **both** | GVfs `nemo-icon-position` | no | GTK | GIO/own | own | own | (a) N, (c) YES (free placement) |
| Caja 1.29.1 | C GTK3 | GPL-2+/LGPL-2+ (icon container LGPL-2+) | 2026-11-19 | gtk-layer-shell | Background | free + keep-aligned | GVfs metadata | **Y** | GTK | GIO/own | own | own | (a) N, (c) |
| budgie-desktop-view 10.10.3 | Vala GTK3 | Apache-2.0 | 2026-09-27 | gtk-layer-shell | ? | grid | `cols x rows` profiles | ? | GTK | GIO | minimal | n/a | (a) N, (c)/(b ideas) |
| cosmic-files desktop 1.11.0 | Rust libcosmic/iced | GPL-3.0-only | 2026-11-19 | sctk layer + cosmic overlap-notify | Bottom | grid-flow, none stored | none | no | COSMIC theme | own/GVfs | libcosmic | gnome-copied only | (a) N, (c) Rust ideas |
| dicons | C GTK3 | GPL-3.0 | 2025-10-04 | gtk-layer-shell | ? | grid | ? | ? | GTK | GIO | none | ? | (d) |
| ld-icons | Python | GPL-3.0 | 2026-03-21 | layer-shell | configurable | grid-snap opt. | JSON | ? | GTK/own | own | basic | ? | (d), (c) snap options |
| omarchy-desktop-icons | QML Quickshell | MIT | 2026-10-24 | layer-shell | bottom | grid | `config.json` | no | theme | own | own | ? | (d) |
| oh-my-desktop | C++ Qt6 LayerShellQt | none seen | 2026-04-13 | LayerShellQt | ? | ? | ? | ? | Qt | ? | ? | ? | (d) |
| qdi | QML Quickshell | none seen | 2026-07-24 | Quickshell | ? | **both** | % based | ? | ? | ? | partial | cut/copy/paste | (d), (c) |
| KIO library route | C++ KF6 | LGPL-2/3 | 6.32.0 | n/a | n/a | n/a | n/a | n/a | KDE names | **KIO**, shared undo | **KDE** | KDE | **(b) YES** |

## 6. Recommendation

**Write our own layer; reuse KF6 as a library; do not run or fork an existing desktop.**

Why, tied to the four requirements:

- **R-kio and R-menu** can only be met by KIO + KFileItemActions (section 3.2). No candidate uses either, so any "run existing" option fails 2 of 4 requirements outright, and a fork would mean replacing its entire data layer (pcmanfm-qt: Fm::FolderModel/GIO) while keeping only a grid-bound `QListView` view.
- **R-icon**: the base doc's route B (the helper sends names/overlays/thumbnail paths; Rust resolves the name with `with_kde_fallbacks`) matches Plasma better than any GIO-based candidate. pcmanfm-qt gets KDE fallbacks only incidentally (Inferred) and still misses `desktop:/` names, `.directory` icons and KDE overlays.
- **R-set**: no candidate reads Plasma's appletsrc; we must write that importer regardless (base doc 1.x, 7).
- **Mass Effect look** requires owning the drawing. The only candidates we could draw ourselves are Qt/GTK3/GTK4 toolkits with different widget stacks; our shell already draws with GTK4 + gtk4-layer-shell, so the layer is "one more surface" with our CSS.
- **Gridless**: pcmanfm-qt snaps on load; Plasma, xfdesktop, Budgie, COSMIC, omarchy are grid-based; free placement exists in Nemo/Caja (GTK3 canvas, LGPL algorithms) and DING (GJS). A new layout engine is needed anyway.
- **Licence**: our own code + LGPL KF6 libraries avoids case C entirely (no GPL code in our binary), leaving the repo's licence open.

**Surface:** `gtk4-layer-shell` surface per output on `Layer::Bottom` (above plasmashell's `Background` desktop by protocol, section 1 point 3), not on Background. Anchors all 4 edges, exclusive zone 0 (like Nemo/COSMIC; pcmanfm-qt and plasmashell use -1 on Background). Input region should cover only icons/rubber-band area so empty desktop clicks still reach plasmashell's menu: the mechanism (a GTK4 input region on a layer surface) is **UNVERIFIED**; if impossible, our layer takes over the empty-space menu entirely (base doc 4.1).

**Experiment worth doing later (owner-approved, not now):** run `pcmanfm-qt --desktop` once on a scratch session purely to see how KWin stacks a LayerShellQt `Background` surface against plasmashell's, to confirm the Inferred statements in section 1 point 3 and 2.2; and try the QML-import of `FolderModel` (section 3.1) only as a throwaway prototype in `scratch/`.

## 7. What to borrow from whom (concrete)

| source (licence) | borrow | where to read | how (case) |
|---|---|---|---|
| **libfm-qt** `src/utilities.cpp` (LGPL-2.1+) | the **exact clipboard formats**: copy = `x-special/gnome-copied-files` ("copy\n"+URIs) + `text/uri-list`; cut = the same with "cut\n" **plus `application/x-kde-cutselection` = `1`**; paste reads both (lines ~76-140) | `scratch/desktop-impls/libfmqt-utilities.cpp` | D (write our own 30 lines in Rust). Gives GTK-file-manager compatibility on top of KIO's (base doc 5.5 said KIO has no gnome format; libfm-qt shows the dual-format approach) |
| **pcmanfm-qt** `desktopwindow.cpp` (GPL-2+) | per-screen window + per-screen-name position file (`loadItemPositions`/`saveItemPositions`, :1561-1645); drop positions whose file no longer exists (:1590); keep *saved* positions apart from *current* ones (`customPosStorage_` vs `customItemPos_`, comment :1555-1560); "stick to current position" toggle (`onStickToCurrentPos`); `getWorkArea` (margins, RTL mirror); layer-shell parameter set (:215-233) | `scratch/desktop-impls/pcmanfm-desktopwindow.cpp` | D only (GPL) |
| **Adw-DING** `Layout_Manager_Design.md` (GPL-3.0; design text) | profile key from sorted monitor identifiers (connector, vendor, product, serial) + logical size, excluding position/primary/margins; `authority: user|baseline`; "write only settled positions"; single FIFO queue for desktop mutations; solver failure keeps previous positions | `scratch/desktop-impls/ding-Layout.md`, `ding-README.md` | D |
| **Caja / Nemo** `*-icon-container.c` (LGPL-2+) | `placement_grid_new/_mark/_position_is_free` + `find_empty_location` (`caja-icon-container.c:1815-2081`): a coarse occupancy bitmap used only to place new or colliding icons; `keep_aligned` as an optional toggle | `scratch/desktop-impls/caja-icon-container.c`, `nemo-icon-container.c` | D (port the algorithm in Rust); LGPL permits studying; copying C into Rust is not applicable |
| **Budgie** `src/layout/layout_ops.vala` (Apache-2.0) | `LayoutOps.place`: saved cells claimed first so a new item cannot take a user's spot; fall back to first free; overflow handling; profile keyed by grid size; `legacy_positions.vala` for importing an older format (our appletsrc import) | github.com/BuddiesOfBudgie/budgie-desktop-view `src/layout/` | permissive: copy with notice is allowed; port to Rust anyway |
| **xfdesktop** `src/xfdesktop-icon-position-configs.c` (GPL-2+) | positions grouped by **monitor-set config** and a `last_seen` timestamp per icon to prune stale entries (our appletsrc import has stale names, base doc 1.3) | `scratch/desktop-impls/xfdesktop-icon-position-configs.c` | D |
| **COSMIC** `src/app.rs:5190-5260`, `src/scan/desktop.rs`, `src/config.rs:284-302` (GPL-3.0-only) | surface per `OutputEvent::Created`, destroy on `Removed`, keyed by output; `DesktopConfig` knob set; desktop content = folder + mounted drives + trash | `scratch/desktop-impls/cosmic-app.rs`, `cosmic-scan-desktop.rs`, `cosmic-config.rs` | D; note the overlap-notify protocol is COSMIC-only |
| **plasmashell** `ws-desktopview.cpp:46-50` (GPL) | confirms background-layer + scope `"desktop"` (our layer must sit on Bottom) | `scratch/kde-menus-src/ws-desktopview.cpp` | D (fact, not code) |
| **qdi / ld-icons** | percentage-based positions (resolution independence); `snap_avoid_overlap` as an optional setting | READMEs | D (ideas) |
| **KF6 KIO** (LGPL) | everything in 3.2 | installed | B (link) |

## 8. Risks

1. **Doubled icons / Plasma's Folder View still runs** (base doc R2/Q5): stacking order is now understood (Bottom above Background) but hiding Plasma's icons is unsolved by every candidate.
2. **Input blocking:** a full-screen Bottom surface can swallow clicks that today reach plasmashell's desktop (right-click menu, middle-click paste). Input-region handling in gtk4-layer-shell is **UNVERIFIED**. Also keyboard focus on a Bottom surface: pcmanfm-qt, Nemo, Caja, COSMIC all use `OnDemand`.
3. **Private API drift** if the QML-import route (3.1) is ever used (6.x updates).
4. **Licence creep:** most of the source worth reading is GPL. Treat it as reading material (case D); decide the project licence before copying anything.
5. **Position data model:** Plasma stores cells per resolution; a pixel store loses nothing on import but cannot be exported back (base doc R1: two writers). Our store stays ours.
6. **Maintenance load:** the dual-format clipboard and `desktop:/` rules must follow KDE; the helper must be rebuilt per KF6 ABI (KF6 promise helps).
7. **Wallpaper:** the owner's wallpaper is a video drawn by plasmashell; any candidate that paints a background (pcmanfm-qt, xfdesktop, Caja) is disqualified; our surface must be fully transparent outside icons.
8. **GNOME/COSMIC/Budgie/Cinnamon candidates depend on their own compositors/protocols** (Mutter extension, `zcosmic_overlap_notify`, Muffin); none was ever tested here.

## 9. Not verified

- Any behaviour on KWin (nothing was run): stacking against plasmashell's Background layer, input handling, focus.
- Whether pcmanfm-qt's `bgColor_` can be fully transparent; whether it works next to plasmashell at all.
- `FolderModel` with a null `Plasma::Applet`; `plasmawindowed org.kde.plasma.folder`.
- Nemo/Caja behaviour on resolution change and multi-monitor details; Caja's metadata key names.
- Budgie's layer-shell parameters (layer value) and its multi-monitor behaviour; DING's thumbnail details and exact position-metadata handling in the older `rastersoft` build; per-file licence headers of DING, xfdesktop, Nemo (outside the icon container).
- HyprIcons (README not retrievable), oh-my-desktop and qdi beyond their READMEs; `rclip-uri-list`, `krateio`, `guth` code.
- COSMIC `overlap_notify` semantics; whether `cosmic-files-applet` runs on any non-COSMIC compositor.
- GitHub "last push" dates are repo pushes (including branches), not necessarily releases.
- Source snapshots are HEAD of default branches on 2026-11-21 without recorded SHAs (section 0).

## 10. Open questions for the owner (recommended first)

**Q1. Overall approach?**
- (Recommended) Own Rust GTK4 layer on `Layer::Bottom` + KF6 helper (base doc 5.7); borrow designs from DING/Caja/Budgie/pcmanfm-qt.
- Prototype with the QML-import of Plasma's `FolderModel` first (fast to a working desktop, but private API, QML visuals, GPL plugin at runtime).
- Adopt pcmanfm-qt `--desktop` as a stopgap: fails KIO, KDE menus, opaque wallpaper; only for a stacking test.

**Q2. Position model?**
- (Recommended) Pixel offsets per output *identity* (connector/vendor/product/serial), `authority user|computed`, one-time import from Plasma's grid (DING-style profile key).
- Percentage-based (qdi-style): resolution-independent but loses exact pixel placement.
- Grid cells with optional snap: not "gridless".

**Q3. Overlap handling?**
- (Recommended) Allow overlap while dragging; for *new/colliding* items use a Caja-style occupancy bitmap to find an empty spot; no constraint solvers.
- DING-style solvers (WebCoLa/Hungarian): heavy, GJS-specific.
- Forbid overlap entirely (grid behaviour).

**Q4. Licence of the repo before we read/port GPL code?**
- (Recommended) Decide now (e.g. GPL-3.0-or-later or permissive), borrow only ideas and permissive/LGPL algorithms, never paste GPL code.
- Stay undecided and keep strictly to ideas.
- Choose GPL and allow adapting pcmanfm-qt/Plasma code.

**Q5. May I plan a throwaway test, in `scratch/` only, of (a) `pcmanfm-qt --desktop` on a nested/second session and (b) a layer-shell `Bottom` test surface over plasmashell?** (needs your approval since running candidates was out of scope here)
- (Recommended) Yes, (b) first with our own tiny GTK4 surface: it answers stacking and input questions without a third-party program.
- Yes to both.
- No tests; rely on protocol reading.

**Q6. Clipboard formats we write on copy/cut?**
- (Recommended) KIO's set plus libfm-qt's `x-special/gnome-copied-files`, so GTK file managers and Dolphin both see correct copy/cut.
- KIO's set only (exact Dolphin parity).

## Owner decisions (2026-11-21)

- **Approach:** our own desktop-icon layer (Rust GTK4 layer-shell surface per output + a KF6 helper for files, menus,
  thumbnails and undo). Forking cosmic-files was considered and rejected (a 7,000+ line file manager on
  libcosmic/iced, COSMIC-only protocols; menus, icons, KIO, settings, theme and positions would all be replaced).
  **COSMIC's small parts may be copied verbatim** where they fit (per-output surface lifecycle `app.rs:5190-5260`,
  desktop scan `scan/desktop.rs`, thumbnailer): those files then carry GPL-3.0-only and must say so in a header.
- **Licence:** GPL-3.0-or-later for the project (no LICENSE file added yet; the owner adds it or asks). Copied
  GPL-3.0-only code pins the combined work to GPL-3.0-only in practice.
- **Positions:** a grid with optional snap (not free pixel placement).
- **Test:** a throwaway Bottom-layer surface of ours in scratch/ first, to check stacking over plasmashell's desktop
  and that it receives clicks.

## A/B prototypes: copy COSMIC vs our own (2026-11-21)

Two throwaway backends with the same scope and the same headless JSON contract: **A** copies cosmic-files
`epoch-1.11.0` (commit 3cc4b800) scan/item/watcher/thumbnail code (`scratch/desktop-proto-cosmic/`, adaptations in
its ADAPTATIONS.md), **B** is written on gio with no new crates (`scratch/desktop-proto-own/`). Both were put through
the same scripted test by the main session (`scratch/desktop-proto-test/compare.py`: launcher add, Name= edit in place,
Hidden/NoDisplay/TryExec, folder + dotfile, 500 created / 250 renamed / 500 deleted, a 50-step rename storm, an
editor-style atomic save; each step checked against the disk within 3 s; "unchanged" steps wait out a quiet period).

| | A: COSMIC copy | B: own (gio) |
|---|---|---|
| Steps correct | 10/10 | 10/10 |
| Time to report a change | ~380-480 ms (COSMIC's 250 ms debounce + notify) | ~120-140 ms (120 ms quiet window, 1 s cap) |
| CPU over the test | 0.17 s | 0.05 s |
| Peak RSS | 26.7 MB | 24.3 MB |
| Crates | 16 direct, 194 resolved (freedesktop-desktop-entry MPL-2.0, notify(-debouncer-full), xdg-mime git rev, mime_guess, md-5, png, url, dirs, rustc-hash, log, futures, serde(_json)) | none new |
| Code | 723 copied (601 verbatim) + 679 own | 1,340 incl. ~300 tests |
| Licence | GPL-3.0-only | project's GPL-3.0-or-later |
| GUI (stacking, clicks, drag) | compiled, not run | compiled, not run |

What copying taught (from A's agent): COSMIC's code was wrong for KDE exactly where it matters: no TryExec / Hidden /
NoDisplay handling; a modified file is not rescanned (an edited `Name=` would not show); its thumbnail check reads
only uncompressed `tEXt` chunks while KDE writes `Thumb::URI` as compressed `zTXt` (399 of the 400 newest cached
thumbnails here), so verbatim it would reject nearly every KDE thumbnail; libcosmic's icon fallback order differs
from KDE's. The surface lifecycle gave no reusable lines (iced/sctk). Worth keeping from A: the thumbnail-spec
validation (canonical URI escaping, `Thumb::MTime`/`Size` checks, fail markers, zTXt fix) and the xdg-mime/mime_guess
fallback idea. B's weakest spot is exactly the thumbnails (no URI check, no watching the cache).

**Recommendation:** build on **B** (faster, a third of the CPU, no new crates, keeps GPL-3.0-or-later), and
reimplement A's thumbnail validation in it (the zTXt `Thumb::URI` check with gio's ZlibDecompressor, no new crate,
roughly 100 lines) rather than copying `thumbnail_cacher.rs`, which would pin those files to GPL-3.0-only. Both GUIs
still need the owner's live stacking/click test (`run-gui.sh` in each folder, against a test folder).

**Owner decision (2026-11-21):** the real desktop-icon layer is built on **prototype B** (our own, on gio), with
COSMIC's thumbnail validation *reimplemented* in it (not copied), so the project stays GPL-3.0-or-later with no
GPL-3.0-only files. The on-screen stacking / click test is skipped for now and done when the real layer runs.

**Correction (2026-11-21):** the survey said the repo had no licence; that was wrong. normandy-shell is
**Apache-2.0** (root `LICENSE`, `license = "Apache-2.0"` in every `Cargo.toml`, `roadmap.md:5`). The owner's earlier
"GPL-3.0-or-later" answer rested on that error and is **withdrawn**: the project stays **Apache-2.0**. Consequence:
no GPL code (COSMIC, Plasma, Caja, DING) may be copied in, only ideas; linking KF6 (LGPL) is fine.
