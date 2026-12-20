#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Build Otorongo's ports (./ports, PHASE7 S3) against a FreeBSD ports tree, unprivileged, in the CI jail:
#
#   tools/dev freebsd tools/ci/build-ports.sh [options] [PORT...]
#
# PORT is x11/otorongo-foreign, devel/otorongo-devel or x11/otorongo (default: all three, in that order). For each port:
# `make stage`, `make check-plist`, `make stage-qa`, and with -p `make package`. Nothing needs root: dependencies are
# NOT installed (-DNO_DEPENDS); the build and library dependencies that are not installed are listed first (the stage fails where one matters).
#
# Options:
#   -p   also `make package` (pkg create runs unprivileged; the files land in $WORK/packages)
#   -s   after x11/otorongo stages, run the headless session smoke from its staged tree (tools/smoke/staged-session.sh),
#        with the port's source tree (and so every .build) moved aside
#   -u   `git pull` the ports tree first (otherwise it is cloned once, shallow, and left alone)
#   -k   keep the work directories of a port that built (default: `make clean` after a success); with the sources and release
#        builds kept, tools/smoke/install-helpers.sh -n takes the smoke helpers from them
#   -d   (root) install the build, library and run dependencies that are absent, from the pkg repository, before each port
#   -i   (root, with -p) `pkg add` each package after it is made, so that the next port's `pkg create` finds its dependency
#        registered (poudriere does this by building in dependency order)
#
# Environment ([default]):
#   OTO_PORTSDIR [~/ports]        the FreeBSD ports tree (shallow clone of https://git.freebsd.org/ports.git)
#   OTO_PORTS_WORK [~/oto-ports]  distfiles, work directories, the overlay copy and packages
#   OTO_TARBALL                   a tarball to use as the source distfile (a `git archive --prefix=Otorongo-VERSION/`
#                                 of a commit); default: this tree, tarred without .build and .git, so that uncommitted
#                                 work is what builds
#   OTO_VERSION [from the port]   the distfile's version
#
# Why a copy of the overlay: `make makesum` writes distinfo, whose checksums are those of the tarball made here, which
# is not a release; the copy keeps the repository free of them.
set -eu

HERE=$(cd "$(dirname "$0")/../.." && pwd)
PORTSDIR=${OTO_PORTSDIR:-$HOME/ports}
WORK=${OTO_PORTS_WORK:-$HOME/oto-ports}
PACKAGE=0 SMOKE=0 UPDATE=0 KEEP=0 DEPS=0 ADD=0
while getopts pskudih o; do
    case $o in
        p) PACKAGE=1;; s) SMOKE=1;; u) UPDATE=1;; k) KEEP=1;; d) DEPS=1;; i) ADD=1;;
        *) sed -n '4,35p' "$0"; exit 2;;
    esac
