# SPDX-License-Identifier: BSD-2-Clause
# AbyssBSD-kernel, once its files are all in place: the loader takes them again.

[ "${PKG_ROOTDIR:-/}" = / ] && [ -z "$PKG_CHROOTED" ] || exit 0
[ "$(sysctl -n security.jail.jailed)" = 0 ] || exit 0
[ "$(sysctl -n kern.ident)" = ABYSSBSD ] || exit 0

sync
touch /var/run/abyssbsd-kernel.upgraded
rm -f /boot/abyss/upgrading
sync
echo "AbyssBSD-kernel: the next boot takes the new kernel; the one before it is /boot/kernel.old"
