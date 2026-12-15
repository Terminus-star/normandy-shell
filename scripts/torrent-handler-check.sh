#!/usr/bin/env bash
# Warns when Prism takes the torrent client role back from qBittorrent.
#
# Prism (the download manager) has its own BitTorrent engine and claims magnet: links and .torrent files. We keep
# it for direct downloads only: qBittorrent is the default for both, and Prism's desktop entry no longer lists them.
# A Prism update (or the AppImage integration rewriting Prism.desktop) could undo that; this script notices.
#
# Run by systemd/torrent-handler-check.path whenever ~/.config/mimeapps.list or Prism.desktop changes; also by hand:
#   bash scripts/torrent-handler-check.sh      (exit 0 = fine, 1 = Prism reclaimed something)
# If it keeps reverting, that is the point to fork Prism and strip the torrent code instead.
set -u

want=org.qbittorrent.qBittorrent.desktop
prism=$HOME/.local/share/applications/Prism.desktop
problems=()

for type in x-scheme-handler/magnet application/x-bittorrent; do
    have=$(xdg-mime query default "$type")
    [ "$have" = "$want" ] || problems+=("$type opens with ${have:-nothing}, not qBittorrent")
done
if [ -f "$prism" ] && grep -q -E '^MimeType=.*(x-bittorrent|magnet)' "$prism"; then
    problems+=("Prism.desktop claims torrent types again")
fi

[ ${#problems[@]} -eq 0 ] && exit 0
msg=$(printf '%s\n' "${problems[@]}")
echo "$msg"
notify-send -a torrent-handlers "Prism took back torrents" \
    "$msg
Fix: xdg-mime default $want x-scheme-handler/magnet application/x-bittorrent" 2>/dev/null || true
exit 1
