#!/bin/bash
# install.sh — install steam-gs on its own.
#
#   ./install.sh               copy the scripts to ~/.local/share/steam-gs and
#                              symlink them into ~/.local/bin
#   ./install.sh --uninstall   remove those copies and symlinks
#
# Desktop entries are not touched by either: run sync-steam-desktop to create or
# rewire them. Uninstalling leaves them pointing at a launcher that is gone, so
# restore them first (see README.md, "Undo").

set -euo pipefail

SRC="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
DEST=~/.local/share/steam-gs
BINDIR=~/.local/bin
TOOLS=(steam-gs-launch sync-steam-desktop)

if [ "${1:-}" = "--uninstall" ]; then
    for t in "${TOOLS[@]}"; do
        # Only our own symlinks; never a file of the same name from elsewhere.
        if [ -L "$BINDIR/$t" ] && [ "$(readlink "$BINDIR/$t")" = "$DEST/$t" ]; then
            rm -f "$BINDIR/$t"
        fi
        rm -f "$DEST/$t"
    done
    echo "install.sh: removed steam-gs from $DEST and its symlinks in $BINDIR"
    echo "install.sh: kept $DEST/desktop-backup (if any) and your desktop entries"
    exit 0
fi

mkdir -p "$DEST" "$BINDIR"
for t in "${TOOLS[@]}"; do
    install -m 755 "$SRC/$t" "$DEST/$t"
    ln -sfn "$DEST/$t" "$BINDIR/$t"
done
echo "install.sh: installed ${TOOLS[*]} to $DEST, symlinked into $BINDIR"
echo "install.sh: next: sync-steam-desktop --dry-run, then sync-steam-desktop"
case ":$PATH:" in
    *":$BINDIR:"*) ;;
    *) echo "install.sh: NOTE - $BINDIR is not on PATH" ;;
esac
