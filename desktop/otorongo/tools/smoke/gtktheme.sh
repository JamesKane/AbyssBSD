#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 checklist row 13 (the GTK half; the Qt-on-X11 menu half is xwayland-qt.sh): a stock GTK 3 window in a real
# (headless) session wears the Otorongo theme installed by tools/foreign/install.sh into a private prefix, found by
# XDG_DATA_HOME and the settings.ini that install.sh ships, as a user would set it up. Proof:
#   - GTK's own settings report theme=Otorongo-Aqua, icons=Otorongo, cursor=Otorongo;
#   - the WindowServer's capture of the window body is the theme's grey (window background #e6e6e6 with a pinstripe,
#     tools/foreign/gtk-3.0/gtk.css), and differs from the same program with no theme set (GTK's default).
# The data directories are the prefix only, so a desktop's own GSettings schemas (whose gtk-theme overrides
# settings.ini on a GNOME session) are not in play: Otorongo's session has none. Skipped without GTK 3 and a C compiler. Building the theme runs `swift build` for otorongo-foreign (set
# OTO_FOREIGN to a built one, or SCRATCH, to save time).
#
#   tools/smoke/gtktheme.sh [tree]   (build otorongo-shell, -windowserver and -services first)
SMOKE=gtktheme
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
[ -e /usr/lib64/libgtk-3.so.0 ] || [ -e /usr/lib/libgtk-3.so.0 ] || [ -e /usr/local/lib/libgtk-3.so.0 ] ||
    [ -e /usr/lib/x86_64-linux-gnu/libgtk-3.so.0 ] || [ -e /usr/lib/aarch64-linux-gnu/libgtk-3.so.0 ] ||
    { echo "gtktheme: skipped (no GTK 3)"; exit 0; }
command -v cc >/dev/null 2>&1 || { echo "gtktheme: skipped (no cc)"; exit 0; }
. "$WT/tools/smoke/lib-realsession.sh"
cc -O0 "$WT/tools/smoke/gtktheme.c" -ldl -o "$R/gtktheme" || fail "could not build the test program"
# The theme, into a private prefix, then the user's settings as install.sh says to.
# (Installed, OTO_PREFIX: the theme is the otorongo-foreign package's, in the system's own prefix.)
if [ -n "${OTO_PREFIX:-}" ]; then
    PREFIX=$OTO_PREFIX
else
    PREFIX=$R/prefix
    SCRATCH=${SCRATCH:-$TMPDIR/scratch-foreign} "$WT/tools/foreign/install.sh" "$PREFIX" >"$R/install.out" 2>&1 ||
        { cat "$R/install.out"; fail "install.sh failed"; }
fi
[ -f "$PREFIX/share/themes/Otorongo-Aqua/gtk-3.0/gtk.css" ] || fail "install.sh left no GTK 3 theme"
# GTK's data directories: the prefix's themes and icons only. An installed system has GSettings schemas in PREFIX/share
# (gsettings-desktop-schemas comes with GTK), whose gtk-theme default, Adwaita, overrides settings.ini: so the installed
# prefix is shown through a directory of its own with nothing but the theme and the icons in it.
DATA=$PREFIX/share
if [ -n "${OTO_PREFIX:-}" ]; then
    DATA=$R/data; mkdir -p "$DATA"
    ln -s "$PREFIX/share/themes" "$DATA/themes"; ln -s "$PREFIX/share/icons" "$DATA/icons"
fi
mkdir -p "$R/cfg-themed/gtk-3.0" "$R/cfg-plain/gtk-3.0"
cp "$PREFIX/share/otorongo/foreign/settings.ini" "$R/cfg-themed/gtk-3.0/settings.ini"
# The WindowServer writes what is on screen when the session ends.
cat >"$R/ws-capture" <<SH
#!/bin/sh
exec "$WS" "\$@" --capture "$R/\$(cat "$R/shot-name").ppm"
SH
chmod +x "$R/ws-capture"
WS=$R/ws-capture

W=$SCREEN_W; Hh=$SCREEN_H
px() { f=$1; size=$(wc -c <"$f"); off=$((size - W * Hh * 3 + (($3 * W + $2) * 3))); dd if="$f" bs=1 skip=$off count=3 2>/dev/null | od -An -tx1 | tr -d ' \n'; }

