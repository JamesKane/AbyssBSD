#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Build FreeBSD's graphics/mesa-libs with our patches (tools/mesa/*.patch), as a package one revision above FreeBSD's, for
# the systems we ship (installer/tools/medium-inputs). Everything else of Mesa stays FreeBSD's package: the library
# with the drivers in it, libgallium, is in mesa-libs.
#
#   build-package.sh          runs on the amd64 build server, as a user with doas; makes the jail if there is none
#   build-package.sh destroy  removes the jail and all in it
#
# The port comes from the quarterly branch that pkg.FreeBSD.org's packages are built from, and must be of the version in
# the repository: mesa-dri needs libgallium of its own version. Its dependencies are FreeBSD's packages. The jail is of
# the oldest release our packages run on, as FreeBSD's own builds are.
# Output: $OUT/mesa-libs-<version>.pkg (default ~/abyss/mesa-pkgs). JOBS (8) limits the build.
set -eu
jail=abyss-ports
ds=zroot/jails/$jail
root=/jails/$jail
rel=15.1-RELEASE
sum=3768988b151c20f965679062b065c63a977d6bbb9f47fd83695ec2c40790c18f
out=${OUT:-$HOME/abyss/mesa-pkgs}
cache=$HOME/abyss/mesa-pkgs/cache
here=$(cd "$(dirname "$0")" && pwd)
port=/usr/ports/graphics/mesa-libs
in_jail() { doas jexec "$jail" env ASSUME_ALWAYS_YES=yes BATCH=yes TMPDIR=/var/tmp "$@"; }
as_build() { doas jexec -U build "$jail" env BATCH=yes TMPDIR=/build/tmp PATH="$PATH" "$@"; }
running() { jls -j "$jail" jid >/dev/null 2>&1; }

if [ "${1:-}" = destroy ]; then
	! running || doas jail -r "$jail"
	! mount -p | awk '{ print $2 }' | grep -qx "$root/dev" || doas umount "$root/dev"
	doas zfs destroy -r "$ds"
	exit 0
fi

if ! zfs list "$ds" >/dev/null 2>&1; then
	mkdir -p "$cache"
	base=$cache/base-$rel-amd64.txz
	[ -f "$base" ] || fetch -o "$base" "https://download.freebsd.org/releases/amd64/$rel/base.txz"
	[ "$(sha256 -q "$base")" = "$sum" ] || { echo "build-package: $base is not the release's"; exit 1; }
	doas zfs create "$ds"
	doas tar -xpf "$base" -C "$root"
fi
doas cp /etc/resolv.conf "$root/etc/resolv.conf"
running || doas jail -c name="$jail" path="$root" host.hostname="$jail" ip4=inherit ip6=inherit persist \
	mount.devfs devfs_ruleset=4
in_jail pkg bootstrap -y >/dev/null
in_jail pkg update -q
in_jail pkg install -y git-lite >/dev/null
in_jail id build >/dev/null 2>&1 || in_jail pw useradd -n build -d /build -m -s /bin/sh
as_build mkdir -p /build/tmp /build/wrk /build/distfiles /build/packages /build/patches

# The quarterly branch now current, with only the commits needed.
branch=$(in_jail git ls-remote --heads https://git.freebsd.org/ports.git 'refs/heads/20[0-9][0-9]Q[1-4]' |
	sed 's|.*/||' | sort | tail -1)
if [ -d "$root/usr/ports/.git" ]; then
	in_jail git -C /usr/ports fetch -q --depth 1 origin "$branch"
	in_jail git -C /usr/ports checkout -q --detach FETCH_HEAD
else
	in_jail git clone -q --depth 1 -b "$branch" https://git.freebsd.org/ports.git /usr/ports
fi
theirs=$(in_jail pkg rquery -U '%v' mesa-libs)
version=$(in_jail make -C $port -V PORTVERSION)
revision=$(in_jail make -C $port -V PORTREVISION)
echo "ports $branch: mesa-libs $version revision ${revision:-0}; the repository has $theirs"
[ "${theirs%%[_,]*}" = "$version" ] || { echo "build-package: the port and the repository differ"; exit 1; }
revision=$((${revision:-0} + 1))

# FreeBSD's packages for all it needs, then the build, without privileges.
in_jail make -C $port install-missing-packages
rm -rf "$cache/patches"; mkdir -p "$cache/patches"; cp "$here"/*.patch "$cache/patches/"
doas rm -rf "$root/build/patches"; doas cp -R "$cache/patches" "$root/build/patches"
extra=$(cd "$here" && for p in *.patch; do printf '/build/patches/%s:-p1 ' "$p"; done)
port_make() {
	as_build nice -n 20 make -C $port WRKDIRPREFIX=/build/wrk DISTDIR=/build/distfiles PACKAGES=/build/packages \
		PORTREVISION=$revision EXTRA_PATCHES="$extra" MAKE_JOBS_NUMBER="${JOBS:-8}" DISABLE_VULNERABILITIES=yes \
		-DNO_DEPENDS "$@"
}
port_make clean
port_make package
pkg=$root/build/packages/All/mesa-libs-${version}_$revision.pkg
[ -f "$pkg" ] || { echo "build-package: no $pkg"; exit 1; }
port_make check-plist

# The same files as FreeBSD's package (but for the version in the licence's directory), the same packages and libraries
# needed and provided: or it is not a replacement.
in_jail pkg fetch -y -q -o /var/tmp/theirs mesa-libs
their=$(doas find "$root/var/tmp/theirs" -name 'mesa-libs-*.pkg' -type f | head -1)
for q in '%Fp' '%dn' '%B' '%b'; do
	doas pkg query -F "$their" "$q" | sort > "$cache/theirs"
	pkg query -F "$pkg" "$q" | sed "s|/mesa-libs-${version}_$revision/|/mesa-libs-$theirs/|" | sort > "$cache/ours"
	diff "$cache/theirs" "$cache/ours" || { echo "build-package: $q differs from FreeBSD's package"; exit 1; }
done
doas rm -rf "$root/var/tmp/theirs"
mkdir -p "$out"; rm -f "$out"/mesa-libs-*.pkg; cp "$pkg" "$out/"
ls -l "$out"/mesa-libs-*.pkg
