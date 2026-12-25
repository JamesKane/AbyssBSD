# SPDX-License-Identifier: BSD-2-Clause
# AbyssBSD-loader: the EFI partition's copy is brought up to date on a running system. It is no
# error when it cannot be, as the loader there passes over a kernel it cannot start.

[ "${PKG_ROOTDIR:-/}" = / ] && [ -z "$PKG_CHROOTED" ] || exit 0
[ "$(sysctl -n security.jail.jailed)" = 0 ] || exit 0
/bin/sh /boot/abyss/install-loader || :
