# SPDX-License-Identifier: BSD-2-Clause
# AbyssBSD-kernel, before its files are replaced (docs/designs/pkgbase.md §3.3). pkg replaces them
# one after another, so what is cut short leaves a kernel and modules of different builds. The
# loader then starts the kernel in the directory that /boot/abyss/upgrading names.
#
# A failure here stops the upgrade, with nothing changed.

[ "${PKG_ROOTDIR:-/}" = / ] && [ -z "$PKG_CHROOTED" ] || exit 0
[ "$(sysctl -n security.jail.jailed)" = 0 ] || exit 0
[ "$(sysctl -n kern.ident)" = ABYSSBSD ] || exit 0

own=kernel.ABYSSBSD
mark=/boot/abyss/upgrading
# One was cut short: what it kept is whole, and what is in the kernel's directory may not be.
[ -e $mark ] && exit 0

set -e
cd /boot
mkdir -p abyss
running=$(sysctl -n kern.bootfile)
running=${running%/kernel}
case $running in
/boot/$own)
	# Upgraded already since the machine started (rc empties /var/run): kernel.old is the kernel that runs, and stays.
	if [ ! -e /var/run/abyssbsd-kernel.upgraded ]; then
		rm -rf kernel.old
		if [ -n "$PKG_UPGRADE" ]; then
			cp -Rpl $own kernel.old
		else
			# No package's files: pkg would keep each beside the new one, as *.pkgsave.
			mv $own kernel.old
		fi
	fi
	whole=kernel.old
	;;
/boot/*)
	whole=${running#/boot/}
	;;
*)
	exit 0
	;;
esac
[ -f "$whole/kernel" ] || exit 0
sync
echo "$whole" > $mark.new
sync
mv -f $mark.new $mark
sync
