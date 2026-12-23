#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Seifelden Abdelmonem
# SPDX-License-Identifier: 0BSD
#
# Builds the normandy-shell package (packaging/normandy-shell/PKGBUILD) from the working tree as it is now, uncommitted
# changes included, and publishes it to the local pacman repository /srv/normandy. Older versions stay there, so
# `sudo pacman -U /srv/normandy/normandy-shell-<older>-1-x86_64.pkg.tar.zst` goes back to one.
#
#   bash ~/Projects/normandy-shell/scripts/shell-package.sh
#   then: sudo pacman -Syu   (the first time: sudo pacman -Syu normandy-shell)
#
# Build folders: scratch/shell-package/{target,menu-build} (kept between builds, so a rebuild is quick) and
# scratch/shell-package/{build,pkg,src,log} for makepkg. Nothing is installed here; pacman does that.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
work=$root/scratch/shell-package
repo=/srv/normandy

# The version is the build time: each build is newer than the one before (PKGBUILD reads NORMANDY_PKGVER).
NORMANDY_PKGVER=$(date +%Y%m%d.%H%M%S)
export NORMANDY_PKGVER
mkdir -p "$work/build" "$work/pkg" "$work/src" "$work/log"

echo "Building normandy-shell $NORMANDY_PKGVER (log: $work/log)"
# --nodeps: the dependencies are the ones the dev build already uses; makepkg would otherwise ask pacman for them.
BUILDDIR=$work/build PKGDEST=$work/pkg SRCDEST=$work/src LOGDEST=$work/log \
    makepkg -D "$root/packaging/normandy-shell" --force --nodeps --log

package=$(find "$work/pkg" -maxdepth 1 -name "normandy-shell-$NORMANDY_PKGVER-1-*.pkg.tar.*" ! -name '*.sig' -print -quit)
[[ -n $package ]] || { echo "makepkg finished but there is no package in $work/pkg" >&2; exit 1; }

cp "$package" "$repo/"
# No --remove: the older files stay in the repository folder for `pacman -U` (the database lists the newest only).
repo-add "$repo/normandy.db.tar.gz" "$repo/${package##*/}"

echo
echo "Published $repo/${package##*/}"
echo "Install or update:  sudo pacman -Syu   (first time: sudo pacman -Syu normandy-shell)"
