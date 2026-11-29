#!/usr/bin/env bash
# Usage (project root): bash scripts/make-usb-smart-rule.sh VENDOR PRODUCT > scratch/70-normandy-usb-smart.rules
# Fills scripts/70-normandy-usb-smart.rules.in with a USB vendor and product id (4 hex digits each, from `lsusb`:
# "ID vvvv:pppp") and writes the rule to stdout. It installs nothing: installing into /etc/udev needs root, so the
# command to run yourself is printed on stderr.
set -eu

if [ "$#" -ne 2 ]; then
    echo "usage: $0 VENDOR PRODUCT   (e.g. 0781 55bb, from lsusb 'ID vvvv:pppp')" >&2
    exit 2
fi
vendor=$1
product=$2
for id in "$vendor" "$product"; do
    case "$id" in
        [0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F]) ;;
        *) echo "error: '$id' is not 4 hex digits" >&2; exit 2 ;;
    esac
done
# udev compares the ids as lower-case text
vendor=$(printf '%s' "$vendor" | tr 'A-F' 'a-f')
product=$(printf '%s' "$product" | tr 'A-F' 'a-f')

template="$(dirname "$0")/70-normandy-usb-smart.rules.in"
sed -e "s/@VENDOR@/$vendor/g" -e "s/@PRODUCT@/$product/g" "$template"

cat >&2 <<EOF

# Save the rule, then install it yourself (root needed), from the project directory:
#   bash scripts/make-usb-smart-rule.sh $vendor $product > scratch/70-normandy-usb-smart.rules
#   sudo install -m 644 scratch/70-normandy-usb-smart.rules /etc/udev/rules.d/70-normandy-usb-smart.rules
#   sudo udevadm control --reload
# then unplug and replug the drive. Undo: sudo rm /etc/udev/rules.d/70-normandy-usb-smart.rules, then replug.
EOF
