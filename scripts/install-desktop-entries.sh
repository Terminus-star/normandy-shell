#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Seifelden Abdelmonem
# SPDX-License-Identifier: Apache-2.0
#
# Installs the repo's menu entries into ~/.local/share/applications, with the path of THIS clone filled in. The
# entries in the repo say ~/Projects/normandy-shell, which a menu entry cannot expand (Exec= and Icon= take no ~), so
# copy them with this script rather than with cp.
#   scripts/install-desktop-entries.sh control/normandy-switch.desktop tab-indicator/normandy-tabbar.desktop ...
set -euo pipefail

repo=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd -P)
dest=${XDG_DATA_HOME:-$HOME/.local/share}/applications
[[ $# -gt 0 ]] || { echo "usage: $0 path/to/entry.desktop ..." >&2; exit 1; }

mkdir -p "$dest"
for entry in "$@"; do
    src=$repo/${entry#"$repo"/}
    [[ -f $src ]] || { echo "not found: $entry" >&2; exit 1; }
    # | as the sed separator: the repo path has slashes; & and \ in it would need escaping.
    [[ $repo != *[\&\\\|]* ]] || { echo "the repo path contains & \\ or |; copy by hand" >&2; exit 1; }
    sed "s|~/Projects/normandy-shell|$repo|g" "$src" >"$dest/$(basename "$src")"
    echo "installed $dest/$(basename "$src")"
done
kbuildsycoca6 >/dev/null 2>&1 || true
