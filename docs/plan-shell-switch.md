# Plan: the shell switch (`normandy shell on|off|status`)

Owner's go-ahead: 2026-11-30 ("go ahead with the switch"). Built by the switch agent, 2026-11-30. Nothing here was run for real:
the code is unit tested and `--dry-run` prints the plan; the first real `on` is the owner's.

## 1. What it does

`normandy shell on` replaces plasmashell by our programs, in one command, with a full rollback on any failure. `normandy shell off`
is the way back. `normandy shell status` is read-only.

| Step | `shell on` | Why this order |
|---|---|---|
| 0 | refuse if: plasmashell is not running, the all-in-one host runs, a unit is not installed (a KIO job cannot be detected: it warns, as `notify on` does) | nothing is touched before the checks |
| 1 | remember which plasma names plasmashell holds, `systemctl --user stop plasma-plasmashell.service` | the names must be free for ours |
| 2 | wait (45 s) until those names are free: `org.kde.plasmashell`, `org.freedesktop.Notifications`, `org.kde.JobViewServer`, `org.kde.kuiserver`, the portal's `plasmanotify`, `org.kde.klipper`, `com.canonical.Unity`, every `org.kde.StatusNotifierHost-*` | exactly the names plasmashell held, so a name another program owns cannot make the wait fail |
| 3 | stop the plain `normandy-menu` (SIGTERM), start `normandy-shell-menu.service`, wait (10 s) for its names: the three takeover names, `io.github.terminus_star.NormandyNotifications`, `org.kde.plasmashell` (the OSD host) | the panel, tab bar and launcher use the menu's services, so it comes first; the keys agent's clipboard and shortcuts are flags on the same process |
| 4 | start `normandy-notify-frontend.service` (existing unit), wait for `io.github.terminus_star.NormandyNotify` and the portal name | popups need the engine |
| 5 | stop the plain panel (its unit, then a bare process), start `normandy-shell-panel.service`, wait for `io.github.terminus_star.NormandyPanelService` | the panel owns the tray host and shortcuts in this mode |
| 6 | start `normandy-desktop.service` and wait for `io.github.terminus_star.NormandyDesktopService`; **only with `[General] enabled = on` in desktop.conf**, otherwise skipped with a note | plasmashell no longer draws icons, so nothing is doubled |
| 7 | start `normandy-wallpaper.service` and check it is still active 1.5 s later | Plasma's desktop window no longer covers mpvpaper |
| 8 | start the launcher by D-Bus activation unless `io.github.terminus_star.NormandyLauncher` is owned | it is optional, last |

**Any failure at step 1 to 8 runs the rollback, which is `shell off`** (below), and reports both the failure and the rollback's
result. The HUD, tab bar and every other program of the owner are never touched.

`shell off`: stop `normandy-desktop`, `normandy-wallpaper`, `normandy-shell-panel`, `normandy-notify-frontend`,
`normandy-shell-menu` (each one whatever the others did; one that is not installed is skipped), `systemctl --user start
plasma-plasmashell.service`, start a plain `normandy-menu` again, start the plain panel again (unit or program), wait (20 s) until
plasmashell owns `org.kde.plasmashell` and `org.freedesktop.Notifications`. Every step runs even when an earlier one failed,
because plasmashell must come back; all errors are reported together.

`shell status`: the verdict (Plasma / Normandy / mixed / neither), the state of every unit, and who owns each name (pid and
process name).

`--dry-run` on `on` and `off` prints the numbered steps and the rollback; it also says whether a real `on` would be refused now
(and still prints the plan). It touches nothing.

## 2. Decisions (assumptions, recorded as the rules ask)

- **Keeping plasmashell from coming back: plain `systemctl --user stop`, no masking.** `plasma-plasmashell.service` has
  `Restart=on-failure`; systemd never restarts a unit that was stopped explicitly. Nothing else starts it: it has no D-Bus
  activation file (checked: `/usr/share/dbus-1/services` has none for `org.kde.plasmashell`), and its reverse dependencies
  (`plasma-core.target`, `graphical-session.target`) only start it at login. The only caller that could race is something sending to
  `org.kde.plasmashell` in the moment between the stop and the OSD host owning the name (a lost volume popup, not a restart).
  A mask (even `--runtime`) would survive a crashed `shell on`, so the owner could be left without a shell; a rollback on failure and
  `shell off` are safer. **Nothing is enabled**, so a relog always returns to Plasma, as with the notification units.
