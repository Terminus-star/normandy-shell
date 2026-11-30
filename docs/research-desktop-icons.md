# Research: a gridless desktop icon layer that keeps Plasma 6.8's Folder View settings, menus, icons and Dolphin/KIO behaviour

Written 2026-11-21 (research only; no code, no config touched). Goal (owner): our own layer-shell surface replaces Plasma's
desktop Folder View and (1) respects the SAME settings, (2) shows the SAME right-click menu where possible, (3) displays
the SAME icons, (4) keeps the same Dolphin/KIO connection.

## 0. How to read this

**Sources.** Plasma 6.8.2 (`plasmashell --version` = 6.8.2) and KIO 6.31.0 (installed `kio 6.31.0`). Files fetched with
`gh api ... contents/...?ref=v6.8.2` (plasma-desktop, plasma-workspace, plasma-integration) and `?ref=v6.31.0` (kio,
kcoreaddons) into `scratch/desktop-research/` (list at the end). Two caveats:

- `fv-*` files under `scratch/kde-menus-src/` come from an earlier research (`docs/research-context-menus.md`) and were
  saved from the **`Plasma/6.8` branch**, not the `v6.8.2` tag; the line numbers below that cite them (`fv-foldermodel.cpp:N`,
  `fv-FolderView.qml:N`, `fv-FolderViewLayer.qml:N`) may differ by a few lines from 6.8.2. The config schema
  (`main.xml`), `positioner.cpp`, `screenmapper.cpp`, `FolderItemDelegate.qml`, `FolderTools.js` are from the tag.
- **LIVE** = read from this machine today (config files and `busctl --user list`, both read-only). **UNCONFIRMED** = not
  seen in source or on this machine.

**Hard rule kept:** nothing here calls plasmashell's `evaluateScript` or any plasmashell scripting D-Bus; only config
FILES were read. No screenshots.

**Menus are not re-derived.** `docs/research-context-menus.md` sections 6 (desktop background) and 7 (icon menu) already
have line-cited tables; section 4 below reuses them, adds what changed since, and adds the verbatim / reimplement / drop
column.

## 1. The desktop's configuration (what exists now)

### 1.1 Four folder containments, not two

`~/.config/plasma-org.kde.plasma.desktop-appletsrc` has FOUR containments with `plugin=org.kde.plasma.folder`
(LIVE, lines 8-40, 442-486, 822-838). The owner's "358 and 447" are the two on the Default activity; two more belong to
the second activity:

| id | screen (`lastScreen`) | activity | wallpaper plugin | has a `[General]` group? |
|---|---|---|---|---|
| 358 | 0 (laptop) | `16176981-...` "Default" | Smart Video Wallpaper Reborn (`citadel-loop.mp4`) | **yes** |
| 445 | 0 | `2976b928-...` "Study" | `org.kde.image` (`illium-low-blur-1.png`) | no, all defaults |
| 447 | 1 (second screen) | Default | Smart Video Wallpaper Reborn (`citadel-full-loop.mp4`) | no, all defaults |
| 519 | 1 | Study | `org.kde.image` | no, all defaults |

Activity names come from `~/.config/kactivitymanagerdrc` (`[activities]`: Default, Study). Which activity is current is
runtime state of kactivitymanagerd (`org.kde.ActivityManager` is on the bus, LIVE), not in a file I read.

**Consequence:** settings are per (screen, activity) containment. 447 has no `[General]` group, so it runs on pure
defaults and differs from 358 (icon size 64 instead of 32, sorted by name instead of manual). A layer that "respects the
settings" must read the containment for (its output, the current activity), not one global setting.

### 1.2 Every key under containment 358 (the only one with values)

Top-level keys of `[Containments][358]` (libplasma, not Folder View):

| key | value | meaning |
|---|---|---|
| `ItemGeometries-1280x800`, `-1536x864`, `-1920x1080`, `-2048x1152`, `-2560x1440`, `-3440x1440`, `ItemGeometriesHorizontal` | empty | positions of applets placed on the desktop (widgets); empty = no widgets. Not Folder View |
| `activityId` | `16176981-bf30-41d6-8ac9-73e669a0e367` | the activity this containment belongs to |
| `formfactor` | 0 | `Plasma::Types::Planar` (a desktop) |
| `immutability` | 1 | `Mutable` (4 = system immutable, 2 = user locked). Not the Folder View "locked" icon-position setting |
| `lastScreen` | 0 | screen number it was last shown on |
| `location` | 0 | `Floating` (not an edge) |
| `plugin` | `org.kde.plasma.folder` | the Folder View containment |
| `wallpaperplugin` | `luisbocanegra.smart.video.wallpaper.reborn` | wallpaper drawn by plasmashell (third-party QML) |

`[Containments][358][ConfigDialog]` `DialogHeight=767`, `DialogWidth=1280`: size of the settings dialog; irrelevant.
`[Containments][358][Wallpaper][...]`: wallpaper plugin settings (video list, last video, `org.kde.image` fallback);
irrelevant to icons. There is NO `[Configuration]` group under 358, only `[General]`.

`[Containments][358][General]` (the Folder View keys; schema = `main.xml` of tag v6.8.2, group `General`):

| key | owner's value | meaning | default in `main.xml` |
|---|---|---|---|
| `iconSize` | `1` | `0` = 22 px, `1` = 32 px, `2` = 48, `3` = 64, `4` = 96, `5` = 128, `6` = 256 (`FolderTools.js:8-14`: `smallMedium, medium, large, huge, large*2, enormous, enormous*2`, i.e. Kirigami icon sizes) | `3` (64 px) |
| `sortMode` | `-1` | **`-1` = Unsorted (manual positions; the positioner is enabled only then, `fv-FolderView.qml:1334`)**; otherwise a `KDirModel` column: `0` Name, `1` Size, `2` ModifiedTime, `6` Type (`fv-viewpropertiesmenu.cpp:24-43`; enum read from `/usr/include/KF6/KIOWidgets/kdirmodel.h:151-158`). NOTE `main.xml`'s own label ("0 = Unsorted, 1 = Name ...") is stale | `0` = **Name**, not unsorted |
| `positions` | JSON string, see 1.4 | the manual grid positions per resolution | empty |
| `lastResolution` | `1280x800` | resolution of the last saved layout. Not declared in `main.xml`; written by `positioner.cpp:1074` | none |
| `changedPositions` | JSON string, see 1.4 | positions the user set by hand, replayed on other resolutions. Not declared in `main.xml`; `positioner.cpp:1076` | none |

Keys NOT present in 358 (so at default; the same defaults apply to 445/447/519 entirely). Semantics from
`main.xml` labels plus the QML/C++ that reads them:

