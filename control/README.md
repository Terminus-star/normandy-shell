# `normandy` (package `normandy-control`)

The control command of normandy-shell. It shows and switches the HUD / panel / tab bar setup (standalone programs or the
all-in-one host); that part is documented in the "Control command" section of the top `README.md`.

This file covers the notification takeover commands added in step S8 (plan:
`docs/plan-notifications.md` section 11).

```
normandy notify status     # read-only: who owns the notification names, and the service's state
normandy notify on         # Plasma's notifications -> Normandy's (stops plasmashell for a moment)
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