- **New units instead of flags on the existing ones.** The notify engine unit stays for `notify on` (plasmashell keeps running there,
  and the OSD host and the keys would refuse beside it). `normandy-shell-menu.service` and `normandy-shell-panel.service` carry the
  shell-mode flags. The frontend unit is reused; its `Requires=` of the engine became `PartOf=` of both menu units (see its header).
- **The desktop follows `enabled` in desktop.conf.** `shell on` does not edit desktop.conf (it is the owner's file): with `enabled = off`
  or `test` the icons are skipped with a note.
- **The keys agent's flags are placeholders** (`--clipboard` on the menu, `--shortcuts` on the panel): `scratch/progress/flags.md` was
  empty when this was written. normandy-menu ignores an unknown flag, so a wrong one costs the feature, not the start. The menu's wait
  does not include `org.kde.klipper` until the real flag is known. Check both units' `ExecStart=` against menu/README.md and panel/README.md.
- **Not verified:** that the session survives the loss of plasmashell (lock screen, logout and shutdown go through ksmserver / KWin,
  not plasmashell, but this is untested), and that a terminal started from plasmashell survives its stop (apps are in their own
  scopes since Plasma 5.26, so it should).

## 3. Safety

- `on`/`off` are never run by the build agent; tests are pure (`control/src/logic.rs`: refusals, order, rollback, keep-going).
- Every systemctl call is `--user`; nothing writes outside our units' own state.
- Our programs die with systemd: each unit has `KillSignal=SIGTERM` and the default `KillMode=control-group`; the programs quit
  cleanly on SIGTERM and give their names back. `normandy` itself spawns no long-lived child here (the plain menu comes from the
  existing `start_plain_menu`, detached as the toggle script does).

## 4. Install (the owner runs these, from the project directory)

```
cargo build --release --workspace
cmake -S menu -B menu/build
cmake --build menu/build
install -Dm644 systemd/normandy-shell-menu.service "$HOME/.config/systemd/user/normandy-shell-menu.service"
install -Dm644 systemd/normandy-shell-panel.service "$HOME/.config/systemd/user/normandy-shell-panel.service"
install -Dm644 systemd/normandy-desktop.service "$HOME/.config/systemd/user/normandy-desktop.service"
install -Dm644 systemd/normandy-notify-frontend.service "$HOME/.config/systemd/user/normandy-notify-frontend.service"
install -Dm644 systemd/normandy-wallpaper.service "$HOME/.config/systemd/user/normandy-wallpaper.service"
install -Dm644 menu/build/io.github.terminus_star.NormandyFiles.service "$HOME/.local/share/dbus-1/services/io.github.terminus_star.NormandyFiles.service"
systemctl --user daemon-reload
```

The frontend line REPLACES the installed copy (its `Requires=` became `PartOf=`; `notify on` still works). If
`normandy-wallpaper.service` is already linked (`systemctl --user link`), skip that line. `normandy-files` is not a unit: it is D-Bus
activated by its service file (the last install line), the same way `normandy-menu` and the launcher are; without that file the
desktop falls back to the gio listing (no menus, file jobs or thumbnails of KDE's). To undo: `rm` the five unit files and the
service file, then `systemctl --user daemon-reload`.

Then, in this order:

```
target/release/normandy shell status
target/release/normandy shell on --dry-run
target/release/normandy shell on
target/release/normandy shell off
```

Before the first real `on`: no file copy running; back up `~/.config/plasma-org.kde.plasma.desktop-appletsrc` and `plasmashellrc`
into a dated folder (desktop plan section 7); set `enabled = on` in `~/.config/normandy-shell/desktop.conf` only when you want the
real `~/Desktop` shown (the first start imports Plasma's icon positions once, read-only, into `desktop-state.conf`).

## 5. If a step fails half-way

1. `shell on` rolls itself back and prints both results; look at `normandy shell status`.
2. If `normandy` itself was killed (closed terminal, power) in the middle: `target/release/normandy shell off` (safe to repeat).
3. If that fails: `systemctl --user stop normandy-desktop.service normandy-wallpaper.service normandy-shell-panel.service
   normandy-notify-frontend.service normandy-shell-menu.service`, then `systemctl --user start plasma-plasmashell.service`, then
   `systemctl --user start normandy-panel.service` and start `menu/build/normandy-menu`.
4. Last resort: log out and in. Nothing is enabled, so Plasma starts as usual.
5. Our files: only `~/.config/normandy-shell/desktop*.conf` (delete `desktop-state.conf` to import the positions again). Plasma's files
   are never written.

## 6. The single live checklist (the owner; each line points to the component's own list)

0. Before: no file copy running; appletsrc backup; `shell status` shows "Plasma"; `shell on --dry-run` reads right.
1. `shell on`: it finishes without a rollback, prints the status; `shell: Normandy`; every name in the status has our owner
   (`normandy-menu` for the notification, job, kuiserver, plasma-shell and klipper names; `normandy-notify` for the bell and portal).
2. Notifications: systemd/README.md "Notification route", checklist items 2 to 9 (cards, history, jobs, DND, Konsole action, KDE Connect reply).
3. OSD and keys: volume / brightness keys show our OSD (menu/README.md, OSD host); the keys agent's shortcuts and clipboard
   history (docs/plan-panels-tray.md, its keys and clipboard steps).
4. Panel and tray: docs/plan-panels-tray.md live checklists (tray icons come back after the stop, menus, applets, tab bar, a second screen).
5. Desktop: docs/plan-desktop-layer.md section 7 checks 1 to 10 and the D8 to D12 checklist in step D13 (with `enabled = on`: the
   imported positions land where Plasma had them; Dolphin interop; sorting; activities).
6. Wallpaper: wallpaper/README.md checklist (one mpvpaper per output, below the icons).
7. Launcher: Alt+Space opens it; its power wheel (lock, logout) works without plasmashell; panel click-through.
8. Session: lock the screen and unlock; open and close a few apps; fullscreen video covers panel and icons.
9. `shell off`: Plasma's panel, wallpaper, icons and notifications are back within about 20 s, a plain `normandy-menu` and the panel run,
   `shell status` says "Plasma", and your icons are where they were.

## First live run (owner, 2026-11-30 17:36): findings and fixes

- **Panels became normal windows** (in the tab bar): gtk4-layer-shell was loaded after libwayland-client, because A5c made the panel
  link libwayland-client itself; gtk4-layer-shell then cannot hook GTK and every layer window falls back to a toplevel. Fixed with
  `panel/build.rs` (names libgtk4-layer-shell first); `scratch/progress/link-order.sh` now shows every release binary in the right order.
- **Global shortcuts refused**: the guard saw `org.kde.plasmashell` on the bus, but its owner was our own normandy-menu (the OSD host).
  Fixed in `panel/src/shortcuts.rs`: an owner counts as plasmashell only when it is not the owner of io.github.terminus_star.NormandyMenu.
- **No wallpaper**: `~/.config/normandy-shell/wallpaper.conf` did not exist (the suggested file was left in scratch for the owner).
  `shell on` only checks the unit stays active, which it does without a config; copying the suggested file is a pre-`on` step now.
- The desktop was skipped by design (`desktop.conf` not `enabled = on`). Notifications, OSD host, clipboard and menus started fine.
- **Wallpaper paused right after starting**: mpvpaper runs mpv with the owner's own `~/.config/mpv/mpv.conf`, which has `pause=yes`
  and `save-position-on-quit=yes`; the launcher assumed a new mpv plays and only sent on a rule flip. Fixed: mpv starts with
  `config=no resume-playback=no save-position-on-quit=no`, and a new mpv is always told the rule's current state.
- **Main bar never hid or reserved space, and stayed over fullscreen windows**: in shell mode it was still the `Compare`
  overlay (the preset default). Fixed: `--shell` in normandy-shell-panel.service makes `Compare` panels `On` (Dodge as in Plasma;
  pinned = always shown with 40 px reserved) and an `On` bar uses the Top layer. Both GTK frontends now run with GSK_RENDERER=cairo.