done
shift $((OPTIND - 1))
[ $# -gt 0 ] || set -- lang/swift-runtime x11/otorongo-foreign x11/otorongo devel/otorongo-devel

# pkg lives in /usr/local/sbin, outside a non-login shell's PATH; make(1) needs it for dependency and plist checks.
PATH=/usr/local/swift6/usr/local/bin:/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin
export PATH
OVERLAY=$WORK/overlay
say() { echo "build-ports: $*"; }
# Is the port with this origin installed? (`pkg info -qO` answers yes for any origin on pkg 2.9.)
installed() { [ -n "$(pkg query -e "%o = $1" %n 2>/dev/null)" ]; }

# 1. The ports tree.
if [ ! -d "$PORTSDIR/Mk" ]; then
    say "cloning the ports tree into $PORTSDIR (shallow)"
    git clone --depth 1 https://git.freebsd.org/ports.git "$PORTSDIR"
elif [ $UPDATE = 1 ]; then
    git -C "$PORTSDIR" pull --depth 1 --ff-only
fi
say "ports tree: $(git -C "$PORTSDIR" log -1 --format='%h %cd' 2>/dev/null || echo unknown)"

# 2. The overlay copy, and the distfile.
mkdir -p "$WORK/distfiles" "$WORK/wrk" "$WORK/packages"
rm -rf "$OVERLAY"
cp -R "$HERE/ports" "$OVERLAY"
VERSION=${OTO_VERSION:-$(sed -n 's/^DISTVERSION?=[[:space:]]*//p' "$OVERLAY/x11/otorongo/Makefile.common")}
DISTFILE=$WORK/distfiles/JamesKane-Otorongo-${VERSION}_GH0.tar.gz
if [ -n "${OTO_TARBALL:-}" ]; then
    cp "$OTO_TARBALL" "$DISTFILE"
else
    # Name and layout as GitHub's archive of tag VERSION: one top directory, Otorongo-VERSION.
    tar -czf "$DISTFILE" --exclude .build --exclude .build-sdk --exclude .git --exclude '*.swp' \
        -s "|^\\./|Otorongo-$VERSION/|" -C "$HERE" .
fi
say "distfile: $DISTFILE ($(wc -c <"$DISTFILE") bytes)"

# 3. One make(1) line for every port. BATCH: no prompts. DISABLE_VULNERABILITIES: no network audit. NO_DEPENDS: nothing
# is installed (there is no root); the dependencies the jail already has are what the build uses.
pmake() { # pmake PORT TARGET...
    port=$1; shift
    make -C "$OVERLAY/$port" PORTSDIR="$PORTSDIR" OVERLAYS="$OVERLAY" DISTDIR="$WORK/distfiles" \
        WRKDIRPREFIX="$WORK/wrk" PACKAGES="$WORK/packages" BATCH=yes DISABLE_VULNERABILITIES=yes \
        DEV_WARNING_WAIT=0 -DNO_DEPENDS -DNOCLEANDEPENDS "$@"
}

say "make makesum (distinfo for this tarball and swift-syntax)"
pmake x11/otorongo makesum
cat "$OVERLAY/x11/otorongo/distinfo"

status=0
for port in "$@"; do
    say "== $port"
    # What `make stage` needs installed (build and library dependencies, as origins: `build-depends-list` has both); runtime-only dependencies, such as
    # the Firefox or GIMP the foreign port may depend on, are not needed to stage, so they are not asked for.
    need=$(pmake "$port" build-depends-list 2>/dev/null | sed "s|^$PORTSDIR/||; s|^$OVERLAY/||" | sort -u)
    absent=
    for o in $need; do
        installed "$o" || absent="$absent $o"
    done
    if [ $DEPS = 1 ]; then
        # Run-time dependencies too (the package's own list must name installed packages); the overlay's ports are not in
        # the repository: they are installed from their own packages (-i), in the order of the port list.
        # (-DNO_DEPENDS would empty this list: it is asked for without it.)
        rundeps=$(make -C "$OVERLAY/$port" PORTSDIR="$PORTSDIR" OVERLAYS="$OVERLAY" BATCH=yes DEV_WARNING_WAIT=0 \
            run-depends-list 2>/dev/null | sed "s|^$PORTSDIR/||; s|^$OVERLAY/||" | sort -u)
        need="$need $rundeps"
        for o in $need; do
            [ -d "$OVERLAY/$o" ] && continue
            installed "$o" || pkg install -y "$o" || say "could not install $o"
        done
        absent=
        for o in $need; do
            [ -d "$OVERLAY/$o" ] || installed "$o" || absent="$absent $o"
        done
    fi
    if [ -n "$absent" ]; then
        say "build/library dependencies not installed (a real build installs them as root):$absent"
    else
        say "all $(echo "$need" | wc -w | tr -d ' ') build/library dependencies are installed"
    fi
    # A work directory kept by an earlier run holds build cookies: stage would skip the build and stage old files.
    pmake "$port" clean >/dev/null 2>&1 || true
    pmake "$port" stage || { say "FAILED: $port: make stage"; status=1; break; }
    pmake "$port" check-plist || { say "FAILED: $port: check-plist"; status=1; }
    pmake "$port" stage-qa || { say "FAILED: $port: stage-qa"; status=1; }
    if [ $PACKAGE = 1 ]; then
        pmake "$port" package || { say "FAILED: $port: package"; status=1; }
        if [ $ADD = 1 ]; then
            pkgfile=$(ls -t "$WORK"/packages/All/"$(pmake "$port" -V PKGNAME)".pkg 2>/dev/null | head -1)
            [ -n "$pkgfile" ] && pkg add -f "$pkgfile" || { say "FAILED: $port: pkg add"; status=1; }
        fi
    fi
    if [ $SMOKE = 1 ] && [ "$port" = x11/otorongo ]; then
        prefix=$(pmake "$port" -V WRKDIR)/stage$(pmake "$port" -V PREFIX)
        # SwiftPM's resource accessor falls back to the absolute path of the build directory: move the port's source tree
        # (which holds every .build) aside while the session runs, so that only the staged files can be read.
        wrksrc=$(pmake "$port" -V WRKSRC)
        mv "$wrksrc" "$wrksrc.hidden"
        # /run/user does not exist for the jail's user, and a Unix socket path must stay short: a directory in $WORK.
        if OTO_SMOKE_DIR=${OTO_SMOKE_DIR:-$WORK/smoke} OTO_STAGED_PREFIX=$prefix "$HERE/tools/smoke/staged-session.sh" release; then
            :
        else
            say "FAILED: staged smoke"; status=1
        fi
        mv "$wrksrc.hidden" "$wrksrc"
    fi
    [ $KEEP = 1 ] || [ $SMOKE = 1 ] || pmake "$port" clean >/dev/null 2>&1 || true
done
[ $status = 0 ] && say "ok" || say "failed"
exit $status
