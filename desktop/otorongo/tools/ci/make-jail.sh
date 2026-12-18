#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Build and manage Otorongo's FreeBSD CI jail. Runs ON the FreeBSD host
# (as a wheel user with doas), e.g.:
#   scp tools/ci/make-jail.sh tools/ci/packages.txt host:/tmp/ && ssh host sh /tmp/make-jail.sh create
#
#   make-jail.sh create    ZFS dataset + pinned base.txz + packages + build user; start it
#   make-jail.sh start     start an existing jail (e.g. after a host reboot)
#   make-jail.sh stop      stop it
#   make-jail.sh destroy   stop it and destroy its dataset
#   make-jail.sh lock      print installed versions of the CI packages (for packages.lock)
#   make-jail.sh status
#
# Environment (defaults in brackets):
#   OTO_JAIL [otorongo-ci]   OTO_POOL [zroot]   OTO_JAILS_DS [$OTO_POOL/jails]
#   OTO_RELEASE [15.1-RELEASE]   OTO_BASE_SHA256 [pinned below]
#   OTO_USER [oto]   OTO_UID [uid of the invoking user]   OTO_PKGS [packages.txt beside this script]
set -eu

JAIL=${OTO_JAIL:-otorongo-ci}
POOL=${OTO_POOL:-zroot}
JAILS_DS=${OTO_JAILS_DS:-$POOL/jails}
RELEASE=${OTO_RELEASE:-15.1-RELEASE}
ARCH=$(uname -m)
# SHA-256 of base.txz for 15.1-RELEASE amd64 (from the release MANIFEST).
BASE_SHA256=${OTO_BASE_SHA256:-3768988b151c20f965679062b065c63a977d6bbb9f47fd83695ec2c40790c18f}
BUSER=${OTO_USER:-oto}
BUID=${OTO_UID:-$(id -u)}
HERE=$(cd "$(dirname "$0")" && pwd)
PKGS=${OTO_PKGS:-$HERE/packages.txt}
CACHE=${OTO_CACHE:-$HOME/.cache/otorongo-ci}
DS=$JAILS_DS/$JAIL

die() { echo "make-jail: $*" >&2; exit 1; }
as_root() { doas "$@"; }
running() { jls -j "$JAIL" jid >/dev/null 2>&1; }
path() { zfs get -H -o value mountpoint "$DS"; }

fetch_base() {
    mkdir -p "$CACHE"
    f=$CACHE/base-$RELEASE-$ARCH.txz
    if [ ! -f "$f" ]; then
        if [ -f /usr/freebsd-dist/base.txz ] && [ "$(sha256 -q /usr/freebsd-dist/base.txz)" = "$BASE_SHA256" ]; then
            cp /usr/freebsd-dist/base.txz "$f"
        else
            fetch -o "$f.part" "https://download.freebsd.org/releases/$ARCH/$RELEASE/base.txz"
            mv "$f.part" "$f"
        fi
    fi
    got=$(sha256 -q "$f")
    [ "$got" = "$BASE_SHA256" ] || die "base.txz checksum mismatch: $got"
    echo "$f"
}

start() {
    running && { echo "$JAIL already running"; return; }
    p=$(path)
    as_root jail -c name="$JAIL" path="$p" host.hostname="$JAIL" \
        ip4=inherit ip6=inherit allow.raw_sockets persist \
        mount.devfs devfs_ruleset=4
    echo "$JAIL started at $p"
}

create() {
    zfs list "$DS" >/dev/null 2>&1 && die "$DS already exists (destroy it first)"
    [ -f "$PKGS" ] || die "no package list at $PKGS"
    base=$(fetch_base)
    zfs list "$JAILS_DS" >/dev/null 2>&1 || as_root zfs create -p -o mountpoint=/jails "$JAILS_DS"
    as_root zfs create "$DS"
    p=$(path)
    echo "extracting base into $p"
    as_root tar -xpf "$base" -C "$p"
    as_root cp /etc/resolv.conf "$p/etc/resolv.conf"
    [ -e /etc/localtime ] && as_root cp /etc/localtime "$p/etc/localtime"
    start
    pkgs=$(grep -v '^[[:space:]]*#' "$PKGS" | grep -v '^[[:space:]]*$' | tr '\n' ' ')
    as_root jexec "$JAIL" env ASSUME_ALWAYS_YES=yes pkg bootstrap -y
    # Big packages (swift6 is ~700 MB) sometimes fail to fetch; retry.
    n=0
    until as_root jexec "$JAIL" env ASSUME_ALWAYS_YES=yes pkg install -y $pkgs; do
        n=$((n + 1)); [ $n -lt 4 ] || die "pkg install failed $n times"
        echo "retrying pkg install ($n)"; sleep 10
    done
    as_root jexec "$JAIL" pw useradd -n "$BUSER" -u "$BUID" -m -s /bin/sh -c "Otorongo CI"
    as_root jexec "$JAIL" sh -c "printf 'export PATH=/usr/local/swift6/usr/local/bin:\$PATH\n' >> /home/$BUSER/.profile"
    as_root jexec -U "$BUSER" "$JAIL" sh -lc 'swift --version'
    echo "done: $JAIL ready; build user $BUSER (uid $BUID) home $p/home/$BUSER"
}

stop_jail() {
    running && as_root jail -r "$JAIL" || true
    # jail -r leaves the devfs mounted for jails made with jail -c; unmount it.
    if zfs list "$DS" >/dev/null 2>&1; then
        p=$(path)
        mount -p | awk '{print $2}' | grep -qx "$p/dev" && as_root umount "$p/dev" || true
    fi
}

case "${1:-}" in
    create)  create ;;
    start)   start ;;
    stop)    stop_jail ;;
    destroy) stop_jail
             zfs list "$DS" >/dev/null 2>&1 && as_root zfs destroy -r "$DS" ; echo "destroyed $DS" ;;
    lock)    as_root jexec "$JAIL" pkg query '%n %v' $(grep -v '^[[:space:]]*#' "$PKGS" | grep -v '^[[:space:]]*$') ;;
    status)  if running; then echo "$JAIL running at $(path)"; else echo "$JAIL not running"; fi ;;
    *)       sed -n '4,20p' "$0"; exit 2 ;;
esac
