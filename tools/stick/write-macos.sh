#!/bin/bash
# SPDX-License-Identifier: BSD-2-Clause
# Writes a compressed disk image (`cargo xtask image --root stick`, then
# gzip) to a USB disk, on a Mac, and reads it back. EVERYTHING ON THE DISK
# IS LOST.
#
#   sudo bash write-macos.sh IMAGE.gz SHA256 --serial S [--dry-run]
#
# SHA256 is the uncompressed image's. The disk is found by S, the serial
# number its USB device gives (System Information shows it), and by nothing
# else: diskN is another disk after another boot. It must be external and on
# USB. --dry-run stops after the checks and needs no sudo.
set -euo pipefail

die() {
	echo "write-macos.sh: $*" >&2
	exit 1
}

[ "$(uname -s)" = Darwin ] || die "this is for a Mac"
[ $# -ge 4 ] && [ "$3" = --serial ] || die "usage: write-macos.sh IMAGE.gz SHA256 --serial S [--dry-run]"
image=$1 want=$2 serial=$4 dry=${5:-}
[ -z "$dry" ] || [ "$dry" = --dry-run ] || die "unknown option $dry"
[ -f "$image" ] || die "no image at $image"
[ -n "$serial" ] || die "no serial number"

# The whole disks under the USB device with that serial number.
disks=$(ioreg -r -c IOUSBHostDevice -l -w0 | awk -v s="$serial" '
	/^\+-o / { mine = 0 }
	/"USB Serial Number" = / { mine = ($0 ~ "\"" s "\"$") }
	mine && /"BSD Name" = "disk[0-9]+"$/ { gsub(/.*= "|"$/, ""); print }' | sort -u)
[ "$(echo "$disks" | grep -c .)" = 1 ] || die "not one disk with serial number $serial: ${disks:-none}"
disk=$disks

info() { diskutil info "$disk" | sed -n "s|^ *$1: *||p" | head -1; }
[ "$(info Protocol)" = USB ] || die "$disk is not on USB"
[ "$(info 'Device Location')" = External ] || die "$disk is not external"
[ "$(info Whole)" = Yes ] || die "$disk is not a whole disk"
room=$(info 'Disk Size' | sed 's/.*(\([0-9]*\) Bytes.*/\1/')

# The image: read whole once, so that nothing is written if it is damaged.
echo "checking $image ..."
sizes=$(mktemp)
trap 'rm -f "$sizes"' EXIT
got=$(gzip -dc "$image" | tee >(wc -c >"$sizes") | shasum -a 256 | cut -d' ' -f1)
while [ ! -s "$sizes" ]; do sleep 1; done
size=$(tr -d ' \n' <"$sizes")
[ $((size % 1048576)) = 0 ] || die "the image is not of whole MiB: $size bytes"
[ "$size" -le "$room" ] || die "the image ($size bytes) does not fit on $disk ($room bytes)"
[ "$got" = "$want" ] || die "the image is damaged: SHA-256 $got"

echo "$image ($((size >> 20)) MiB) -> $disk, $(info 'Device / Media Name'), $((room / 1000000000)) GB, serial $serial"
diskutil list "$disk"
if [ -n "$dry" ]; then
	echo "dry run: nothing written"
	exit 0
fi
[ "$(id -u)" = 0 ] || die "run this with sudo"

diskutil unmountDisk "$disk"
gzip -dc "$image" | dd of="/dev/r$disk" ibs=64k obs=4m
sync
echo "reading it back ..."
diskutil unmountDisk "$disk" >/dev/null || true
got=$(dd if="/dev/r$disk" bs=1m count=$((size >> 20)) 2>/dev/null | shasum -a 256 | cut -d' ' -f1)
[ "$got" = "$want" ] || die "$disk does not hold what was written: SHA-256 $got"
diskutil eject "$disk" || true
echo "written and read back: $disk"
