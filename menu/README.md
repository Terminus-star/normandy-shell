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

## Behaviour

- A transparent layer-shell surface (layer Overlay, all edges, exclusive zone -1) is created at start. On `Popup` it is
  mapped with exclusive keyboard focus, the menu pops up on it, and when the menu closes the overlay is hidden again.
  A click outside the menu closes it. It is mapped on demand, so it stacks above anything mapped earlier in the
  Overlay layer (normandy-launcher's own surface).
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
| method `OpenView` | `(s view_id, a{sv} options) -> ()` | Create (or replace) a view. Options below. |
| method `CloseView` | `(s view_id) -> ()` | Delete the view. |
| method `GetTasks` | `(s view_id) -> aa{sv}` | The flattened rows, in model order; a group parent is followed by its children (`parent` = index of the parent row in this array). Unknown view: empty array. |
| signal `TasksChanged` | `(s view_id)` | The view's rows changed; call `GetTasks`. Coalesced: at most one per 50 ms per view, and one after the last change. Carries no data. |
| signal `LaunchersChanged` | `(s view_id, as launchers)` | The view's pinned launcher list changed (after `RequestPin`); the panel stores it in ITS config (pins are not plasmashell's). |
| methods `Activate`, `NewInstance`, `Close`, `ToggleMinimized`, `ToggleMaximized` | `(s view_id, s id) -> ()` | The model's `request*` on that row. Rows are looked up by `id` in a fresh scan; an unknown id is ignored. |
| method `MoveToVirtualDesktop` | `(s view_id, s id, s desktop) -> ()` | `desktop` = a desktop id from a row's `desktops`; empty = all desktops. |
| method `RequestPin` | `(s view_id, s id, b pin) -> ()` | `requestAddLauncher` / `requestRemoveLauncher` with the row's launcher URL; `LaunchersChanged` follows. |
| methods `ActivateNext`, `ActivatePrevious` | `(s view_id) -> ()` | Mouse wheel: step through the window tasks (group parents, launchers and minimized windows skipped), wrapping. |

`GetTasks` returns `aa{sv}` (an array of dictionaries; a `a(a{sv})` with a one-field struct would carry the same data
with an extra wrapper and no benefit).

`OpenView` options (all optional): `screen` (s, output connector, e.g. `eDP-1`), `filterByScreen` (b, default false),
`filterByVirtualDesktop` (b, default true), `filterByActivity` (b, default true), `groupMode` (s `applications` default
| `none`, or i), `sortMode` (s `manual` default | `disabled` | `alpha` | `virtual-desktop` | `activity` |
`last-activated` | `window-position`, or i = `TasksModel::SortMode`), `launchers` (as, pinned launcher URLs such as
`applications:org.kde.dolphin.desktop` or `preferred://browser`). Fixed, as in Plasma 6.8's icon task manager
(`applets/taskmanager/qml/main.qml` + `main.xml`, iconsOnly): `hideActivatedLaunchers` true, `launchInPlace` true
(sort mode manual), `separateLaunchers` true, `groupInline` false, `groupingWindowTasksThreshold` -1. The model's
activity follows the current activity; `screenGeometry` is the named output's geometry.

Row keys (`GetTasks`): `id` s, `parent` i (-1 = top level), `app_id` s, `app_name` s, `title` s, `icon_name` s,
`icon_path` s, `launcher_url` s, `is_launcher`, `is_startup`, `is_window`, `is_group`, `has_launcher` b, `child_count` i,
`is_active`, `is_minimized`, `demands_attention`, `is_on_all_desktops` b, `desktops` as, `activities` as, `screen` s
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

Needs Qt6 (Core, Gui, Widgets, DBus, Quick), LayerShellQt, KF6 ItemModels + Service, LibTaskManager and cmake; compiled
with `-Wall -Wextra`.

## D-Bus activation (optional, not installed by the build)

The build writes `menu/build/io.github.terminus_star.NormandyMenu.service` from `io.github.terminus_star.NormandyMenu.service.in` with the
binary path filled in. To let the first `Popup` start the program on demand, install it for your user:

    install -Dm644 menu/build/io.github.terminus_star.NormandyMenu.service "$HOME/.local/share/dbus-1/services/io.github.terminus_star.NormandyMenu.service"

Undo: `rm "$HOME/.local/share/dbus-1/services/io.github.terminus_star.NormandyMenu.service"`.
