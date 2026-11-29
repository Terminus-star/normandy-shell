#!/usr/bin/env bash
# Measures how much memory a Wayland compositor uses when idle: starts it NESTED (as a window inside the current
# session), on a PRIVATE D-Bus, with a minimal config, waits for it to settle, reads its memory, then stops it.
#
# Usage, from the project root:   bash scripts/measure-compositor-ram.sh hyprland
#   (more compositors can be added to the `case` below; each needs its build in the Nix store)
# Output: one line per process the compositor started (itself, Xwayland if any), plus a total, to stdout and to
#         shots/compositor-ram/<name>.txt
#
# Numbers: RSS = all memory the process touches, PSS = shared libraries split between the processes using them,
# private = memory only this process uses. Graphics memory on the GPU is not included.
# Nested is not identical to a real session (a real one drives the screen itself), so treat it as close, not exact.
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
NAME="${1:?name of the compositor, e.g. hyprland}"
OUT="$ROOT/shots/compositor-ram"
SETTLE=8

if [ -z "${MEASURE_PRIVATE_BUS:-}" ]; then
    export MEASURE_PRIVATE_BUS=1
    exec dbus-run-session -- bash "$0" "$@"
fi
mkdir -p "$OUT"

# A nested compositor copies its own WAYLAND_DISPLAY / DISPLAY into YOUR systemd user manager (systemctl talks to it
# over its own socket, so the private D-Bus above does not stop that). Every service started on demand afterwards
# (e.g. the KWallet / Secret Service daemon) would then aim at the nested display and fail. So the real values are
# saved here and put back at the end.
saved_env() { systemctl --user show-environment | grep -E "^(WAYLAND_DISPLAY|DISPLAY)="; }
SAVED_ENV="$(saved_env)"
restore_env() {
    for var in WAYLAND_DISPLAY DISPLAY; do
        line="$(grep "^$var=" <<< "$SAVED_ENV")"
        if [ -n "$line" ]; then systemctl --user set-environment "$line"; else systemctl --user unset-environment "$var"; fi
    done
}
trap restore_env EXIT
NIXGL="$(nix build "$ROOT#nixGL" --no-link --print-out-paths 2>/dev/null)"

case "$NAME" in
    hyprland)
        BIN="$(nix build "$ROOT#hyprland" --no-link --print-out-paths 2>/dev/null | grep -v -- '-man$')/bin/Hyprland"
        CMD=("$BIN" --config "$ROOT/tab-indicator/hypr/test.lua")
        MATCH="bin/Hyprland --config $ROOT/tab-indicator/hypr/test.lua"   # the real compositor, under its wrapper
        ;;
    *)
        echo "unknown compositor: $NAME" >&2
        exit 2
        ;;
esac

"$NIXGL/bin/nixGLIntel" "${CMD[@]}" > "$OUT/$NAME.log" 2>&1 &
PID=$!
sleep "$SETTLE"

mem() {  # pid -> "rss pss private" in kB
    awk '/^Rss:/{r=$2} /^Pss:/{p=$2} /^Private_Clean:|^Private_Dirty:/{u+=$2} END{print r+0, p+0, u+0}' \
        "/proc/$1/smaps_rollup" 2>/dev/null
}
{
    echo "$NAME (nested, idle, ${SETTLE}s after start)"
    total_r=0; total_p=0; total_u=0
    # The launched pid, what it started, and the real compositor (a wrapper can start it as a separate process).
    for p in $(printf "%s\n" "$PID" $(pgrep -P "$PID") $(pgrep -f "$MATCH") | sort -u); do
        read -r r pss u <<< "$(mem "$p")"
        [ -z "${r:-}" ] && continue
        printf "  %-12s RSS %6.1f MB  PSS %6.1f MB  private %6.1f MB\n" "$(cat /proc/$p/comm)" \
            "$(echo "$r/1024" | bc -l)" "$(echo "$pss/1024" | bc -l)" "$(echo "$u/1024" | bc -l)"
        total_r=$((total_r + r)); total_p=$((total_p + pss)); total_u=$((total_u + u))
    done
    printf "  %-12s RSS %6.1f MB  PSS %6.1f MB  private %6.1f MB\n" "total" \
        "$(echo "$total_r/1024" | bc -l)" "$(echo "$total_p/1024" | bc -l)" "$(echo "$total_u/1024" | bc -l)"
} | tee "$OUT/$NAME.txt"

# Stop it and anything it started; the real compositor is found by its command line (see MATCH).
PIDS="$(printf "%s\n" "$PID" $(pgrep -P "$PID") $(pgrep -f "$MATCH") | sort -u)"
for p in $PIDS; do kill "$p" 2>/dev/null; done
sleep 1
for p in $PIDS; do kill -9 "$p" 2>/dev/null; done
pgrep -af "$MATCH" | grep -v pgrep && echo "WARNING: still running (above)" || true
restore_env
[ "$(saved_env)" = "$SAVED_ENV" ] && echo "systemd user environment restored" || echo "WARNING: systemd user environment differs"

