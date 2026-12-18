#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Build the foreign-app themes into a staging directory:
#
#   tools/foreign/build-gtk-theme.sh OUTDIR
#
# OUTDIR/themes/Otorongo-Aqua   the GTK 3 and GTK 4 theme (CSS from tools/foreign, images drawn from Aqua)
# OUTDIR/icons/Otorongo         the icon theme and, in cursors/, the Xcursor theme
#
# OTO_FOREIGN names a built otorongo-foreign; otherwise it is built here
# (SCRATCH names the build directory). OTO_THEME_DIR names a private Aqua copy.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
OUT=${1:?usage: build-gtk-theme.sh OUTDIR}
if [ -z "${OTO_FOREIGN:-}" ]; then
    SCRATCH=${SCRATCH:-${TMPDIR:-/tmp}/otorongo-foreign-build}
    swift build --package-path "$ROOT/Packages/otorongo-devtools" --scratch-path "$SCRATCH" --product otorongo-foreign >&2
    OTO_FOREIGN=$SCRATCH/debug/otorongo-foreign
fi
GTK=$OUT/themes/Otorongo-Aqua
ICONS=$OUT/icons/Otorongo
rm -rf "$GTK" "$ICONS"
mkdir -p "$GTK" "$ICONS"
cp "$HERE/index.theme" "$GTK/index.theme"
for v in gtk-3.0 gtk-4.0; do
    mkdir -p "$GTK/$v"
    cp "$HERE/$v/gtk.css" "$GTK/$v/gtk.css"
    "$OTO_FOREIGN" assets "$HERE/assets.tsv" "$GTK/$v/assets"
done
"$OTO_FOREIGN" icons "$ROOT/tools/icons/mapping.tsv" "$ICONS"
"$OTO_FOREIGN" cursors "$ICONS/cursors"

# Every file the CSS names must have been written.
status=0
for css in "$GTK"/gtk-*/gtk.css; do
    dir=$(dirname "$css")
    for f in $(grep -o 'url("[^"]*")' "$css" | sed 's/^url("//; s/")$//' | sort -u); do
        [ -f "$dir/$f" ] || { echo "build-gtk-theme: $css names $f, which was not written" >&2; status=1; }
    done
done
# Every directory the icon theme lists must exist.
for d in $(sed -n 's/^Directories=//p' "$ICONS/index.theme" | tr ',' ' '); do
    [ -d "$ICONS/$d" ] || { echo "build-gtk-theme: index.theme lists $d, which was not written" >&2; status=1; }
done
"$OTO_FOREIGN" check "$OUT" || status=1
exit $status
