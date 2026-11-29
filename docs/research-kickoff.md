# Research: KDE Plasma 6.8 Kickoff, feature by feature (for normandy-launcher)

Date: 2026-11-20. Installed here: `plasma-desktop 6.8.2-1.1`, `plasma-workspace 6.8.2-1.1` (also `kservice 6.31.0`,
`krunner 6.31.0`, `plasma-activities(-stats) 6.8.2`, `kmenuedit 6.8.2`, `appstream-qt 1.2.3`; Discover is NOT installed).
This describes BEHAVIOUR in our own words. The sources are GPL/LGPL; nothing here is copied code, and a port must be
written from this description, not from the files.

Sources read (upstream branch `Plasma/6.8`; tag `v6.31.0` for kservice/krunner's resultsmodel), copies in `scratch/kickoff-src/`
(created by this research; removal command is in the hand-back report). Citations are `file:line` of those copies.
`applets/kickoff` has NO C++ (only QML, `code/tools.js`, `main.xml`, `metadata.json`); all behaviour that looks native
(menus, models, runners) is in plasma-workspace `applets/kicker`. Not read (assumed unimportant, say so if wrong):
`DropAreaListView.qml`, `HorizontalStackView.qml`, `VerticalStackView.qml`, `EmptyPage.qml`'s internals, `config.qml`,
`metadata.json`, kicker's `draghelper.cpp`, `abstractmodel.cpp`, `placeholdermodel.cpp`, `forwardingmodel.cpp`, kmenuedit's
own code, Kirigami's `Icon`, krunner's `RunnerManager`.
Paths: `plasma-desktop/applets/kickoff/*` = **K/** , `plasma-workspace/applets/kicker/*` = **KI/**.
Marks: **core** = needed for a faithful port, **minor** = polish. **UNCONFIRMED** = not proven by the sources.

Contents: 0 architecture, 1 context menus, 2 other features, 3 app list correctness and differences from
`launcher/src/data.rs`, 4 things asked about that are NOT in 6.8, 5 open questions.

---------------------------------------------------------------------------------------------------------------------

## 0. How Kickoff is built (needed to read the rest)

- A QML plasmoid (K/main.qml) on top of the shared C++ "Kicker" models (KI/). One `RootModel` (K/main.qml:51-82) feeds
  the left sidebar. It is configured: `flat: true` (categories, no sub-categories), `sorted: alphaSort`,
  `showSeparators: !sorted && applicationsDisplay != 0`, `showRootSeparator`, `showTopLevelItems: true`,
  `showAllApps: true`, `showAllAppsCategorized: false`, `showRecentApps/Docs: false`, `showPowerSession: false`,
  `showFavoritesPlaceholder: true`, `highlightNewlyInstalledApps` from config.
- Sidebar rows built by `RootModel::refresh` (KI/rootmodel.cpp:347-626), in order: **Favorites** (icon `bookmarks`,
  :574), **All Applications** (icon `applications-all-symbolic`, :80, :556), a **separator** (:605-608), then one row per
  menu category (icon and caption come from the menu's `.directory` file) and any top-level loose apps.
  Sidebar index 0 = Favorites, 1 = All Applications, 2 = the separator, 3+ = categories (K/ApplicationsPage.qml:141-147,
  :266-285).
- Pages: tab bar at the bottom (Applications | Places). Search replaces the whole central area (FullRepresentation).
- Every row has a model "role set": display, decoration (icon), compactName, description, favoriteId, url, group,
  isNewlyInstalled, hasActionList, actionList, disabled, isSeparator... (KI/appsmodel.cpp:134-196).
- Actions are dictionaries `{text, icon, actionId, actionArgument, type: title|separator, subActions, checkable, checked,
  enabled}` (KI/actionlist.cpp:52-84; K/ActionMenu.qml:54-68).

---------------------------------------------------------------------------------------------------------------------

## 1. RIGHT-CLICK (context) MENU

### 1.0 How it opens (core)

- Right mouse button: opens on PRESS, at the pointer position (K/AbstractKickoffItemDelegate.qml:238-241), like Qt
  Widgets. Menu key on the keyboard: `Keys.onMenuPressed` opens it for the current item, relative to the item
  (K/KickoffListView.qml:256-262; K/KickoffGridView.qml:219-225). Touch: long-press (TapHandler, :249-251).
- An item shows a menu only if the model says it has one: `hasActionList = favoriteId !== null || model.hasActionList`
  (:45). The list is `model.actionList` plus the favourites item (below). If the final list is empty, no menu opens
  (:99).
- Menu is a QMenu (`PlasmaExtras.Menu`), placement "below, left aligned" (K/ActionMenu.qml:28-33). Item text with `&` is
  escaped to `&&` for jump-list actions and "Open with" entries (so `&` shows literally).
- Titles are disabled, bold section labels (`type: title`); `type: separator` draws a line; `subActions` makes a submenu;
  `checkable/checked` makes a check item (K/ActionMenu.qml:54-68). QMenu collapses repeated/leading/trailing
  separators by default; the sources emit some doubled separators (see 1.1). **Port: collapse them.**
- Clicking an item: favourite actions (`_kicker_favorite_*`) are handled in QML directly; everything else is sent to the
  model's `trigger(row, actionId, argument)`. If it returns true and "Keep Open" is off, the popup closes
  (K/code/tools.js:131-148; K/ActionMenu.qml:78-89). Adding to desktop/task manager/panel returns false, so the popup
  STAYS open (KI/appentry.cpp:437-438, bug 390585 comment).
- Rows that get **no menu at all**: sidebar rows (Favorites, All Applications, categories, separator), tab buttons,
  header and footer buttons, leave/power buttons, the overflow "Session/Power/More" menu items. Sidebar rows have
  `favoriteId == ""` (not null) so `hasActionList` is true, but their action list is empty and `createFavoriteActions`
  returns null for an empty id, so nothing opens (KI/appsmodel.cpp:152, :168-188; K/tools.js:22).

### 1.1 Application (grid or list; All Applications, categories) and Favourite application (core)

Source: `AppEntry::actions()` (KI/appentry.cpp:355-417) plus the favourites action inserted by QML
(K/AbstractKickoffItemDelegate.qml:71-97). The final order, top to bottom. "Cond" = when shown.

| # | Label (exact) | Icon | Cond | What it does |
|---|---|---|---|---|
| 1..n | each **jump-list action** from the .desktop `[Desktop Action x]` (label = its `Name`, icon = its `Icon`) | action icon | entry is a plain app (not itself a jump-list action, appentry.cpp:359); actions with empty `Name` skipped (actionlist.cpp:227) | launches the action's `Exec` (KIO ApplicationLauncherJob on the KServiceAction), returns true so the popup closes (appentry.cpp:443-446) |
| (special) | for `systemsettings.desktop` only: the 5 most used System Settings modules instead of its .desktop actions | module icon | activity stats query `AllResources / Agent org.kde.systemsettings / HighScoredFirst / Limit 5`; if fewer than 5 results the normal .desktop actions are used (actionlist.cpp:216-222, :240-269) | launches that module's service |
| sep | separator | | only if the jump-list list is non-empty (appentry.cpp:361-363) | |
| fav | **Remove from Favorites** | `bookmark-remove` | app is already a favourite (tools.js:31-34) | `favoriteModel.removeFavorite(id)` (unlinks from ANY activity, see 1.9) |
| fav | **Add to Favorites** | `bookmark-new` | not a favourite and `count < maxFavorites` (always true: maxFavorites = -1) | `addFavorite(id)` links to `:global` |
| fav (multi activity) | **Show in Favorites** (icon `favorite`), a submenu | | `activities.length > 1` replaces the two items above (tools.js:47-128) | submenu: see 1.9 |
| add | **Add to Desktop** | `list-add` | desktop containment of this screen/activity exists and is Mutable (containmentinterface.cpp:60-67), and the system is not SystemImmutable (appentry.cpp:370-379) | Folder-view desktop: calls its `addLauncher(file://entryPath)`; any other desktop: creates an `org.kde.plasma.icon` applet on it with that URL (containmentinterface.cpp:161-182) |
| add | **Pin to Task Manager** | `pin` | the Kickoff sits in a panel (`org.kde.panel`) that contains a task manager (ids `org.kde.plasma.taskmanager`, `.icontasks`, `.expandingiconstaskmanager`, containmentinterface.cpp:27-31) whose `supportsLaunchers` is true AND the app is NOT already pinned there (actionlist.cpp:157-162) | calls the task manager's `addLauncher(file://entryPath)` (containmentinterface.cpp:191-206). If already pinned: NO item, and no Panel fallback either (the `else if` belongs to the outer if, actionlist.cpp:157-166) |
| add | **Add to Panel (Widget)** | `list-add` | only when the task-manager branch is unavailable (no task manager / not supported) and the panel is Mutable (actionlist.cpp:163-166; containmentinterface.cpp:69-74) | creates an `org.kde.plasma.icon` applet in the panel with the .desktop URL (containmentinterface.cpp:185-188) |
| recent | title **Recent Files** (disabled) then up to **5** file entries (label = file name, icon = file's icon), then **Forget Recent Files** (`edit-clear-history`) | | the app has used files in the CURRENT activity: activity-stats query `UsedResources / RecentlyUsedFirst / Agent(storageId without .desktop) / Type any / Activity current / Url file` (actionlist.cpp:285-292); loop stops at 6 list entries incl. the title (:299); entries that are not regular files are skipped (:312-313) | file entry: opens that file with THIS app (if the app does not handle the file's MIME type, with the preferred app for that MIME type instead, actionlist.cpp:368-380), via ApplicationLauncherJob. Forget: `KRecentDocument::removeApplication(storageId)` + `forgetResources(same query)` (actionlist.cpp:339-359); returns false (popup stays open) |
| sep | separator | | after recents if any (appentry.cpp:383) | |
| extra | one item per action found in **additional action files** (see below) | action's icon | `plasma/kickeractions/*.desktop` under any XDG data dir; `X-KDE-OnlyForAppIds` empty or containing this app's storage id (without `.desktop`) and `X-KDE-ExcludeAppIds` not containing it (actionlist.cpp:455-482) | runs that action's Exec with the app's .desktop path as the URL (actionlist.cpp:484-502). **On this machine** `/usr/share/plasma/kickeractions/steam.desktop` (package steamos-add-to-steam) has no OnlyForAppIds, so "Add to Steam" appears in EVERY app's menu |
| sep | separator | | after extras if any (appentry.cpp:388) | |
| sep | separator | | always for `isApplication()` (appentry.cpp:397-398); can double up with the previous one | |
| edit | **Edit Application…** | `kmenuedit` | service is an application AND not system-immutable (KIOSK) | starts `kmenuedit` with the menu id as argument (`/` if none): finds service `org.kde.kmenuedit`, runs its Exec with `[arg]` (processrunner.cpp:17-35; actionlist.cpp:388-408). Returns true (closes popup) |
| manage | **Uninstall or Manage Add-Ons…** | icon of the app that handles `x-scheme-handler/appstream` (here: Pamac's `org.manjaro.pamac.manager`) | plasma-workspace built with AppStreamQt (here yes) AND some app is registered for `x-scheme-handler/appstream` (actionlist.cpp:414-432) | loads the AppStream pool, finds the component whose `launchable desktop-id` = `<desktopEntryName>.desktop`, opens URL `appstream://<component id>` with `QDesktopServices::openUrl` (actionlist.cpp:434-453). No component found: nothing happens. Discover is not required, any appstream handler works |

Notes on the table:
- The favourites item goes **before the first of `addToDesktop/addToTaskManager/addToPanel`**; if none of those is
  present it is **appended after a separator** (K/AbstractKickoffItemDelegate.qml:85-93). So the usual layout is:
  jump list, separator, Favorites item, Add to Desktop, Pin to Task Manager / Add to Panel, Recent Files..., etc.
- The "add launcher" items are suppressed when the entry is a jump-list action shown as an entry (appentry.cpp:374).
- If `immutability == SystemImmutable`, the list stops after the additional actions: no add-launcher, no Edit, no
  Uninstall, no drag (appentry.cpp:391-395; AbstractKickoffItemDelegate.qml:52-53).
- "Hide Application", "Unhide Applications in this Submenu / in '%1'": coded in KI/ but gated on the applet config having a
  `hiddenApplications` key (appentry.cpp:403-413; appsmodel.cpp:224, :253, :278). Kickoff's `main.xml` has no such key,
  so **these never appear in Kickoff** (they exist for Kicker/Kickerdash).
- Application name format does not change the menu.

### 1.2 Favourite file / folder / URL (the Favorites page can hold these) (core, minor for URLs)

`FileEntry::actions()` (KI/fileentry.cpp:87-94, no isFile check for the list itself) + favourites item appended after a
separator (no add-launcher items exist in this list):

1. title **Open with:** (disabled) , then one item per application that handles the file's MIME type
   (`KApplicationTrader::queryByMimeType`, label = app Name, icon = app icon), then a separator. These two parts only if
   at least one handler exists (actionlist.cpp:86-103). Click: opens the file with that app, closes popup
   (actionlist.cpp:124-140).
2. **Properties** (`document-properties`) opens KDE's file properties dialog; popup stays open (actionlist.cpp:105-121).
3. separator, then **Remove from Favorites** (`bookmark-remove`) (or the multi-activity submenu).

Default action (click): `KIO::OpenUrlJob` with the "open or execute" dialog (fileentry.cpp:102-107).

### 1.3 Recent application (Places > History / Frequently Used, application rows) (core)

`RecentUsageModel::appData` (KI/recentusagemodel.cpp:242-270). Both History and Frequently Used are `RecentUsageModel`
with usage `AppsAndDocs` (ordering Recent / HighScored). Order:

1. jump-list actions (as 1.1) , 2. Recent Files block (as 1.1: title, up to 5, Forget Recent Files)
3. separator (only if 1 or 2 not empty)
4. **Forget Application** (`edit-clear-history`): removes that app from the activity statistics of the current activity
   (`ResultModel::forgetResource`, :452-463). Popup stays open.
5. **Forget All** (`edit-clear-history`; for AppsAndDocs the label is plain "Forget All", :522-535): `KRecentDocument::clear()`
   and `forgetAllResources()` (:467-474), clearing apps AND files of this list.
6. then (appended by QML, no add-launcher items present) separator + **Add to / Remove from Favorites** (favourite id =
   storage id, e.g. `org.kde.dolphin.desktop`, :231).
There is **no** Add to Desktop / Pin / Edit / Uninstall for recent applications.

Rows only exist for apps still installed (InvalidAppsFilterProxy hides uninstalled ones, :56-80).

### 1.4 Recent file or folder (Places > History / Frequently Used, file rows) (core)

`RecentUsageModel::docData` (KI/recentusagemodel.cpp:368-389). Order:

1. **Open with:** title + one item per handler app, separator, **Properties** (as 1.2),
2. separator,
3. **Open Containing Folder** (`folder-open`): `KIO::highlightInFileManager({url})` (selects the file in the file
   manager; D-Bus `org.freedesktop.FileManager1.ShowItems` with a fallback, UNCONFIRMED which) (:464-466),
4. **Forget File** or **Forget Folder** (`edit-clear-history`; "Folder" if it is a directory or a Places entry):
   `KRecentDocument::removeFile(url)` + `forgetResource(row)` (:443-463),
5. **Forget All** (same as 1.3 item 5),
6. then separator + **Add / Remove from Favorites** (favourite id = the file URL).

Left-click opens with `KIO::OpenUrlJob` (open-or-execute dialog on, :405-409).
Not present: "Show Contents", "Copy path", "Move to trash".

### 1.5 Computer page rows (core for apps, UNCONFIRMED for places)

- **System applications** at the top (default `systemsettings.desktop, org.kde.kinfocenter.desktop, org.kde.discover.desktop`,
  K/main.xml:36-39; entries that do not resolve are dropped) are `AppEntry`s from `SimpleFavoritesModel` (KI/simplefavoritesmodel.cpp:74-81),
  so they get the **full application menu of 1.1** (including Add to Favorites).
- **Show KRunner** row (icon `plasma-search`, description "Search, calculate, or run a command", only if KAuthorized
  `run_command`; click = D-Bus `org.kde.krunner /App display()`, computermodel.cpp:80-117): no menu.
- **Places / devices** (KFilePlacesModel without hidden places and without fixed devices; non-devices first, devices last,
  computermodel.cpp:47-66): non-device places expose their URL as `favoriteId`, so the only possible menu is
  **Add to Favorites** / **Remove from Favorites** (a URL placed under the documents agent). These models return no
  `actionList`, so `Array.from(model.actionList)` in `openActionMenu` (AbstractKickoffItemDelegate.qml:74) is applied to
  `undefined`; this very likely throws a TypeError and no menu opens. **UNCONFIRMED**: treat as "no menu" for places and
  devices unless tested live. Click: non-device place -> `KIO::OpenUrlJob(url, inode/directory)`; unmounted device ->
  Solid `setup()` then opens the mount point when done (computermodel.cpp:228-281).

### 1.6 System / leave actions (Sleep, Restart, Shut Down, Lock, Log Out, ...) (core)

No context menu on the footer buttons or on the overflow menu entries (they are `PC3.ToolButton` / `PlasmaExtras.MenuItem`,
K/LeaveButtons.qml:113-155, :209-226). They are plain buttons with a tooltip when icon-only (:128-130). `SystemEntry`
has no `actions()` (KI/systementry.cpp, KI/abstractentry.cpp:83-91). See 2.7 for what each does.

### 1.7 Search results (Kickoff search view) (core)

`RunnerMatchesModel` role `actionList` (KI/runnermatchesmodel.cpp:127-219). A result gets a menu if its runner is
`krunner_services` OR the runner object has any QAction children (:128).

1. **The runner's own actions for that match** (label, icon from KRunner; e.g. file results "Open Containing Folder", calculator "Copy to Clipboard"...). Click: `RunnerManager::run(match, action)` (:235-239).
   For matches of other runners (files, settings, calculator, etc.) THIS IS THE WHOLE MENU (:147-149); there is no
   favourites item (favoriteId only exists for services results, :96-99).
2. Only when the runner is `krunner_services` or `krunner_systemsettings` AND the result's data URL is `applications:<id>`
   AND it is not itself a jump-list-action result (`?action=` in the URL, :160-164) AND the service resolves:
   - separator (if runner actions came first), jump-list actions + separator,
   - add-launcher items (Add to Desktop / Pin to Task Manager / Add to Panel (Widget)) unless system-immutable,
   - Recent Files block,
   - separator if either of those two was shown,
   - additional (`kickeractions`) actions + separator,
   - (not if system-immutable) **Edit Application…**, **Uninstall or Manage Add-Ons…** (no separator before them, differs from 1.1).
3. For `krunner_services` results the QML inserts **Add/Remove Favorites** before the first add-launcher item or appends
   it after a separator (same rule as 1.1). `favoriteId` = the match data string (`applications:<id>`).
All handled actions are the same functions as 1.1 (:254-267). Left-click / Enter: `RunnerManager::run(match)` (:243).

### 1.8 Right-click on the panel launcher button itself (minor)

Plasma adds "Edit Applications…" (`kmenuedit`, hidden if SystemImmutable) to the widget's own context menu
(K/main.qml:356-363), next to Plasma's standard widget entries (Configure..., Show Alternatives..., Remove...), which are
Plasma's, not Kickoff's.

### 1.9 The "favourites" actions in detail (core)

K/code/tools.js:21-129. All via the model `KAStatsFavoritesModel` (KI/kastatsfavoritesmodel.cpp). Shown only if the
favourites model is enabled and the row has a non-empty favourite id.

- **Single activity** (`activities.length <= 1`): one item, "Remove from Favorites" (`bookmark-remove`) if
  `isFavorite(id)` else "Add to Favorites" (`bookmark-new`).
- **Several activities** (`activities.length > 1`): one item "Show in Favorites" (icon `favorite`) with a submenu:
  1. **On All Activities** (checkable; checked iff linked to `:global`). Click: if checked -> `removeFavoriteFrom(id, "")`,
     else `setFavoriteOn(id, "")` (unlink from every activity with `:any`, then link to the activity string `""`; the empty
     string is the "all activities" link as stored in the database, `:global` in the query; exact meaning of `""` for
     kactivitymanagerd is **UNCONFIRMED**, `addFavorite` uses the explicit `:global`) (kastatsfavoritesmodel.cpp:717-734).
  2. **On the Current Activity** (checkable; checked iff linked to the current activity and not global). Click: if
     linked to all -> `setFavoriteOn(id, current)` (replace global by this one); elif linked to current ->
     `removeFavoriteFrom(id, current)`; else `addFavoriteTo(id, current)`.
  3. separator
  4. one checkable item per activity (name from the activity manager), same three-way rule.
- Model operations and their D-Bus (KI/kastatsfavoritesmodel.cpp:649-735; plasma-activities-stats resultwatcher.cpp:324-352;
  `org.kde.ActivityManager.ResourcesLinking.xml`): all go to the session bus, service `org.kde.ActivityManager`, object
  `/ActivityManager/Resources/Linking`, interface `org.kde.ActivityManager.ResourcesLinking`:
  - `LinkResourceToActivity(agent: s, resource: s, activity: s)`
  - `UnlinkResourceFromActivity(agent: s, resource: s, activity: s)`
  - `addFavorite(id[, index])` = link to activity `:global`; `removeFavorite(id)` = unlink from `:any`;
    `addFavoriteTo(id, ":current", i)` is used for URL drops from outside (drag and drop, 2.5).
  - `agent` = `org.kde.plasma.favorites.applications` for `applications:` / `preferred:` / `.desktop` ids,
    `org.kde.plasma.favorites.documents` for absolute paths, `file:/` URLs (not `.desktop`) and any URL with a known KIO
    protocol (kastatsfavoritesmodel.cpp:45-62).
  - `resource` string for an app: `applications:<storageId>` (e.g. `applications:org.kde.dolphin.desktop`).
  - Adding at a position (`index`) is stored by saving the order, not by the link (below).
- Order is NOT in the link table; it is in `~/.config/kactivitymanagerd-statsrc`, group `Favorites-<clientId>-<activityId>`
  and `Favorites-<clientId>-global`, key `ordering` (string list of normalised ids), where `clientId` =
  `org.kde.plasma.kickoff.favorites.instance-<plasmoid id>` (K/main.qml:73; kastatsfavoritesmodel.cpp:189-201, :468-497).
  Both groups are written together on every change. Items not in the list sort after the listed ones, by id string
  (:264-284). If this instance has no ordering, it adopts the ordering of the instance with the highest number whose
  group name contains `.favorites.instance-` (kicker instances included) and ends with `-global` or the current
  activity (:218-262). The owner's file has 7 kickoff instances (24, 119, 263, 330, 360, 474, 522) + 2 kicker ones (220, 520).

---------------------------------------------------------------------------------------------------------------------

## 2. ALL OTHER FEATURES

### 2.1 Layout, pages, tabs

| Feature | Behaviour | Source | Mark |
|---|---|---|---|
| Header | Top row: avatar button, user full name, search field, configure button, "keep open" pin button | K/Header.qml | core |
| Central area | Left sidebar + vertical separator line + content area; sidebar side swappable (`paneSwap`) | K/BasePage.qml:20-144 | core |
| Footer | Bottom row: tab bar (left, same width as the sidebar) + leave buttons (right) | K/Footer.qml | core |
| Tab: **Applications** | icon `applications-all-symbolic`. Sidebar = Favorites, All Applications, separator, categories | K/Footer.qml:90-106, ApplicationsPage.qml:50-102 | core |
| Tab: **Places** | icon `compass`. Sidebar of 3 rows: **Computer** (icon `computer`, or `computer-laptop` if PowerDevil reports a lid), **History** (`view-history`), **Frequently Used** (`clock`). English labels as written | K/Footer.qml:107-118, PlacesPage.qml:54-68 | core |
| Places > Computer content | "Show KRunner", system apps, then places/devices (group headers from KFilePlacesModel) | KI/computermodel.cpp | minor |
| Places > History | `RecentUsageModel` AppsAndDocs, ordering Recent, current activity, mixed apps/files, **max 30** (apps+files query `Limit(30)`); sorted: apps first (in recency order), then folders, then files; section headers "Applications", "Folders", "Files" | KI/recentusagemodel.cpp:564-621, :60-120, :228, :324-331; K/main.qml:105-109 | core |
| Places > Frequently Used | the same model, ordering `HighScoredFirst` (activity score) | K/main.qml:111-116 | core |
| Favorites page | `KAStatsFavoritesModel`; default view **grid** (`favoritesDisplay = 0`), optionally list | K/ApplicationsPage.qml:168-187, main.xml:44-47 | core |
| All Applications page | one flat, sorted list of every app (no categories) in **list** (default, `applicationsDisplay = 1`) or "list of grids" (one grid per first letter) | K/ApplicationsPage.qml:196-248, main.xml:48-51 | core |
| Category pages | the apps of one category (sub-categories flattened into it), in grid or list | KI/appsmodel.cpp:664-746 | core |
| Page transition | sliding + fade (long duration) when switching categories | K/ApplicationsPage.qml:107-139 | minor |
| Empty state | search with no hits shows `edit-none` icon and "No matches" (fades in when the query finishes) | K/FullRepresentation.qml:130-161 | core |
| Reset on close | search text cleared, tab back to Applications, selection to first item, view scrolled to top | K/Header.qml:201-208, Footer.qml:120-127, KickoffListView.qml:200-208 | core |
| Sidebar selection on reopen | the tab resets to Applications; whether the sidebar keeps its last category on reopen is UNCONFIRMED (the list views reset their current index to 0, which is the item, not the sidebar row) | KickoffListView.qml:200-208 | minor |

### 2.2 List and grid, per page

- Favorites: grid by default (K/main.xml:44-47). Applications (All Applications and categories): list by default
  (:48-51). Each is a user setting (2.9). Places pages and search results are always lists.
- **List row** (K/KickoffListDelegate.qml): icon (medium = 32 px; small-medium = 22 px in compact mode and for sidebar
  rows), then the name; in non-compact mode a **second smaller line** (75% opacity) with the description; in compact
  mode name and description on ONE line (description right-aligned). Sidebar rows have a coloured highlight even when not
  hovered if current.
  Description is shown when `text.length > 0` and (it is a search result that is not an application/System Settings result,
  or it is a search result for an app with name format > 1, or it differs from the name and the name format is > 1 and
  the row is not a sidebar row) (:94-98).
- **Grid cell** (K/KickoffGridDelegate.qml): large icon (48 px) centred, label below, centred, max 2 lines, wraps, elided;
  label box height reserves 2 lines. Cell size = this delegate's implicit height (square). `New!` badge at the icon's
  top-right (:49-63).
- Application name format `appNameFormat` (default 2). What each shows (KI/appentry.cpp:172-201, :454-476):
  | value | row text (`compactName`) | description (model value) | description line VISIBLE in the list? |
  |---|---|---|---|
  | 0 Name only | Name | Comment (or GenericName if no Comment) | NO (hidden outside search; tooltip only when truncated) |
  | 1 Description only | GenericName (or Comment) | Name | NO |
  | 2 Name (Description) **default** | Name | Comment (or GenericName if no Comment) | yes, when it differs from the name and is not empty |
  | 3 Description (Name) | GenericName | Name | yes, same rule |
  (Visibility rule: KickoffListDelegate.qml:94-98, which needs `appNameFormat > 1` for non-search rows. Formats 0 and 1
  therefore show one line per row. The tooltip also uses the description when it is hidden and the format is > 1.)
  The long `display` form ("Name (Comment)", "GenericName (Name)") is used for tooltips. When GenericName and Comment are both
  empty or equal to the name, only the name is shown. Search results always show a description line for non-application
  results.
- Section headers in lists: the section text is upper-cased if it is one letter (K/KickoffListView.qml:147-164).
  Group letters for apps: first character upper-cased; digits -> `#`; punctuation/symbol/space -> `&`; Hangul -> choseong
  (first jamo); Japanese Han -> the single kanji `漢`; Chinese Han and Japanese Katakana -> first letter of the ICU
  transliteration (`Han-Latin; Latin-ASCII`, `Katakana-Hiragana`) if built with ICU (KI/appentry.cpp:83-135).

### 2.3 Search

| Item | Behaviour | Source | Mark |
|---|---|---|---|
| Start | typing anywhere (any item focused) forwards the key to the search field; the field takes focus; the page is replaced by the results view the moment the text is non-empty, and put back (reverse animation) when it becomes empty | K/FullRepresentation.qml:199-221, Header.qml:209-211 | core |
| Backend | `RunnerModel`, `mergeResults: true` => ONE merged results list from KRunner's `RunnerManager` (the in-process plugins of `krunnerrc`) | K/main.qml:84-94, KI/runnermodel.cpp:298-307 | core |
| Which runners | Kickoff passes no runner list (`runners` empty), so `setEnabledRunners({})`; the merged model then calls `setAllowedRunners` with that empty list (KI/runnermodel.cpp:224-241, :298-307). What an empty allowed list means is decided in krunner's `RunnerManager`, which was not read: it is **UNCONFIRMED**, but the roadmap's own finding (Tettegouche/Kickoff use the same runner set as KRunner: services, baloo, recentdocuments, systemsettings, calculator, unitconverter, datetime) agrees with "all runners enabled in `krunnerrc [Plugins]`". The settings button opens `kcm_plasmasearch` | KI/runnermodel.cpp:224-242; K/ConfigGeneral.qml:195-200 | core |
| Delay | 10 ms single-shot timer after each text change, then `setQueryString` on the manager. **No minimum query length** (even 1 character queries) | KI/runnermodel.cpp:30-32, :254-266, :268-289 | core |
| Ordering | categories ordered by: (1) position of the category's runner in the `krunnerrc [Plugins][Favorites] plugins` list (default `krunner_services`, so Applications come first), then (2) CategoryRelevance, then (3) the best relevance in the category. Inside a category: relevance, descending. Sections shown with category names ("Applications", "System Settings", "Documents", ...). No per-category cap is set in Kickoff (limit 0) | KI/runnermodel.cpp:33-44; krunner `resultsmodel.cpp:55-79` (v6.31.0) | core |
| Row | icon (from `iconName`, else the QIcon), text, description = the match's subtext, multiline text supported (styled text, wrapped) for calculator results | KI/runnermatchesmodel.cpp:84-130; K/KickoffListDelegate.qml:83-87 | core |
| Enter | launches the current item; if the query is still running and the current row does not yet contain the typed text, Enter starts a **750 ms wait** and launches the first row that matches the text (or the current one when the query finishes / the timer ends) | K/KickoffListView.qml:131-141, :222-241, :337-349 | core |
| History | KRunner's history environment id = current activity | KI/runnermatchesmodel.cpp:31-40 | minor |
| Up from first result | Up goes to the search field | K/FullRepresentation.qml:120-122 | core |
| Tab from results | Tab -> header first item, Shift+Tab -> header last item | :114-119 | minor |
| Close search | clearing the field | | core |

### 2.4 Keyboard (core unless marked)

Focus chain (default `paneSwap=false`): avatar -> search field -> configure button -> keep-open button -> sidebar ->
content area -> tab bar (Applications, Places) -> leave buttons -> back to avatar. With `paneSwap` the sidebar/content and
avatar/pin orders are mirrored (K/main.qml:137-143; Header.qml:95-117; BasePage.qml:66-143; Footer.qml:102-105).

| Key | Where | Action |
|---|---|---|
| any printable | everywhere | goes to the search field (Keys.forwardTo) |
| Up / Down | list | previous / next row, skipping separators (K/KickoffListView.qml:271-306) |
| Ctrl+K / Ctrl+J | list | Up / Down (vim-style) (**minor**) |
| Ctrl+K / J / H / L | grid | Up / Down / Left / Right (**minor**) (KickoffGridView.qml:254-281) |
| Home / End | list | first / last row |
| Home / End | grid | start / end of the current row; Ctrl+Home / Ctrl+End = first / last item (:282-297) |
| PageUp / PageDown | list and grid | move by one viewport height (:298-319; list :315-336) |
| Left / Right | grid | move cell (not while the search field has focus); at the edge in a list/grid, Left/Right moves focus between sidebar and content (BasePage.qml:74-83, :126-135) |
| Up from top of content | content area | to the search field (BasePage.qml:136-138) |
| Enter / Return | list or grid | activate (launch); grid: triggers the delegate action directly (KickoffGridView.qml:244-247) |
| Menu key | list or grid | open the context menu of the current item |
| Ctrl+Tab, Ctrl+Shift+Tab (also StandardKey.NextChild/PreviousChild) | anywhere | toggle Applications <-> Places tab (Footer.qml:207-212) |
| Left/Right | tab bar | previous/next tab; Right on the last tab goes to the leave buttons (Footer.qml:129-145) |
| Up | tab bar / leave buttons | back to the central pane (Footer.qml:146-148, :163-165) |
| Down | header / central panes | next pane; footer "eats" Down (NormalPage.qml:52) |
| Left/Right | header | move between avatar, search field, configure, pin (Header.qml) |
| Ctrl+Shift+Up/Down/Left/Right | Favorites view | move the current favourite one place (one row in grids) (K/KickoffDropArea.qml:73-106) |
| Esc | popup | closes (Plasma popup behaviour; search-field clear on Esc is the standard SearchField behaviour, UNCONFIRMED) |
| Wheel | tab bar | rotating >= 15 steps switches tab (Footer.qml:187-204) (**minor**) |

Hover vs keyboard: hover selects the item under the pointer (sets the current index and takes focus) **except** (a) for 200 ms
after any keyboard navigation, (b) for 200 ms after wheel scrolling, (c) until the pointer actually moves after the popup
opens or the page changes (`blockingHoverFocus`, `interceptedPosition`), (d) sidebar rows unless `switchCategoryOnHover`
is on; separators never highlight (K/KickoffListView.qml:219-232; AbstractKickoffItemDelegate.qml:212-232;
FullRepresentation.qml:175-197). **minor but important for feel.**
With `switchCategoryOnHover` on, a `TriangleMouseFilter` (the "Amazon menu" triangle) stops accidental category switches
while the mouse travels diagonally to the content (BasePage.qml:49-61) (**minor**).

### 2.5 Drag and drop (core except where marked)

- Dragging starts from any non-sidebar item with mouse, touchpad or stylus (DragHandler) and from touch with horizontal
  movement only (so vertical drags scroll) (AbstractKickoffItemDelegate.qml:174-191). Drag data = MIME `text/uri-list`
  with the item's URL; drag image = the item's icon; allowed actions Copy|Link|Move (K/main.qml:145-150 for the drag source; K/AbstractKickoffItemDelegate.qml:154-172 for the data).
  App URL = the .desktop file path with symlinks resolved (KI/appentry.cpp:314-333). Disabled when system-immutable.
- **Reorder favourites**: dropping/hovering over another favourite moves the dragged one live to that position
  (`moveRow`); moves are remembered and UNDONE if the pointer leaves the grid (so dragging a favourite out to the desktop
  or panel does not change the order) (K/KickoffDropArea.qml:24-66). Auto-scroll when the pointer is within 2 header/footer
  heights of the top/bottom edge (200 px/s) (:108-121).
- **Drop a URL from outside onto the Favorites view**: adds each URL as a favourite for the CURRENT activity only
  (`addFavoriteTo(url, ":current", index)`) at the drop cell, or at the end if dropped on empty space (:47-61).
- **Drag an app onto the "Favorites" sidebar row** (only row 0 accepts, only if the dragged item is not already a
  favourite): adds it to favourites for all activities at the end of the list, copy cursor; the row highlights while
  hovering (K/ApplicationsPage.qml:70-100).
- **Drag a favourite out of the grid but within the popup**: the icon becomes the `list-remove` glyph and the label hides
  ("removal placeholder"); dropping removes it from favourites (K/FullRepresentation.qml:225-259;
  KickoffGridDelegate.qml:47). How this full-window drop area and the grid's own reorder area decide between them is
  **UNCONFIRMED** (both are DropAreas, the outer one is declared later).
- **Drag an app out of Kickoff** onto the desktop, a panel, or the task manager: the receiver reads the URL; Kickoff does
  nothing itself. (**core** for "add to Desktop/pin via drag")
- Compact (panel) button accepts drags: if a drag with URLs hovers over it for 250 ms, the popup opens
  (K/main.qml:260-275) (**minor**). A drop on the button itself is not handled.
- Sidebar rows are not draggable (`isCategoryListItem`) (AbstractKickoffItemDelegate.qml:52).

### 2.6 Hover, tooltips, badges, highlight

- Tooltip (delay = Kirigami toolTipDelay) on hover, only if non-empty (AbstractKickoffItemDelegate.qml:255-265):
  1. if the label is elided: the full `display` string;
  2. else if the description is elided, OR the description line is hidden and (it is a search result OR name format > 1):
     the description;
  3. else nothing.
  Header name label: tooltip only when truncated.
- Highlight: the current item shows a themed highlight (stronger when the view has focus, "pressed" while the left button
  is down or dragging). Sidebar rows highlight on hover or when current. (core, visual)
- **"New!" badge** (config `highlightNewlyInstalledApps`, default on) (core):
  - list row: green "New!" badge at the end of the row; sidebar category rows: a small dot (empty badge) when any app in it is
    new; the "All Applications" row never shows it (KI/rootmodel.cpp:84-89); grid: badge at the icon's top-right.
  - An app is "new" for 3 days from the day first seen (KI/appentry.cpp:137, :345-348).
  - Bookkeeping in `~/.local/state/kickerstaterc` (KSharedConfig state config): top-level `InstalledApps` (string list of
    storage ids), and `[Application][<storageId>] FirstSeen=<date>` / `LastSeen=<date>` (rootmodel.cpp:471-549). Rules:
    on the very first survey (no stored list) every app counts as already known; an app not in the stored list and without
    a LastSeen key gets `FirstSeen = today`; apps no longer new have their group deleted; uninstalled apps are remembered
    3 days with `LastSeen`, so a reinstall keeps its date. A 24 h timer plus a D-Bus listener
    (`org.kde.ActivityManager /ActivityManager/Resources/Scoring ResourceScoreUpdated`) refreshes the state
    (rootmodel.cpp:628-669).
- Accessibility: roles ListItem / Cell, grid description "Grid with N rows, M columns", badge descriptions "Newly-installed
  application" / "There is a newly-installed application in this category", activation via accessible press action
  (AbstractKickoffItemDelegate.qml:125-130; KickoffGridView.qml:116) (**minor**).

### 2.7 Header, footer, leave buttons

| Feature | Behaviour | Source | Mark |
|---|---|---|---|
| Avatar | round user picture (`~/.face.icon`, via KUser `faceIconUrl`, cache off); visible only if KAuthorized allows control module `kcm_users`; click opens System Settings `kcm_users`; tooltip/accessible text "Open user settings" | K/Header.qml:78-120 | core |
| User name | heading (level 4) with the full name; on hover cross-fades to `login@host (OS)` or `login@host` if the OS string is empty; tooltip when that text is truncated | :122-172 | minor |
| Search field | `PlasmaExtras.SearchField`, focused at start; editing text re-focuses it; auto-cleared when the popup closes | :187-242 | core |
| Configure button | icon `configure`, icon-only with tooltip (Plasma's "Configure Application Launcher..." text); visible only if the applet's configure action is enabled (hidden when immutable) | :244-270 | minor |
| Keep Open (pin) | checkable `window-pin`, tooltip "Keep Open": when on, the popup does not hide on focus loss and the launch actions do not close it (`hideOnWindowDeactivate = !pin`); stored in config `pin` | :271-305 | core |
| Leave buttons | `Kicker.SystemModel`; each a tool button with the action's icon and text; which are visible/overflowed depends on `primaryActions` (below) | K/LeaveButtons.qml | core |
| Leave action names/icons (English) | Lock `system-lock-screen`; Log Out `system-log-out`; Save Session `system-save-session`; Switch User `system-switch-user`; Sleep `system-suspend`; Hibernate `system-suspend-hibernate`; Restart `system-reboot`; Shut Down `system-shutdown` | KI/systementry.cpp:155-221 | core |
| Descriptions (tooltips in lists) | Lock screen / End session / Save Session / Start a parallel session as a different user / Suspend to RAM / Suspend to disk / Restart computer / Turn off computer | :243-275 | minor |
| Validity | an action is listed only if usable: Lock = KAuthorized action `lock_screen`; Log Out = actions `logout`; Save Session = logout allowed AND `ksmserverrc` `loginMode=restoreSavedSession`; Switch User = can switch user AND lock allowed; Sleep/Hibernate/Restart/Shut Down = logind `CanSuspend/CanHibernate/CanReboot/CanPowerOff` answers (and logout allowed for the last two) | KI/systementry.cpp:76-137; plasma-workspace libkworkspace sessionmanagement.cpp:88-136; sessionmanagementbackend.cpp:138-160 | core |
| What they call | Lock: session bus `org.freedesktop.ScreenSaver /ScreenSaver Lock()` (:264-271). Log Out: if the user wants confirmation (`confirmLogout`, default from ksmserver config): `org.kde.LogoutPrompt /LogoutPrompt promptLogout()`, else `org.kde.Shutdown /Shutdown logout()` (:214-230; interface objects at :44-60). Restart: `promptReboot()` on LogoutPrompt, else `org.kde.Shutdown logoutAndReboot()` (:190-212). Shut Down: `promptShutDown()`, else `logoutAndShutdown()` (:165-188). Sleep / Hibernate: system bus login1 `Manager.Suspend(true)` / `Hibernate(true)` (sessionmanagementbackend.cpp:185-207; this repo's launcher passes `false`). Switch User: needs `XDG_SEAT_PATH`; Lock first, then system bus `org.freedesktop.DisplayManager`, object = `$XDG_SEAT_PATH`, interface `org.freedesktop.DisplayManager.Seat`, method `SwitchToGreeter` (:273-305). Save Session: `org.kde.Shutdown saveSession()` (:307-314) | sessionmanagement.cpp as cited | core |
| `primaryActions` | 0 **Power** (default): buttons = `suspend, hibernate, reboot, shutdown`; the rest (lock, logout, save-session, switch-user) go in an overflow menu button named "Session" (icon `system-log-out`). 1 **Session**: buttons = lock, logout, save-session, switch-user; overflow "Power" (icon `system-shutdown`). 2 **Custom**: overflow button "More" (icon `view-more-symbolic`). 3 **Power and session**: all 8 as buttons, no overflow unless space runs out ("Session and Power"). `systemFavorites` is the button list; the config page writes it for 0/1/3 | K/main.xml:24-31; ConfigGeneral.qml:261-287; LeaveButtons.qml:28-52, :166-171 | core |
| Captions | `showActionButtonCaptions` (default on): buttons show icon + text; off = icon-only with tooltips. When space runs short (LeaveButtons.qml:40-41): first the overflow button turns icon-only (text dropped), and only if the buttons
still do not fit does every action move into the overflow menu | LeaveButtons.qml:28-52, :113-130, :193-207 | core |
| Overflow menu | placement above the button for bottom panels; items = the actions not shown as buttons (all of them when collapsed); click runs it and closes the popup | :209-241 | core |
| Hide after use | clicking a leave button closes the popup when not pinned | :119-124 | core |
| Switch User gap | extra gridUnit right margin before Switch User when all actions are primary | :126 | minor |

### 2.8 Sizing and layout metrics (minor, approximate; no px in the sources)

- Grid cell = implicit height of one grid delegate (48 px icon + 2 lines of text + padding); the content area is
  `minimumGridRowCount` cells wide and tall: **4** normally, **2** on small screens
  (`min(screen w,h) * dpr < cell*4 + sidebar` ) (K/main.qml:184). Default popup = 4x4 cells + the sidebar.
- Columns = floor(available width / cell width); the grid is centred except when a scrollbar may appear
  (`mayHaveGridWithScrollBar`), then it is offset by half a scrollbar to keep click targets stable (KickoffGridView.qml:78-103).
- Sidebar width = max(tab bar's implicit width, widest category row); header name area and footer tab bar share it
  (NormalPage.qml:13). The popup height has an initial value that fits all sidebar rows, limited to 75% of the available
  screen height; afterwards the popup size is Plasma's (user-resizable, remembered) (BasePage.qml:23-47).
- Compact list mode (`compactMode`): smaller icons (22 px), name + description on one line, little padding; sidebar
  rows get no extra spacing in compact mode (KickoffListView.qml:143-145; KickoffListDelegate.qml:25-36).
- List items are as wide as the view minus margins; scroll bar vertical, wheel step = system wheel lines * 20 px;
  kinetic scrolling off at the bounds (StopAtBounds) (KickoffListView.qml:117-125, :186-198).
- When both favourites and applications are lists, the view height is a whole number of list rows (:103-112).

### 2.9 Configuration keys (`K/main.xml`; every key, default, meaning)

| Key | Type | Default | Meaning | Mark |
|---|---|---|---|---|
| `icon` | string | `start-here-kde-symbolic` | panel button icon (name, or absolute path; vertical panels always need one) | minor |
| `menuLabel` | string | empty | text next to the panel icon (not for vertical panels) | minor |
| `appNameFormat` | int | 2 | 0 name only, 1 description only, 2 name (description), 3 description (name) (see 2.2) | core |
| `favorites` | string list | `preferred://browser, org.kde.kontact.desktop, systemsettings.desktop, org.kde.dolphin.desktop, org.kde.discover.desktop` | LEGACY list; ported once into KActivities if the model is empty (`favoritesPortedToKAstats`, main.qml:75-80). Supports menu ids, `preferred://` URLs, document URLs, KPeople URIs | minor |
| `systemFavorites` | string list | `suspend,hibernate,reboot,shutdown` | leave buttons that are shown as buttons | core |
| `primaryActions` | int | 0 | 0 Power, 1 Session, 2 Custom, 3 Power and session | core |
| `favoritesPortedToKAstats` | bool | false | one-time migration flag | minor |
| `systemApplications` | string list | `systemsettings.desktop, org.kde.kinfocenter.desktop, org.kde.discover.desktop` | apps at the top of Places > Computer | minor |
| `paneSwap` | bool | false | sidebar on the right (left in RTL) | minor |
| `favoritesDisplay` | int | 0 | 0 grid, 1 list | core |
| `applicationsDisplay` | int | 1 | 0 grid, 1 list | core |
| `alphaSort` | bool | false | sort category contents alphabetically; off = the menu's own order (kmenuedit layout); "does not affect search results or favourites" (ConfigGeneral.qml:174-176); All Applications is ALWAYS sorted alphabetically | core |
| `pin` | bool | false | keep the popup open when focus is lost | core |
| `showActionButtonCaptions` | bool | true | captions on leave buttons | core |
| `compactMode` | bool | false | compact list style | minor |
| `switchCategoryOnHover` | bool | false | hovering a sidebar category selects it | minor |
| `highlightNewlyInstalledApps` | bool | true | "New!" badges (2.6) | core |

Settings dialog (K/ConfigGeneral.qml): icon chooser menu (Choose..., Reset to default icon, Remove icon), Text label
field, "Show applications as" combo (Name only / Description only / Name (Description) / Description (Name)), "Sort
applications alphabetically" (+ help text), "Use compact list item style", "Highlight newly-installed applications",
"Switch sidebar categories when hovering over them", "Configure Search Plugins..." button (opens `kcm_plasmasearch`, enabled
if KAuthorized allows it), "Sidebar position" Left/Right, "Show favorites" In a grid/In a list, "Show other applications" In a
grid/In a list, "Show buttons for" Power/Session/Power and session, "Show action button captions".
There is no `hiddenApplications`, `showRecent*`, `recentOrdering`, `maxFavorites`, or `sort order` key in Kickoff.

### 2.10 Alphabet jump ("A to Z") (core)

- All Applications (flat sorted list) has a section header per group letter (`#`, `&`, A, B, ...). Clicking a header
  opens the **section view**: a grid of the letters that exist (cell = letter, hovering selects, click = jump); it returns to
  the list positioned at that letter's first app (list mode: first row of the group; grid mode: that group)
  (K/SectionView.qml:15-86; ApplicationsPage.qml:161-166, :208-224). Sections are built in order from the sorted entries,
  upper-cased (KI/appsmodel.cpp:626-649). Pointer cursor on headers only for the All Applications list (`hasSectionView`)
  (KickoffListView.qml:157-160).
- In "grid" mode All Applications = `ListOfGridsView`: a list of sections, each a full grid, with the highlight inside only
  the current section's grid; cursor navigation crosses sections (ListOfGridsView.qml, ListOfGridsViewDelegate.qml:25-62).

### 2.11 Activities (core for correctness of favourites)

- Favourites come from `LinkedResources` for agents applications+documents, `Activity::current() | Activity::global()`, limit
  100 (kastatsfavoritesmodel.cpp:176). When the activity changes (kactivitymanagerd `currentActivityChanged`), or KSycoca
  changes, the model reloads (:510-545).
- History/Frequently used and "Recent Files" in app menus are per current activity (activity-stats `Activity::current()`).
- Favourite add/remove menu changes to the "Show in Favorites" submenu when more than one activity exists (1.9).

### 2.12 Touch and misc

- Touch: long-press = context menu; horizontal drag to start drag-and-drop; list rows have larger vertical padding in the
  footer (2 x small spacing) for touch targets (K/Footer.qml:26-30) (**minor**).
- Panel button: click toggles the popup; icon highlights on hover/drag-over; label optional; "activation toggles expanded"
  (Meta key / global shortcut handled by Plasma, `Plasmoid.activationTogglesExpanded`, K/main.qml:365-367) (**minor**).
- Animations: Kirigami long/very-long durations for page and favourite-flash (a favourite just added flashes the
  Favorites sidebar row twice: ApplicationsPage.qml:18-48) (**minor**).
- KIOSK/KAuthorized checks that change what is visible: SystemImmutable (no drag, add-launcher, Edit, Uninstall), containment
  Mutable (Desktop/Panel items), `kcm_users` (avatar), `run_command` ("Show KRunner"), `lock_screen`, `logout`, configure
  action enabled (header gear), `kcm_plasmasearch` (settings button).

---------------------------------------------------------------------------------------------------------------------

## 3. APP LIST CORRECTNESS

### 3.1 How Kickoff builds the lists (all from the KSycoca menu tree)

1. **Menu file.** The tree is not "all .desktop files" but KDE's XDG menu: `VFolderMenu` loads `applications.menu` from
   `$XDG_CONFIG_DIRS/menus/`, honouring `XDG_MENU_PREFIX` (here `plasma-`, so `/etc/xdg/menus/plasma-applications.menu`);
   if none is found it falls back to a built-in `fallback-applications.menu` (kservice vfolder_menu.cpp:715-745, :667-671).
   The `<MergeFile>` / `<DefaultMergeDirs/>` entries pull in `~/.config/menus/applications-kmenuedit.menu` (the user's
   kmenuedit edits: this owner's file has per-category `<Exclude>`, `<Layout>` orderings and moves) and
   `applications-merged/*.menu` (here `waydroid.menu`).
2. **Desktop file directories** = `QStandardPaths::ApplicationsLocation` (user dir first, then system dirs), each becoming an
   `<AppDir>` that is scanned recursively (vfolder_menu.cpp:773-776, :512-513, :902-925). A sub-directory name is prefixed to the
   file name with `-` (menu id `kde4-foo.desktop`), `.desktop` files only, symlinked directories are not followed, and
   `addApplication(id, service)` with the same id "replaces, if already there" within one AppsInfo (:321-326); each AppDir
   gets its own AppsInfo (`createAppsInfo`, :1075-1085) and lookups walk the AppsInfo stack in order
   (`findApplication`, :308-319). Which directory therefore wins for the same id (user over system, as the XDG spec says) is
   **UNCONFIRMED** from these files alone (the stack order and `addApplication`'s target were not traced); KDE's behaviour in
   practice is that the user's file overrides. Menu id = path relative to the applications dir with `/` replaced by `-`.
3. **Validity of a service** (`KService`, kservice.cpp:33-130):
   - `Hidden=true` => deleted/invalid (:50-55);
   - `Type` empty => treated as Application (warning); `Type` other than `Application` or `Service` => invalid (:70-78);
   - `TryExec` set and the program not found => deleted/invalid (:86-91);
   - `Type=Application` located outside an "applications" dir (and not an absolute path) => invalid (:95-100);
   - missing `Name` => made up from the file name (:57-68).
4. **noDisplay()** (kservice.cpp:509-523) hides an entry from menus (but it still exists for MIME handling) when:
   `NoDisplay=true`; or `showInCurrentDesktop()` is false: `OnlyShowIn` present and none of the `XDG_CURRENT_DESKTOP`
   entries (colon list; empty => `KDE`) is in it, else `NotShowIn` contains one of them (OnlyShowIn wins if present, :441-481);
   or `X-KDE-OnlyShowOnQtPlatforms` / `X-KDE-NotShowOnQtPlatforms` excludes the current Qt platform (:483-507).
   A menu **group** is hidden if `NoDisplay` in its .directory or its caption starts with `.` (kservicegroup.cpp:190-193), and
   Kickoff shows a group only if `childCount() > 0`, which counts visible services recursively (:110-127).
5. **Categorisation**: the `.menu` rules (Include/Exclude/And/Or/Not on `<Category>` and `<Filename>`) place each service in
   zero or more groups, indexed from the service's `Categories=` (vfolder_menu.cpp:328-347). `OnlyUnallocated` menus take what no
   other menu used: in the default menu that is **"Lost & Found"** (`kf5-unknown.directory`, icon `applications-other-symbolic`)
   (plasma-applications.menu:22-50). Category captions/icons come from `desktop-directories/*.directory`.
   Category set in this menu: Lost & Found, Development (+ Translation, Web Development), Science, Education, Games,
   Graphics, Internet, Multimedia, Office, System, Utilities, Help, + kmenuedit additions.
6. **Duplicates**: the same app CAN be in several categories (e.g. Categories=Network;Office;). Inside one category list
   entries are de-duplicated by **storage id** (`containsSameStorageId`, appsmodel.cpp:503-508, :715). For **All Applications**
   all categories are walked recursively and put into a hash keyed by **menu id**, so each id appears once (rootmodel.cpp:362-385).
   **There is no merging by `Exec` or `StartupWMClass`**: two different .desktop files with the same command both show.
   (Exec-based de-duplication exists only in KRunner's services runner, i.e. in Kickoff's search results.)
7. **Flat vs categories**: `flat: true` => a category flattens its sub-categories into itself
   (`processServiceGroup` recurses; and because of that `m_sorted` becomes true for that category, appsmodel.cpp:729-740),
   so "Development" shows Translation and Web Development apps as well. Top-level loose apps are included
   (`showTopLevelItems`). Separators from the menu layout (`<Separator/>`) are shown only when `showSeparators`
   (= not alphaSort and list display) and never first/last/doubled (appsmodel.cpp:718-728, :556-575).
8. **Order**: `KServiceGroup::entries(sorted=true, excludeNoDisplay=true, allowSeparators, sortByGenericName)`: groups first then
   services, each alphabetical by `strxfrm`-collated key of `name + " " + genericName + storageId` (or `genericName + " " +
   name + storageId` when the name format is 1/3) (kservicegroup.cpp:336-405), THEN the menu's `<Layout>` (`:M` menus, `:F`
   files, explicit Menuname/Filename/Separator entries) is applied (:407-590). So with `alphaSort` off, a category's order is
   "menu layout" (kmenuedit's manual order, this owner has many explicit `<Filename>` lines in `<Layout>`), and with
   `alphaSort` on (or for flattened categories) the Kickoff re-sorts with `sortEntries`.
9. **`sortEntries`** (appsmodel.cpp:748-777): by entry type first (higher type value first, `a->type() > b->type()`; the enum order
   is **UNCONFIRMED**, in practice apps and groups are not mixed in one list), then by **group letter** with
   `#` first, `&` second, then other letters by `QCollator` (locale collation, default options), then by name with
   `QCollator::compare`. **All Applications always uses this** (the list built at rootmodel.cpp:387-391).
10. **Group letter** (`groupName`, appentry.cpp:83-135): `name` = the displayed (translated) Name in the chosen name format; see 2.2.
11. **Icon**: `AppEntry::icon()` = the jump-list action's icon if the entry is an action, otherwise the service's `Icon=`
    string as is (may be a theme name or an absolute path) (appentry.cpp:208-219). It is passed to `Kirigami.Icon`
    (`decoration || icon.name || icon.source`, KickoffListDelegate.qml:56) which resolves a theme icon name through the
    current icon theme (with the usual fallback chain) or loads an absolute file path. What happens when nothing resolves
    (Kirigami's own fallback icon) is **UNCONFIRMED** (Kirigami.Icon source not read); the Kickoff QML provides no fallback.
    Group icons come from the `.directory` `Icon=`.
12. **Favourites list** has its own rules (1.9, 3.3 below); **History/Frequent** lists are not from the menu.

### 3.2 What normandy-launcher does today (`launcher/src/data.rs`)

- Apps: `gio::AppInfo::all()` filtered with `should_show()`, sorted by `name.to_lowercase()` (data.rs:275-279). No categories,
  no groups, no menu file.
- Pins: SQL on `ResourceLink` with agent `org.kde.plasma.favorites.applications` only, ordered by `rowid`, current-activity +
  `:global` + `:any`, only `applications:<id>.desktop` and `file://` resources (data.rs:13, :139-158, :241-273).
- Recent files: `gtk::RecentManager` (xbel), newest first, 60 max (data.rs:281-309).
- Search apps: own scorer modelled on the services runner, de-duplicating by Exec (this is KRunner's behaviour, not Kickoff's
  All Applications), min query 2 chars, debounce 70 ms (search.rs:20-30).
- No context menu, no drag and drop. Grep of `launcher/src` for `LinkResource` finds nothing: no code calls the activity manager's
  linking API yet (data.rs:242 only says pins "change through kactivitymanagerd's D-Bus API"; the roadmap plans a Dolphin
  "Pin to Start" for apps and files and dropping onto the pinned area). `kactivitymanagerd-statsrc` is never read (grep `statsrc`: no hits).

### 3.3 Concrete DIFFERENCES (what to change for "All Applications" and Favourites to match Kickoff)

1. **Source of the app list.** Kickoff uses the KSycoca/XDG-menu tree (plasma-applications.menu + kmenuedit's merge file);
   the launcher scans desktop files via GIO. Consequences: (a) categories do not exist in the launcher; (b) apps the owner
   excluded or moved with kmenuedit (14 Include/Exclude/Move/Deleted rules in `~/.config/menus/applications-kmenuedit.menu`)
   are not honoured; (c) category ORDER and in-category manual order (`<Layout>`) are lost; (d) "Lost & Found" membership is
   unknown to the launcher. To match, either read the menu XML + `.directory` files (no dependency needed, ~300 lines) or
   call KDE's own code through a helper. **UNCONFIRMED**: whether kmenuedit's delete of an app is expressed in the menu XML
   (`<Exclude>`/`<Deleted>`) or by a `Hidden=true` override file in `~/.local/share/applications`; the menu file is the safe
   source either way.
2. **Visibility rule.** Kickoff = `Hidden`, `TryExec`, `Type` (Application|Service only), absolute-path rule, `NoDisplay`,
   `OnlyShowIn`/`NotShowIn` against `XDG_CURRENT_DESKTOP` (empty => KDE), `X-KDE-OnlyShowOnQtPlatforms`/`NotShow...`, and
   parent groups hidden via `.directory` `NoDisplay`/leading dot. GIO `should_show()` covers `NoDisplay` and `OnlyShowIn/NotShowIn`
   against the desktop it was told (default from `XDG_CURRENT_DESKTOP`, **UNCONFIRMED**), probably `Hidden`/`TryExec` at load
   (**UNCONFIRMED**), and does NOT know the `X-KDE-*QtPlatforms` keys nor KDE's `Type=Service` rule. Test with a `.desktop`
   containing each key.
3. **Sorting.** Launcher: lowercase name only. Kickoff All Applications: group letter (digits `#`, then symbols/space `&`, then
   letters by locale collation), then name by `QCollator`. Non-ASCII first letters follow the special rules in 2.2. A faithful
   port needs: group-letter function, collator (ICU/`unicode-collation`, **a dependency decision for the owner**), section
   headers, the A-Z jump grid.
4. **Name format.** Kickoff default shows `Name` plus a second line `Comment` (fallback GenericName); the launcher's tile
   shows only the name. Sorting key in Kickoff uses `name + genericName + storageId`.
5. **De-duplication.** Kickoff: by menu id (both inside a category and for All Applications); never by Exec/StartupWMClass.
   GIO also yields each desktop id once (user overrides system). The launcher's search de-dups by Exec like KRunner; its All
   Apps (Apps mode) does not de-dup by Exec: matches Kickoff. Keep search as is (it mirrors the services runner).
6. **Menu ids vs GIO ids.** Both turn sub-directories into `-`. Pin matching uses `AppInfo::id()`; fine.
7. **Icon.** Kickoff passes the raw `Icon=` string (theme name or absolute path) to a themed lookup; the launcher uses
   `app.icon()` (GThemedIcon / GFileIcon) and an own cache. Equivalent in practice; the missing-icon fallback differs
   (UNCONFIRMED for Kickoff).
8. **Favourites (pins), several real gaps:**
   a. **Agents**: the launcher reads only `org.kde.plasma.favorites.applications`. File/folder/URL favourites are stored
      under `org.kde.plasma.favorites.documents`, so favourites that Kickoff created for files/folders/URLs are never
      found. (`pin_entry` has a `file://` branch and the unit test inserts a `file://` row under the APPLICATIONS agent, so
      file pins written by this launcher itself under that agent would show here but NOT in Kickoff; when the planned
      write path is built, use the agent Kickoff uses: documents for files, `agentForUrl` in 1.9.) Kickoff queries both
      agents (kastatsfavoritesmodel.cpp:176).
   b. **Order**: the launcher uses `ORDER BY rowid` (link creation order). Kickoff orders by the `ordering` list in
      `~/.config/kactivitymanagerd-statsrc` (group `Favorites-<clientId>-<activity|global>`), unknown ids last, alphabetical.
      Dragging favourites in Kickoff changes only this file, so the launcher's order is already wrong after the first drag.
      The owner has 7 kickoff instance groups; the port must pick a client id (the live Kickoff's: from
      `plasma-org.kde.plasma.desktop-appletsrc`, **UNCONFIRMED** which) or follow Kickoff's fallback rule (highest instance
      number, kicker instances included).
   c. **`preferred://browser`** (default favourite): `desktop_id_of` accepts only `applications:...desktop`; `preferred:` ids
      are dropped. Kickoff resolves it to the system default browser (`x-scheme-handler/http` preferred service).
   d. **Other id forms** Kickoff normalises and the launcher drops: scheme-less `foo.desktop`, `applications:foo.desktop?action=x`
      (a favourited jump-list action; shows the action's name/icon and runs the action), absolute paths `/home/...`, and
      known KIO URLs (`smb:`, `trash:` ...).
   e. **Activity filter**: Kickoff = current activity + `:global`; the launcher also keeps `:any` rows; harmless.
   f. **Writes**: add/remove must call `LinkResourceToActivity` / `UnlinkResourceFromActivity` (1.9) AND update the
      `ordering` groups in `kactivitymanagerd-statsrc` (both `...-<activity>` and `...-global`) to place at an index; Kickoff
      never writes the SQLite file itself (matches the roadmap rule).
   g. Invalid entries (app uninstalled) are skipped silently by both.
9. **Recent files / History.** Launcher: xbel via `RecentManager`, newest first, 60 max, no apps, global. Kickoff History:
   KActivities `UsedResources`, per current activity, 30 max mixed (apps first, then folders, then files), real "recently used"
   data fed by launches through `KActivities::ResourceInstance::notifyAccessed("applications:<storageId>", agent
   org.kde.plasma.kicker)` (appentry.cpp:430; the exact D-Bus call of that library is **UNCONFIRMED**). Without that
   notification after a launch, Kickoff's Recent/Frequently Used never learns about launches from this launcher.
10. **Context menu / new-app badge / drag**: absent from the launcher; the badge state file is `~/.local/state/kickerstaterc` (2.6).

---------------------------------------------------------------------------------------------------------------------

## 4. Asked about, NOT present in Plasma 6.8 Kickoff (with grep evidence)

| Item | Result |
|---|---|
| "Run with dedicated GPU" / PRIME | Not in Kickoff or Kicker. GitHub code search for `PrefersNonDefaultGPU` in org KDE finds only `kio` (properties dialog), `kservice`, `kmenuedit` (a checkbox). It is a .desktop key honoured at launch, not a menu item. A .desktop's own `[Desktop Action]` such as "Launch using Dedicated Graphics Card" appears as an ordinary jump-list action. Grep of all fetched kickoff/kicker sources for `prime|dedicated`: no hits. |
| "Show Contents" / open-folder-contents | Not present. The nearest is "Open Containing Folder" for recent files (1.4). |
| Sort / edit menu for favourites | Not present. Ordering is by drag and Ctrl+Shift+arrows only (2.4, 2.5). (Kickoff has no "Sort alphabetically" for Favorites.) |
| Hide Application / Unhide Applications | Code exists in KI/ but needs a `hiddenApplications` config key Kickoff does not define (1.1). |
| "Hide Recent Applications/Files/Places" category action (rootmodel.cpp:120-137) | Needs `showRecentApps/Docs/Folders` true; Kickoff sets them false (main.qml:66-67), so never. |
| `menuentryeditor` source | No such file in `applets/kicker/` (directory listing). Editing = launching `kmenuedit` (1.1). |
| "Add to Panel (Widget)" with a task manager present | Hidden by design (1.1). |
| Per-item tooltip for leave buttons when captions shown | Not shown (only when icon-only). |
| Context menu on sidebar rows, leave buttons, header | None. |

---------------------------------------------------------------------------------------------------------------------

## 5. Open questions (UNCONFIRMED, test live on Plasma before relying on them)

1. Does right-click on Places > Computer place rows open "Add to Favorites" or nothing (1.5)?
2. How the full-window removal DropArea and the grid reorder DropArea share a drag (2.5).
3. Kirigami.Icon's behaviour for a missing icon (3.1 item 11).
4. Whether `Esc` clears the search before closing the popup (2.4).
5. GIO's treatment of `Hidden`, `TryExec` and desktop-env for `OnlyShowIn` (3.3 item 2).
6. How kmenuedit expresses a deleted app (3.3 item 1).
7. The exact D-Bus call behind `KActivities::ResourceInstance::notifyAccessed` and `KIO::highlightInFileManager`.
8. Which Kickoff instance id the live panel uses (3.3 item 8b).
9. Suggested (NOT from the sources) way to do "Add to Desktop / Pin to Task Manager / Add to Panel" from outside plasmashell:
   `org.kde.PlasmaShell /PlasmaShell evaluateScript(js)`; the Kickoff code instead calls QObject methods in-process, which a
   separate program cannot do.
