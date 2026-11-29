#!/usr/bin/env bash
# Memory / latency test of the Normandy launcher's `idle` modes. Run it from the PROJECT ROOT, with the screen UNLOCKED
# (it shows and hides the launcher for real, about 3 x (cold + 2 x 20 s) = 2 minutes):
#
#     scripts/launcher-memory-test.sh
#
# For each of three modes it repeats RUNS (3) times: stop any running launcher, start a fresh one, measure.
#   cold start : t0 = wall clock just before the process is started; the launcher starts hidden; once its window is built
#                we call Show over D-Bus; the launcher logs the wall clock of its first painted frame
#                ("first frame wall-clock-ns"). Result = first frame - t0 (ms): process start to first frame. Then Hide.
#   resident   : launcher.conf `idle = resident` (today's behaviour). One show + hide, wait 3 s (the sheet has folded and
#                the trim delay has passed), read PSS / Pss_Anon / Swap from /proc/<pid>/smaps_rollup, then Show again and
#                read the launcher's own "t+X ms first frame painted" of that second show (show request to first frame).
#   trimmed    : the same with `idle = trim` (icon cache, texture and search results dropped + malloc_trim once hidden).
# At the end it prints a table (min and median of the runs) and starts the owner's normal launcher again.
#
# The owner's real config is never changed: the launcher runs with XDG_CONFIG_HOME=scratch/launcher-memtest/xdg, whose
# normandy-shell/launcher.conf is a COPY of ~/.config/normandy-shell/launcher.conf (read only) with the `idle` line set, and
# whose kdeglobals / plasma-localerc / kcmfonts are symlinks to the real files (the launcher only reads them).
# Logs of every run: scratch/launcher-memtest/<mode>-<n>.log.
set -euo pipefail

RUNS=3
BIN="$PWD/target/release/normandy-launcher"
WORK="$PWD/scratch/launcher-memtest"
XDG="$WORK/xdg"
REAL_CONF="$HOME/.config/normandy-shell/launcher.conf"
CONTROL=(busctl --user call io.github.terminus_star.NormandyLauncher /io/github/terminus_star/NormandyLauncher/Control io.github.terminus_star.NormandyLauncher.Control)

[[ -x "$BIN" ]] || { echo "build first: cargo build --release --workspace" >&2; exit 1; }
[[ -f launcher/normandy-launcher-toggle.sh ]] || { echo "run this from the project root" >&2; exit 1; }

# Locked screen: showing the launcher over it is pointless (and the numbers would be wrong). Skip.
if busctl --user call org.freedesktop.ScreenSaver /ScreenSaver org.freedesktop.ScreenSaver GetActive 2> /dev/null | grep -q "true"; then
    echo "the screen is locked (ScreenSaver GetActive = true): unlock it and run again" >&2
    exit 1
fi

mkdir -p "$WORK" "$XDG/normandy-shell"
for f in kdeglobals plasma-localerc kcmfonts; do
    [[ -e "$HOME/.config/$f" ]] && ln -sfn "$HOME/.config/$f" "$XDG/$f"
done

# stop_launcher: ends every running launcher (the owner's or ours) and waits until the process is gone.
stop_launcher() {
    pkill -x normandy-launch 2> /dev/null || true
    for _ in $(seq 1 50); do
        pgrep -x normandy-launch > /dev/null || return 0
        sleep 0.1
    done
    echo "the launcher did not exit" >&2
    return 1
}

# Whatever happens, leave the owner's normal launcher running (started hidden with the real config, as after a login).
restore() {
    stop_launcher || true
    launcher/normandy-launcher-toggle.sh || true
    echo "the normal launcher was started again."
}
trap restore EXIT

# write_conf <idle value>: the scratch launcher.conf = a copy of the real one with its `idle` lines replaced.
write_conf() {
    if [[ -f "$REAL_CONF" ]]; then
        grep -v -E '^[[:space:]]*idle[[:space:]]*=' "$REAL_CONF" > "$XDG/normandy-shell/launcher.conf" || true
    else
        : > "$XDG/normandy-shell/launcher.conf"
    fi
    echo "idle = $1" >> "$XDG/normandy-shell/launcher.conf"
}

# wait_for <file> <pattern> <count> <seconds>: waits until the file has at least <count> lines matching <pattern>.
wait_for() {
    local file=$1 pattern=$2 count=$3 limit=$(($4 * 20))
    for _ in $(seq 1 "$limit"); do
        if [[ $(grep -c -E "$pattern" "$file" 2> /dev/null || true) -ge $count ]]; then
            return 0
        fi
        sleep 0.05
    done
    return 1
}

