#!/usr/bin/env bash
# Keeps our app forks' packages up to date without stopping pacman (generalises the old ytm-rs-auto.sh).
#
# Started (without waiting) after every pacman transaction by packaging/forks/hooks/zz-normandy-forks.hook, through the
# user service systemd/normandy-fork-update.service, so it runs as you, in the background, outside pacman's database
# lock. A pacman hook cannot build or install a package itself: pacman holds that lock while hooks run.
#
# Each app is one file in packaging/forks/<name>.conf (bash variables, documented in packaging/forks/README.md).
# For each app:
#   1. Stop if a rebase in its fork is waiting for you.
#   2. CHECK: is upstream newer? Exit 10 = yes (run UPDATE: rebase, re-export, build), 0 = no (BUILD only if the
#      local repo lacks the version the recipe names), anything else = the check failed.
#   3. Copy the built package into the local [normandy] repo and repo-add it, so the NEXT `sudo pacman -Syu`
#      installs it.
# A failure (a rebase conflict, a build error) sends a desktop notification and moves on to the next app.
#
# Usage: fork-update.sh [name ...]   (no names: every packaging/forks/*.conf)
# Override (for tests): NORMANDY_REPO=/path/to/repo
# One-time repo setup: see packaging/forks/README.md.
set -u

cd "$(dirname "$(readlink -f "$0")")/.." || exit 1

REPO=${NORMANDY_REPO:-/srv/normandy}
DB="$REPO/normandy.db.tar.gz"

log() { echo "fork-update: $*"; }
notify() { notify-send -a normandy-forks "$1" "${2:-}" 2>/dev/null || true; }

# The recipe's pkgver-pkgrel, as makepkg names the package (an epoch is not part of the file name's glob below).
recipe_version() {
    local v r
    v=$(grep -m1 '^pkgver=' "$RECIPE/PKGBUILD" | cut -d= -f2-)
    r=$(grep -m1 '^pkgrel=' "$RECIPE/PKGBUILD" | cut -d= -f2-)
    echo "$v-$r"
}

# Branch mode (packaging/forks/README.md): our commits on $BRANCH of $FORK, rebased onto the remote branch $UPSTREAM,
# built from the recipe committed at $RECIPE_PATH on $BRANCH. Configs use these as CHECK/UPDATE/BUILD/VERSION.
branch_check() {
    git -C "$FORK" fetch -q "${UPSTREAM%%/*}" || return 2
    git -C "$FORK" merge-base --is-ancestor "$UPSTREAM" "$BRANCH" && return 0
    return 10
}
branch_update() {
    # Only rebase a fork that is on our branch with nothing uncommitted, so nobody's work in progress is touched.
    [ "$(git -C "$FORK" branch --show-current)" = "$BRANCH" ] || { log "$FORK is not on $BRANCH"; return 1; }
    [ -z "$(git -C "$FORK" status --porcelain --untracked-files=no)" ] || { log "$FORK has uncommitted changes"; return 1; }
    git -C "$FORK" rebase -q "$UPSTREAM" || {
        log "the rebase of $BRANCH onto $UPSTREAM stopped on a conflict in $FORK: resolve it, git rebase --continue,"
        log "then run: scripts/fork-update.sh $(basename "$CONF" .conf)"
        return 1
    }
    branch_build
}
branch_build() {
    # A copy of the committed recipe: makepkg rewrites pkgver= in the PKGBUILD it builds, which would dirty the fork.
    local dir="$BUILD_DIR/recipe"
    mkdir -p "$dir" "$PKG_OUT"
    git -C "$FORK" show "$BRANCH:$RECIPE_PATH/PKGBUILD" > "$dir/PKGBUILD" || return 1
    PKGDEST="$(realpath "$PKG_OUT")" makepkg -D "$dir" -f --noconfirm
}
# The branch tip as it appears in the package version (pkgver() ends in .g<hash>; git may print more than 7).
branch_version() { echo "g$(git -C "$FORK" rev-parse --short=7 "$BRANCH")*"; }

# One app; runs in a subshell, so `exit 1` ends only this app.
update_one() {
    local conf=$1
    NAME= PKGNAME= FORK= RECIPE= PKG_OUT= CHECK= UPDATE= BUILD= READY_HINT= VERSION=recipe_version
    BRANCH= UPSTREAM= RECIPE_PATH= BUILD_DIR= CONF=$conf
    # shellcheck source=/dev/null
    source "$conf"
    fail() { log "$NAME FAILED: $*"; notify "$NAME update failed" "$*"; exit 1; }

    if [ -d "$FORK/.git/rebase-merge" ] || [ -d "$FORK/.git/rebase-apply" ]; then
        fail "a rebase in $FORK is waiting for you to resolve it"
    fi

    eval "$CHECK"
    local rc=$?
    case $rc in
        10)
            notify "$NAME: updating" "A newer $NAME is out; rebasing our changes and building in the background."
            eval "$UPDATE" || fail "the update stopped (usually a rebase conflict); the steps are in: journalctl --user -u normandy-fork-update"
            ;;
        0)
            if compgen -G "$REPO/$PKGNAME-*$(eval "$VERSION")-*.pkg.tar.zst" >/dev/null; then
                log "$PKGNAME $(eval "$VERSION") is already in $REPO; nothing to do."
                exit 0
            fi
            eval "$BUILD" || fail "the build failed; run: $BUILD"
            ;;
        *)
            fail "the upstream check failed (exit $rc); run: $CHECK"
            ;;
    esac

    local version package
    version=$(eval "$VERSION")
    package=$(ls -t "$PKG_OUT/$PKGNAME"-*$version-*.pkg.tar.zst 2>/dev/null | head -n1)
    [ -n "$package" ] || fail "no package for $version in $PKG_OUT after the build"
    cp -f "$package" "$REPO/" || fail "could not copy $package into $REPO"
    repo-add --remove "$DB" "$REPO/$(basename "$package")" || fail "repo-add failed for $DB"
    log "published $(basename "$package")"
    notify "$NAME is ready: $(basename "$package")" "${READY_HINT:-Install it with: sudo pacman -Syu}"
}

if ! [ -d "$REPO" ] || ! [ -w "$REPO" ]; then
    log "FAILED: $REPO is missing or not writable (see packaging/forks/README.md)"
    notify "Fork updates failed" "$REPO is missing or not writable"
    exit 1
fi

if [ $# -gt 0 ]; then
    confs=()
    for name in "$@"; do confs+=("packaging/forks/$name.conf"); done
else
    confs=(packaging/forks/*.conf)
fi

failed=0
for conf in "${confs[@]}"; do
    [ -f "$conf" ] || { log "no such app config: $conf"; failed=1; continue; }
    ( update_one "$conf" ) || failed=1
done
exit $failed
