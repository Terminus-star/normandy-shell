#!/usr/bin/env bash
# Toggles the tab indicator on/off. Meant to be invoked repeatedly — from the
# start menu, a keybinding, etc. — each run flips the current state: starts it if
# it isn't running, stops it if it is. Stopping uses SIGTERM, which the binary
# handles by unloading its KWin script before exiting.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
BIN="$SCRIPT_DIR/target/release/wm-tab-indicator"

if [[ ! -x "$BIN" ]]; then
    msg="binary not found at $BIN — run: cargo build --release --manifest-path $SCRIPT_DIR/Cargo.toml"
    echo "wm-tab-indicator: $msg" >&2
    # Started from the start menu or at login there is no terminal to show the line above (that is
    # how a missing binary made the bar silently not start), so also say it on the desktop.
    if command -v notify-send > /dev/null; then
        notify-send -a wm-tab-indicator "Tab bar did not start" "$msg" || true
    fi
    exit 1
fi

if pgrep -f "$BIN" > /dev/null; then
    pkill -f "$BIN"
else
    nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
