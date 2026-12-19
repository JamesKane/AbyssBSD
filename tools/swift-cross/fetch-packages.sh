#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Fetch FreeBSD's aarch64 packages for the libraries Otorongo links (wayland, xkbcommon, pixman, jpeg, cairo,
# harfbuzz, freetype, fontconfig, wlroots) with their dependencies, and extract them (no install scripts run)
# into $B/pkgprefix, for pkg-config in build-package.sh. Needs doas, pkgconf, and runs from / (pkg checks
# the current directory's owner).
set -e
. "$(dirname "$0")/env.sh"
R=$B/pkgroot
mkdir -p $R/etc/pkg $R/var/db/pkg
cat > $R/etc/pkg/FreeBSD.conf <<CONF
FreeBSD: { url: "pkg+http://pkg.FreeBSD.org/\${ABI}/quarterly", mirror_type: "srv", enabled: yes }
CONF
doas chown -R root:wheel $R; doas chmod 755 $R
cd /
export ASSUME_ALWAYS_YES=yes
P="doas pkg -o ABI=FreeBSD:15:aarch64 -o OSVERSION=1500000 -o IGNORE_OSVERSION=yes -o REPOS_DIR=$R/etc/pkg -o PKG_DBDIR=$R/var/db/pkg -o PKG_CACHEDIR=$R/cache"
$P update -f
$P fetch -d -y wayland libxkbcommon pixman jpeg-turbo cairo harfbuzz freetype2 fontconfig wlroots020 wayland-protocols libpng libuuid sqlite3
doas chown -R "$(id -un)" $R
rm -rf $B/pkgprefix; mkdir -p $B/pkgprefix
for f in $(find $R -name '*.pkg'); do tar -xf $f -C $B/pkgprefix --exclude '+*' 2>/dev/null || true; done
