#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE5 T3, the foreign half of the exit: a stock GTK 3 application's file
# chooser is answered by Otorongo's. loginwindow starts the WindowServer,
# bootstrapd and dbus-bridge headless; the bridge runs the program named by
# OTO_FILECHOOSER: Otorongo's own `oto-filechooser`, whose Open panel is driven
# by virtual keys (the path typed into Go to:, then Return). GTK, told to use
# the portal, prints what it was given. With OTO_SMOKE_STANDIN=1 a script
# answers instead of the panel.
#
#   tools/smoke/gtkchooser.sh [tree]     (build first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
R=${OTO_SMOKE_DIR:-/var/tmp/oto-gc-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H/.config"; chmod 700 "$R"
B=$WT/Packages
LW=$(oto_product otorongo-shell loginwindow)
WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd)
BRIDGE=$(oto_product otorongo-services dbus-bridge)
CHOOSER=$(oto_product otorongo-shell oto-filechooser)
VK=$(oto_product otorongo-windowserver oto-vkeyboard)
cc -O0 "$WT/tools/smoke/gtkchooser.c" -ldl -o "$R/gtkchooser" || exit 1
cat >"$R/fake-chooser" <<'SH'
#!/bin/sh
echo "$@" >"$OTO_SMOKE_ARGS"
printf 'ok\0/etc/passwd\0'
SH
chmod +x "$R/fake-chooser"
[ "${OTO_SMOKE_STANDIN:-0}" = 1 ] && CHOOSER=$R/fake-chooser
# The real program's complaints go to a file the run prints when it fails.
printf '#!/bin/sh\necho "started $*" >>"%s/chooser.err"\nWAYLAND_DEBUG=${OTO_SMOKE_WLDEBUG:-0} exec "%s" "$@" 2>>"%s/chooser.err"\n' "$R" "$CHOOSER" "$R" >"$R/chooser-wrap"
chmod +x "$R/chooser-wrap"; CHOOSER=$R/chooser-wrap
env XDG_RUNTIME_DIR=$R HOME=$H OTO_FILECHOOSER=$CHOOSER OTO_SMOKE_ARGS=$R/args \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" \
    --service "com.otorongo.dbus-bridge=$BRIDGE" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/bus" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/bus" ] || { echo "no bus"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
sleep 1
# The keyboard is there before the panel is: a seat with none has nobody to give the keys to.
mkfifo "$R/keys"
env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" <"$R/keys" >"$R/vk.out" 2>&1 &
exec 3>"$R/keys"
env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 GDK_BACKEND=wayland GTK_USE_PORTAL=1 \
    DBUS_SESSION_BUS_ADDRESS=unix:path=$R/otorongo/bus timeout $(oto_scale 30) "$R/gtkchooser" >"$R/gtk.out" 2>&1 &
gtk=$!
if [ "${OTO_SMOKE_STANDIN:-0}" != 1 ]; then
    # The panel maps a moment after GTK asks; its Go to: field has the keys. The path goes in
    # character by character through the keyboard, then Return.
    sleep ${OTO_SMOKE_WAIT:-4}
    ps ax | grep -E "[o]to-filechooser" >"$R/ps.out"
    # A click on the panel's title bar (it opens in the middle of 1024 x 768) gives it the keyboard.
    { printf 'm 512 205\np\nr\n'; sleep 0.5; } |
        env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$(oto_product otorongo-windowserver oto-vpointer)" 1024 768 >/dev/null 2>&1
    { sleep 1; echo "t /etc/passwd"; sleep 1.5; echo "k 28"; sleep 3; } >&3
fi
wait $gtk
st=$?
cat "$R/gtk.out" | grep -v dbind
echo "args: $(cat "$R/args" 2>/dev/null)"; [ -n "${OTO_SMOKE_DEBUG:-}" ] && tail -20 "$R/lw.log"
kill $lw 2>/dev/null; wait $lw 2>/dev/null
if [ $st -eq 77 ]; then echo "gtk chooser: skipped"; exit 0; fi
# With the stand-in the arguments it was run with are proof it ran; the panel needs none.
if grep -q '^chose=/etc/passwd' "$R/gtk.out" && { [ "${OTO_SMOKE_STANDIN:-0}" != 1 ] || grep -q '^open' "$R/args"; }; then
    echo "gtk chooser: ok ($CHOOSER)"; exit 0
fi
echo "gtk chooser: failed"; tail -${OTO_SMOKE_TAIL:-5} "$R/chooser.err" 2>/dev/null; tail -3 "$R/vk.out" 2>/dev/null; cat "$R/ps.out" 2>/dev/null; exit 1
