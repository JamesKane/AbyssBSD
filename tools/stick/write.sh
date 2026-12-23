#!/bin/bash
# SPDX-License-Identifier: BSD-2-Clause
# Writes a disk image (`cargo xtask image --root stick`) to a USB stick, from
# the Linux workstation, and reads it back. EVERYTHING ON THE STICK IS LOST.
#
#   tools/stick/write.sh --list
#   tools/stick/write.sh IMAGE /dev/sdX --serial S [--fixed] [--dry-run]
#
# The stick must be a whole disk on USB that says it is removable (a disk in
# a USB enclosure does not, nor does a drive full of someone's files: --fixed
# says that this one is meant), with
# nothing on it mounted or in use, and S must be its serial number (--list
# shows it): a letter such as sdb is not the same disk from one boot to the
# next. --dry-run stops after the checks. Writing needs root, so run it with
# sudo.
set -euo pipefail

die() {
	echo "write.sh: $*" >&2
	exit 1
}

list() {
	lsblk -dpno NAME,SIZE,RM,TRAN,SERIAL,MODEL |
		awk '$4 == "usb" { print $0 ($3 == 1 ? "" : "  (not removable: --fixed)") }'
}

image= device= serial= dry=0 fixed=0
while [ $# -gt 0 ]; do
	case $1 in
	--list) list; exit 0 ;;
	--serial) [ $# -ge 2 ] || die "--serial needs a value"; serial=$2; shift ;;
	--dry-run) dry=1 ;;
	--fixed) fixed=1 ;;
	-h | --help) sed -n '3,/^set -/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
	-*) die "unknown option $1" ;;
	*)
		if [ -z "$image" ]; then image=$1
		elif [ -z "$device" ]; then device=$1
		else die "one image and one device"; fi ;;
	esac
	shift
done
[ "$(uname -s)" = Linux ] || die "this is for the Linux workstation"
[ -n "$image" ] && [ -n "$device" ] && [ -n "$serial" ] || die "usage: write.sh IMAGE /dev/sdX --serial S [--fixed] [--dry-run]"
[ -f "$image" ] || die "no image at $image"
[ -b "$device" ] || die "$device is not a block device"
device=$(readlink -f "$device")

field() { lsblk -dno "$1" "$device" | tr -d ' '; }
[ "$(field TYPE)" = disk ] || die "$device is not a whole disk"
[ "$(field TRAN)" = usb ] || die "$device is not on USB"
[ "$(field RM)" = 1 ] || [ "$fixed" = 1 ] ||
	die "$device does not say it is removable: if it is the disk in an enclosure you mean, add --fixed"
[ "$(field SERIAL)" = "$serial" ] || die "$device has serial number $(field SERIAL), not $serial"
mounted=$(lsblk -nro MOUNTPOINTS "$device" | grep -v '^$' || true)
[ -z "$mounted" ] || die "$device is in use: $mounted"
holders=$(lsblk -nro TYPE "$device" | grep -vE '^(disk|part)$' || true)
[ -z "$holders" ] || die "$device holds part of something else: $holders"

# The image is ours, so a wrong file is not written: a GPT, and the root's
# label in its first entries (UTF-16).
dd if="$image" bs=512 skip=1 count=1 status=none | head -c 8 | grep -aqx "EFI PART" || die "$image has no GPT"
dd if="$image" bs=512 skip=2 count=32 status=none | tr -d '\0' | grep -aq stickroot ||
	die "$image is not a stick image (no partition labelled stickroot)"

size=$(stat -c %s "$image")
room=$(lsblk -bdno SIZE "$device" | tr -d ' ')
[ "$size" -le "$room" ] || die "$image ($size bytes) does not fit on $device ($room bytes)"

echo "$image ($((size >> 20)) MiB) -> $device, $(lsblk -dno SIZE,MODEL "$device"), serial $serial"
lsblk -no NAME,SIZE,FSTYPE,LABEL,PARTLABEL "$device"
if [ "$dry" = 1 ]; then
	echo "dry run: nothing written"
	exit 0
fi
[ -w "$device" ] || die "no permission to write $device: run this with sudo"

dd if="$image" of="$device" bs=4M oflag=direct conv=fsync status=progress
# Read from the stick, not from memory.
blockdev --flushbufs "$device"
cmp -n "$size" "$image" "$device" || die "the stick does not hold what was written"
blockdev --rereadpt "$device" 2>/dev/null || true
echo "written and read back: $device"
