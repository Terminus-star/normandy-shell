# steam-gs

Makes every installed Steam game, and every non-Steam shortcut, show up in the
desktop launcher's search, and starts it through a gamescope Big Picture session
instead of desktop Steam. Each entry keeps Steam's own icon.

## Pieces

- `steam-gs-launch GAMEID`: launches one game.
  - Steam not running: starts the gamescope session script (`steam-bigpicture`)
    with `steam://rungameid/GAMEID` added to Steam's arguments; Big Picture opens
    and starts the game.
  - Steam already running: hands the game to it (`steam steam://rungameid/GAMEID`).
    If that is desktop Steam, the game runs outside gamescope that time.
  - `STEAM_GS_BIGPICTURE=path` picks the session script; default: `steam-bigpicture`
    on `PATH`, else `~/.local/share/wine-hidpi/steam-bigpicture`.
- `sync-steam-desktop`: keeps the entries in `~/.local/share/applications`.
  - Entries Steam made ("Add desktop shortcut") keep their name and icon; only
    `Exec=` is pointed at `steam-gs-launch`. Each original is backed up once to
    `~/.local/share/steam-gs/desktop-backup/`.
  - Games without one get `steam-gs-<GAMEID>.desktop`.
  - Game shortcuts already in `~/Desktop` are rewired the same way (Exec, and
    your custom icon), keeping their executable bit; backups go to
    `~/.local/share/steam-gs/desktop-backup/Desktop/`. None are created there.
  - Skips runtimes, Proton, and the tools Lossless Scaling, Wallpaper Engine,
    Game Pauser.
  - `--dry-run` shows changes, `--self-test` checks the `shortcuts.vdf` reader.
  - Rerun after installing games; it only changes what is out of date.

## Install

```
~/Projects/normandy-shell/steam-gs/install.sh
~/.local/bin/sync-steam-desktop --dry-run
~/.local/bin/sync-steam-desktop
```

Icons, first found wins: an icon you set with Decky's SteamGridDB plugin (read
from Steam's icon cache, copied to `~/.local/share/steam-gs/icons/<ID>.png`);
Steam's own `steam_icon_<ID>` (written by right-click > Manage > Add desktop
shortcut); the generic Steam icon. Non-Steam shortcuts use the icon set in their
Properties in Steam (or by the plugin). Rerun `sync-steam-desktop` after changing
an icon.

## Undo

```
cp ~/.local/share/steam-gs/desktop-backup/*.desktop ~/.local/share/applications/
rm ~/.local/share/applications/steam-gs-*.desktop
~/Projects/normandy-shell/steam-gs/install.sh --uninstall
```

The first line puts Steam's original entries back; the second removes the
generated ones (irreversible); the third removes the scripts.
