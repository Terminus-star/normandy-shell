#!/usr/bin/env bash
# Hands KDE's Play/Pause and Pause media keys to the HUD, or gives them back.
#
# Why: KDE's media-key service (kded6 'mprisservice') always acts on ONE sticky "active" player (the one that last
# played), and nothing outside it can change that, so picking another target in the HUD's pop-up never changed what
# the key played. With the HUD owning these two keys it plays/pauses the target you picked (src/mediakeys.rs).
# Only Play/Pause (playpausemedia) and Pause (pausemedia) move; Play, Stop, Next, Previous, seek and volume stay
# with KDE.
#
# Run from the project root:
#   bash scripts/media-keys-to-hud.sh status      what KDE and the HUD hold now (read-only)
#   bash scripts/media-keys-to-hud.sh enable      save KDE's two keys, release them, turn the HUD's opt-in on
#   bash scripts/media-keys-to-hud.sh disable     release the HUD's keys, give KDE's back, turn the opt-in off
#   bash scripts/media-keys-to-hud.sh release-arrows   give the Left / Right arrow keys back (see below)
#   DRY=1 bash scripts/media-keys-to-hud.sh enable   print what it would do; change nothing
#
# The HUD also takes the Left and Right arrow keys as global shortcuts, but only WHILE its media pop-up is up (about
# 2 s), so the arrows can switch the media target without the pop-up taking your page's keyboard focus. KDE does not
# notice a program that crashes, so if the HUD ever died during that moment Left and Right would stay grabbed (and do
# nothing in your apps) until the HUD runs again: it releases them every time it starts, and `release-arrows` does
# the same by hand. `status` shows whether they are held (a key list instead of "none").
#
# After `enable`, RESTART the HUD (it only registers its keys when it starts):
#   pkill -x mass-effect-hud ; setsid target/release/mass-effect-hud > /dev/null 2>&1 &
# Until the HUD is running again, Play/Pause and Pause do nothing. If the HUD ever crashes the keys do nothing until
# it is started again; `disable` always gives them back to KDE.
#
# It talks to KDE's global-shortcut service (org.kde.KGlobalAccel, inside kwin_wayland) with busctl. The key lists
# are written the way the service wants them ("a(ai)": N sequences, each a count then Qt key codes) and the flag 4
# (NoAutoloading) makes the change stick in ~/.config/kglobalshortcutsrc.
set -u

SERVICE=org.kde.kglobalaccel
OBJ=/kglobalaccel
IFACE=org.kde.KGlobalAccel
KDE_COMPONENT=mediacontrol
KDE_COMPONENT_NAME="Media Controller"
HUD_COMPONENT=mass-effect-hud
HUD_COMPONENT_NAME="Mass Effect HUD"
CONF_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/mass-effect-hud"
MARKER="$CONF_DIR/media-keys-owned"
BACKUP="$CONF_DIR/media-keys-kde-backup"

# KDE's action, its description, the key KDE ships for it (Qt::Key_MediaPlay, Qt::Key_MediaPause), and the HUD's action
KDE_ACTIONS=("playpausemedia|Play/Pause media playback|1 4 16777344 0 0 0|playpause" "pausemedia|Pause media playback|1 4 16777349 0 0 0|pause")
# the HUD's two arrow-key actions and their descriptions (as src/mediakeys.rs registers them)
ARROW_ACTIONS=("popup-left|Previous media target (only while the media pop-up is up)" "popup-right|Next media target (only while the media pop-up is up)")

run() {   # prints the command in a dry run, runs it otherwise
  if [ "${DRY:-0}" = 1 ]; then echo "   would run: $*"; return 0; fi
  "$@"
}

keys_of() {  # <component> <component name> <action> <description>  -> the key list as busctl prints it after "a(ai) "
  local out
  out="$(busctl --user call "$SERVICE" "$OBJ" "$IFACE" shortcutKeys as 4 "$1" "$3" "$2" "$4" 2>/dev/null)" || return 1
  echo "${out#a(ai) }"
}

set_keys() {  # <component> <component name> <action> <description> <key list words...>
  local comp="$1" cname="$2" action="$3" desc="$4"; shift 4
  run busctl --user call "$SERVICE" "$OBJ" "$IFACE" setShortcutKeys 'asa(ai)u' 4 "$comp" "$action" "$cname" "$desc" "$@" 4 > /dev/null
}

need_service() {
  busctl --user introspect "$SERVICE" "$OBJ" --no-pager > /dev/null 2>&1 || { echo "KDE's global-shortcut service ($SERVICE) is not on the session bus: nothing to do." >&2; exit 1; }
}

