# normandy-menu

A small Qt6 program that shows the system's real right-click menu (a `QMenu`, styled by Kvantum exactly like
Dolphin's) on behalf of the GTK parts of the shell (normandy-launcher now; panel and desktop icons later). It stays
running, and is driven over the session D-Bus.

Why Qt: Kvantum is a Qt widget style. Only a Qt process using `QMenu` gets that look; GTK cannot imitate it.

## D-Bus API

Session bus. Name `io.github.terminus_star.NormandyMenu`, path `/io/github/terminus_star/NormandyMenu`, interface `io.github.terminus_star.NormandyMenu`.

| Member | Signature | Meaning |
|---|---|---|
| method `Popup` | `(s request_id, s items_json, i x, i y, s output_name) -> ()` | Show a menu. Returns at once. `x`,`y` = logical coordinates of the pointer on that output. Empty or unknown `output_name` = the output the compositor considers active. A Popup while a menu is open closes the old one first (`Closed` for the old id). |
| method `Close` | `(s request_id) -> ()` | Close that menu (no-op if it is not the open one). |
| signal `Activated` | `(s request_id, s item_id)` | An item was chosen. |
| signal `Closed` | `(s request_id)` | The menu is gone. Always sent, also after `Activated` (and after `Close`, and when it is replaced). |

`items_json` is an array of objects:

```json
[
  {"id": "open", "label": "Open New Window", "icon": "window-new"},
  {"kind": "separator"},
  {"kind": "title", "label": "Recent Files"},
  {"id": "pin", "label": "Pinned", "checked": true},
  {"id": "x", "label": "Disabled", "enabled": false},
  {"kind": "submenu", "label": "More", "children": [ {"id": "a", "label": "Child"} ]}
]
```

