#!/usr/bin/env bash
# Tries the media pop-up's SLIDE-IN speed: writes ~/.config/mass-effect-hud/popup.conf with the speed you give
# (the HUD re-reads that file at every pop-up, so no restart is needed once the HUD runs the build that has
# slow_in) and starts the pop-up.
#
# Run from the project root:
#   bash scripts/popup-try-speed.sh 1.5            one pop-up with slow_in=1.5, the SDDM-style slide
#   bash scripts/popup-try-speed.sh 1.5 kde        the same speed with the KDE-style slide
#   bash scripts/popup-try-speed.sh sweep          plays 1.0 1.3 1.6 1.9 2.2 2.5 one after another (SDDM style)
#   bash scripts/popup-try-speed.sh sweep kde      the same series in the KDE style
#
# slow_in is how many times longer than the original timing the slide-in takes (1.0 = the original: SDDM 0.27 s,
# KDE about 0.27 s). The slide-out and the hold keep the values below unless you set SLOW_OUT / HOLD, e.g.
#   SLOW_OUT=1.6 HOLD=2.0 bash scripts/popup-try-speed.sh 1.5
# DRY=1 only prints what would happen (writes nothing, starts nothing).
# The file is left holding the LAST speed tried: tell Claude the one that felt right, to make it the default.
set -u

SLOW_OUT="${SLOW_OUT:-1.6}"
HOLD="${HOLD:-2.0}"
CONF_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/mass-effect-hud"
CONF="$CONF_DIR/popup.conf"
APP=io.github.terminus_star.MassEffectHud

what="${1:-}"
style="${2:-sddm}"
case "$style" in sddm|kde) ;; *) echo "style must be sddm or kde (got: $style)" >&2; exit 2 ;; esac
if [ -z "$what" ]; then
  sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
fi

try() {  # <slow_in>
  local slow_in="$1"
  case "$slow_in" in ''|*[!0-9.]*) echo "not a number: $slow_in" >&2; return 2 ;; esac
  local secs
  secs="$(awk -v s="$slow_in" 'BEGIN { printf "%.2f", (style == "kde" ? 0.27 : 8 / 30) * s }' style="$style")"
  echo "slow_in=$slow_in  ->  the $style slide-in takes about $secs s (slide-out slow_out=$SLOW_OUT, hold ${HOLD} s)"
  if [ "${DRY:-0}" = 1 ]; then
    echo "   (dry run: would write $CONF and run: gapplication action $APP popup-$style)"
    return 0
  fi
  mkdir -p "$CONF_DIR"
  printf 'slow_in=%s\nslow_out=%s\nhold=%s\n' "$slow_in" "$SLOW_OUT" "$HOLD" > "$CONF"
  gapplication action "$APP" "popup-$style" || echo "   (could not reach the HUD: is it running the new build?)" >&2
}

if [ "$what" = sweep ]; then
  for speed in 1.0 1.3 1.6 1.9 2.2 2.5; do
    try "$speed" || exit 2
    # a whole pop-up is: slide-in + hold + slide-out + the second slide-in, so wait for it to finish
    [ "${DRY:-0}" = 1 ] || sleep 7
  done
  echo "done: $CONF now holds the last speed tried (2.5)"
else
  try "$what"
fi
