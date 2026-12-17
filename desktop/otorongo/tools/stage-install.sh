#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Stage an install of Otorongo into DESTDIR, as the ports do (ADR-0008), from builds already made:
#
#   tools/stage-install.sh [-c debug|release] [-p PREFIX] DESTDIR
#
# Layout under DESTDIR/PREFIX (default /usr/local):
#   bin/                       loginwindow, WindowServer, open, otorongo-bundle, otorongo-session
#   libexec/otorongo/          the session's components and the resource bundles they read beside themselves
#   share/otorongo/LaunchAgents/   lsd's agent plist
#   Applications/              Finder.app, TextEdit.app, ... (tools/make-*-app.sh)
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
mkdir -p "$ROOT/bin" "$ROOT/libexec/otorongo" "$ROOT/share/otorongo/LaunchAgents" "$ROOT/Applications"

b() { echo "$P/$1/.build/$CONFIG"; }
put() { # put DIR PACKAGE PRODUCT...
    dir=$1 pkg=$2; shift 2
    for product in "$@"; do
        [ -x "$(b "$pkg")/$product" ] || { echo "stage-install: $(b "$pkg")/$product is not built" >&2; exit 1; }
        install -m 755 "$(b "$pkg")/$product" "$ROOT/$dir/$product"
    done
}
put bin otorongo-shell loginwindow
put bin otorongo-windowserver WindowServer
put bin otorongo-services open
put bin otorongo-devtools otorongo-bundle
put libexec/otorongo otorongo-shell SystemUIServer Dock NotificationBanner oto-lock oto-greeter oto-menuextra-clock oto-menuextra-volume
put libexec/otorongo otorongo-services bootstrapd lsd pbs notifyd dbus-bridge settings-helper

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

# The applications, as bundles lsd indexes.
"$HERE/tools/make-finder-app.sh" "$(b otorongo-shell)" "$ROOT/Applications" >/dev/null
for app in textedit terminal systempreferences preview activitymonitor; do
    "$HERE/tools/make-$app-app.sh" "$(b otorongo-apps)" "$ROOT/Applications" >/dev/null
done

# One copy of each shared resource bundle: the apps' copies become links to libexec's.
for app in "$ROOT"/Applications/*.app; do
    for r in "$app"/Contents/Resources/*_*.bundle "$app"/Contents/Resources/*_*.resources; do
        [ -d "$r" ] && [ ! -L "$r" ] || continue
        name=${r##*/}
        [ -d "$ROOT/libexec/otorongo/$name" ] || cp -R "$r" "$ROOT/libexec/otorongo/$name"
        rm -rf "$r"
        ln -s "../../../../libexec/otorongo/$name" "$r"
    done
done

sed "s|@PREFIX@|$PREFIX|g" "$HERE/tools/install/otorongo-session.in" >"$ROOT/bin/otorongo-session"
chmod 755 "$ROOT/bin/otorongo-session"
sed "s|@PREFIX@|$PREFIX|g" "$HERE/tools/install/org.otorongo.lsd.plist.in" \
    >"$ROOT/share/otorongo/LaunchAgents/org.otorongo.lsd.plist"

(cd "$ROOT" && find . \( -type f -o -type l \) | sed 's|^\./||' | sort) >"$DEST/pkg-plist"
echo "staged $(wc -l <"$DEST/pkg-plist") files into $ROOT"
