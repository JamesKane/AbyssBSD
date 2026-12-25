#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Copies /boot/abyss/loader.efi over AbyssBSD's loader on the EFI partition, which no package can
# own (docs/designs/pkgbase.md §3.2). It replaces a file only if that is AbyssBSD's loader; the one
# before it stays beside it as *.OLD.

new=/boot/abyss/loader.efi
esp=/boot/efi
marker='AbyssBSD loader '

say() {
	echo "install-loader: $*"
}

if ! mount -p | awk -v at=$esp '$2 == at && $3 == "msdosfs" { found = 1 } END { exit !found }'; then
	say "no EFI partition is mounted on $esp. Mount it, then run: sh /boot/abyss/install-loader"
	exit 1
fi
if ! grep -qa "$marker" $new; then
	say "$new is not AbyssBSD's loader"
	exit 1
fi
case $(uname -p) in
amd64)	other=BOOTAA64.EFI ;;
*)	other=BOOTX64.EFI ;;
esac

found=
failed=
for file in $esp/[Ee][Ff][Ii]/*/*.[Ee][Ff][Ii]; do
	[ -f "$file" ] && grep -qa "$marker" "$file" || continue
	[ "$(basename "$file" | tr a-z A-Z)" = $other ] && continue
	found=1
	cmp -s $new "$file" && continue
	base=${file%.*}
	# Whole and on the disk under other names first. FAT has no rename that replaces a file in
	# one step, so for a moment there is only the copy.
	if cp $new "$base.NEW" && cp "$file" "$base.OLD" && sync &&
	    cmp -s $new "$base.NEW" && cmp -s "$file" "$base.OLD" &&
	    mv -f "$base.NEW" "$file"; then
		sync
		say "$file is the new loader; the one before it is $base.OLD"
	else
		rm -f "$base.NEW"
		say "$file could not be replaced"
		failed=1
	fi
done
if [ -z "$found" ]; then
	say "no loader of AbyssBSD's on $esp: nothing changed"
	exit 1
fi
[ -z "$failed" ]
