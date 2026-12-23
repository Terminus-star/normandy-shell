# systemd user services

The units here run the INSTALLED programs in `/usr/bin`, never the build folder (on 2026-12-23 a vanished `target/`
kept the whole shell from starting). The `normandy-shell` package (`packaging/normandy-shell/`) installs them, with the
programs, into `/usr/lib/systemd/user`. A unit of the same name in `~/.config/systemd/user` hides the package's one, so
keep no copies or links of the shell's units there.

Two setups of the same parts (HUD, tab bar, launcher, the ams file index); systemd keeps them from running together
(`Conflicts=`) and restarts a crashed program:

| Setup | Units | After a crash |
|---|---|---|
| All in one process (at login) | `normandy-host.service` | the host restarts (2 s later); if it fails to start or crashes 5 times within a minute, systemd starts the standalone target instead (`OnFailure=`) |
| Standalone (one program each) | `normandy-standalone.target` -> `normandy-hud.service`, `normandy-tabbar.service`, `normandy-launcher.service`, `amalgam-search.service` (`Wants=`) | only the crashed program restarts (2 s later); the others keep running |

The panel is in neither: it runs in shell mode (`normandy-shell-panel.service`), or alone with `normandy-panel.service`.
The toggle scripts (`normandy-hud-toggle.sh`, `panel/…`, `tab-indicator/…`, `host/…`, `launcher/…`) use these units
when they are installed, and start the programs from `target/release` only when they are not.

## Install (once)

```
bash ~/Projects/normandy-shell/scripts/shell-package.sh     # build and publish to /srv/normandy
sudo pacman -Syu normandy-shell                               # later builds: sudo pacman -Syu
systemctl --user daemon-reload
systemctl --user enable normandy-host.service                # what starts at login
systemctl --user disable amalgam-search.service              # the host runs ams itself
```

