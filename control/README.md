# `normandy` (package `normandy-control`)

The control command of normandy-shell. It shows and switches the HUD / panel / tab bar setup (standalone programs or the
all-in-one host); that part is documented in the "Control command" section of the top `README.md`.

This file covers the notification takeover commands added in step S8 (plan:
`docs/plan-notifications.md` section 11).

```
normandy notify status     # read-only: who owns the notification names, and the service's state
normandy notify on         # Plasma's notifications -> Normandy's (stops plasmashell for a moment); default route: the Plasma engine in normandy-menu
normandy notify on --dry-run   # print the steps, touch nothing (also: off --dry-run)
normandy notify on --rust  # the all-Rust server instead (normandy-notify.service)
normandy notify off        # Normandy's -> Plasma's (stop ours, restart plasmashell)
```

## `status`

Read-only, safe any time. It prints `normandy-notify.service`'s installed / active / enabled state
(`systemctl --user show -p LoadState,ActiveState,UnitFileState`), then for each of

- `org.freedesktop.Notifications`
- `org.kde.JobViewServer`
- `org.kde.kuiserver`
- `org.freedesktop.impl.portal.desktop.plasmanotify`
- `io.github.terminus_star.NormandyNotifyService` (our server's guard name, added with the takeover tools)

the owner's PID and process name, and for `org.freedesktop.Notifications` the `ListQueuedOwners` list (the current
owner is first, so one entry is normal). The D-Bus calls go to `org.freedesktop.DBus` only, through `gdbus` (gio's
command-line tool; no crate was added). Example while Plasma still owns everything:

```
normandy-notify.service: installed yes, active no, enabled no (disabled)
org.freedesktop.Notifications: pid 2809 (plasmashell); queued owners: :1.9
org.kde.JobViewServer: pid 2809 (plasmashell)
org.kde.kuiserver: pid 2809 (plasmashell)
org.freedesktop.impl.portal.desktop.plasmanotify: pid 2809 (plasmashell)
io.github.terminus_star.NormandyNotifyService: no owner
```

## `on`

Needs `systemd/normandy-notify.service` installed (not enabled; see `systemd/README.md`). It refuses when the unit is
missing. The KIO-job check has no D-Bus method to ask (`JobViewServer` only offers `requestView`; kuiserver's `jobUrls`
is a signal and `registeredJobContacts` is empty in KDE itself), so it prints a warning instead of pretending: check
for a running file copy yourself, or its progress card is lost during the switch.

Then, in order:

1. `systemctl --user stop plasma-plasmashell.service`
2. poll every 100 ms (up to 45 s) until `org.freedesktop.Notifications` has no owner
3. `systemctl --user start normandy-notify.service`
4. poll every 100 ms (up to 10 s) until that process owns `org.freedesktop.Notifications`, `org.kde.JobViewServer` and
   `org.kde.kuiserver`
5. **always** `systemctl --user start plasma-plasmashell.service`, also when a step above failed (Plasma's notification
   part then fails while ours holds the names; the rest of the shell comes back)
6. print `notify status`

Use `scripts/notify-takeover.sh` (a commented wrapper).

## `off`

1. `systemctl --user stop normandy-notify.service` (skipped with a note when the unit is not installed)
2. `systemctl --user restart plasma-plasmashell.service` (it registers its names only at start); this also runs when the
   stop failed
3. poll every 100 ms (up to 20 s) until plasmashell owns `org.freedesktop.Notifications` again
4. print `notify status`

Use `scripts/notify-giveback.sh`.

## Code

The decisions are pure functions in `src/logic.rs`, unit tested: argument parsing, the refusal order, the `on`/`off`
step sequences, the polling boundary (`poll_verdict`), the always-restart rule (`finish_with_restart`,
`run_notify_steps`) and the status formatting/parsers. `src/main.rs` is the thin I/O: `gdbus` calls to
`org.freedesktop.DBus`, `systemctl --user`, `/proc` for process names.

### The plasma route (2026-11-30)

`notify on` / `off` (no `--rust`) switch to the engine in normandy-menu with `normandy-notify --backend plasma` in front of it
(units `normandy-notify-engine.service` and `normandy-notify-frontend.service`, systemd/README.md). `on`: refuse when a KIO job is
known to run or a unit is missing; stop plasmashell; wait up to 45 s for `org.freedesktop.Notifications` to be free; stop the plain
`normandy-menu` (SIGTERM, waits for `io.github.terminus_star.NormandyMenu`); start the engine and wait up to 10 s for it to own the three
notification names and `io.github.terminus_star.NormandyNotifications`; start the frontend and wait for `io.github.terminus_star.NormandyNotify` and our portal
name; start plasmashell again ALWAYS, also after a
failure, and then unless both hold all their names they are stopped first (all or nothing) and a plain normandy-menu starts again.
`off`: stop the engine, the frontend and the Rust route's unit (one step: a failed stop never skips another, so plasmashell never restarts
against a live engine), restart plasmashell, start a plain `menu/build/normandy-menu` (before the wait: a slow plasmashell must not
leave the panel without one), then wait up to 20 s for plasmashell to own the name. `status` also lists the two units and the plasma
route's names. `--dry-run` prints each step in words and runs nothing. The plans are pure functions in `src/logic.rs` with tests.

### `desktop` and `shell` (2026-11-30)

`normandy desktop status|on|off [--dry-run]` starts and stops `normandy-desktop.service` (refuses: unit not installed, desktop.conf
`enabled = off`, `enabled = on` while plasmashell runs). `normandy shell status|on|off [--dry-run]` is the whole switch: plasmashell
out, ours in (menu with the notification engine, OSD host and keys; notify frontend; panel; desktop; wallpaper; launcher), a full
rollback on any failure, and the way back. Plan, order, install commands, the way back and the live checklist:
`docs/plan-shell-switch.md`. The decisions are pure functions in `logic.rs` (`plan_desktop_on`, `plan_shell_on`, `plan_shell_off`,
`run_shell_on`, `run_keep_going`, with tests); `main.rs` runs the steps.
