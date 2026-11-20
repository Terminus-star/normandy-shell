#!/usr/bin/env bash
# Test client for normandy-menu: pops up a sample Kickoff-like app menu, keeps it 4 s, then closes it.
#   demo-popup.sh [X Y [OUTPUT]]     default: the middle of a 1280x800 logical screen (this laptop: 2560x1600 at scale 2)
set -euo pipefail

X="${1:-640}"
Y="${2:-400}"
OUTPUT="${3:-}"

ITEMS='[
 {"id":"jump.new-window","label":"Open New Window","icon":"window-new"},
 {"id":"jump.private","label":"Open a New Private Window","icon":"view-private"},
 {"kind":"separator"},
 {"id":"fav.add","label":"Add to Favorites","icon":"bookmark-new"},
 {"kind":"separator"},
 {"kind":"title","label":"Recent Files"},
 {"id":"recent.1","label":"notes & ideas.txt","icon":"text-plain"},
 {"id":"recent.2","label":"screenshot.png","icon":"image-png"},
 {"kind":"separator"},
 {"id":"app.edit","label":"Edit Application…","icon":"document-edit"},
 {"id":"app.uninstall","label":"Uninstall or Manage Add-Ons…","icon":"edit-delete"}
]'

CALL=(busctl --user call io.github.terminus_star.NormandyMenu /io/github/terminus_star/NormandyMenu io.github.terminus_star.NormandyMenu)

"${CALL[@]}" Popup ssiis "demo-1" "$ITEMS" "$X" "$Y" "$OUTPUT"
sleep 4
"${CALL[@]}" Close s "demo-1"