- `kind`: `action` (default), `separator`, `title` (a `QMenu::addSection` row, as Kickoff's "Recent Files"), `submenu`.
- `id`: returned in `Activated`. `label`: text. `icon`: icon theme name (`QIcon::fromTheme`), optional.
- `enabled`: default true. `checked`: if present (true/false) the item is checkable.
- Labels are shown literally: every `&` is doubled before it reaches Qt, so there are no mnemonics (Kickoff does the
  same; `notes & ideas` shows as written).

## Modifier watcher: `io.github.terminus_star.NormandyKeys`

The same process and bus name (`io.github.terminus_star.NormandyMenu`) also owns a small, read-only modifier-key watcher:
object `/io/github/terminus_star/NormandyKeys`, interface `io.github.terminus_star.NormandyKeys`. The contract is
`menu/dbus/io.github.terminus_star.NormandyKeys.xml`. Its first user is the tab bar's Alt-held active background
(`tab-indicator/README.md`); any other front end can use it the same way.

| Member | Signature | Meaning |
|---|---|---|
| method `GetPressed` | `() -> as pressed` | The modifier keys held down right now, in the fixed order `alt`, `control`, `shift`, `meta`, `altgr`. |
| signal `ModifierChanged` | `(s key, b pressed)` | One of those keys was pressed (`true`) or released (`false`). `key` is one of the five names above. |

It only listens: nothing ever sets, latches or locks a key. On Wayland it uses KWin's
`org_kde_kwin_keystate` version 5 through `KModifierKeyInfo`; the keys KWin reports there (Alt included) arrive as
`pressed`. A tab bar calls `GetPressed` once at start (D-Bus activation starts this program if it is not running,
see below) and then subscribes to `ModifierChanged`.

Dependency: `KF6GuiAddons` (CMake package `KF6GuiAddons`, target `KF6::GuiAddons`; LGPL-2.1-only OR
LGPL-3.0-only), already installed here. It is the only addition this watcher makes.

## Behaviour

- A transparent layer-shell surface (layer Overlay, all edges, exclusive zone -1) is created at start. On `Popup` it is
  mapped with exclusive keyboard focus, the menu pops up on it, and when the menu closes the overlay is hidden again.
  A click outside the menu closes it. It is mapped on demand, so it stacks above anything mapped earlier in the
  Overlay layer (normandy-launcher's own surface).
- The overlay is NOT blurred. Kvantum (with "blur windows with hard-coded translucency") registers every window that
  has `Qt::WA_TranslucentBackground` when it is polished and asks the compositor (ext_background_effect_v1
  `set_blur_region`, whole surface) to blur behind it, which blurred the whole screen. The attribute is therefore set only
  while the native window is created (it gives the alpha buffer) and cleared right after, before the first show. The
  menu's own popup keeps its menu-shaped Kvantum blur. (Evidence: `scratch/menu-live/blur-debug-before.log` has two
  `get_background_effect` objects, the overlay's and the popup's; `blur-debug.log` only the popup's.)
- Qt only creates a grabbing popup once its parent window has received input, so the menu is shown when the overlay
  gets keyboard focus (about one compositor round trip). If no focus arrives within 300 ms (for example the session is
  locked) the request is closed without showing anything.
- Timings are logged to stderr per Popup: `overlay focused`, `aboutToShow`, `first paint` (ms since the call).
- The style is not forced: it comes from the platform theme (kdeglobals `widgetStyle`). At start it logs
  `style=... icon theme=...`.
- Debug aid: `NORMANDY_MENU_DUMP=/path/menu.png` saves an image of each shown menu (works without a compositor).
- Single instance: if the bus name is taken the new process prints a message and exits 0.

## Task service: `io.github.terminus_star.NormandyTasks`

The same process also owns a second bus name and object: Plasma's own task model (`libtaskmanager`, `TaskManager::TasksModel`)
served to the panel. Only meaningful on KDE (it needs KWin's `org_kde_plasma_window_management`); on other compositors
the Rust side (`common/src/tasks/`) uses its own backends instead. Session bus, name `io.github.terminus_star.NormandyTasks`, path
`/io/github/terminus_star/NormandyTasks`, interface `io.github.terminus_star.NormandyTasks`. It is registered after the menu is ready, so menu
popups never wait for it; if the name is taken the task service is disabled and the menu still works.

A **view** is one panel's task list (its own `TasksModel`, because filters differ per panel, e.g. per screen).

| Member | Signature | Meaning |
|---|---|---|
| method `OpenView` | `(s view_id, a{sv} options) -> ()` | Create (or replace) a view. Options below; absent keys take their default. |
| method `UpdateView` | `(s view_id, a{sv} options) -> ()` | Change only the options present, on the existing model (no new model: cheap enough for a region that follows a sliding panel). Unknown view: ignored. A `TasksChanged` follows. Sending `launchers` here makes the model emit `LaunchersChanged` with that list. |
| method `CloseView` | `(s view_id) -> ()` | Delete the view. |
| method `GetTasks` | `(s view_id) -> aa{sv}` | The flattened rows, in model order; a group parent is followed by its children (`parent` = index of the parent row in this array). Unknown view: empty array. |
| signal `TasksChanged` | `(s view_id)` | The view's rows changed; call `GetTasks`. Coalesced: at most one per 50 ms per view, and one after the last change. Carries no data. |
| signal `LaunchersChanged` | `(s view_id, as launchers)` | The view's pinned launcher list changed (after `RequestPin`); the panel stores it in ITS config (pins are not plasmashell's). |
| methods `Activate`, `NewInstance`, `Close`, `ToggleMinimized`, `ToggleMaximized`, `ToggleKeepAbove` | `(s view_id, s id) -> ()` | The model's `request*` on that row. Rows are looked up by `id` in a fresh scan; an unknown id is ignored. |
| method `RequestMove` | `(s view_id, s id) -> ()` | `requestMove`: KWin starts an interactive move (the window follows the pointer until a click), like the window menu's "Move". Not a move to coordinates. |
| method `MoveToVirtualDesktop` | `(s view_id, s id, s desktop) -> ()` | `desktop` = a desktop id from a row's `desktops`; empty = all desktops. |
| method `RequestPin` | `(s view_id, s id, b pin) -> ()` | `requestAddLauncher` / `requestRemoveLauncher` with the row's launcher URL; `LaunchersChanged` follows. |
| methods `ActivateNext`, `ActivatePrevious` | `(s view_id) -> ()` | Mouse wheel: step through the window tasks (group parents, launchers and minimized windows skipped), wrapping. |

`GetTasks` returns `aa{sv}` (an array of dictionaries; a `a(a{sv})` with a one-field struct would carry the same data
with an extra wrapper and no benefit).

`OpenView` options (all optional): `screen` (s, output connector, e.g. `eDP-1`), `filterByScreen` (b, default false),
`filterByVirtualDesktop` (b, default true), `filterByActivity` (b, default true), `groupMode` (s `applications` default
| `none`, or i), `sortMode` (s `manual` default | `disabled` | `alpha` | `virtual-desktop` | `activity` |
`last-activated` | `window-position`, or i = `TasksModel::SortMode`), `launchers` (as, pinned launcher URLs such as
`applications:org.kde.dolphin.desktop` or `preferred://browser`), `groupingAppIdBlacklist` (as, app ids never
grouped, e.g. `steam_app_431960`), `groupingLauncherUrlBlacklist` (as), `filterMinimized` (b, default false: hide
minimized windows), `filterByRegion` (s `disabled` default | `inside` | `intersect` | `outside`, or i =
`RegionFilterMode`), `region` (ai `[x, y, width, height]`, logical pixels relative to the top-left corner of `screen`,
or global when `screen` is empty; an empty array or a non-positive size = no region). Fixed, as in Plasma 6.8's icon
task manager (`applets/taskmanager/qml/main.qml` + `main.xml`, iconsOnly): `hideActivatedLaunchers` true,
`launchInPlace` true (sort mode manual), `separateLaunchers` true, `groupInline` false, `groupingWindowTasksThreshold`
-1. The model's activity follows the current activity.

**Output hot-plug:** the model's `screenGeometry` (the `filterByScreen` filter) and the region are global
coordinates, so they are recomputed from the named output's current geometry whenever an output is added, removed or
moves (`QGuiApplication::screenAdded` / `screenRemoved`, `QScreen::geometryChanged`), and every view then sends
`TasksChanged` (the rows' `screen` key may have changed). While the named output is absent, the screen and region
filters are OFF for that view (libtaskmanager takes an invalid rect as "no filter") and `[tasks] view …: output … is
not present` is logged; the panel on that output is gone by then anyway.

Row keys (`GetTasks`): `id` s, `parent` i (-1 = top level), `app_id` s, `app_name` s, `generic_name` s (the .desktop
`GenericName`, e.g. "Web Browser"), `title` s, `icon_name` s,
`icon_path` s, `launcher_url` s, `is_launcher`, `is_startup`, `is_window`, `is_group`, `has_launcher` b, `child_count` i,
`is_active`, `is_minimized`, `is_maximized`, `is_fullscreen`, `is_keep_above`, `demands_attention`,
`is_on_all_desktops` b, `desktops` as, `activities` as, `screen` s
(connector of the output holding the window's centre; empty without a window), `has_jump_actions` b (the .desktop file
has `[Desktop Action]` entries), `has_recent` b (always false for now: needs plasma-activities-stats), `pid` i,
`closable`, `movable`, `minimizable`, `maximizable`, `fullscreenable` b.

- **`id`** is derived from the model's own identity roles, so it is the same on every call while the task exists:
  `w:<first WinIdList entry>` for a window (KWin's window uuid on Wayland), `g:<AppId>` for a group parent,
  `l:<LauncherUrlWithoutIcon>` for a launcher and `s:<...>` for a starting application. (`QModelIndex` itself is not
  stable: rows move on every insert; `LauncherUrlWithoutIcon` is used instead of `LauncherUrl` because the latter
  embeds icon data in the URL.) A duplicate gets `#2`, `#3`.
- **Icons**: `icon_name` is the theme name when the icon has one (a few bytes; the client resolves it itself). Only
  icons without a name (a window's own pixmap) are rendered at 48 px, written once per distinct image as a PNG to
  `$XDG_RUNTIME_DIR/normandy-tasks-icons/<sha1>.png` and given as `icon_path`. Sending bytes would repeat them in every
  `GetTasks` reply.
- **`preferred://` pins are resolved by the model:** with `launchers` = `preferred://filemanager, preferred://browser`
  the reply has a launcher row `l:applications:org.kde.dolphin.desktop` (`launcher_url` resolved) and the running
  browser window in the browser pin's place with `has_launcher` true and its own `launcher_url`
  (`applications:brave-browser.desktop`). A client cannot match those to its pin list by string; it keeps the model's
  order (`common/src/tasks/cells.rs`, `RowShape::Merged`). (Live probe, 2026-11-22.)
- Nothing here changes windows by itself: the action methods are only run on request. Read-only check:
  `busctl --user call io.github.terminus_star.NormandyTasks /io/github/terminus_star/NormandyTasks io.github.terminus_star.NormandyTasks GetTasks s <view>`.
- Log lines on stderr start with `[tasks]`.

Dependency: `libtaskmanager` (plasma-workspace; CMake package `LibTaskManager`, target `PW::LibTaskManager`;
LGPL-2.1-only OR LGPL-3.0-only), plus `KF6Service` for the jump-list check. Its own libraries are pulled in at run time
(Qt6 Quick/Qml, KF6 ItemModels/Service/ConfigCore/WindowSystem/KIO*/Solid/I18n/..., PlasmaActivities, Qt6WaylandClient).
It is plasma-workspace's internal library: no ABI promise, rebuild after Plasma updates.

## Build and run

From the project root (`normandy-shell/`):

    cmake -S menu -B menu/build
    cmake --build menu/build
    menu/normandy-menu-toggle.sh      # start detached (run again to stop)
    menu/demo-popup.sh                # sample Kickoff-like menu at 640,400 (logical), closed after 4 s
    menu/demo-popup.sh 300 200 eDP-1  # optional x y output

Needs Qt6 (Core, Gui, Widgets, DBus, Quick, Test for the small key-name test), LayerShellQt, KF6 ItemModels + Service +
GuiAddons, LibTaskManager and cmake; compiled with `-Wall -Wextra`. `ctest --test-dir menu/build` runs the test.

After a Plasma / KDE Frameworks update the link step can fail with `cannot find /usr/lib/libtaskmanager.so.6.8.2`
(the CMake cache still names the old versioned files): run the `cmake -S menu -B menu/build` line again, then build.
Rebuild after every Plasma update anyway (libtaskmanager has no ABI promise). A running normandy-menu keeps the old
binary until it is restarted: stop it, then start it again (`menu/normandy-menu-toggle.sh`, or the next call to
`io.github.terminus_star.NormandyMenu` or `io.github.terminus_star.NormandyTasks`, both activatable once their files are installed, below).

## D-Bus activation (optional, not installed by the build)

The build writes `menu/build/io.github.terminus_star.NormandyMenu.service` and `menu/build/io.github.terminus_star.NormandyTasks.service` from
the `.service.in` templates with the binary path filled in. Both start the same program (it owns both names), so the
first `Popup`, the first task-service call (a panel opening its task view), or the tab bar's first `GetPressed`
(io.github.terminus_star.NormandyKeys) starts it on demand. Install both for your user, then ask the bus to read them:

    install -Dm644 menu/build/io.github.terminus_star.NormandyMenu.service "$HOME/.local/share/dbus-1/services/io.github.terminus_star.NormandyMenu.service"
    install -Dm644 menu/build/io.github.terminus_star.NormandyTasks.service "$HOME/.local/share/dbus-1/services/io.github.terminus_star.NormandyTasks.service"
    busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig

Undo: `rm "$HOME/.local/share/dbus-1/services/io.github.terminus_star.NormandyMenu.service" "$HOME/.local/share/dbus-1/services/io.github.terminus_star.NormandyTasks.service"`.

## normandy-files (the files service, plan D8-D11)

A second executable of this project (`normandy-files`), owning `io.github.terminus_star.NormandyFiles` at `/io/github/terminus_star/NormandyFiles`
(interface of the same name). It lists folders with KDE's `KCoreDirLister` (so `desktop:/` rules, icons and overlays are
Plasma's), makes thumbnails with `KIO::PreviewJob`, and runs the file jobs. The Rust client is `common/src/files/`.
`normandy-files --selftest DIR` lists a folder headless and prints one JSON line (no bus, no compositor).

| Member | Signature | Meaning |
|---|---|---|
| `Version` | `() -> s` | protocol version (`"1"`) |
| `OpenFolder` | `(s view_id, s url, a{sv} options)` | list `url` (`desktop:/` or `file://`); options: `show_hidden` b, `previews` b, `preview_plugins` as, `thumb_px` i, `sort_mode` i (-1 manual, 0 name, 1 size, 2 modified, 6 type), `sort_desc` b, `dirs_first` b. Re-opening replaces the view |
| `SetOptions` / `CloseFolder` / `Refresh` | `(s view_id, a{sv})` / `(s)` / `(s)` | |
| `GetItems` | `(s) -> aa{sv}` | rows: `name url local_url display icon generic_icon mime link_target thumb` (s), `overlays` (as), `is_dir is_link is_hidden is_desktop_file can_rename can_trash can_delete` (b), `mtime` x, `size` t, `order` i |
| signal `ItemsChanged` | `(s view_id)` | coalesced to 50 ms, no data: call `GetItems` |
| signal `Renamed` | `(s view_id, as old_new)` | flat `old1, new1, ...` (the plan's `a(ss)` is flattened); sent before the `ItemsChanged` that shows the result |
| signal `FolderError` | `(s view_id, s message)` | |

`thumb` is a PNG path under `$XDG_RUNTIME_DIR/normandy-files/thumbs/<view>/`, written once per (url, mtime, size) and deleted
when the view closes. Not done: the overlay/menu code is NOT shared with normandy-menu (the plan's `overlay.{h,cpp}` split would
rewrite `main.cpp`, which other agents also edit); `kiconutils.cpp` (overlay corner rules, R11) is not installed as source.