| key | default | meaning and where it acts |
|---|---|---|
| `url` | `desktop:/` | folder shown. `desktop:/` is a KIO worker of plasma-workspace (`kioworkers/desktop`, `desktop.so`, section 5.1) that maps to `$XDG_DESKTOP_DIR`. Owner: `~/.config/user-dirs.dirs` says `XDG_DESKTOP_DIR="$HOME/Desktop"` (LIVE), so **it shows `~/Desktop`, not `~`** |
| `arrangement` | `0` | `0` = Rows (`GridView.FlowLeftToRight`), `1` = Columns (`FlowTopToBottom`) (`fv-FolderViewLayer.qml:~222`) |
| `alignment` | `0` | `0` = left (layout direction LTR), `1` = right-to-left |
| `locked` | `false` | icon positions locked (no drag). Menu: Icons > Locked. Also forced on by KIOSK `editable_desktop_icons` (`fv-FolderViewLayer.qml:37`) |
| `sortDesc` | `false` | descending |
| `sortDirsFirst` | `true` | folders before files |
| `toolTips` | `false` | info tooltip on hover; the tooltip still appears for a truncated label (`FolderItemDelegate.qml:165`) |
| `selectionMarkers` | `true` | the small +/- selection button on hover; **only drawn when single-click activation is on** (`FolderItemDelegate.qml:390`), so no effect for the owner (double-click) |
| `renameInline` | `true` | clicking the label of an already selected item starts inline rename; **only in double-click mode** (`fv-FolderView.qml:395-396`) |
| `popups` | `true` | hovering a folder icon opens a preview popup (`FolderViewDialog`); the Desktop folder has no sub-folders now, so nothing shows |
| `previews` | `true` | thumbnails on (`KFilePreviewGenerator`, `fv-foldermodel.cpp:659`) |
| `previewPlugins` | empty | empty => `KIO::PreviewJob::defaultPlugins()` = all available thumbnailers except `textthumbnail` (`previewjob.cpp:523-533`). **Not** Dolphin's list: `dolphinrc [PreviewSettings] Plugins` is Dolphin's own and is not read by Folder View |
| `labelWidth` | `1` | `0` narrow, `1` medium, `2` wide: cell width = `max(iconSize + 2*gridUnit + 2*smallSpacing, 16 * (labelWidth*2 + 4))` plus extra spacing to fill the screen (`fv-FolderView.qml:721-731`) |
| `textLines` | `2` | max label lines; cell height = `iconSize + gridUnit*textLines + 3*smallSpacing` (`:739`) |
| `textColor` | `white` | declared but **not referenced** by the 6.8 QML (grep found no use): on the desktop the label is hard-coded white with a drop shadow (`FolderItemDelegate.qml:349-364`) |
| `labelMode`, `labelText` | `1`, empty | the title label of the widget form (not shown on the desktop containment, `fv-FolderViewLayer.qml:80`) |
| `filterMode` | `0` | `0` show all, `1` show matching, `2` hide matching |
| `filterPattern` | `*` | wildcard for the mode above |
| `filterMimeTypes` | `all/all` | mime filter |
| `showHiddenFiles` | `false` | `KDirLister::setShowHiddenFiles` (`fv-foldermodel.cpp:2325-2332`); not tied to Dolphin's setting |
| `useTypeAhead` | `false` | typing selects icons instead of opening KRunner |
| `viewMode`, `icon`, `useCustomIcon`, `ToolBox*`, `FirstStartup`, `ItemsGeometries` | n/a | widget-form or toolbox state, unused on the desktop |

Defaults of the owner's actual desktops, in plain words: **358** (laptop, Default): 32 px icons, manual positions, rows,
left, folders first, previews on, show `~/Desktop`. **447 / 445 / 519**: 64 px icons, sorted by Name, rows, left, folders
first, previews on, same folder. (A 358 sort or size change in the Plasma UI would write the key; deleting the group
resets it.)

### 1.3 Where positions are stored: appletsrc, `[General] positions=`

LIVE. Same file `~/.config/plasma-org.kde.plasma.desktop-appletsrc`, group `[Containments][<id>][General]`, key `positions`.
The value is a **JSON object stored as a string** (declared `StringList` in `main.xml` but written as one JSON
string: `positioner.cpp:1070-1075`; old files with escaped commas are cleaned by `loadConfigData`, :1116). Format
(`positioner.cpp:167-182`, :1017-1055, constants in `positioner.h`):

```
{"<W>x<H>": ["<numStripes>", "<perStripe>", "<name>", "<stripe>", "<pos>", "<name>", "<stripe>", "<pos>", ...], ...}
```

- one entry per screen resolution (`"1280x800"`, `"2048x1152"`, ...), taken from the screen geometry floored to ints
  (`updateResolution`, :1081-1096);
- `numStripes` and `perStripe` describe the grid at that resolution; owner's `1280x800` = `["1","13", ...]`: 1 row of 13
  columns (13 = floor(1280 / 96); 96 = the cell width for 32 px icons and `labelWidth` 1 from the formula in 1.2);
