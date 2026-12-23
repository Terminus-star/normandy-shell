#!/usr/bin/env bash
# Toggles the tab indicator on/off. Meant to be invoked repeatedly — from the
# start menu, a keybinding, etc. — each run flips the current state: starts it if
# it isn't running, stops it if it is. Stopping uses SIGTERM, which the binary
# handles by unloading its KWin script before exiting.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
# Built in the repository's Cargo workspace, whose shared target/ folder is one level up.
# The binary's canonical path (no "..") and an EXACT match of the whole command line: a copy started by another
# route (the `normandy` command, systemd, a different relative path) has the canonical path, and a plain substring
# match would miss it (the script then "started" a second copy instead of stopping the running one).
BIN="$(readlink -f "$SCRIPT_DIR/../target/release/normandy-tabbar")"

# With the systemd user services installed (the normandy-shell package, systemd/README.md) systemd runs the installed
# program: it restarts it after a crash and keeps the standalone and all-in-one setups from running together. This comes
# before the build-folder check, so a missing target/ does not matter then. Without them, the build is started directly.
UNIT="normandy-tabbar.service"
if systemctl --user cat "$UNIT" > /dev/null 2>&1; then
    if systemctl --user is-active --quiet "$UNIT"; then
        systemctl --user stop "$UNIT"
    else
        systemctl --user start "$UNIT"
    fi
    exit 0
fi

if [[ ! -x "$BIN" ]]; then
    msg="binary not found at $BIN — run: cargo build --release --manifest-path $SCRIPT_DIR/Cargo.toml"
    echo "normandy-tabbar: $msg" >&2
    # Started from the start menu or at login there is no terminal to show the line above (that is
    # how a missing binary made the bar silently not start), so also say it on the desktop.
    if command -v notify-send > /dev/null; then
        notify-send -a normandy-tabbar "Tab bar did not start" "$msg" || true
    fi
    exit 1
fi

if pgrep -fx "$BIN" > /dev/null; then
    pkill -fx "$BIN"
else
    nohup "$BIN" > /dev/null 2>&1 &
    disown
fi
