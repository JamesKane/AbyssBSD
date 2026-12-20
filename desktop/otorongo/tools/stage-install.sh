#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Stage an install of Otorongo into DESTDIR, as the ports do (ADR-0008), from builds already made:
#
#   tools/stage-install.sh [-c debug|release] [-p PREFIX] DESTDIR
#
# Layout under DESTDIR/PREFIX (default /usr/local):
#   bin/                       loginwindow, WindowServer, open, defaults, otorongo-bundle, otorongo-session
#   lib/otorongo/              the kits as shared libraries (CoreGraphics, text, Appearance, AppKit, ...): one copy for every program
#   libexec/otorongo/          the session's components and the resource bundles they read beside themselves
#   share/otorongo/LaunchAgents/   lsd's agent plist
#   Applications/              Finder.app, TextEdit.app, ... (tools/make-*-app.sh, over otorongo-bundle)
# and DESTDIR/pkg-plist, the files relative to PREFIX. Nothing under .build/ is referenced afterwards.
set -eu
CONFIG=debug PREFIX=/usr/local
while getopts c:p: o; do case $o in c) CONFIG=$OPTARG;; p) PREFIX=$OPTARG;; *) exit 2;; esac; done
shift $((OPTIND - 1))
[ $# -eq 1 ] || { echo "usage: stage-install.sh [-c debug|release] [-p PREFIX] DESTDIR" >&2; exit 2; }
DEST=$1
HERE=$(cd "$(dirname "$0")/.." && pwd)
P=$HERE/Packages
ROOT=$DEST$PREFIX
rm -rf "$DEST"
mkdir -p "$ROOT/bin" "$ROOT/lib/otorongo" "$ROOT/libexec/otorongo" "$ROOT/share/otorongo/LaunchAgents" "$ROOT/Applications"

b() { echo "$P/$1/.build/$CONFIG"; }
put() { # put DIR PACKAGE PRODUCT...
    dir=$1 pkg=$2; shift 2
    for product in "$@"; do
        [ -x "$(b "$pkg")/$product" ] || { echo "stage-install: $(b "$pkg")/$product is not built" >&2; exit 1; }
        install -m 755 "$(b "$pkg")/$product" "$ROOT/$dir/$product"
    done
}
# otorongo-bundle makes the applications below; a debug build of it is brought up to date here.
. "$HERE/tools/lib-bundle.sh"
[ "$CONFIG" != debug ] || oto_bundle_tool >/dev/null
# The kits are dynamic products (ADR-0007): every package's build holds its own copy of the libraries, built from the same
# sources with the same flags (the same exported symbols; only paths inside them differ), and the programs of all packages
# run against this one set, found through the loader's hints (the port registers the directory with ldconfig). The shell's
# build has all of them.
for lib in "$(b otorongo-shell)"/lib*.so; do
    [ -f "$lib" ] || { echo "stage-install: no kit libraries in $(b otorongo-shell)" >&2; exit 1; }
    install -m 755 "$lib" "$ROOT/lib/otorongo/${lib##*/}"
done
put bin otorongo-shell loginwindow
put bin otorongo-windowserver WindowServer
put bin otorongo-services open
put bin otorongo-devtools otorongo-bundle defaults
put libexec/otorongo otorongo-shell SystemUIServer Dock NotificationBanner oto-lock oto-greeter oto-menuextra-clock oto-menuextra-volume
put libexec/otorongo otorongo-services bootstrapd lsd pbs notifyd dbus-bridge settings-helper auth-helper

# The packages' resources (the theme, the fonts) are read from beside the executable: SwiftPM names them .bundle on
# FreeBSD and .resources on Linux. They live once, in libexec; bin/ links to them.
for pkg in otorongo-shell otorongo-services otorongo-windowserver otorongo-devtools; do
    for r in "$(b "$pkg")"/*_*.bundle "$(b "$pkg")"/*_*.resources; do
        [ -d "$r" ] || continue
        name=${r##*/}
        [ -d "$ROOT/libexec/otorongo/$name" ] || cp -R "$r" "$ROOT/libexec/otorongo/$name"
        [ -e "$ROOT/bin/$name" ] || ln -s "../libexec/otorongo/$name" "$ROOT/bin/$name"
    done
done

# The applications, as bundles lsd indexes, made by otorongo-bundle (the tools/make-*-app.sh wrappers). Their resource
# bundles are kept once, in libexec, and each application links to that copy.
export OTO_BUNDLE_TOOL=$ROOT/bin/otorongo-bundle OTO_LINK_RESOURCES_INTO=$ROOT/libexec/otorongo
"$HERE/tools/make-finder-app.sh" "$(b otorongo-shell)" "$ROOT/Applications" >/dev/null
for app in textedit terminal systempreferences preview activitymonitor systemprofiler; do
    "$HERE/tools/make-$app-app.sh" "$(b otorongo-apps)" "$ROOT/Applications" >/dev/null
done

sed "s|@PREFIX@|$PREFIX|g" "$HERE/tools/install/otorongo-session.in" >"$ROOT/bin/otorongo-session"
chmod 755 "$ROOT/bin/otorongo-session"
sed "s|@PREFIX@|$PREFIX|g" "$HERE/tools/install/org.otorongo.lsd.plist.in" \
    >"$ROOT/share/otorongo/LaunchAgents/org.otorongo.lsd.plist"

(cd "$ROOT" && find . \( -type f -o -type l \) | sed 's|^\./||' | sort) >"$DEST/pkg-plist"
echo "staged $(wc -l <"$DEST/pkg-plist") files into $ROOT"
