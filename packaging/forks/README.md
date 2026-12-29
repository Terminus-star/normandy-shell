# App forks kept up to date

`scripts/fork-update.sh` rebuilds the packages of the apps we carry changes on when their upstream moves, and puts
them in the local `[normandy]` pacman repo, so the next `sudo pacman -Syu` installs them. It runs after every pacman
transaction (hook `hooks/zz-normandy-forks.hook` → user service `systemd/normandy-fork-update.service`), in the
background, and only sends a desktop notification when something needs you (a rebase conflict, a failed build).

Run it by hand: `scripts/fork-update.sh` (all apps) or `scripts/fork-update.sh ytm-rs` (one). Its log:
`journalctl --user -u normandy-fork-update`.

## One app = one `<name>.conf`

Plain bash variables (paths relative to the normandy-shell folder, or absolute):

| Field | Meaning |
|---|---|
| `NAME` | name in notifications |
| `PKGNAME` | the package's name (what makepkg puts first in the file name) |
| `FORK` | the fork's git folder; a rebase waiting there stops this app's update |
| `RECIPE` | the folder with the PKGBUILD; its `pkgver`/`pkgrel` say which version should be in the repo |
| `PKG_OUT` | where the built `.pkg.tar.zst` lands |
| `CHECK` | command: exit 10 = upstream is newer, 0 = up to date, other = the check failed |
| `UPDATE` | command run on 10: rebase our changes and build |
| `BUILD` | command run on 0 when the repo lacks the recipe's version (e.g. after you finished a rebase by hand) |
| `READY_HINT` | optional text for the "ready" notification |
| `VERSION` | command printing the version glob to look for in the repo (default `recipe_version`: the recipe's `pkgver-pkgrel`) |

### Branch mode (Handy, and Kwi and Prism next)

Our commits live on one branch of the fork, and the recipe is committed on that branch. Set
`CHECK=branch_check UPDATE=branch_update BUILD=branch_build VERSION=branch_version` and:

| Field | Meaning |
|---|---|
| `BRANCH` | our branch in `FORK` |
| `UPSTREAM` | the remote branch we follow, e.g. `origin/main`; newer when it has commits `BRANCH` lacks |
| `RECIPE_PATH` | the recipe's folder inside the fork; built from `git show BRANCH:<path>/PKGBUILD`, so a build never dirties the fork (makepkg rewrites `pkgver=`) |
| `BUILD_DIR` | where makepkg works (`scratch/fork-builds/<app>`) |

`branch_update` rebases only when the fork is on `BRANCH` with nothing uncommitted, so it never touches work in
progress. On a conflict the rebase stays open in the fork: resolve it, `git rebase --continue`, then run
`scripts/fork-update.sh <app>`. `branch_version` looks for the branch tip's hash (`…g<hash>`) in the repo, which
VCS recipes put in `pkgver`.

## One-time setup (as root)

```
sudo install -d -o "$USER" -g "$USER" -m 755 /srv/normandy
```
`/etc/pacman.conf`:
```
[normandy]
SigLevel = Optional TrustAll
Server = file:///srv/normandy
```
Then the hook and the service, from the repo folder:
```
sudo install -m 755 packaging/normandy-start-user-unit /usr/local/libexec/normandy-start-user-unit
sudo install -m 644 packaging/forks/hooks/zz-normandy-forks.hook /etc/pacman.d/hooks/
systemctl --user link "$PWD/systemd/normandy-fork-update.service"
```
