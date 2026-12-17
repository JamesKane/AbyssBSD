#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Install the foreign-app themes (GTK 3/4 "Otorongo-Aqua", icon theme and Xcursor
# theme "Otorongo") under a prefix:
#
#   tools/foreign/install.sh PREFIX            e.g. /usr/local, or ~/.local
#   tools/foreign/install.sh --stage DIR       only build into DIR/share (no install)
#
# Files go to PREFIX/share/themes/Otorongo-Aqua, PREFIX/share/icons/Otorongo (the
# icon theme, with cursors/ for the Xcursor theme) and an example settings.ini in
# PREFIX/share/otorongo/foreign/. Nothing goes into an application bundle.
# POSIX sh; no GNU-only flags (FreeBSD runs it too).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
if [ "${1:-}" = "--stage" ]; then
    exec "$HERE/build-gtk-theme.sh" "${2:?usage: install.sh --stage DIR}/share"
fi
PREFIX=${1:?usage: install.sh PREFIX | --stage DIR}
STAGE=${TMPDIR:-/tmp}/otorongo-foreign-stage.$$
trap 'rm -rf "$STAGE"' EXIT INT TERM
"$HERE/build-gtk-theme.sh" "$STAGE/share"
for d in themes/Otorongo-Aqua icons/Otorongo; do
    mkdir -p "$PREFIX/share/$d"
    rm -rf "$PREFIX/share/$d"
    mkdir -p "$PREFIX/share/$(dirname "$d")"
    cp -RP "$STAGE/share/$d" "$PREFIX/share/$d"
done
mkdir -p "$PREFIX/share/otorongo/foreign"
cp "$HERE/settings.ini" "$PREFIX/share/otorongo/foreign/settings.ini"
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -f "$PREFIX/share/icons/Otorongo" || true
fi
echo "installed: $PREFIX/share/themes/Otorongo-Aqua, $PREFIX/share/icons/Otorongo"
echo "to use:    copy $PREFIX/share/otorongo/foreign/settings.ini to ~/.config/gtk-3.0/ and ~/.config/gtk-4.0/,"
echo "           and set XCURSOR_THEME=Otorongo XCURSOR_PATH=$PREFIX/share/icons (see docs/FOREIGN-THEME.md)"
