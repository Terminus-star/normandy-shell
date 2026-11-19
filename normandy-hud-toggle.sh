#!/usr/bin/env bash
# Toggles the Normandy HUD on/off. Meant to be invoked repeatedly — from an
# app launcher, a keybinding, etc. — each run flips the current state: starts
# the HUD if it isn't running, stops it if it is.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
# The binary's canonical path (no "..") and an EXACT match of the whole command line: a copy started by another
# route (the `normandy` command, systemd, a different relative path) has the canonical path, and a plain substring
# match would miss it (the script then "started" a second copy instead of stopping the running one).
BIN="$(readlink -f "$SCRIPT_DIR/target/release/normandy-hud")"

if [[ ! -x "$BIN" ]]; then
    echo "normandy-hud binary not found at $BIN — run 'cargo build --release' first." >&2
    exit 1
fi

# With the systemd user services installed (systemd/README.md) systemd runs the program: it restarts it after a crash
# and keeps the standalone and all-in-one setups from running together. Without them, the program is started directly.
UNIT="normandy-hud.service"
if systemctl --user cat "$UNIT" > /dev/null 2>&1; then
    if systemctl --user is-active --quiet "$UNIT"; then
        systemctl --user stop "$UNIT"
    else
        systemctl --user start "$UNIT"
    fi
    exit 0
fi

if pgrep -fx "$BIN" > /dev/null; then
    pkill -fx "$BIN"
else
    nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