cmd="${1:-}"
case "$cmd" in
  status)
    need_service
    # the daemon prints a key list as "N M code code ..." (N sequences, each M codes); a bare "0" is an empty list
    say() { [ "$1" = 0 ] && echo "none" || echo "$1"; }
    echo "KDE's Media Controller (KDE's own default in brackets):"
    for entry in "${KDE_ACTIONS[@]}"; do
      IFS='|' read -r action desc default hud <<< "$entry"
      echo "   $action: $(say "$(keys_of "$KDE_COMPONENT" "$KDE_COMPONENT_NAME" "$action" "$desc" || echo unknown)")   [$default]"
    done
    echo "The HUD's own registration:"
    for entry in "${KDE_ACTIONS[@]}"; do
      IFS='|' read -r action desc default hud <<< "$entry"
      echo "   $hud: $(say "$(keys_of "$HUD_COMPONENT" "$HUD_COMPONENT_NAME" "$hud" "$desc" || echo unknown)")"
    done
    echo "The HUD's arrow keys (only ACTIVE while its media pop-up is up; the key list stays stored after the first"
    echo "pop-up, so a list here is normal and this command cannot tell whether they are active right now):"
    for entry in "${ARROW_ACTIONS[@]}"; do
      IFS='|' read -r action desc <<< "$entry"
      echo "   $action: $(say "$(keys_of "$HUD_COMPONENT" "$HUD_COMPONENT_NAME" "$action" "$desc" || echo unknown)")"
    done
    [ -e "$MARKER" ] && echo "HUD opt-in marker: on ($MARKER)" || echo "HUD opt-in marker: off"
    [ -e "$BACKUP" ] && echo "Backup of KDE's keys: $BACKUP" || echo "Backup of KDE's keys: none"
    pgrep -x mass-effect-hud > /dev/null && echo "HUD: running" || echo "HUD: NOT running (its keys do nothing until it is)"
    ;;

  enable)
    need_service
    run mkdir -p "$CONF_DIR"
    # save what KDE holds now (only the first time, so running `enable` twice never overwrites the original)
    if [ ! -e "$BACKUP" ]; then
      for entry in "${KDE_ACTIONS[@]}"; do
        IFS='|' read -r action desc default hud <<< "$entry"
        current="$(keys_of "$KDE_COMPONENT" "$KDE_COMPONENT_NAME" "$action" "$desc")" || { echo "cannot read $action: stopping, nothing changed" >&2; exit 1; }
        [ "$current" = "0" ] && current="$default"   # already empty: remember KDE's default instead
        if [ "${DRY:-0}" = 1 ]; then echo "   would save: $action=$current  ->  $BACKUP"; else echo "$action=$current" >> "$BACKUP"; fi
      done
    fi
    for entry in "${KDE_ACTIONS[@]}"; do
      IFS='|' read -r action desc default hud <<< "$entry"
      echo "releasing KDE's $action"
      set_keys "$KDE_COMPONENT" "$KDE_COMPONENT_NAME" "$action" "$desc" 0     # an empty key list
    done
    run touch "$MARKER"
    echo "done. Now restart the HUD so it registers the keys:"
    echo "   pkill -x mass-effect-hud ; setsid target/release/mass-effect-hud > /dev/null 2>&1 &"
    ;;

  disable)
    need_service
    for entry in "${KDE_ACTIONS[@]}"; do
      IFS='|' read -r action desc default hud <<< "$entry"
      echo "releasing the HUD's $hud"
      run busctl --user call "$SERVICE" "$OBJ" "$IFACE" setInactive as 4 "$HUD_COMPONENT" "$hud" "$HUD_COMPONENT_NAME" "$desc" > /dev/null 2>&1
      saved=""
      [ -e "$BACKUP" ] && saved="$(sed -n "s/^$action=//p" "$BACKUP" | tail -1)"
      echo "giving KDE its $action back (${saved:-$default})"
      # shellcheck disable=SC2086   (the key list is several words on purpose)
      set_keys "$KDE_COMPONENT" "$KDE_COMPONENT_NAME" "$action" "$desc" ${saved:-$default}
    done
    run rm -f "$MARKER"
    echo "done. The backup file ($BACKUP) is kept; remove it when you no longer need it."
    ;;

  release-arrows)
    need_service
    for entry in "${ARROW_ACTIONS[@]}"; do
      IFS='|' read -r action desc <<< "$entry"
      echo "releasing the HUD's $action"
      run busctl --user call "$SERVICE" "$OBJ" "$IFACE" setInactive as 4 "$HUD_COMPONENT" "$action" "$HUD_COMPONENT_NAME" "$desc" > /dev/null 2>&1
    done
    echo "done: Left and Right reach your apps again."
    ;;

  *)
    sed -n '2,30p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