# start_launcher <log>: starts a fresh launcher on the scratch config; sets T0 (wall clock ns just before the start) and
# waits until its window is built (it logs its idle mode last in build_window's set-up).
start_launcher() {
    stop_launcher
    : > "$1"
    T0=$(date +%s%N)
    XDG_CONFIG_HOME="$XDG" nohup "$BIN" > "$1" 2>&1 &
    disown
    wait_for "$1" "normandy-launcher: idle = " 1 15
    wait_for "$1" "D-Bus control at" 1 15
}

# smaps <pid> <field>: the field of /proc/<pid>/smaps_rollup in kB.
smaps() {
    awk -v f="$2:" '$1 == f { print $2 }' "/proc/$1/smaps_rollup"
}

# median <numbers...>: the middle one (the lower of the two middle ones for an even count).
median() {
    printf '%s\n' "$@" | sort -n | awk '{ a[NR] = $1 } END { print a[int((NR + 1) / 2)] }'
}
minimum() {
    printf '%s\n' "$@" | sort -n | head -n 1
}

COLD=()
declare -A PSS ANON SWAP SHOW
for mode in resident trim; do
    PSS[$mode]=""
    ANON[$mode]=""
    SWAP[$mode]=""
    SHOW[$mode]=""
done

# --- cold start (idle = resident) ---
for n in $(seq 1 "$RUNS"); do
    log="$WORK/cold-$n.log"
    ms="n/a"
    write_conf resident
    start_launcher "$log"
    "${CONTROL[@]}" Show > /dev/null
    if wait_for "$log" "first frame wall-clock-ns" 1 15; then
        frame_ns=$(grep "first frame wall-clock-ns" "$log" | head -n 1 | awk '{ print $NF }')
        ms=$(awk -v a="$frame_ns" -v b="$T0" 'BEGIN { printf "%.0f", (a - b) / 1e6 }')
        COLD+=("$ms")
    else
        echo "cold run $n: no first frame in $log" >&2
    fi
    "${CONTROL[@]}" Hide > /dev/null
    sleep 1
    echo "cold run $n done: $ms ms"
done

# --- resident and trimmed ---
for mode in resident trim; do
    for n in $(seq 1 "$RUNS"); do
        log="$WORK/$mode-$n.log"
        write_conf "$mode"
        start_launcher "$log"
        "${CONTROL[@]}" Show > /dev/null
        wait_for "$log" "first frame wall-clock-ns" 1 15 || echo "$mode run $n: no first frame" >&2
        sleep 1
        "${CONTROL[@]}" Hide > /dev/null
        sleep 3
        pid=$(pgrep -x normandy-launch | head -n 1)
        PSS[$mode]+="$(smaps "$pid" Pss) "
        ANON[$mode]+="$(smaps "$pid" Pss_Anon) "
        SWAP[$mode]+="$(smaps "$pid" Swap) "
        if [[ $mode == trim ]] && ! grep -q "trimmed (idle = trim)" "$log"; then
            echo "trim run $n: the log has no 'trimmed' line (see $log)" >&2
        fi
        "${CONTROL[@]}" Show > /dev/null
        if wait_for "$log" "first frame wall-clock-ns" 2 15; then
            SHOW[$mode]+="$(grep "first frame painted" "$log" | tail -n 1 | sed -E 's/.*t\+([0-9.]+) ms.*/\1/') "
        else
            echo "$mode run $n: no first frame of the second show" >&2
        fi
        "${CONTROL[@]}" Hide > /dev/null
        sleep 1
        echo "$mode run $n done (log: $log)"
    done
done

# --- the table ---
# kB -> MB with one decimal; the lists are space separated numbers.
mb() { for v in "$@"; do awk -v v="$v" 'BEGIN { printf "%.1f\n", v / 1024 }'; done; }
row() { # <mode label> <metric> <unit> <numbers...>
    local label=$1 metric=$2 unit=$3
    shift 3
    [[ $# -gt 0 ]] || { printf '%-10s %-22s %10s %10s   %s\n' "$label" "$metric" "n/a" "n/a" "$unit"; return; }
    printf '%-10s %-22s %10s %10s   %s   (runs: %s)\n' "$label" "$metric" "$(minimum "$@")" "$(median "$@")" "$unit" "$*"
}
echo
printf '%-10s %-22s %10s %10s   %s\n' "mode" "metric" "min" "median" "unit"
row "cold" "process start -> frame" ms "${COLD[@]}"
for mode in resident trim; do
    label=$mode
    [[ $mode == trim ]] && label=trimmed
    # shellcheck disable=SC2046
    row "$label" "PSS (hidden, +3 s)" MB $(mb ${PSS[$mode]})
    # shellcheck disable=SC2046
    row "$label" "Pss_Anon (hidden)" MB $(mb ${ANON[$mode]})
    # shellcheck disable=SC2046
    row "$label" "Swap (hidden)" MB $(mb ${SWAP[$mode]})
    # shellcheck disable=SC2086
    row "$label" "show -> first frame" ms ${SHOW[$mode]}
done
