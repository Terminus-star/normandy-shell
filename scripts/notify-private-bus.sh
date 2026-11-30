#!/usr/bin/env bash
# S1a smoke test of normandy-notify on a PRIVATE session bus (docs/plan-notifications.md S1a).
#
# Run from the project directory, after `cargo build --release -p normandy-notify`:
#     scripts/notify-private-bus.sh
#
# What it does:
#   1. Re-runs itself inside `dbus-run-session`, which starts a throw-away dbus-daemon and points
#      DBUS_SESSION_BUS_ADDRESS at it. The real session bus (and plasmashell's notification server) is never
#      touched: the script refuses to go on if the address did not change.
#   2. Starts the server headless under the real name org.freedesktop.Notifications (--takeover), which only this
#      private bus ever sees, with the test-only control methods on (NORMANDY_NOTIFY_TEST=1).
#   3. Waits until the server owns the name (a Notify before that would be D-Bus-activated into
#      plasma_waitforname, plan F3), then sends notify-send / gdbus calls and prints the server's lines.
#
# Nothing is left running: the EXIT trap kills the server; dbus-run-session then stops its daemon, and the server
# would also exit on its own when that bus closes (gio exit-on-close).

set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/release/normandy-notify"
NAME=org.freedesktop.Notifications

if [ -z "${NORMANDY_PRIVATE_BUS:-}" ]; then
    if [ ! -x "$BIN" ]; then
        echo "missing $BIN; build it first: cargo build --release -p normandy-notify" >&2
        exit 1
    fi
    # Remember the real address so the inner run can check it really is on another bus.
    exec dbus-run-session -- env NORMANDY_PRIVATE_BUS=1 NORMANDY_REAL_BUS="${DBUS_SESSION_BUS_ADDRESS:-}" "$0" "$@"
fi

if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] || [ "$DBUS_SESSION_BUS_ADDRESS" = "${NORMANDY_REAL_BUS:-}" ]; then
    echo "not on a private bus; refusing" >&2
    exit 1
fi
echo "private bus: $DBUS_SESSION_BUS_ADDRESS"

# Since S2 the server keeps a history file and reads notify.conf. Both point into a scratch folder of this script,
# with the history switched off there: the test notifications never reach your real ~/.local/state/normandy-shell/,
# and no restored entry can shift the fixed IDs below. Safe to delete afterwards: scratch/notify-private-bus/.
STATE="$ROOT/scratch/notify-private-bus"
mkdir -p "$STATE/state" "$STATE/config/normandy-shell"
printf '[History]\nEnabled=false\n' > "$STATE/config/normandy-shell/notify.conf"
# The server's stdout goes through `sed` (process substitution), so $! is the server itself, not the sed.
XDG_STATE_HOME="$STATE/state" XDG_CONFIG_HOME="$STATE/config" NORMANDY_NOTIFY_TEST=1 \
    "$BIN" --backend rust --bus-name "$NAME" --takeover --headless > >(sed -u 's/^/server: /') &
SERVER=$!
trap 'kill "$SERVER" 2>/dev/null; wait "$SERVER" 2>/dev/null' EXIT

# Wait (without activating anything) until our server owns the name.
if ! gdbus wait --session --timeout 5 "$NAME"; then
    echo "the server never owned $NAME" >&2
    exit 1
fi

# One client call, echoed first. Errors are printed, not fatal.
run() {
    echo "client: $*"
    "$@" 2>&1 | sed 's/^/        -> /'
    sleep 0.1
}

test_call() {
    run gdbus call --session --dest "$NAME" --object-path /io/github/terminus_star/NormandyNotify \
        --method "io.github.terminus_star.NormandyNotify.Test.$1" "${@:2}"
}

run notify-send -p "one" "first body"
run notify-send -p "one" "first body"                       # identical within 1 s: refused
run notify-send -p -r 1 "one, updated" "replaced"           # same ID
run notify-send -p -u critical "critical" "no timeout"
# gdbus arguments are GVariant text, so strings are quoted inside ('...'); an empty string is "''".
# The IDs below are fixed by this order: 1, (2 used up by the refused duplicate), 3 critical, 4, 5.
run gdbus call --session --dest "$NAME" --object-path /org/freedesktop/Notifications \
    --method "$NAME.Notify" "'script'" 0 "''" "'with actions'" "'body'" \
    "['default', 'Open', 'ok', 'OK']" "@a{sv} {}" -- -1
# gdbus quits right after sending, so the server sees the sender leave and strips its actions (research 3.2):
# this Invoke is therefore refused with UnknownAction. The full action path (token, ActionInvoked, closed 3) needs
# a client that stays connected; the private-bus test in notify/tests/private_bus.rs covers it.
test_call Invoke 4 "'ok'"
run gdbus call --session --dest "$NAME" --object-path /org/freedesktop/Notifications \
    --method "$NAME.CloseNotification" 999                  # unknown ID: still closed 3
test_call Dismiss 1                                         # X: closed 2, kept (owner override)
test_call FireSafety 3                                      # critical: no safety timer, nothing happens
run notify-send -p "safety" "waits"
test_call CardShown 5                                       # a card takes it: safety timer off
test_call FireSafety 5                                      # nothing to fire
test_call CardGone 5                                        # card gone without outcome: timer on again
test_call FireSafety 5                                      # fire it early: closed 1
run gdbus call --session --dest "$NAME" --object-path /io/github/terminus_star/NormandyNotify \
    --method io.github.terminus_star.NormandyNotify.Dump
sleep 0.3
