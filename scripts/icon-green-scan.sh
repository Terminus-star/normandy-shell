#!/usr/bin/env bash
# Scan the user's ME Legendary Edition packages for object names that look like the Systems Alliance emblem.
# Read-only on the game; output goes to scratch/icon-green/scan.txt. Run from the project root.
set -u
GAME="/mnt/PortableSSD/SteamLibrary/steamapps/common/Mass Effect Legendary Edition/Game"
UNPACK=SDDM/app/tools/pcc-unpack/target/release/pcc-unpack
OUT=scratch/icon-green/scan.txt
: > "$OUT"
for f in "$GAME"/ME1/BioGame/CookedPCConsole/*.pcc "$GAME"/ME2/BioGame/CookedPCConsole/*.pcc "$GAME"/ME3/BioGame/CookedPCConsole/*.pcc; do
  case "$f" in *_LOC_*|*_ss*|*BIOA_*|*BioA_*|*bioa_*|*BIOG_*|*BioD_*|*BIOD_*) continue;; esac
  hits=$("$UNPACK" names "$f" 2>/dev/null | grep -iE "allian|emblem|sysall|navy|_crest|logo" | head -20)
  if [ -n "$hits" ]; then
    echo "== $f" >> "$OUT"
    echo "$hits" >> "$OUT"
  fi
done
echo done >> "$OUT"
