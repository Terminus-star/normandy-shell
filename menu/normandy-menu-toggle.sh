#!/usr/bin/env bash
# Starts / stops normandy-menu (the Qt menu helper), like launcher/normandy-launcher-toggle.sh.
#   normandy-menu-toggle.sh          not running: start it detached.   Running: stop it.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
# Built out of source by cmake into menu/build. Canonical path and an EXACT whole-command-line match (-x), so a plain
# substring cannot hit this script's own command line.
BIN="$(readlink -f "$SCRIPT_DIR/build/normandy-menu")"

if [[ ! -x "$BIN" ]]; then
    echo "normandy-menu binary not found at $BIN - run 'cmake -S menu -B menu/build' and 'cmake --build menu/build' first." >&2
    exit 1
fi

if pgrep -fx "$BIN" > /dev/null; then
    pkill -fx "$BIN"
else
    nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
