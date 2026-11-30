# normandy-desktop

The desktop-icon layer: our own Mass Effect-styled icons on a `Layer::Bottom` layer-shell surface per output, above
plasmashell's wallpaper and below every window. Plan: `docs/plan-desktop-layer.md`. Plasma's files are only ever READ
(`plasma.rs` has no write path; a test checks the source).

Off by default. The program is `normandy-desktop`; the guard name is `io.github.terminus_star.NormandyDesktopService`.

**The real `~/Desktop` (owner's permission 2026-11-30, plan D21).** `[General] enabled = on` in `desktop.conf` shows the folder in
`[General] folder` (default `desktop:/` = `~/Desktop`) and runs the one-time, read-only import of Plasma's icon positions into
`desktop-state.conf`. The `--folder` flag stays scratch-only. Start and stop it with `normandy desktop on|off|status [--dry-run]`
(unit `systemd/normandy-desktop.service`); `on` refuses while plasmashell runs with `enabled = on` (two sets of icons): use
`normandy shell on` (docs/plan-shell-switch.md), which stops plasmashell first. `enabled = off` makes the program exit with status 2
(the unit does not retry). Menus, file jobs and KDE thumbnails need the D-Bus activated `normandy-files`: install its service file
(docs/plan-shell-switch.md section 4), otherwise the icons use the gio fallback.

## Interface (what other frontends can reuse)

| Module | Role | Needs GTK? |
|---|---|---|
| `model` | `Item`, the `Source` trait | no |
| `source::gio` | read-only folder listing, `desktop:/` rules, thumbnails | gio only |
| `thumbs` | freedesktop thumbnail validation and cache watch | gio only |
| `plasma` | read-only appletsrc parsing, position import | no |
| `settings` | `desktop.conf` merged with the Plasma containment | gio only (watch) |
| `grid` | cell metrics (Plasma's formula), sort order, layouts | no |
| `store` | our position file, per (activity, screen) | no |
| `surface` | one window per output | GTK |

## `~/.config/normandy-shell/desktop.conf`

KConfig style, live-reloaded, written only by the owner or our menu. A missing key falls back to the matching Plasma
containment (only with `follow_plasma = on`), then to Plasma's own default (`main.xml`).

| Group / key | Default | Meaning |
|---|---|---|
| `[General] enabled` | `off` | `off` no surfaces; `test` surfaces on a scratch folder (`test_folder`); `on` the real desktop |
| `[General] test_folder` | empty | the folder used with `enabled = test` |
| `[General] folder` | `desktop:/` | Plasma's `url` |
| `[General] backend` | `auto` | `auto` / `kio` / `gio` |
| `[General] empty_space` | `plasma` | `plasma`: clicks on empty space reach plasmashell; `ours`: the whole surface takes input |
| `[General] screens` | `primary` | `primary` (Plasma screen 0) / `all` |
| `[General] namespace` | `normandy-desktop` | the layer-shell namespace |
| `[General] snap` | `on` | icons snap to cells (`off` = fractional cells) |
| `[General] follow_plasma` | `on` | missing `[Icons]` keys come from the Plasma containment of (screen, activity) |
| `[Look] labels` | `me1` | `me1` or `plasma` (white with a shadow) |
| `[Icons] iconSize` | 3 | index: 22, 32, 48, 64, 96, 128, 256 px |
| `[Icons] labelWidth` | 1 | 0 narrow, 1 medium, 2 wide |
| `[Icons] textLines` | 2 | label lines |
| `[Icons] sortMode` | 0 | -1 manual; 0 Name, 1 Size, 2 Modified, 6 Type |
| `[Icons] sortDesc`, `sortDirsFirst` | false, true | |
| `[Icons] arrangement` | 0 | 0 rows, 1 columns |
| `[Icons] alignment` | 0 | 0 left, 1 right-to-left |
| `[Icons] locked` | false | no drag-moving |
| `[Icons] previews`, `previewPlugins` | true, empty | thumbnails; empty = KDE's default plugin set |
| `[Icons] showHiddenFiles`, `renameInline`, `toolTips` | false, true, false | |

`kdeglobals [KDE] SingleClick` (default false) and `DoubleClickInterval` (default 400 ms) decide how items open.

## State

`~/.config/normandy-shell/desktop-state.conf` (written only by the program, atomically): icon positions per profile,
`[Positions][<activity>][<screen index>]`, one `<percent-encoded file name>=<column>,<row>` per placed icon, and
`[Import] done=` once Plasma's positions were imported.
