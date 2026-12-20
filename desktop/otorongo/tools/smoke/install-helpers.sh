#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# The helpers the smokes drive an installed session with, which no package ships: the virtual keyboard and pointer, the
# menu client, the Services requestor, the file chooser, the terminal checker and the three samples. They are built in
# release from a source tree and copied beside the installed programs, with the resource bundles the samples read, so that
# the smokes (OTO_PREFIX=/usr/local tools/smoke/NAME.sh) read nothing from a .build directory (D4):
#
#   tools/smoke/install-helpers.sh [-n] TREE [PREFIX]      (PREFIX defaults to /usr/local; they go to PREFIX/libexec/otorongo-smoke)
#   -n   do not build: the tree's release builds are made already (a ports work directory is: `make -k`)
#
# They are linked against the kits in PREFIX/lib/otorongo like the installed programs (the same sources, the same flags).
# Run it as the user that builds; installing into PREFIX needs root. With the ports' environment (build-ports.sh sets the
# toolchain's PATH and OTO_VENDORED_SYNTAX_DIR); the build flags are the ports'.
set -eu
BUILD=1
[ "${1:-}" != -n ] || { BUILD=0; shift; }
TREE=$1 PREFIX=${2:-/usr/local}
DEST=$PREFIX/libexec/otorongo-smoke
mkdir -p "$DEST"
take() { # PACKAGE PRODUCT...
    pkg=$1; shift
    dir=$TREE/Packages/$pkg
    for product in "$@"; do
        if [ ! -x "$dir/.build/release/$product" ] && [ $BUILD = 1 ]; then
            (cd "$dir" && ${OTO_VENDORED_SYNTAX_DIR:+env OTO_VENDORED_SYNTAX_DIR="$OTO_VENDORED_SYNTAX_DIR"} \
                swift build -c release --product "$product" --disable-sandbox -Xswiftc -no-toolchain-stdlib-rpath)
        fi
        install -m 755 "$dir/.build/release/$product" "$DEST/$product"
    done
    for r in "$dir"/.build/release/*_*.bundle "$dir"/.build/release/*_*.resources; do
        [ -d "$r" ] || continue
        [ -e "$DEST/${r##*/}" ] || cp -R "$r" "$DEST/${r##*/}"
    done
}
take otorongo-windowserver oto-vkeyboard oto-vpointer oto-shellprobe
take otorongo-services otomenu
take otorongo-shell oto-filechooser oto-dockpost
take otorongo-apps oto-servicessmoke oto-terminalsmoke
take otorongo-samples CurrencyConverter Tally Scribble TextTools
echo "install-helpers: $(ls "$DEST" | wc -l) files in $DEST"
