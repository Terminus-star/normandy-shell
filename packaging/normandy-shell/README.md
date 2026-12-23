<!--
SPDX-FileCopyrightText: 2026 Seifelden Abdelmonem
SPDX-License-Identifier: Apache-2.0
-->
# normandy-shell package

Installs the shell's programs so the session runs them from `/usr/bin`, not from the cargo build folder. Until
2026-12-23 every unit, D-Bus file and autostart entry ran `target/release/…`; that folder vanished before a reboot and
the whole shell failed to start.

## Build, publish, install

```
bash ~/Projects/normandy-shell/scripts/shell-package.sh
sudo pacman -Syu normandy-shell        # the first time
sudo pacman -Syu                      # after later builds
```

The script builds the working tree as it is, uncommitted changes included, and publishes the package to the local
repository `/srv/normandy` (pacman.conf `[normandy]`). The version is the build time (`20261223.153000`), so each build
is newer than the last; older files stay in `/srv/normandy`. Its build folders are in
`~/Projects/normandy-shell/scratch/shell-package/`; it never touches `target/` or `menu/build/`.
`/usr/share/normandy-shell/BUILD-INFO` says which commits were built (`-dirty`: with uncommitted changes).

## What it installs

| Where | What |
|---|---|
| `/usr/bin` | `normandy`, `normandy-desktop`, `-host`, `-hud`, `-launcher`, `-notify`, `-panel`, `-tabbar`, `-wallpaper`, and `normandy-menu`, `normandy-files` (menu/, C++) |
| `/usr/share/normandy-shell` | `assets/`, `tab-indicator/assets/`, the two KWin scripts (the programs find them through `NORMANDY_SHARE_DIR`, set at build time; see `common::source_path`) |
| `/usr/lib/systemd/user` | the shell's units and `normandy-standalone.target` (systemd/README.md) |
| `/usr/share/dbus-1/services` | D-Bus activation for `io.github.terminus_star.NormandyMenu`, `NormandyTasks`, `NormandyFiles` (none for the launcher: the host or `normandy-launcher.service` owns its name, and an activated copy would keep the name from a restarting host) |
| `/usr/share/applications` | `normandy-switch.desktop` |

Not in it: the update and reload helpers in `systemd/` (`normandy-fork-update`, `normandy-launcher-reload`,
`torrent-handler-check`, `ytm-rs-normandy-update`), which run repository scripts; the pacman hooks, installed by hand in
`/etc/pacman.d/hooks`; the launcher's panel widget (`scripts/install-launcher-plasmoid.sh`).

Files of the same name in `~/.config/systemd/user`, `~/.local/share/dbus-1/services` or `~/.local/share/applications`
hide the package's ones. Keep none there.

## Dev builds

A `cargo build` in the repository still builds programs that read `assets/` and the KWin scripts from the source tree,
as before. They are not what the session runs once the package is installed: test one by stopping its unit and running
`~/Projects/normandy-shell/target/release/<program>` by hand, or build a new package.

## Undo

`sudo pacman -U /srv/normandy/normandy-shell-<older version>-1-x86_64.pkg.tar.zst` goes back one build;
`sudo pacman -R normandy-shell` removes it (then the old autostart entries and a dev build are needed again).