`amalgam-search.service` must not be enabled as well: it starts first (`default.target`), the host conflicts with it,
and systemd drops a start pulled in by `Wants=` (the session's pull on the host) when it would stop a running service.
The host then never starts at login (2026-12-23). The fallback target still starts ams (`Wants=`).

Retire the old autostart entries before the next login (kept, just renamed so KDE ignores them; rename back to undo).
With the units installed their toggles start the standalone units, and those stop the host:

```
mv ~/.config/autostart/mass-effect-hud.desktop ~/.config/autostart/mass-effect-hud.desktop.disabled
mv ~/.config/autostart/wm-tab-indicator.desktop ~/.config/autostart/wm-tab-indicator.desktop.disabled
mv ~/.config/autostart/normandy-launcher.desktop ~/.config/autostart/normandy-launcher.desktop.disabled
```

After the package is installed, `cargo build` plus a toggle no longer tests a fresh build (the toggles run `/usr/bin`):
build a new package, or run `target/release/<program>` by hand with the unit stopped.

## Use

```
systemctl --user status normandy-standalone.target normandy-host.service
systemctl --user start normandy-host.service          # switch to all-in-one (stops the standalone programs)
systemctl --user start normandy-standalone.target     # switch back
journalctl --user -u normandy-panel.service -e        # a program's output
```

`normandy mode standalone|host|toggle` (see the "Control command" section of the top README) does this switching for you,
using these units when they are installed.

## Notification server (step S8)

`normandy-notify.service` runs `normandy-notify --takeover`: it owns `org.freedesktop.Notifications`,
`org.kde.JobViewServer` and `org.kde.kuiserver` instead of plasmashell (plan: `docs/plan-notifications.md` section 11).
It is **installed but not enabled** on purpose, so a relog returns to Plasma. Once enabled, the ordering in the comment
at the end of the unit matters (it must start after KWin and before `plasma-plasmashell.service`).

Install it (a copy, not a link; you run these):

```
install -Dm644 systemd/normandy-notify.service ~/.config/systemd/user/normandy-notify.service
systemctl --user daemon-reload
```

Then, with no file copy running (a KIO job would lose its progress card; `notify on` cannot check this itself and warns):

```
scripts/notify-takeover.sh                      # normandy notify on: Plasma out, ours in, Plasma back
target/release/normandy notify status           # read-only: owners, queued owners, unit state
scripts/notify-giveback.sh                      # normandy notify off: ours out, Plasmashell restarted
```

`notify on` refuses when the unit is not installed, stops `plasma-plasmashell.service`, waits up to 45 s for
`org.freedesktop.Notifications` to be free, starts ours, waits up to 10 s for its three names, and **always** starts
plasmashell again (also when a step failed). `notify off` stops ours, restarts plasmashell (it registers its names only
at start) and waits up to 20 s for it to take the fdo name back. Both print `notify status` at the end.

Uninstall (`disable` also stops it):

```
systemctl --user disable --now normandy-notify.service
rm ~/.config/systemd/user/normandy-notify.service
systemctl --user daemon-reload
```

## Undo

```
systemctl --user disable --now normandy-host.service
sudo pacman -R normandy-shell
```
Then rename the autostart entries back (they need a `cargo build --release --workspace` in the repository).

## Older install steps below

The sections below predate the package: they copy or link units into `~/.config/systemd/user` and run programs from
`target/release` and `menu/build`. With the package installed, skip their install commands (the package has every one
of these units, and its D-Bus files point at `/usr/bin`) and use `/usr/bin/normandy` for `target/release/normandy`.

## Notification route: Plasma's engine (default since 2026-11-30)

Two more units, installed but not enabled, for `normandy notify on|off` (plan: `docs/plan-notify-engine.md`,
`docs/plan-notifications.md` section 11): `normandy-notify-engine.service` runs `normandy-menu --notify-engine --notify-takeover`
(Plasma's own libnotificationmanager owning the notification, job and portal names; it is also the normandy-menu the panel and tab
bar use, so `notify on` stops the plain one first) and `normandy-notify-frontend.service` runs `normandy-notify --backend plasma` in
front of it (`Requires=` the engine: stopping the engine on purpose stops it; a crash of the engine does not, it reconnects).
Neither has an `[Install]` section.

From the project directory, once (the engine is built into normandy-menu by default; an old `menu/build` cache may say OFF):
```
cmake -S menu -B menu/build -DNORMANDY_NOTIFY_ENGINE=ON
cmake --build menu/build
cargo build --release --workspace
install -Dm644 systemd/normandy-notify-engine.service ~/.config/systemd/user/normandy-notify-engine.service
install -Dm644 systemd/normandy-notify-frontend.service ~/.config/systemd/user/normandy-notify-frontend.service
systemctl --user daemon-reload
```
Look first (changes nothing): `target/release/normandy notify on --dry-run` and `target/release/normandy notify status`.
Switch (no file copy running; stops plasmashell for a moment, replaces the plain normandy-menu by the engine's, starts the frontend,
starts plasmashell again, whose notification part then fails): `target/release/normandy notify on`. Way back (stops ours, restarts
plasmashell, starts a plain normandy-menu again): `target/release/normandy notify off`. The Rust server stays selectable:
`notify on --rust` / `notify off --rust` use `normandy-notify.service` (re-install it: `install -Dm644 systemd/normandy-notify.service
~/.config/systemd/user/normandy-notify.service`, its `ExecStart` now says `--backend rust`).

**Live checklist (plasma route; the owner runs it, with no file copy running).** Restart the apps you test after the switch
(KNotification caches the capability list per process, F7).
1. `normandy notify status` shows the engine (`normandy-menu`) owning `org.freedesktop.Notifications`, the two job names and
   `io.github.terminus_star.NormandyNotifications`, and `normandy-notify` owning `io.github.terminus_star.NormandyNotify`.
2. `notify-send` (all urgencies, `-t 0`, replace with `-r`, transient `-h boolean:transient:true`): cards in the media look, KDE's
   timer rules; `-h string:sound-name:message-new-instant` plays, `-h boolean:suppress-sound:true` does not, and nothing plays in DND.
3. A bare `notify-send` (no desktop-entry) is NOT in the history (`plasmanotifyrc` `@other`), yet its card's X and its action buttons
   work (`notify-send -A act=Do ...` needs libnotify 0.8: `ActionInvoked` reaches the sender).
4. A Dolphin copy with Cancel: the job card, the bell's ring and count; Pause / Resume / Cancel.
5. Konsole's notification action raises its window (activation token); KDE Connect inline reply from the CARD and from the HISTORY
   PANEL (the Reply button there opens a field; Send reaches only the sender).
6. Configure opens System Settings > Notifications for the app; DND from our bell and from Plasma's agree; a critical card survives
   DND; the bell's count follows MarkAllRead; closing the history moves "last read".
7. Fullscreen: a fullscreen window turns DND on (`fullscreen` reason) and popups keep off its output; mirrored screens turn it on.
8. Chromium / Electron notifications; a Flatpak app's notification (plasma's `plasmanotify` name is the engine's: card shows;
   action buttons and the app being told are NOT yet seen on a private bus: they need this live check; the spare in notify/README.md cannot be routed to without root).
9. History survives a restart of `normandy-notify` (the file) but not of the engine (its own memory, then the file's entries show
   as saved ones).
10. `normandy notify off` brings Plasma's popups back within seconds, removes our files, and a plain `normandy-menu` runs again.

## Wallpaper (mpvpaper)

`normandy-wallpaper.service` runs `normandy-wallpaper run`, which starts one mpvpaper per output from
`~/.config/normandy-shell/wallpaper.conf` (wallpaper/README.md). It has no `[Install]` section: only meant to run while
plasmashell is switched off, started and stopped with `normandy wallpaper on|off`. Install (once, from the project directory):

```
systemctl --user link "$PWD"/systemd/normandy-wallpaper.service
systemctl --user daemon-reload
```

## Desktop icons and the shell switch (2026-11-30)

Four more units, installed but not enabled (no `[Install]` section), for `normandy desktop on|off` and `normandy shell on|off`:
`normandy-desktop.service` (the icon layer), `normandy-shell-menu.service` (normandy-menu with the notification engine, OSD host,
clipboard and shortcuts), `normandy-shell-panel.service` (the panel with its shell-mode flags) and the existing
`normandy-notify-frontend.service` (changed: `PartOf=` both menu units instead of `Requires=` the engine, so reinstall it).
`normandy-files` (menus, file jobs, thumbnails for the desktop) is not a unit: it is D-Bus activated, like `normandy-menu`, through
the file the build generates in `menu/build/`. Install commands, the order, the way back and the checklist: `docs/plan-shell-switch.md`.