# run_case NAME CONFIG_DIR THEME_ENV: a session, the program in it for a few seconds, the capture at its end.
run_case() {
    name=$1; cfg=$2; shift 2
    echo "$name" >"$R/shot-name"
    start_session
    from=$(($(lines) + 1))
    env XDG_RUNTIME_DIR="$R" WAYLAND_DISPLAY="$R/otorongo/wayland-0" GDK_BACKEND=wayland HOME="$H" \
        XDG_CONFIG_HOME="$cfg" XDG_DATA_HOME="$DATA" XDG_DATA_DIRS="$DATA" GSETTINGS_BACKEND=memory \
        XCURSOR_PATH="$PREFIX/share/icons" NO_AT_BRIDGE=1 "$@" \
        timeout $(oto_scale 30) "$R/gtktheme" 20 ${POPARG:-} >"$R/$name.out" 2>"$R/$name.err" &
    gtk=$!
    wait_log 'trace [0-9]+ mapped [0-9]+ .*title=GTK Smoke' 15 "$from" || { cat "$R/$name.out" "$R/$name.err" | head; kill $gtk 2>/dev/null; fail "$name: the GTK window never mapped"; }
    if [ -n "${POPARG:-}" ]; then   # a menu or a popover opens a second after the window
        wait_log '^' 1 "$from" >/dev/null 2>&1
        n=0; while ! grep -q "^$KIND" "$R/$name.out" && [ $n -lt 100 ]; do sleep 0.1; n=$((n + 1)); done
        grep -q "^$KIND" "$R/$name.out" || fail "$name: the program never opened its $KIND"
    fi
    sleep 1.5
    rect=$(since "$from" 'mapped [0-9]+ .*title=GTK Smoke' | head -1 | sed -E 's/.* rect (-?[0-9]+) (-?[0-9]+) ([0-9]+) ([0-9]+) title=.*/\1 \2 \3 \4/')
    echo "$rect" >"$R/$name.rect"
    since "$from" 'popup mapped rect' | head -1 | sed -E 's/.*popup mapped rect (-?[0-9]+) (-?[0-9]+) ([0-9]+) ([0-9]+).*/\1 \2 \3 \4/' >"$R/$name.popup"
    stop_session
    kill $gtk 2>/dev/null; wait $gtk 2>/dev/null
    [ -s "$R/$name.ppm" ] || fail "$name: no capture was written"
}
run_case themed "$R/cfg-themed"
grep -q '^theme=Otorongo-Aqua icons=Otorongo cursor=Otorongo$' "$R/themed.out" ||
    fail "GTK's settings are not the theme: $(head -1 "$R/themed.out") $(head -3 "$R/themed.err")"
run_case plain "$R/cfg-plain"
grep -q '^theme=Otorongo-Aqua' "$R/plain.out" && fail "the control run wears the theme too"
# The window body: left, low in the window, clear of the label and the button.
set -- $(cat "$R/themed.rect"); x=$(($1 + 40)); y=$(($2 + $4 - 30))
set -- $(cat "$R/plain.rect"); px2=$(($1 + 40)); py2=$(($2 + $4 - 30))
a=$(px "$R/themed.ppm" $x $y); b=$(px "$R/plain.ppm" $px2 $py2)
echo "window body pixel: themed $a (at $x,$y), default $b (at $px2,$py2)"
[ "$a" != "$b" ] || fail "the themed window's body is the default theme's colour"
# The theme's grey: every channel between d4 and f0 and the three alike within 6 (the pinstripe varies a little).
r=$((0x$(echo $a | cut -c1-2))); g=$((0x$(echo $a | cut -c3-4))); bl=$((0x$(echo $a | cut -c5-6)))
for c in $r $g $bl; do [ $c -ge 212 ] && [ $c -le 240 ] || fail "the themed body ($a) is not Aqua's grey"; done
[ $((r - bl)) -le 6 ] && [ $((bl - r)) -le 6 ] || fail "the themed body ($a) is not a neutral grey"

# Menus and popovers (PHASE7 S7): a GtkMenu popup, an xdg_popup of a real GTK 3, and a GtkPopover, each themed and plain.
POPARG=1 KIND=menu run_case menu-themed "$R/cfg-themed"
POPARG=1 KIND=menu run_case menu-plain "$R/cfg-plain"
set -- $(cat "$R/menu-themed.popup"); [ -n "$1" ] || fail "the themed menu never mapped as a popup"
mx=$(($1 + $3 - 8)); my=$(($2 + $4 / 2))
set -- $(cat "$R/menu-plain.popup"); [ -n "$1" ] || fail "the plain menu never mapped as a popup"
mx2=$(($1 + $3 - 8)); my2=$(($2 + $4 / 2))
a=$(px "$R/menu-themed.ppm" $mx $my); b=$(px "$R/menu-plain.ppm" $mx2 $my2)
echo "menu body pixel: themed $a (at $mx,$my), default $b (at $mx2,$my2)"
[ "$a" != "$b" ] || fail "the themed menu's body is the default theme's colour"
r=$((0x$(echo $a | cut -c1-2))); g=$((0x$(echo $a | cut -c3-4))); bl=$((0x$(echo $a | cut -c5-6)))
for c in $r $g $bl; do [ $c -ge 225 ] && [ $c -le 250 ] || fail "the themed menu ($a) is not Aqua's paper"; done
POPARG=2 KIND=popover run_case popover-themed "$R/cfg-themed"
POPARG=2 KIND=popover run_case popover-plain "$R/cfg-plain"
set -- $(cat "$R/popover-themed.rect"); px1=$(($1 + 180)); py1=$(($2 + 150))
set -- $(cat "$R/popover-plain.rect"); px3=$(($1 + 180)); py3=$(($2 + 150))
a=$(px "$R/popover-themed.ppm" $px1 $py1); b=$(px "$R/popover-plain.ppm" $px3 $py3)
echo "popover body pixel: themed $a (at $px1,$py1), default $b (at $px3,$py3)"
[ "$a" != "$b" ] || fail "the themed popover's body is the default theme's colour"
r=$((0x$(echo $a | cut -c1-2))); g=$((0x$(echo $a | cut -c3-4))); bl=$((0x$(echo $a | cut -c5-6)))
for c in $r $g $bl; do [ $c -ge 225 ] && [ $c -le 250 ] && [ $r = $g ] && [ $g = $bl ] || fail "the themed popover ($a) is not Aqua's paper"; done
finish_ok