- then triples `<name>, <stripe>, <pos>`: `name` is the item URL as `desktop:/<file name>`, grid index = `stripe *
  perStripe + pos` (`positioner.cpp:228`, :923). With arrangement Rows, `stripe` is the row and `pos` the column
  (this decoding is mine; it fits the owner's numbers, e.g. `steam-bigpicture.desktop` = `"0","5"` at 840x525);
- `changedPositions` = `{"<name>": ["<res1>,<res2>,...", "<stripe>", "<pos>"]}`: where the user last placed the item
  and the resolutions already visited, used to restore positions when the resolution changes (`:1121-1151`, :1158-1260).
  Written by Plasma in the same call as `positions` (`savePositionsConfig`, :1057-1079; also `lastResolution`).

**Positions are cells of a grid, per resolution.** A gridless layer cannot be stored in this format without losing
information. See open question Q2.

**Stale data (LIVE):** `~/Desktop` currently contains only `steam-bigpicture.desktop` and `.directory`
(`ls -la`), but `positions` still names about two dozen files (`CrossCode.desktop`, `if you stay.desktop`,
`mpv-shot0001.jpg`, ...). Plasma keeps old entries. **An importer must drop every name that has no file.**

### 1.4 Multi-screen and activity mapping: `[ScreenMapping]`

Corona-level group `[ScreenMapping]` in the same file (`screenmapper.cpp`):

- `screenMapping` = flat list of triples `<item URL>, <screen id>, <activity id>` (`screenMapping()`, :322-343). It
  assigns each ITEM to exactly one screen per activity. LIVE example: `desktop:/Undertale.desktop,0,2976b928-...`
  (item lives on screen 0 in the Study activity).
- `itemsOnDisabledScreens` = a comma-separated list serialised as `<screen>,<activity>,<count>,<url>,<url>,...`
  (`:416-440`, :483-486), for items whose screen is currently disconnected. **This machine's value lists recovery-key and
  disk-header file names, so it is deliberately not reproduced here.** Shape: `0,<activity>,64,recentlyused:/files/...,file:///home/...,...`
  (note it also holds `recentlyused:` and `file:///home/...` URLs, i.e. other folder URLs the owner once used).
- `sharedDesktops` (bool, default false; `screenmapper.cpp:314`): not present, so false = each screen has its own set.
- Both lists contain stale entries too (same cleanup rule as 1.3).

So "which items show on which screen" is a second piece of state that Plasma writes. Our layer must either read it (to
match today) or define its own (Q3).

### 1.5 Global settings that change what the desktop shows

LIVE reads, with how the Folder View (or the KIO code it calls) uses each:

| file / key | value | effect on the desktop |
|---|---|---|
| `kdeglobals [KDE] SingleClick` | absent => `false` | `khintssettings.cpp:90,395` default `false` => double-click to open. Folder View reads `Application.styleHints.singleClickActivation`. Selection markers and inline-rename-on-click depend on it (1.2) |
| `kdeglobals [KDE] ShowDeleteCommand` | `true` | `isDeleteCommandShown()` (`fv-foldermodel.cpp:2427`): both **Move to Trash** and **Delete** appear (`:2061`); with `false` there is one "Move to Trash" entry that turns into Delete while Shift is held |
| `kdeglobals [Icons] Theme` | `YAMIS-Citadel` | icon theme. `~/.local/share/icons/YAMIS-Citadel/index.theme`: `Inherits=Papirus-Dark,breeze-dark,Cosmic,Adwaita,hicolor` |
| `kdeglobals [General] font` | `Slider,10,...` | the desktop label font: `PlasmaExtras.ShadowedLabel` with no font override uses the application font = platform theme general font. `menuFont`, `fixed`, `smallestReadableFont` are not used by labels |
| `kdeglobals [KDE] AnimationDurationFactor` | absent (also not in `kwinrc`, `plasmarc`) | 1.0 (default; **UNCONFIRMED** from source, standard KDE default). Only affects UI animations (hover fades), no functional effect |
| `kdeglobals [General] ColorScheme` / `[KDE] widgetStyle` | `MassEffectCitadel` / `kvantum` | selection / highlight colours (`Kirigami.Theme.highlightedTextColor`, `highlightItemSvg`) and menus. Root-view labels ignore the scheme (white) |
| `kdeglobals [PreviewSettings]` | `EnableRemoteFolderThumbnail=true`, `MaximumRemoteSize=241174577152` | remote-folder thumbnails and size cap; irrelevant for a local desktop |
| `kiorc [Confirmations]` | `ConfirmDelete=true`, `ConfirmEmptyTrash=true`, `ConfirmTrash=false` | read by `KIO::DeleteOrTrashJob` with `DefaultConfirmation` (`fv-foldermodel.cpp:2357-2392`): Delete and Empty Trash ask, Move to Trash does not |
| `kiorc [Executable scripts] behaviourOnLaunch` | `alwaysAsk` | when opening an executable script; `.desktop` files in the `desktop:/` root are run without this dialog (`fv-foldermodel.cpp:854`) |
| `trashrc [Status] Empty` | `false` | Plasma's "Empty Trash" visibility reads **`trashrc`** (`fv-foldermodel.cpp:2410`). `ktrashrc` (the trash size/days policy of the KCM) is a different file and is not read by Folder View |
| `dolphinrc [ContextMenu] ShowCopyMoveMenu` | `true` | **Not honoured on the desktop**: Plasma reads `dolphinrc [General] ShowCopyMoveMenu` (`fv-foldermodel.cpp:2089`, default false), and the owner's key is under `[ContextMenu]`. So the desktop icon menu has NO "Copy To / Move To" today. Whether Dolphin itself reads `[ContextMenu]` is **UNCONFIRMED** (Dolphin source not read), but the file layout suggests it does. To match the desktop we must not show Copy/Move To |
| `dolphinrc` other keys (`ShowToolTips`, `IconsMode`, `PreviewSettings`) | | Dolphin-only; Folder View does not read them |
| `~/.config/user-dirs.dirs` | `XDG_DESKTOP_DIR="$HOME/Desktop"`, `XDG_TEMPLATES_DIR="$HOME/Templates"` | the folder `desktop:/` maps to (`kio_desktop.cpp:111-116`), and where "Create New" finds templates |
| `~/.config/plasma-org.kde.plasma.desktop-appletsrc [ActionPlugins][0]` | `RightButton;NoModifier=org.kde.contextmenu`, `MiddleButton;NoModifier=org.kde.paste` | (type 0 = desktop containments; `[ActionPlugins][1]` for panels has only the right button.) Right click = the desktop context-menu plugin (section 4.1). **Middle click = "Paste" plugin**: pastes the PRIMARY SELECTION at the pointer into the desktop (`paste.cpp:40-53`, calls the containment's `processMimeData(mimeData, x, y)`). There is no per-plugin config group, so the context-menu plugin runs on its defaults (the "disabled" set in `docs/research-context-menus.md` section 6) |

## 2. What the `desktop:/` folder actually is (matters for icons and renaming)

`desktop:/` is NOT a plain `file://~/Desktop` listing. It is a forwarding KIO worker from plasma-workspace
(`/usr/lib/qt6/plugins/kf6/kio/desktop.so`, owned by `plasma-workspace 6.8.2-1.1`, LIVE; source
`kioworkers/desktop/kio_desktop.cpp`, tag v6.8.2). It differs from raw gio listing in four ways:

1. **Display name** of a `.desktop` file is its `Name=` (`adjustUDSEntry`, :154-170: `UDS_DISPLAY_NAME = file.readName()`),
   also for a folder whose `.directory` has a Name. So `steam-bigpicture.desktop` shows as its `Name=`, not the file name.
2. **Hidden if TryExec fails:** `if (!file.tryExec()) entry.replace(UDS_HIDDEN, 1)` (:166-167): a launcher whose
   `TryExec=` program is missing is hidden (and `UDS_HIDDEN` items are hidden unless `showHiddenFiles`).
3. **Rename of a `.desktop` file rewrites `Name=`** (`rename`, :180-235), and if the file is not writable it first copies it
   to `~/.local/share/applications` and leaves a symlink. Plain gio rename would break both.
4. First start: creates `~/Desktop` and copies `.directory` + default links if the folder is empty (`checkLocalInstall`,
   :57-88); `listDir` registers the folder with `kded6`'s `desktopnotifier` module for change notices (:118-127; kded6 is
   running, LIVE).

URLs are therefore `desktop:/<name>`; the position and screen-mapping keys use exactly that form (1.3, 1.4).

## 3. How Folder View gets its icons, and how to match them

### 3.1 The path in Plasma (source-verified)

`FolderItemDelegate.qml:171,288-306`: icon `source: main.decoration` (the model's `Qt::DecorationRole`) drawn at
`iconSize` (`Kirigami.Icon`, `animated: false`), opacity 0.6 if `isHidden`; label = `displayWrapped`
(`KStringHandler::preProcessWrap(item.text())`, `fv-foldermodel.cpp:1516`), `font.italic: isLink`, up to `textLines` lines,
hard-coded white with a shadow. `DecorationRole` is `KDirModel::data` (`kdirmodel.cpp:906-931`):

1. `iconName = KFileItem::iconName()`; absolute path => `QIcon(path)`, else `QIcon::fromTheme(iconName, "unknown")`;
2. `KIconUtils::addOverlays(icon, KFileItem::overlays())`.

`KFileItem::iconName()` (`kfileitem.cpp:1227-1291`), in order:

1. `UDS_ICON_NAME` from the worker's entry (the `desktop:/` worker does not set one);
2. for `application/x-desktop` files: the file's `Icon=` (`iconFromDesktopFile`, :1206-1207, `KDesktopFile::readIcon`);
3. for directories: `.directory`'s `Icon=` (`iconFromDirectoryFile`, :1172-1178; owner's `~/Desktop/.directory` has
   `Icon=user-desktop`), then the XDG-dir icon (`KIOPrivate::iconForStandardPath`: Documents, Music, ... folder icons);
4. otherwise the MIME type's icon name (`mime.iconName()`, shared-mime-info).

`KFileItem::overlays()` (:1321-1366) = `UDS_ICON_OVERLAY_NAMES` + `emblem-symbolic-link` (symlink) + `emblem-locked` (not
readable) + `emblem-important` (an executable `.desktop` that is not trusted/authorised) + `hidden` + `emblem-shared`
(Samba/NFS shared folder). `KIconUtils::addOverlays` places them in the corners (size/placement rule not read,
**UNCONFIRMED**). Extra overlays can come from `KOverlayIconPlugin` plugins (`KIOCore/KOverlayIconPlugin`), not enumerated.

**Thumbnails:** `KFilePreviewGenerator` (KIOFileWidgets) runs `KIO::PreviewJob` at `adapterIconSize = iconSize * 2`
(`fv-FolderView.qml:1356`) for the plugins above, and replaces the icon with the thumbnail once ready. The cache is the
freedesktop thumbnail spec, `~/.cache/thumbnails/{normal=128, large=256, x-large=512, xx-large=1024}/<md5 of the
canonical file URI>.png`, valid only when the PNG text chunks `Thumb::URI` and `Thumb::MTime` match (`thumbnailcache_p.cpp:24-28,
73-76, 94-96, 115-135`). LIVE: all four directories exist in `~/.cache/thumbnails`. So a 32 px icon asks for 64 px, which
is served from `normal/` (a 128 px file, scaled).

### 3.2 How our layer can match, two routes

| route | what we do | match quality | cost |
|---|---|---|---|
| **A. Rust/GTK/gio** | `gio::FileInfo` icon (`standard::icon`, content type) -> `with_kde_fallbacks` (`launcher/src/view.rs:1355-1366`, same `-`-cut rule as KIconLoader) -> GTK icon theme lookup; `.desktop` icon via `gio::DesktopAppInfo::icon()`; thumbnails by reading `~/.cache/thumbnails` ourselves | misses: `desktop:/` display names and TryExec hiding (section 2), `.directory` icons for folders only if we parse it, XDG-folder icons (`iconForStandardPath`), `emblem-*` overlay composition, trust warning, and **thumbnail creation** (cache misses need KIO's thumbnailers; we would only show what the cache already has) | no new dependency; more code to keep in step with KDE |
| **B. Qt/KF6 helper tells us** | the helper owns a `KDirLister`/`KDirModel` on `desktop:/` and sends, per item: URL, display name, `iconName`, overlay names, mime, isDir/isLink/isHidden, link target, and a thumbnail file path from the same `KIO::PreviewJob` + cache | exact same names and fallbacks as Plasma, and thumbnails created by the same plugins | new dependencies (section 6); a D-Bus API to maintain; the Rust side still resolves the icon NAME in the GTK theme (so `with_kde_fallbacks` still matters, but only for theme lookup, which is its job today) |

Recommended: **B for the data (names, overlays, thumbnails), Rust for pixels.** The helper never sends pixmaps; the GTK
side resolves `iconName` with the same `with_kde_fallbacks` lookup the launcher already uses (so icons match
Kickoff and Plasma, and the owner's `YAMIS-Citadel` -> Papirus-Dark -> breeze-dark chain applies). Absolute-path
`iconName`s (from `Icon=/path/x.png`) load as files. Thumbnails: the helper (or a plain `PreviewJob`) returns the
cache path.

## 4. Right-click menus

Grounding: `docs/research-context-menus.md` sections 6 and 7, re-checked against `fv-foldermodel.cpp:1966-2127` and
`fv-FolderViewLayer.qml:26,355-380`. The corrections that doc already made to the brief still stand:

- **On empty desktop space Folder View shows NO menu of its own.** It falls through to the containment-action plugin
  `org.kde.contextmenu` (plasma-workspace `containmentactions/contextmenu/menu.cpp`), which prepends Folder View's
  contextual actions. There is **no "Refresh" and no "Open in Dolphin"** entry (Refresh Desktop exists as an action with
  F5, but is not in the menu list `["newMenu","paste","undo","emptyTrash"]`).
- On an icon, `KFileItemActions` supplies ONLY the Open / Open With block and the Actions block; Cut, Copy, Rename,
  Trash, Delete, Paste Into, Show Target, Properties are `FolderModel`'s own QActions.

Classification used below: **V** = verbatim from a KF6 library, in our Qt helper, no plasmashell; **R** = reimplement
(a few lines, no library gives the exact entry); **D** = plasmashell-only, drop or replace with ours.

### 4.1 Right-click on empty desktop (order as rendered)

| # | entry | what it does | KDE API | class |
|---|---|---|---|---|
| 1 | **Create New** (submenu: Folder..., Text File, Link to Application/Location, templates from `~/Templates`) | creates a file/folder in the desktop dir, asks a name | `KNewFileMenu` (KF6::KIOFileWidgets) with `setWorkingDirectory(desktop url)` | **V** |
| 2 | separator | | | |
| 3 | **Paste** (text becomes e.g. "Paste One File") | pastes the clipboard (copy or cut) into the folder; disabled when nothing pasteable | `KIO::pasteActionText()` + `KIO::paste()` (KIOWidgets, `kio/paste.h`) | **V** (clipboard source: see 5.5) |
| 4 | **Undo: <last operation>** | undoes the last file operation | `KIO::FileUndoManager::self()->undo()` | **V** (stack shared across processes, 5.3) |
| 5 | **Empty Trash** (only shown for the trash folder/link) | | `KIO::DeleteOrTrashJob(EmptyTrash)`; visibility from `trashrc [Status] Empty` | **V** |
| 6 | **Icons** submenu: Sort By {Unsorted, Name, Size, Type, Date; Descending; Folders First}, Icon Size {Tiny ... Huge}, Arrange {In Rows, In Columns}, Sort Alignment {Left-to-Right, Right-to-Left}, Show Previews, Locked | view settings, written to the containment config | `ViewPropertiesMenu` (plasma-desktop code, GPL-2.0-or-later: do not copy), `fv-viewpropertiesmenu.cpp:20-95` | **R**: our own entries, writing OUR settings store (Q1/Q2); labels can come from the same translation catalog (domain name **UNCONFIRMED**) |
| 7 | separator | | | |
| 8 | disabled by default: Configure shortcuts, Open Terminal, Show KRunner (`_open_terminal`, `_run_command`) | | contextmenu plugin | **D** (off) |
| 9 | disabled by default: Add or Manage Widgets, Add Panel | widget explorer, panel creation | libplasma / shellcorona | **D** |
| 10 | **Show Activity Switcher** (hidden when only one activity; the owner has two, so it is visible) | | plasmashell | **D** (an activity switcher of our own is a separate feature) |
| 11 | Remove <containment> (only in edit mode) | | | **D** |
| 12 | **Enter Edit Mode** | | plasmashell `desktop edit mode` action | **D** |
| 13 | separator; disabled by default: Lock Screen, Show Logout Screen | | `SessionManagement` | **D** (off) |
| 14 | wallpaper plugin actions ("Open Wallpaper Image", "Next Wallpaper Image" for the slideshow plugin) | | wallpaper plugin QML. For the owner's Smart Video Wallpaper Reborn the actions are **UNCONFIRMED** (third-party QML not read) | **D** |
| 15 | **Desktop and Wallpaper** (Ctrl+Shift+D) | opens the containment config dialog | plasmashell | **D**; replace with our own settings entry |
| 16 | **Display Configuration** | `kcmshell6 kcm_kscreen` | `KCMLauncher` / process | **V-ish** (a launch of a KCM) |

Our empty-space menu therefore = rows 1-6 and 16 verbatim or re-made, plus our own settings entry; rows 8-15 gone.

### 4.2 Right-click on one icon or a selection (order as rendered, `fv-foldermodel.cpp:2022-2104`)

| # | entry | what it does | KDE API | class |
|---|---|---|---|---|
| 1 | **Open** / preferred app, other apps ("Open With <app>"), **Open With...** | opens with the chosen app | `KFileItemActions::insertOpenWithActionsTo(nullptr, menu, {})` (KIOWidgets); the job opens via `KIO::OpenUrlJob` / `ApplicationLauncherJob` (KIOGui) | **V** (not shown for the trash folder or trash link) |
| 2 | **Empty Trash** (trash link only) / in the trash: **Restore** | | `DeleteOrTrashJob`, `KIO::restoreFromTrash` | **V** |
| 3 | **Show Target** (a symlink only) + separator | goes to the link target | `QAction`; opens the target folder in the file manager | **R** |
| 4 | **Cut**, **Copy** | clipboard with `text/uri-list` (+ `application/x-kde-cutselection` for cut) | `KUrlMimeData`, `KIO::setClipboardDataCut` | **V** for the mime data; the action wiring is ours |
| 5 | **Paste One File** (one folder selected) / **Paste** (several) | | `KIO::paste` | **V** |
| 6 | **Rename...** | inline editor on the icon (`renameInline`), or in the dialog | `KStandardAction::renameFile`; the actual rename `KIO::moveAs` / `KIO::rename` (and for `.desktop`, the worker rewrites `Name=`, section 2) | **R**: GTK inline editor in the Rust layer, then a helper call; the helper must go through `desktop:/` URLs |
| 7 | separator | | | |
| 8 | **Move to Trash** + **Delete** (owner's `ShowDeleteCommand=true`); otherwise one entry that flips on Shift; trash link shows **Remove Trash Icon** | trash / permanent delete, with `kiorc` confirmations | `KIO::DeleteOrTrashJob(Trash/Delete)` | **V** for the job; the Shift flip uses plasma-desktop's `RemoveAction` (GPL, do not copy) so it is **R** and only needed when `ShowDeleteCommand` is false |
| 9 | separator | | | |
| 10 | **Actions** block: service menus (`KAbstractFileItemActionPlugin` plugins and `.desktop` ServiceMenus); three or more collapse into an **Actions** submenu | | `KFileItemActions::addActionsTo(menu)` | **V**. This is where the owner's service menus (4.4) and the installed plugins come in |
| 11 | **Copy To / Move To** | **not shown today** (`ShowCopyMoveMenu` is read from the wrong group, 1.5) | `KFileCopyToMenu` | **omit** to match the desktop |
| 12 | **Properties** (Alt+Return) | the file properties dialog | `KPropertiesDialog::showDialog(items, nullptr, false)` (KIOWidgets), only when `canDisplay` | **V** |

Multiple selection: the same list with `KFileItemListProperties` over all items; "Paste Into" becomes plain Paste;
Rename and Properties act on the group as Plasma does; Show Target disappears (needs exactly one item); the
Actions block only offers entries valid for every item (`X-KDE-RequiredNumberOfUrls`, mime types). All inside
`KFileItemActions`/`KFileItemListProperties`.

### 4.3 Menu gaps vs. our infrastructure

`normandy-menu`'s current `Popup(id, items_json, x, y, output)` takes a static JSON tree. A files menu must be built from
live Qt objects (`KNewFileMenu` creates its submenu itself; `KFileItemActions` adds QActions that run their own
service-menu commands). So it needs a new mode, as `docs/research-context-menus.md` 7.3 and section 9 already suggest:
**`PopupFiles(request_id, context_json, x, y, output)`** where `context` = `{kind: "desktop"|"icons", dir: url, urls: [...]}` and
the service builds a real `QMenu` (Kvantum-styled, same overlay/focus logic as `Popup`), reports `Activated(id)` for entries
the caller must perform (Rename, Icons settings) and executes the KIO ones itself. `KFileItemActions` also wants an
`QObject` parent and, for dialogs (Open With..., KNewFileMenu name dialog, Properties), a QWidget parent; with a
layer-shell overlay as parent these dialogs show as ordinary toplevels (behaviour with the overlay mapped is
**UNCONFIRMED**; test with one entry first).

### 4.4 The owner's installed service menus (LIVE)

`~/.local/share/kio/servicemenus/` (7 service files + 1 script; permissions `rwx------` on some, which KIO treats as
"authorised"):

| file | entry (`Name=`) | applies to (`MimeType=`) | notes |
|---|---|---|---|
| `addtosteam.desktop` | Add to Steam | desktop files, executables, AppImage, shell scripts, DOS exe | TopLevel priority: would show on the owner's `steam-bigpicture.desktop` |
| `amalgam-search-here.desktop` | Search Here with Amalgam Search | folders | TopLevel (new today, Nov 21) |
| `com.anthropic.Claude.OpenInCode.desktop` | Open in Claude Code | folders | also in `~/.local/share/kservices5/ServiceMenus/` (KF6 scanning of `kservices5` is **UNCONFIRMED**) |
| `com.anthropic.Claude.SendTo.desktop` | Send to Claude | `all/all` | same duplicate |
| `file-minnow-search-here.desktop` | Search Here with File Minnow | folders | |
| `fsearch-here.desktop` | Search in this folder with FSearch | folders | |
| `SetAsWallpaperAndLockScreen.desktop` | Set as wallpaper and lockScreen | jpeg, png, svg, webp, avif | |
| `steamos-add-to-steam` | none (a script, not a service file) | | not a service menu |

`/usr/share/kio/servicemenus/`: `com.mitchellh.ghostty.desktop` (Open Ghostty Here, folders), `filelight.desktop` (View Disk
Usage Statistics, folders), `installfont.desktop` (Install..., fonts), `konsolerun.desktop` (Run In Konsole, executables).
`/usr/share/kservices6/ServiceMenus/steam.desktop` (Add to Steam, legacy location).
`KAbstractFileItemActionPlugin`s (`/usr/lib/qt6/plugins/kf6/kfileitemaction/`): compress and extract (Ark), forget,
gdrive, hide, `kactivitymanagerd_fileitem_linking_plugin`, kdeconnect (Send via KDE Connect), kio-admin, movetonewfolder,
setfoldericon, share, slideshow, snapshot, tags, wallpaper ("Set as Wallpaper").
All of these are loaded by `KFileItemActions` itself; **we write no code for them**, which is the strongest argument for
linking KIOWidgets.

## 5. Dolphin / KIO connection

### 5.1 Same folder, live updates

Plasma: `KDirModel` + `DirLister : KDirLister` (`fv-foldermodel.cpp:175`, `m_dirModel->dirLister()->setAutoUpdate(true)`, :241)
on the config `url`; a `KDirWatch` on `<desktop>/.directory` refreshes the folder's own icon (:453-456). `desktop:/` change
notices come through `kded6`'s desktopnotifier (section 2). Options for us:

| route | live updates | same behaviour as Plasma |
|---|---|---|
| Rust + `gio::FileMonitor` on `~/Desktop` | yes (inotify) | no: raw names, TryExec hiding, `.desktop` rename rules missing (section 2) |
| Qt helper `KDirLister` on `desktop:/` | yes, identical | **yes**: same worker, same display names and hiding; also handles `trash:/`, `smb:/`, `recentlyused:/` if a containment ever uses another `url` (the owner's `[ScreenMapping]` shows other URLs were used once) |

### 5.2 Opening things

Plasma: `KIO::OpenUrlJob(item.targetUrl())` (`fv-foldermodel.cpp:848`) with `setRunExecutables(true)` and
`setShowOpenOrExecuteDialog(...)`: executables ask unless they are a `.desktop` in the `desktop:/` root (:854), folders open
in the default file manager (Dolphin), `.desktop` files launch the app (`ApplicationLauncherJob`). **Same call in a helper
= same behaviour** (including the `kiorc` "Executable scripts" prompt). "Open in Dolphin / reveal": the file manager
D-Bus interface `org.freedesktop.FileManager1` is activatable on this session (LIVE, `busctl --user list`), and KIO wraps
it as `KIO::OpenFileManagerWindowJob` (`src/gui/openfilemanagerwindowjob.cpp`, tag v6.31.0; calls not read). Neither is in
Plasma's desktop menu today, so adding a "Show in Dolphin" entry would be an addition, not parity.

### 5.3 File operations and undo

All of these are KIO jobs in Plasma; the helper would run the same:

| action | job |
|---|---|
| copy / move (paste, drop) | `KIO::paste` (`PasteJob`), `KIO::drop` (`DropJob`), recorded for undo via `FileUndoManager::recordCopyJob` (`fv-foldermodel.cpp:2156`) |
| trash / delete / empty trash | `KIO::DeleteOrTrashJob` with `DefaultConfirmation` (:2357-2392) |
| restore from trash | `KIO::restoreFromTrash` |
| create | `KNewFileMenu` |
| link | `KIO::link` (:2155) |

**Undo IS shared between processes.** `FileUndoManagerPrivate` registers `/FileUndoManager` on the session bus and
connects `org.kde.kio.FileUndoManager` signals `lock`, `pop`, `push(QByteArray)`, `unlock` from ANY sender
(`fileundomanager.cpp:256-266`, kio v6.31.0); every process that records a job pushes the command to all others. So a
delete made on our desktop can be undone from Dolphin's Edit menu and the other way round, as long as all use KIO.
(What the undo stack does while a process is not running: it lives in memory in each process, so a job recorded while our
helper was down is unknown to it; **UNCONFIRMED** detail, not read.)

**Job UI needs a home.** `org.kde.kuiserver`, `org.kde.JobViewServer` (progress), `org.freedesktop.Notifications` and
`org.kde.klipper` are all owned by **plasmashell** right now (LIVE `busctl`). While plasmashell runs, copy progress and
errors keep showing; when plasmashell is gone they disappear unless our own notification/job server exists (already a
roadmap item). Plasma itself sets `KNotificationJobUiDelegate` on its paste (`fv-foldermodel.cpp:2217-2218`), so errors
there go to KNotification, not to a dialog.

### 5.4 Drag and drop

Plasma drag out (`fv-foldermodel.cpp:1191-1193`): `KDirModel::mimeData` = `KUrlMimeData::mimeDataTypes` plus
`KUrlMimeData::exportUrlsToPortal`: `text/uri-list` (most-local URLs, and as `text/plain`), `application/x-kde4-urilist`,
`application/x-kio-metadata`, `application/x-kde-source-id`, `application/vnd.portal.filetransfer` (document portal; only if
the portal is available) (`kurlmimedata.cpp:35-72,97-118,152,162,393`). Drop in (`:1239-1440`): `KIO::drop(QDropEvent*,
dir, flags)` returns a `DropJob` that shows the Copy/Move/Link/Cancel menu itself when no modifier decides
(`popupMenuAboutToShow`, :1371), plus the task manager's `text/x-orgkdeplasmataskmanager_taskurl` as a URL. Dropped
files get placed where dropped (`m_dropTargetPositions`, :241-268); dropping on a non-locked manual desktop switches
sorted desktops to Unsorted (`setUnsortedModeOnDrop`, :408-416).

For us on Wayland/GTK4: a `gtk::DragSource` offering `text/uri-list` (and `text/plain`, `application/x-kde4-urilist`) is enough
for Dolphin and other KDE apps to accept the drop (they build a KIO job from the URL list). A `gtk::DropTarget` for
`gdk::FileList` / `text/uri-list` receives drops from Dolphin. The Copy/Move/Link choice must be made by someone: either our
Rust code with a menu through `normandy-menu`, or the helper using `KIO::drop` with a synthetic `QDropEvent` (exactly what
Plasma does at `:1351`: `QDropEvent ev(pos, actions, mimeData, buttons, modifiers); KIO::drop(&ev, target)`), so the
**same** popup menu and conflict handling appear. Recommended: the helper (`DropJob` includes the menu, undo
recording and `desktop:/` rules). Wayland detail: DnD actions reported by GTK must be mapped to Qt actions;
**UNCONFIRMED**.

### 5.5 Clipboard compatible with Dolphin

Copy: `text/uri-list` (+ the other `KUrlMimeData` formats); Cut: the same with `application/x-kde-cutselection` set to `1`
(`KIO::setClipboardDataCut`, `paste.h:54`). Paste: `KIO::paste()` reads them. `pastejob.cpp` has no `x-special/gnome-copied-files`
handling (grep found nothing), so GNOME-style cut markers are not honoured by KIO; **GTK files managers' copies still paste
as copy of the URI list**. Wayland subtlety: a client only receives clipboard data while it has keyboard focus. The
simplest split: the Rust layer (focused when the user presses Ctrl+C / Ctrl+V) owns the `gdk::Clipboard` work: put
`text/uri-list` + `application/x-kde-cutselection` through a `gdk::ContentProvider`, and on paste read those formats and
hand `(urls, cut)` to the helper, which builds a `QMimeData` and calls `KIO::paste`. For the menu's "Paste" enabled/disabled
state and text the Rust side passes the clipboard's mime list/URLs in the `PopupFiles` context (the helper's own overlay
does take focus while a menu is open, but relying on that is **UNCONFIRMED**).

### 5.6 Trash and rename

Trash = `trash:/` KIO worker (`kio_trash.so` installed, LIVE); the desktop's Move to Trash is `DeleteOrTrashJob`, identical for
Dolphin. A trash link on the desktop is a `.desktop` of type Link with `URL=trash:/` (`fv-foldermodel.cpp:2013-2018`);
the owner has none now. Rename: Plasma edits inline (`RenameEditor.qml`, `renameInline` = click on the label of a selected
icon in double-click mode) or via the Rename action; the work is a KIO rename on the `desktop:/` URL.

### 5.7 What goes where

| part | live in | why |
|---|---|---|
| layer-shell surface, drawing icons and labels (white + shadow, 2 lines, cell sizes from 1.2), hit testing, selection, rubber band, inline rename editor, gridless placement and its persistence, GTK DnD source/target, Ctrl+C/V/Delete/F2/Enter key handling | **Rust** (`gtk4-layer-shell`, like the panel and launcher) | it is our look and our free-form layout; GTK has the surface |
| listing, live updates, display names, icon names, overlays, thumbnails, `desktop:/` rules | **Qt/KF6 helper** (`KDirLister`, `KFileItem`, `KIO::PreviewJob`) | exact parity (sections 2, 3) |
| menus (Create New, Open With, service menus, Properties) | **normandy-menu** (new `PopupFiles`) | needs live QActions (`KNewFileMenu`, `KFileItemActions`) styled by Kvantum |
| file jobs (paste, drop, trash, delete, undo, open, properties) | **Qt/KF6 helper** | same jobs as Plasma and Dolphin; shared undo stack |
| settings store (our own, read at start from Plasma's files, then ours) | Rust (reads), see Q1 | |

Whether the helper is the existing `normandy-menu` process (one process, already links KF6 Service and libtaskmanager) or a
new `normandy-files` binary (a hang or crash in a KIO dialog would not take the menus and the task service with it) is
Q4.

## 6. Dependencies (owner approves each later)

Nothing is added by this research. For the plan above, all libraries are already installed (`kio 6.31.0`; CMake targets
exist, `docs/research-context-menus.md` 7.3):

| library | for | licence | note |
|---|---|---|---|
| `KF6::KIOCore` | `KFileItem`, `KDirLister`, jobs, `KUrlMimeData` helpers | LGPL-2.0-only OR LGPL-3.0-only (as in kio's headers) | already a runtime dependency of libtaskmanager |
| `KF6::KIOGui` | `OpenUrlJob`, `ApplicationLauncherJob`, `PreviewJob`, `OpenFileManagerWindowJob` | same | |
| `KF6::KIOWidgets` | `KDirModel`, `KFileItemActions`, `KPropertiesDialog`, `FileUndoManager`, `DeleteOrTrashJob`, `PasteJob`/`DropJob` | same | |
| `KF6::KIOFileWidgets` | `KNewFileMenu`, `KFileCopyToMenu` (not needed), `KFilePreviewGenerator` | same | |
| `KF6::ConfigWidgets` (`KStandardAction`) | Cut/Copy/Rename/Undo action text and icons | LGPL-2.0-or-later (**UNCONFIRMED**) | optional: we can write the labels |
| `KF6::Notifications` (`KNotificationJobUiDelegate`) | job errors to notifications | LGPL-2.1-or-later (**UNCONFIRMED**) | optional |
| `KF6::CoreAddons` (`KDesktopFile` is in `KF6::ConfigCore`/`CoreAddons`) | `.desktop` reading | LGPL | already pulled in |

**Do not copy** `foldermodel.cpp`, `positioner.cpp`, `viewpropertiesmenu.cpp`, `removeaction.cpp`, `FolderItemDelegate.qml`
(plasma-desktop, GPL-2.0-or-later: `desktopschemehelper.cpp:5` and `FolderTools.js:4` carry that header; the others were
not individually checked): the plan uses KF6 libraries, not Plasma's plugin. `kio_desktop.cpp`
(plasma-workspace) is a worker we only talk to over KIO, not link. Rust side: no new crate if the helper is reached over the
session bus with `gio::DBusProxy` as `common/src/menu_client.rs` does (zbus is not in the tree). `serde_json` is not in the
tree either ("no serde in the tree", `menu_client.rs:10`); positions/rows JSON would use the existing hand-written
serialiser or a new crate (owner's call, later).

## 7. Setting -> current value -> our layer's behaviour

For containment (output, current activity); "358" = laptop Default, "447" = second screen Default, "445/519" = Study.

| setting | current value | our layer |
|---|---|---|
| folder (`url`) | `desktop:/` (= `~/Desktop`) | same URL, through the helper's `KDirLister` |
| `iconSize` | 358: `1` (32 px); others default `3` (64 px) | read it and use the same px; a gridless layer keeps icon box sizes |
| `sortMode` | 358: `-1` (manual); others `0` (Name) | `-1`: free placement (the point of the layer); `>= 0`: sorted flow, same order (`sortDesc`, `sortDirsFirst`) |
| `arrangement` / `alignment` | default Rows / Left | only matters for sorted flow and for converting old cell positions; read and respect |
| `positions` (cell grid per resolution) | 358: 8 resolutions, mostly stale names | one-time import: for current resolution convert `(stripe,pos)` to pixel with the cell formula (1.2), drop names with no file; then our own pixel store (Q2) |
| `locked` | default false | respect; an "Icons > Locked" entry writes OUR store |
| `labelWidth` / `textLines` | default 1 / 2 | same cell sizes and 2-line labels |
| `previews` / `previewPlugins` | default on / empty | on, plugin list from the helper (`defaultPlugins()`) |
| `popups` | default true | v2 (folder hover popups); no folders on the owner's desktop now |
| `toolTips` | default false | no tooltip except truncated labels |
| `selectionMarkers` | default true, only in single-click mode | no effect for double-click; implement only if `SingleClick=true` |
| `renameInline` | default true (double-click mode only) | click on a selected icon's label starts the inline editor |
| `filterMode` / `filterPattern` / `filterMimeTypes` | defaults (show all) | apply in the helper's listing |
| `showHiddenFiles` | default false | pass to `KDirLister::setShowHiddenFiles` |
| `useTypeAhead` | default false | type letters opens KRunner in Plasma; ours: later |
| `kdeglobals SingleClick` | absent = false | double-click opens; honour the key if the owner changes it |
| `kdeglobals ShowDeleteCommand` | `true` | menu shows Move to Trash AND Delete |
| icon theme `YAMIS-Citadel` | | GTK theme lookup with `with_kde_fallbacks` |
| general font `Slider,10` | | label font = the app font |
| `kiorc` confirmations | Delete and Empty Trash ask | automatic, because the helper runs the same KIO jobs |
| `trashrc Empty` | `false` | "Empty Trash" enabled for a trash link |
| `dolphinrc ShowCopyMoveMenu` | `[ContextMenu] true` | Plasma ignores it on the desktop; we omit Copy/Move To to match |
| `[ScreenMapping]` | item -> screen per activity | Q3 |
| `[ActionPlugins][0]` | right = context menu, middle = paste PRIMARY selection | right as 4.1; middle-click paste optional (primary selection, Wayland focus rules) |
| wallpaper plugin | video / image, drawn by plasmashell | not ours; the layer sits above it (risk R2) |

## 8. Menu table (entry -> API -> verbatim / reimplement / drop)

| entry | API | class |
|---|---|---|
| Create New | `KNewFileMenu` | verbatim |
| Paste / Paste One File | `KIO::pasteActionText`, `KIO::paste` | verbatim |
| Undo | `KIO::FileUndoManager` | verbatim |
| Empty Trash | `KIO::DeleteOrTrashJob` | verbatim |
| Icons submenu (Sort By, Icon Size, Arrange, Sort Alignment, Show Previews, Locked) | none (plasma-desktop code) | reimplement, our settings |
| Open / Open With / Open With... | `KFileItemActions::insertOpenWithActionsTo` | verbatim |
| Show Target | `QAction` + open target | reimplement |
| Cut, Copy | `KUrlMimeData`, `KIO::setClipboardDataCut` | verbatim data |
| Rename... | `KIO::moveAs`; GTK inline editor | reimplement (UI), job verbatim |
| Move to Trash, Delete | `KIO::DeleteOrTrashJob` | verbatim (Shift flip: reimplement if `ShowDeleteCommand=false`) |
| Actions: service menus, Ark, KDE Connect, tags, ... | `KFileItemActions::addActionsTo` | verbatim |
| Copy To / Move To | `KFileCopyToMenu` | omit (not on the desktop today) |
| Properties | `KPropertiesDialog` | verbatim |
| Display Configuration | `kcm_kscreen` launch | verbatim-ish |
| Desktop and Wallpaper, Enter Edit Mode, Add Widgets, Add Panel, Activity Switcher, Remove, Lock/Logout, wallpaper plugin actions, Configure shortcuts / Open Terminal / Show KRunner | plasmashell | drop (replace with our own settings entry) |
| (not in Plasma's menu) Show in Dolphin, Refresh | `OpenFileManagerWindowJob`; `KDirLister::updateDirectory` | optional additions |

## 9. Open questions for the owner (recommended first)

**Q1. Where do our layer's settings live (icon size, sort, locked, and so on)?**
- (Recommended) Read Plasma's appletsrc read-only as the starting point, keep our own settings file for every change
  (new `~/.config/normandy-shell/desktop-icons.*`). Two programs never write the same file, so plasmashell and our layer
  cannot corrupt each other; "same settings" holds on day 1 and drifts only when the owner changes them in OUR menu.
- Write back into appletsrc: true two-way sync, but plasmashell rewrites the whole file and `[Containments][N][General]`
  at any time; a lost-update race is likely (R1).
- Own file only, no import: simplest, but breaks "respects the same settings".

**Q2. Gridless positions: keep Plasma's cell positions or free pixels?**
- (Recommended) Free pixel positions in our own store, imported once from the grid of the current resolution (cell sizes
  from the formula in 1.2), keyed by item URL and output; sorted modes (`sortMode >= 0`) keep Plasma's flow.
- Keep the grid and store cells: exact parity but not "gridless".
- Snap-to-grid toggle: pixel store plus an optional snap.

**Q3. Which items on which screen/activity?** (`[ScreenMapping]`, 1.4)
- (Recommended) Start with every item on the primary output only and our own per-output store; import `screenMapping` for
  the owner's two screens later (read-only, drop stale names).
- Import `screenMapping` now (more code; its serialisation has stale and sensitive entries).
- Show all items on every output.

**Q4. One process or two for the KF6 side?**
- (Recommended) Extend `normandy-menu` for menus (`PopupFiles`) and run the model and jobs in a separate small `normandy-files`
  binary (crash and hang isolation: KIO dialogs, `KPropertiesDialog`, drop menus).
- Everything inside `normandy-menu`: one process, one KF6 start; a stuck KIO dialog also stalls menus and the task service.
- No helper, Rust + gio only: no new dependency, but loses `desktop:/` rules, overlays, thumbnail creation, service menus
  (section 3.2 and 4.3). Not recommended given the "same" requirement.

**Q5. How do Plasma's own icons go away while plasmashell still draws the wallpaper (R2)?**
- (Recommended) Develop and test the layer against an output/folder where Plasma's icons are not in the way (a test
  `url` override), and defer hiding Plasma's icons to the plasmashell-optional step; decide then.
- Hide them now by setting a filter in the appletsrc `[General]` (`filterMode=1` with an impossible pattern) and restarting
  plasmashell: touches the config we mirror and restarts the video wallpaper, so not advisable.
- Cover them: impossible while the wallpaper is a video drawn by plasmashell.

**Q6. Scope of v1 on parity extras.** Folder hover popups, middle-click paste, selection markers (single-click mode only),
type-ahead, trash-link icons: (Recommended) skip all in v1; add only on request.

## 10. Risks

- **R1. Two writers.** Plasmashell owns `plasma-org.kde.plasma.desktop-appletsrc` and rewrites `[General]` positions on
  every resolution/screen change (`savePositionsConfig` also stores `lastResolution`, `changedPositions`). A second writer
  loses updates. Mitigation: read-only import, own store.
- **R2. Plasma's desktop is still running underneath.** Its Folder View draws the same icons; ours doubles them. Which
  stacks higher, a layer-shell `Bottom` surface or plasmashell's desktop window, and whether Plasma's icons can be
  hidden without editing its config, are **UNCONFIRMED** (not tested; test needs an owner-approved run). The video wallpaper
  is plasmashell's, so our layer must not be opaque.
- **R3. Focus and keyboard on a background layer.** Keys (Ctrl+C/V, Delete, F2, Enter, arrows) need keyboard focus on a
  layer surface at `Bottom`: `OnDemand` interactivity (gtk4-layer-shell) gives focus on click; selection on one desktop
  must clear when another surface gets focus. Also, Wayland clipboard data reaches only the focused client (5.5).
  Windows above hide the layer; drag from it needs the desktop visible ("Show Desktop" or empty workspace).
- **R4. Multi-screen and per-containment settings.** Four containments, two screens, two activities (1.1); defaults differ
  between 358 and 447. The layer needs the current activity (`org.kde.ActivityManager`, on the bus) and the output name
  mapping to Plasma's screen number (`lastScreen`); the screen-number order in Plasma is not the connector name
  (**UNCONFIRMED** mapping).
- **R5. `desktop:/` semantics.** `.desktop` rename rewrites `Name=`, TryExec hides entries, a non-writable launcher is
  copied to `~/.local/share/applications` (section 2). Any plain-filesystem rename or delete from our code would break
  these; all writes must go through KIO on `desktop:/` URLs.
- **R6. Job UI vanishes with plasmashell.** Progress and errors currently go to plasmashell's kuiserver/JobViewServer and
  notification server (5.3).
- **R7. KIO is not an ABI promise across Plasma updates for helper code built against plasma-workspace** (`libtaskmanager`
  already has this risk in `menu/README.md`); the KF6 libraries above follow the KF6 ABI, so the files helper is safer than
  the task service.
- **R8. Position data hygiene.** Plasma's config contains stale, sensitive file names (1.3/1.4); an importer must drop entries
  with no file and never log the lists.
- **R9. Service-menu trust.** `KFileItemActions` runs `.desktop` service menus that execute commands; some owner files are
  `rwx------`. KIO decides authorisation; our helper inherits it, so behaviour matches Dolphin's, but it also means a
  menu click can run arbitrary commands, same as today.

## 11. What was NOT verified

- Exact `KIconUtils::addOverlays` placement/size; which `KOverlayIconPlugin`s exist here.
- `KFileItemActions` scanning of `~/.local/share/kservices5/ServiceMenus` and `/usr/share/kservices6/ServiceMenus` in
  KF 6.31 (the same entries exist under `kio/servicemenus`, so the visible result is probably unaffected).
- Dolphin's own reading of `ShowCopyMoveMenu` (`[ContextMenu]` vs `[General]`).
- The translation domain name for the Folder View strings (for matching labels in other languages).
- Behaviour of Qt dialogs parented to a layer-shell overlay; GTK-to-Qt drag action mapping.
- Which activity is current, and Plasma screen-number to connector mapping.
- Whether the Smart Video Wallpaper plugin adds desktop-menu actions.
- `fv-*` files are from the `Plasma/6.8` branch (see section 0).

## Files created for this research

All under `scratch/desktop-research/` (no Python helpers were needed; every file is a plain `gh api` download, and the
only other write is this document). Useful: `main.xml`, `positioner.cpp`, `screenmapper.cpp`, `khintssettings.cpp`,
`FolderTools.js`, `FolderItemDelegate.qml`, `paste.cpp`, `kio_desktop.cpp`, `fileundomanager.cpp`, `kfileitem.cpp`,
`kdirmodel.cpp`, `kurlmimedata.cpp`, `previewjob.cpp`, `thumbnailcache_p.cpp`. Yielded nothing for the questions asked
(safe to delete later, see the handback): `file.cpp`, `file_unix.cpp`, `pastejob.cpp`.
