#!/usr/bin/env bash
# Keeps ytm-rs-normandy up to date without stopping pacman.
#
# Started (without waiting) after every pacman transaction by packaging/ytm-rs-normandy/hooks/zz-ytm-rs-normandy.hook,
# through the user service systemd/ytm-rs-normandy-update.service, so it runs as you, in the background, outside
# pacman's database lock. A pacman hook cannot build or install a package itself: pacman holds that lock while
# hooks run.
#
# What it does:
#   1. scripts/ytm-rs-update.sh check: is there a newer stable upstream tag?
#   2. yes: `update` (rebase the patches, re-export, makepkg). No: build only if the local repo does not yet hold
#      the version the PKGBUILD names (e.g. after you resolved a rebase by hand and ran `export`).
#   3. Copy the package into the local repo and `repo-add` it, so the NEXT `sudo pacman -Syu` installs it.
# Any failure (a rebase conflict, a build error) only sends a desktop notification and exits; nothing else waits.
#
# One-time setup (yours, as root), the same way as /srv/syswine:
#   sudo install -d -o "$USER" -g "$USER" -m 755 /srv/normandy
#   and in /etc/pacman.conf:   [normandy]
#                              SigLevel = Optional TrustAll
#                              Server = file:///srv/normandy
#   and seed the database, or `pacman -Syu` fails on the missing normandy.db (repo-add refuses an empty one):
#                              cp scratch/ytm-rs-makepkg/pkg/<installed version>.pkg.tar.zst /srv/normandy/
#                              repo-add /srv/normandy/normandy.db.tar.gz /srv/normandy/<that file>
#
# Override (for tests): NORMANDY_REPO=/path/to/repo
set -u

cd "$(dirname "$(readlink -f "$0")")/.." || exit 1

REPO=${NORMANDY_REPO:-/srv/normandy}
DB="$REPO/normandy.db.tar.gz"
PKG_OUT=scratch/ytm-rs-makepkg/pkg

log() { echo "ytm-rs-auto: $*"; }
notify() { notify-send -a ytm-rs-normandy "$1" "${2:-}" 2>/dev/null || true; }
fail() { log "FAILED: $*"; notify "ytm-rs update failed" "$*"; exit 1; }

[ -d "$REPO" ] && [ -w "$REPO" ] \
    || fail "$REPO is missing or not writable; create it once: sudo install -d -o $USER -g $USER -m 755 $REPO"

# A rebase stopped on a conflict earlier is waiting for you; running again would only fail on it.
if [ -d scratch/ytm-rs/.git/rebase-merge ] || [ -d scratch/ytm-rs/.git/rebase-apply ]; then
    fail "a rebase in scratch/ytm-rs is waiting for you to resolve it (then: bash scripts/ytm-rs-update.sh export)"
fi

bash scripts/ytm-rs-update.sh check
rc=$?
pkgver=$(grep -m1 '^pkgver=' packaging/ytm-rs-normandy/PKGBUILD | cut -d= -f2-)
pkgrel=$(grep -m1 '^pkgrel=' packaging/ytm-rs-normandy/PKGBUILD | cut -d= -f2-)

case $rc in
    10)
        notify "ytm-rs: updating" "A newer ytm-rs is out; rebasing the patches and building in the background."
        # A stopped rebase stays in progress, so running update again would only fail: point at the steps it printed.
        bash scripts/ytm-rs-update.sh update || fail "the update stopped (usually a rebase conflict); the steps to finish it are in: journalctl --user -u ytm-rs-normandy-update"
        pkgver=$(grep -m1 '^pkgver=' packaging/ytm-rs-normandy/PKGBUILD | cut -d= -f2-)
        pkgrel=$(grep -m1 '^pkgrel=' packaging/ytm-rs-normandy/PKGBUILD | cut -d= -f2-)
        ;;
    0)
        # Up to date upstream: publish only if the repo lacks the PKGBUILD's version (the glob skips the epoch).
        if compgen -G "$REPO/ytm-rs-normandy-*$pkgver-$pkgrel-*.pkg.tar.zst" >/dev/null; then
            log "ytm-rs-normandy $pkgver-$pkgrel is already in $REPO; nothing to do."
            exit 0
        fi
        bash scripts/ytm-rs-update.sh build || fail "the build failed; run: bash scripts/ytm-rs-update.sh build"
        ;;
    *)
        fail "the upstream check failed (exit $rc); run: bash scripts/ytm-rs-update.sh check"
        ;;
esac

package=$(ls -t "$PKG_OUT"/ytm-rs-normandy-*"$pkgver-$pkgrel"-*.pkg.tar.zst 2>/dev/null | head -n1)
[ -n "$package" ] || fail "no package for $pkgver-$pkgrel in $PKG_OUT after the build"

cp -f "$package" "$REPO/" || fail "could not copy $package into $REPO"
repo-add --remove "$DB" "$REPO/$(basename "$package")" || fail "repo-add failed for $DB"

log "published $(basename "$package")"
notify "ytm-rs $pkgver is ready" "Quit ytm-rs, then install it with: sudo pacman -Syu"
