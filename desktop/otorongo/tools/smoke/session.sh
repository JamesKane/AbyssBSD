#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# A real session, headless: loginwindow starts the real bootstrapd and
# WindowServer, then CurrencyConverter as a login item. Type into it, then
# look its menus up through bootstrapd with otomenu, quit it over MenuWire,
# and log out (PHASE3 §12, exit criterion 7). It also starts one process that
# is both a shell client and a service (PHASE4 S1 exit). Takes a few seconds,
# so it is a smoke run, not a test. The menu bar, SystemUIServer, runs in it
# too (PHASE4 S2.5): its menus hide the application, and its Log Out panel
# ends the session. It starts its menu extras, and the clock shows (S2.6).
# lsd is declared in a property list and starts when first looked up (S4.4).
# The Finder (S5.6) draws the desktop: a folder is opened from it, one inside
# that, and gone back from.
# The Dock (S3.6) runs in it, magnifying: a click starts an application through lsd, and
# a GTK one where there is one; `open` starts that one with a file (S3.3), and text is copied and pasted between the two, both ways (S4.0).
#
#   tools/smoke/session.sh [tree]      (default: this checkout; build first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
# A short directory: Unix socket paths are limited to about 108 bytes.
# /var/tmp, not /tmp: that is memory on the Linux development box.
R=${OTO_SMOKE_DIR:-/var/tmp/oto-ss-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H/.config"; chmod 700 "$R"
LW=$(oto_product otorongo-shell loginwindow)
WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd)
OM=$(oto_product otorongo-services otomenu)
APP=$(oto_product otorongo-samples CurrencyConverter)
VK=$(oto_product otorongo-windowserver oto-vkeyboard)
VP=$(oto_product otorongo-windowserver oto-vpointer)
PROBE=$(oto_product otorongo-windowserver oto-shellprobe)
BAR=$(oto_product otorongo-shell SystemUIServer)
DOCK=$(oto_product otorongo-shell Dock)
LSD=$(oto_product otorongo-services lsd)
BRIDGE=$(oto_product otorongo-services dbus-bridge)
OPEN=$(oto_product otorongo-services open)
BANNER=$(oto_product otorongo-shell NotificationBanner)
# The Finder, in a bundle as installed, and something on its desktop.
FINDER=$(oto_app Finder "$R/Applications" make-finder-app.sh otorongo-shell) || exit 1
# lsd indexes only the Finder: with an install's other applications in sight (TextEdit takes plain text), a document opened
# from the desktop would not reach the smoke's reader, and the keys meant for the Finder would go to TextEdit.
if [ -n "${OTO_PREFIX:-}" ]; then mkdir -p "$R/Applications"; ln -s "$OTO_PREFIX/Applications/Finder.app" "$R/Applications/Finder.app"; fi
mkdir -p "$H/Desktop/Projects/Inner"
# A document, and what opens plain text: a program that notes what it is
# given. (Found before any port's in the system's folders.)
echo hello >"$H/Desktop/zz.log"
cat >"$R/reader.sh" <<EOF
#!/bin/sh
printf '%s\n' "\$@" >>"$R/read.txt"
EOF
chmod 755 "$R/reader.sh"
mkdir -p "$H/.local/share/applications"
printf '[Desktop Entry]\nType=Application\nName=Smoke Reader\nNoDisplay=false\nExec=%s %%f\nMimeType=text/plain;\n' \
    "$R/reader.sh" >"$H/.local/share/applications/org.otorongo.smoke-reader.desktop"
PBS=$(oto_product otorongo-services pbs)
NOTIFYD=$(oto_product otorongo-services notifyd)
# The converter again, as a port would have it.
mkdir -p "$H/.local/share/applications"
printf '[Desktop Entry]\nType=Application\nName=Smoke Converter\nExec=%s\n' "$APP" \
    >"$H/.local/share/applications/org.otorongo.smoke.desktop"
# lsd, started when something first looks it up.
mkdir -p "$R/agents"
cat >"$R/agents/org.otorongo.lsd.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>org.otorongo.lsd</string>
<key>ProgramArguments</key><array><string>$LSD</string></array>
<key>MachServices</key><dict><key>com.otorongo.lsd</key><true/></dict></dict></plist>
EOF
GTK=
command -v geany >/dev/null 2>&1 && GTK=geany
# What is kept in the Dock: the converter, and the GTK application.
{
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<plist version="1.0"><dict><key>magnification</key><true/><key>persistent-apps</key><array>'
    echo '<string>org.otorongo.smoke</string>'
    [ -z "$GTK" ] || echo "<string>$GTK</string>"
    echo '</array></dict></plist>'
} >"$H/.config/org.otorongo.dock.plist"
cat >"$H/.config/org.otorongo.loginwindow.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>AutoLaunchedApplicationDictionary</key>
<array><dict><key>Path</key><string>$APP</string></dict></array></dict></plist>
EOF
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_MENUBAR_TRACE=1 OTO_DOCK_TRACE=1 \
    OTO_FINDER_TRACE=1 OTO_BANNER_TRACE=1 OTO_APPLICATION_DIRS="$R/Applications" "$LW" --autologin --headless \
    --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" \
    --service "com.otorongo.notifyd=$NOTIFYD" \
    --service "com.otorongo.dbus-bridge=$BRIDGE" \
    --shell-service "com.otorongo.shellprobe=$PROBE" \
    --shell-service "com.otorongo.pbs=$PBS" \
    --shell-service "com.otorongo.SystemUIServer=$BAR" \
    --shell-service "com.otorongo.Dock=$DOCK" \
    --shell-service "com.otorongo.notifications=$BANNER" \
    --shell-service "com.otorongo.Finder=$FINDER" >"$R/lw.log" 2>&1 &
LW_PID=$!
echo "$LW_PID" >"$R/lw.pid"
sleep 2
echo "--- runtime dir"; ls "$R/otorongo"
echo "--- otomenu list (look-up through bootstrapd)"
XDG_RUNTIME_DIR=$R "$OM" list 2>&1
# The converter's: the Finder runs too.
APPNAME=$(XDG_RUNTIME_DIR=$R "$OM" list 2>/dev/null | grep -vi '^finder' | head -1 | cut -f1 | tr 'A-Z' 'a-z')
echo "--- otomenu describe $APPNAME (first lines)"
XDG_RUNTIME_DIR=$R "$OM" describe "$APPNAME" 2>&1 | head -6
echo "--- type 1.5 Tab 10 Return"
{ sleep 0.4; echo "t 1.5"; sleep 0.2; echo "k 15"; sleep 0.2; echo "t 10"; sleep 0.2; echo "k 28"; sleep 0.5; } |
    XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" >/dev/null 2>&1
# The virtual pointer and keys, on the ordinary socket.
point() { XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VP" 1024 768 >/dev/null 2>&1; }
echo "--- the bar: Hide, from the application's menu"
{ sleep 0.3; printf 'm 52 10\np\nr\n'; sleep 0.4; printf 'm 100 66\np\nr\n'; sleep 0.4; } | point
echo "--- quit over MenuWire"
XDG_RUNTIME_DIR=$R "$OM" run "$APPNAME" terminate: 2>&1 | head -2
sleep 0.5
# Click the tile at place $1 (from 0): where the Dock says it is.
click_tile() {
    set -- "$(grep '^dock: shelf ' "$R/lw.log" | tail -1)" "$1"
    x=$(echo "$1" | awk -v i="$2" '{ print int((1024 - $3) / 2) + $(5 + i) }')
    { sleep 0.3; printf 'm %s 735\np\nr\n' "$x"; sleep 0.6; } | point
}
echo "--- the Dock: a click starts the converter"
reopened=0
click_tile 1
sleep 1
XDG_RUNTIME_DIR=$R "$OM" list 2>/dev/null | grep -qi "^$APPNAME" && reopened=1
# Keys on the ordinary socket: `c MASK CODE` holds Command (64) or Control (4).
keys() { XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" >/dev/null 2>&1; }
gtk_pid=
pasted_into_gtk=
kept_for_gtk=
if [ -n "$GTK" ]; then
    echo "--- copy and paste, the converter and $GTK, both ways"
    : >"$R/clip.txt"
    # Native: type a number, select it and copy it, twice: the second copy
    # replaces a selection that is already its own.
    { sleep 0.4; echo "t 37.5"; sleep 0.3; echo "c 64 30"; sleep 0.2; echo "c 64 46"; sleep 0.4
      echo "c 64 46"; sleep 0.4; } | keys
    XDG_RUNTIME_DIR=$R "$OPEN" -b "$GTK" "$R/clip.txt"
    sleep 3
    gtk_pid=$(sed -n 's/^lsd: started pid //p' "$R/lw.log" | tail -1)
    ps -p "${gtk_pid:-0}" -o pid= -o command=
    gtk_alive=$?
    # GTK: paste into the empty file and save it.
    { sleep 0.4; echo "c 4 47"; sleep 0.4; echo "c 4 31"; sleep 1; } | keys
    pasted_into_gtk=$(cat "$R/clip.txt")
    # GTK: put another number there instead, and copy that.
    { sleep 0.3; echo "c 4 30"; sleep 0.2; echo "t 42"; sleep 0.3; echo "c 4 30"; sleep 0.2; echo "c 4 46"; sleep 0.6; } |
        keys
    # Back to the converter (⌘Tab): paste over the number, convert at 2.
    { sleep 0.3; echo "c 64 15"; sleep 0.8; echo "c 64 30"; sleep 0.2; echo "c 64 47"; sleep 0.4
      echo "k 15"; sleep 0.2; echo "t 2"; sleep 0.2; echo "k 28"; sleep 0.8; } | keys
    # It has unsaved text and would ask about it: it is killed.
    [ -z "$gtk_pid" ] || kill -KILL "$gtk_pid" 2>/dev/null
    sleep 1
    # What it copied is still there (pbs): paste its 42 again, convert at 3.
    { sleep 0.4; echo "k 15"; sleep 0.2; echo "c 64 30"; sleep 0.2; echo "c 64 47"; sleep 0.4
      echo "k 15"; sleep 0.2; echo "t 3"; sleep 0.2; echo "k 28"; sleep 0.8; } | keys
    # And a number of the converter's, for after it has quit.
    { sleep 0.3; echo "k 15"; sleep 0.2; echo "t 58"; sleep 0.3; echo "c 64 30"; sleep 0.2; echo "c 64 46"
      sleep 0.5; } | keys
fi
echo "--- the Dock: hold the converter's tile and choose Quit"
menu_quit=0
# The menu comes up while the button is held; it opens upward from the tile,
# its last row, Quit, just above it.
x=$(grep '^dock: shelf ' "$R/lw.log" | tail -1 | awk '{ print int((1024 - $3) / 2) + $6 }')
# Magnified under the pointer, the tile stands 128 high from 6 above the
# bottom (y634): the menu's last row is just above that.
{ sleep 0.3; printf 'm %s 735\np\n' "$x"; sleep 0.9; printf 'r\n'; sleep 0.4; printf 'm %s 620\np\nr\n' "$x"
  sleep 0.8; } | point
XDG_RUNTIME_DIR=$R "$OM" list 2>/dev/null | grep -qi "^$APPNAME" || menu_quit=1
XDG_RUNTIME_DIR=$R "$OM" run "$APPNAME" terminate: >/dev/null 2>&1
sleep 0.5
if [ -n "$GTK" ]; then
    echo "--- the converter has quit: paste what it copied into $GTK"
    : >"$R/clip2.txt"
    XDG_RUNTIME_DIR=$R "$OPEN" -b "$GTK" "$R/clip2.txt"
    sleep 3
    after_pid=$(sed -n 's/^lsd: started pid //p' "$R/lw.log" | tail -1)
    { sleep 0.4; echo "c 4 47"; sleep 0.4; echo "c 4 31"; sleep 1; } | keys
    kept_for_gtk=$(cat "$R/clip2.txt")
    [ -z "$after_pid" ] || kill -KILL "$after_pid" 2>/dev/null
    sleep 1
fi
dock_gtk=
if [ -n "$GTK" ]; then
    echo "--- the Dock: a click starts $GTK"
    started=$(grep -c '^lsd: started pid ' "$R/lw.log")
    click_tile 2
    sleep 3
    if [ "$(grep -c '^lsd: started pid ' "$R/lw.log")" -gt "$started" ]; then
        dock_gtk=$(sed -n 's/^lsd: started pid //p' "$R/lw.log" | tail -1)
        ps -p "$dock_gtk" -o pid= -o command=
        kill -TERM "$dock_gtk" 2>/dev/null
        sleep 1
    fi
fi
# S6.2: a GTK application's menus, read by dbus-bridge from the application
# (org.gtk.Menus / org.gtk.Actions on the session "bus" that is the bridge) and
# served as MenuWire: `gtkmenu` is a stock GtkApplication with a GMenuModel
# menubar, which geany (a GtkMenuBar) is not. Choosing File > Open runs the
# action in GTK's own process, which says so.
# The skip is only for a machine with no GTK 3 runtime (the program's status
# 77); the check prints how it went every time.
gtk_menus=failed
if ! cc -O0 "$WT/tools/smoke/gtkmenu.c" -ldl -o "$R/gtkmenu" 2>"$R/gtkmenu.cc"; then
    echo "--- a GTK application's menus: could not build the test program"; cat "$R/gtkmenu.cc"
else
    echo "--- a GTK application's menus through dbus-bridge and the bar"
    env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 GDK_BACKEND=wayland \
        DBUS_SESSION_BUS_ADDRESS=unix:path=$R/otorongo/bus "$R/gtkmenu" >"$R/gtkmenu.out" 2>&1 &
    gtk_pid=$!
    i=0; while [ $i -lt 30 ] && ! grep -q '^ready' "$R/gtkmenu.out" 2>/dev/null && kill -0 $gtk_pid 2>/dev/null; do
        sleep 0.2; i=$((i + 1))
    done
    if grep -q '^ready' "$R/gtkmenu.out"; then
        grep -v dbind "$R/gtkmenu.out"
        sleep 1.5
        # 1. The bar: it was told whose menus are in front, asked the bridge for
        # them, and shows GTK's titles.
        grep '^menubar: titles .*File.*Edit' "$R/lw.log" | tail -1
        centres=$(grep '^menubar: title-centres ' "$R/lw.log" | tail -1 | cut -d' ' -f3-)
        file_x=$(echo "$centres" | cut -d' ' -f2)
        # 2. Through the menu service, as a script would.
        gtk_name=$(XDG_RUNTIME_DIR=$R "$OM" list 2>&1 | grep -i -- '_w[0-9]' | head -1 | cut -f2)
        echo "service: $gtk_name"
        [ -z "$gtk_name" ] || XDG_RUNTIME_DIR=$R "$OM" describe "$gtk_name" 2>&1 | tee "$R/gtk-menus.txt" | head -14
        XDG_RUNTIME_DIR=$R "$OM" run "$gtk_name" app.open 2>&1 | head -2
        sleep 0.5
        # 3. With the pointer, on the bar: File, then its first item (New).
        # The menu opens below the bar; its first row is about 14 below it.
        if [ -n "$file_x" ]; then
            { sleep 0.3; printf 'm %s 10\np\nr\n' "$file_x"; sleep 0.5; printf 'm %s 34\np\nr\n' "$((file_x + 8))"; sleep 0.5; } | point
        fi
        sleep 0.5
        grep '^activated=' "$R/gtkmenu.out"
        grep -q '^menubar: titles .*File.*Edit' "$R/lw.log" && grep -q '^activated=open' "$R/gtkmenu.out" &&
            grep -q '^activated=new' "$R/gtkmenu.out" && grep -qi 'file' "$R/gtk-menus.txt" && gtk_menus=ok
    elif kill -0 $gtk_pid 2>/dev/null; then
        cat "$R/gtkmenu.out"
    else
        wait $gtk_pid 2>/dev/null; st=$?
        if [ $st -eq 77 ]; then gtk_menus=skipped; echo "(skipped: no GTK 3 runtime: $(head -1 "$R/gtkmenu.out"))"
        else cat "$R/gtkmenu.out"; fi
    fi
    kill $gtk_pid 2>/dev/null
fi
echo "gtk menus: $gtk_menus"
# S7.N: a notification, as any application sends it to the session "bus"
# (dbus-bridge answers org.freedesktop.Notifications), shown by the banner
# (NotificationBanner, a layer surface under the bar). The banner's trace says
# what it showed: one that expires by itself (the bridge's clock, over
# NotificationWire), and one that a click on the card dismisses.
# Skipped only where there is no gdbus to speak D-Bus with.
notifications=failed
if ! command -v gdbus >/dev/null 2>&1; then
    notifications=skipped
    echo "--- notifications: (skipped: no gdbus)"
else
    echo "--- a notification through dbus-bridge and the banner"
    bus="unix:path=$R/otorongo/bus"
    notify() {
        DBUS_SESSION_BUS_ADDRESS=$bus gdbus call --session \
            --dest org.freedesktop.Notifications --object-path /org/freedesktop/Notifications \
            --method org.freedesktop.Notifications.Notify smoke 0 '' "$1" 'Said by gdbus' '[]' '{}' "$2" 2>&1
    }
    notify 'Smoke expiring' 1200 | tee "$R/notify1.txt"
    sleep 0.6
    shown_one=0
    grep -q '^banner: show [0-9]* Smoke expiring' "$R/lw.log" && shown_one=1
    sleep 2
    expired=0
    id1=$(sed -n 's/^banner: show \([0-9]*\) Smoke expiring.*/\1/p' "$R/lw.log" | head -1)
    [ -n "$id1" ] && grep -qx "banner: close $id1" "$R/lw.log" && expired=1
    # One that stays until clicked: its card is at the top right, under the bar.
    notify 'Smoke sticky' 0 >/dev/null
    sleep 0.6
    id2=$(sed -n 's/^banner: show \([0-9]*\) Smoke sticky.*/\1/p' "$R/lw.log" | head -1)
    { sleep 0.3; printf 'm 900 50\np\nr\n'; sleep 0.6; } | point
    clicked=0
    [ -n "$id2" ] && grep -qx "banner: dismissed $id2" "$R/lw.log" && clicked=1
    # libnotify's own client, where there is one: it posts and exits.
    sent_by_tool=1
    if command -v notify-send >/dev/null 2>&1; then
        sent_by_tool=0
        DBUS_SESSION_BUS_ADDRESS=$bus notify-send -a smoke -t 3000 -u critical 'Smoke notify-send' 'Posted and gone' \
            >"$R/notify-send.txt" 2>&1
        sleep 0.6
        grep -q '^banner: show [0-9]* Smoke notify-send' "$R/lw.log" && sent_by_tool=1
        echo "notify-send: $sent_by_tool $(cat "$R/notify-send.txt")"
    fi
    info=$(DBUS_SESSION_BUS_ADDRESS=$bus gdbus call --session \
        --dest org.freedesktop.Notifications --object-path /org/freedesktop/Notifications \
        --method org.freedesktop.Notifications.GetServerInformation 2>&1)
    echo "server: $info"
    if [ $shown_one -eq 1 ] && [ $expired -eq 1 ] && [ $clicked -eq 1 ] && [ $sent_by_tool -eq 1 ]; then
        case "$info" in *Otorongo*) notifications=ok ;; esac
    fi
    echo "banner lines:"; grep '^banner: ' "$R/lw.log" | tail -12
fi
echo "notifications: $notifications"
# The portals (PHASE4 S7): the session's bridge answers org.freedesktop.portal.Desktop
# (Settings, OpenURI) and org.freedesktop.FileManager1. A real GDBus client reads
# Aqua's colour scheme and the interfaces' versions and introspects the object.
# FileChooser is there too (PHASE5 T3).
# Nothing is opened: OpenURI would start an application.
portals=failed
if ! command -v gdbus >/dev/null 2>&1; then
    portals=skipped; echo "(skipped: no gdbus)"
else
    portal_bus="unix:path=$R/otorongo/bus"
    portal_call() { DBUS_SESSION_BUS_ADDRESS=$portal_bus gdbus call --session --timeout 5 \
        --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop --method "$@" 2>&1; }
    p_scheme=$(portal_call org.freedesktop.portal.Settings.ReadOne org.freedesktop.appearance color-scheme)
    p_version=$(portal_call org.freedesktop.DBus.Properties.Get org.freedesktop.portal.OpenURI version)
    p_xml=$(DBUS_SESSION_BUS_ADDRESS=$portal_bus gdbus introspect --session \
        --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop 2>&1)
    p_files=$(DBUS_SESSION_BUS_ADDRESS=$portal_bus gdbus introspect --session \
        --dest org.freedesktop.FileManager1 --object-path /org/freedesktop/FileManager1 2>&1)
    echo "color-scheme: $p_scheme"; echo "OpenURI version: $p_version"
    if [ "$p_scheme" = "(<uint32 2>,)" ] && [ "$p_version" = "(<uint32 4>,)" ] &&
        echo "$p_xml" | grep -q "ReadOne" && echo "$p_xml" | grep -q "OpenURI" &&
        echo "$p_xml" | grep -q "FileChooser" && echo "$p_files" | grep -q "ShowItems"; then
        portals=ok
    else
        echo "$p_xml" | head -5
    fi
fi
echo "portals: $portals"
# S7.Q: a Qt application's menus. Stock `kcalc` (KDE's calculator) with KDE's
# platform integration: the bridge owns com.canonical.AppMenu.Registrar so
# Qt exports its menu bar as com.canonical.dbusmenu, the WindowServer's
# org_kde_kwin_appmenu_manager (offered while the bar runs) says where, and the
# bridge serves it as MenuWire. The check: the bar shows kcalc's File and
# Edit, the menu service has them, and choosing a toggle through
# MenuWire switches it in kcalc (its own layout then says so, and describe
# marks it checked). Skipped where there is no kcalc or no Qt/KDE platform
# plugin (the program exits, or never shows a window).
qt_menus=skipped
if command -v kcalc >/dev/null 2>&1; then
    qt_menus=failed
    echo "--- a Qt application's menus through dbus-bridge and the bar"
    mkdir -p "$R/qtcfg"
    env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 QT_QPA_PLATFORM=wayland \
        QT_QPA_PLATFORMTHEME=kde XDG_CURRENT_DESKTOP=KDE KDE_FULL_SESSION=true HOME=$H \
        XDG_CONFIG_HOME=$R/qtcfg DBUS_SESSION_BUS_ADDRESS=unix:path=$R/otorongo/bus \
        kcalc >"$R/kcalc.out" 2>&1 &
    qt_pid=$!
    i=0; while [ $i -lt 75 ] && ! grep -q '^menubar: titles kcalc | File' "$R/lw.log" 2>/dev/null && kill -0 $qt_pid 2>/dev/null; do
        sleep 0.2; i=$((i + 1))
    done
    if grep -q '^menubar: titles kcalc | File' "$R/lw.log"; then
        sleep 1
        grep '^menubar: titles kcalc' "$R/lw.log" | tail -1
        qt_name=$(XDG_RUNTIME_DIR=$R "$OM" list 2>&1 | grep -- '^kcalc' | head -1 | cut -f2)
        echo "service: $qt_name"
        [ -z "$qt_name" ] || XDG_RUNTIME_DIR=$R "$OM" describe "$qt_name" >"$R/qt-menus.txt" 2>&1
        head -14 "$R/qt-menus.txt"
        # Settings > Science Mode, a radio item of kcalc's own, chosen through
        # MenuWire: kcalc switches mode and says so (ItemsPropertiesUpdated or
        # a new layout), so the service then describes it as checked.
        grep -q 'settings.science-mode.*checked' "$R/qt-menus.txt" && echo "FAIL (setup): Science Mode was on already"
        XDG_RUNTIME_DIR=$R "$OM" run "$qt_name" settings.science-mode 2>&1 | head -2
        i=0; while [ $i -lt 25 ]; do
            XDG_RUNTIME_DIR=$R "$OM" describe "$qt_name" 2>&1 | grep -q 'settings.science-mode.*checked' && break
            sleep 0.2; i=$((i + 1))
        done
        XDG_RUNTIME_DIR=$R "$OM" describe "$qt_name" 2>&1 | grep 'science-mode\|simple-mode'
        # And with the pointer on the bar: Edit, then its first item (Undo,
        # which does nothing to an empty calculator); the bar says it chose it.
        qt_centres=$(grep '^menubar: title-centres ' "$R/lw.log" | tail -1 | cut -d' ' -f3-)
        edit_x=$(echo "$qt_centres" | cut -d' ' -f3)
        if [ -n "$edit_x" ]; then
            { sleep 0.3; printf 'm %s 10\np\nr\n' "$edit_x"; sleep 0.5; printf 'm %s 34\np\nr\n' "$((edit_x + 8))"; sleep 0.5; } | point
        fi
        sleep 0.3
        grep '^menubar: chose Undo' "$R/lw.log" | tail -1
        grep -q '^menubar: titles kcalc | File | Edit | Settings' "$R/lw.log" && grep -q 'file.quit' "$R/qt-menus.txt" &&
            grep -q '^menubar: chose Undo' "$R/lw.log" &&
            ! grep -q 'settings.science-mode.*checked' "$R/qt-menus.txt" && [ $i -lt 25 ] && qt_menus=ok
    elif kill -0 $qt_pid 2>/dev/null; then
        cat "$R/kcalc.out"
    else
        wait $qt_pid 2>/dev/null; echo "(kcalc ended: $(head -3 "$R/kcalc.out"))"
        # No Qt Wayland platform plugin (or no KDE one): nothing of ours to judge.
        grep -qi 'platform plugin\|could not load\|cannot connect' "$R/kcalc.out" && qt_menus=skipped
    fi
    kill $qt_pid 2>/dev/null
fi
echo "qt menus: $qt_menus"
echo "--- no window: ⌘M, then ⌘Q goes through the bar"
windowless_quit=0
XDG_RUNTIME_DIR=$R "$OPEN" -b org.otorongo.smoke
sleep 1
{ sleep 0.4; echo "c 64 50"; sleep 0.8; } | keys
# Its tile, after the separator, brings it back: the place of the bracketed
# name among the tiles.
place=$(grep '^dock: tiles ' "$R/lw.log" | tail -1 | sed 's/^dock: tiles //' |
    awk -F' [|] ' '{ for (i = 1; i <= NF; i++) if (substr($i, 1, 1) == "[") { print i - 1; exit } }')
[ -z "$place" ] || click_tile "$place"
restored=$(grep -c "^dock: restore " "$R/lw.log")
sleep 0.5
{ sleep 0.4; echo "c 64 50"; sleep 0.8; echo "c 64 16"; sleep 1; } | keys
XDG_RUNTIME_DIR=$R "$OM" list 2>/dev/null | grep -qi "^$APPNAME" || windowless_quit=1
XDG_RUNTIME_DIR=$R "$OM" run "$APPNAME" terminate: >/dev/null 2>&1
sleep 0.5
echo "--- browse in the Finder: a folder from the desktop, into one, and back"
# The desktop's second icon, ~/Desktop/Projects, double clicked.
{ sleep 0.3; printf 'm 951 139\np\nr\np\nr\n'; sleep 0.8; } | point
# In its window: the first item (Down), opened (⌘O), then back (⌘[).
{ sleep 0.4; echo "k 108"; sleep 0.2; echo "c 64 24"; sleep 0.6; echo "c 64 26"; sleep 0.6; } | keys
browsed=$(grep -E '^finder: (window|shows) ' "$R/lw.log" | sed -E 's/^finder: //' | tr '\n' ';')
# ⌘W closes it.
{ sleep 0.3; echo "c 64 17"; sleep 0.6; } | keys
echo "--- open: a document from the desktop, and a folder from a shell"
{ sleep 0.3; printf 'm 951 219\np\nr\np\nr\n'; sleep 1.2; } | point
document=$(cat "$R/read.txt" 2>/dev/null)
XDG_RUNTIME_DIR=$R "$OPEN" "$H/Desktop/Projects/Inner"
shown=$?
sleep 0.8
# ⌘W closes it.
{ sleep 0.3; echo "c 64 17"; sleep 0.6; } | keys
echo "--- files: a new folder named, a file dragged to the Dock's Trash, and the Trash emptied"
# ~/Desktop/Projects again, from the desktop; ⇧⌘N, a name over the
# folder's, Return.
{ sleep 0.3; printf 'm 951 139\np\nr\np\nr\n'; sleep 0.8; } | point
{ sleep 0.4; echo "c 65 49"; sleep 0.5; echo "t Made"; sleep 0.3; echo "k 28"; sleep 0.6; echo "c 64 17"
  sleep 0.5; } | keys
made=0
[ -d "$H/Desktop/Projects/Made" ] && made=1
# The document, dragged from the desktop to the Trash: the Dock's last tile.
trash_x=$(grep '^dock: shelf ' "$R/lw.log" | tail -1 | awk '{ print int((1024 - $3) / 2) + $NF }')
{ sleep 0.3; printf 'm 951 219\np\n'; sleep 0.2; printf 'm 930 300\n'; sleep 0.2; printf 'm %s 600\n' "$trash_x"
  sleep 0.2; printf 'm %s 735\n' "$trash_x"; sleep 0.4; printf 'r\n'; sleep 1; } | point
thrown=0
[ ! -e "$H/Desktop/zz.log" ] && [ -f "$H/.local/share/Trash/files/zz.log" ] && thrown=1
# Its tile opens it; ⇧⌘⌫ asks, and Return says yes.
trash_x=$(grep '^dock: shelf ' "$R/lw.log" | tail -1 | awk '{ print int((1024 - $3) / 2) + $NF }')
{ sleep 0.3; printf 'm %s 735\np\nr\n' "$trash_x"; sleep 1; } | point
# The window must be up and listed before the keys come (a slower machine needs longer).
{ sleep 2.0; echo "c 65 14"; sleep 1.2; echo "k 28"; sleep 1.2; echo "c 64 17"; sleep 0.5; } | keys
emptied=0
[ -z "$(ls -A "$H/.local/share/Trash/files" 2>/dev/null)" ] && [ $thrown -eq 1 ] && emptied=1
# A folder made on the desktop, which takes the keyboard when clicked, and
# dragged from there into a window: a drag between the Finder's own two
# connections. One press brings the Finder forward and leaves the keyboard
# with the desktop.
{ sleep 0.3; printf 'm 300 600\np\nr\n'; sleep 0.8; } | point
{ sleep 0.4; echo "c 65 49"; sleep 0.8; echo "t zz.dir"; sleep 0.3; echo "k 28"; sleep 0.6; } | keys
named=0
[ -d "$H/Desktop/zz.dir" ] && named=1
{ sleep 0.3; printf 'm 951 139\np\nr\np\nr\n'; sleep 1; printf 'm 951 219\np\n'; sleep 0.2; printf 'm 800 300\n'
  sleep 0.2; printf 'm 520 400\n'; sleep 0.2; printf 'm 512 410\n'; sleep 0.4; printf 'r\n'; sleep 1; } | point
across=0
[ -d "$H/Desktop/Projects/zz.dir" ] && [ ! -e "$H/Desktop/zz.dir" ] && across=1
{ sleep 0.4; echo "c 64 17"; sleep 0.6; } | keys
# An icon moved about the desktop stays: it is dragged again from where it
# was put.
for drag in '951 139 600 300' '600 300 600 450'; do
	set -- $drag
	{ sleep 0.3; printf 'm %s %s\np\n' "$1" "$2"; sleep 0.2; printf 'm 700 250\n'; sleep 0.2; printf 'm %s %s\n' "$3" "$4"
	  sleep 0.3; printf 'r\n'; sleep 0.8; } | point
done
# The Finder doesn't quit when asked to.
XDG_RUNTIME_DIR=$R "$OM" run finder terminate: >/dev/null 2>&1
sleep 0.4
finder_stayed=0
XDG_RUNTIME_DIR=$R "$OM" list 2>/dev/null | grep -qi '^finder' && finder_stayed=1
echo "--- the bar: Log Out"
{ sleep 0.3; printf 'm 27 10\np\nr\n'; sleep 2.5; } | point &
POINTER=$!
{ sleep 0.8; echo "k 103"; sleep 0.2; echo "k 28"; sleep 0.8; echo "k 28"; sleep 0.8; } |
    XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" >/dev/null 2>&1
wait "$POINTER"
sleep 1.5
left_running=0
ps -p "$LW_PID" >/dev/null && { left_running=1; kill -TERM "$LW_PID"; sleep 2; }
echo "--- loginwindow log"; cat "$R/lw.log"
echo "--- left in the runtime dir"; ls -A "$R/otorongo" 2>/dev/null
ok=0
grep -q "^oto-shellprobe: shell bound and com.otorongo.shellprobe claimed through bootstrapd$" "$R/lw.log" ||
    { echo "FAIL: no process was both a shell client and a service"; ok=1; }
grep -qxF "loginwindow: org.otorongo.lsd starts when com.otorongo.lsd is looked up" "$R/lw.log" &&
    [ "$(grep -cxF 'loginwindow: org.otorongo.lsd started' "$R/lw.log")" -eq 1 ] ||
    { echo "FAIL: lsd was not started once, on demand"; ok=1; }
grep -qxF "notifyd: ready" "$R/lw.log" || { echo "FAIL: notifyd did not start"; ok=1; }
grep -q "^dbus-bridge: ready" "$R/lw.log" || { echo "FAIL: dbus-bridge did not start"; ok=1; }
[ "$gtk_menus" != failed ] ||
    { echo "FAIL: a GTK application's menus did not reach the bar and back (through dbus-bridge)"; ok=1; }
# Where GTK 3 is installed (FreeBSD's CI jail), skipping is a failure too.
if [ "$gtk_menus" = skipped ] && { [ "$(uname -s)" = FreeBSD ] || [ -n "${OTO_SMOKE_REQUIRE_GTK:-}" ]; }; then
    echo "FAIL: the GTK menu check was skipped where GTK 3 is required"; ok=1
fi
[ "$notifications" != failed ] ||
    { echo "FAIL: a notification did not reach the banner, expire, or take a click (through dbus-bridge)"; ok=1; }
# Where gdbus is installed (FreeBSD's CI jail), skipping is a failure too.
if [ "$notifications" = skipped ] && { [ "$(uname -s)" = FreeBSD ] || [ -n "${OTO_SMOKE_REQUIRE_GDBUS:-}" ]; }; then
    echo "FAIL: the notification check was skipped where gdbus is required"; ok=1
fi
grep -qxF "banner: ready" "$R/lw.log" || { echo "FAIL: the notification banner did not start"; ok=1; }
[ "$portals" != failed ] || { echo "FAIL: the portals did not answer through dbus-bridge"; ok=1; }
if [ "$portals" = skipped ] && [ "$(uname -s)" = FreeBSD ]; then
    echo "FAIL: the portals check was skipped where gdbus is required"; ok=1
fi
[ "$qt_menus" != failed ] ||
    { echo "FAIL: a Qt application's menus did not reach the bar and back (through dbus-bridge)"; ok=1; }
# Skipping is allowed where no Qt application is installed; on request (a
# machine known to have kcalc), or where the owner has established Qt is there,
# it is a failure too. FreeBSD is not listed: whether kcalc and KDE's platform
# plugin are in the CI jail isn't established.
if [ "$qt_menus" = skipped ] && [ -n "${OTO_SMOKE_REQUIRE_QT:-}" ]; then
    echo "FAIL: the Qt menu check was skipped where Qt is required"; ok=1
fi
grep -qxF "pbs: ready" "$R/lw.log" || { echo "FAIL: pbs did not start"; ok=1; }
grep -q "^pbs: a request that makes no sense" "$R/lw.log" && { echo "FAIL: pbs refused an application"; ok=1; }
grep -q "is disabled" "$R/lw.log" && { echo "FAIL: a component was disabled"; ok=1; }
grep -qF "dock: claimed com.otorongo.Dock through bootstrapd" "$R/lw.log" ||
    { echo "FAIL: the Dock did not start"; ok=1; }
grep -qxF "dock: quit Smoke Converter" "$R/lw.log" && [ $menu_quit -eq 1 ] ||
    { echo "FAIL: Quit in the Dock's menu did not quit the converter"; ok=1; }
[ "$restored" -ge 1 ] && grep "^dock: tiles " "$R/lw.log" | grep -q "\[Currency Converter\]" ||
    { echo "FAIL: no tile for the minimised window, or it was not clicked"; ok=1; }
grep -q "^menubar: key chose Quit" "$R/lw.log" && [ $windowless_quit -eq 1 ] ||
    { echo "FAIL: ⌘Q with no window did not quit the converter"; ok=1; }
grep -qxF "dock: magnified" "$R/lw.log" || { echo "FAIL: the Dock never magnified"; ok=1; }
# The login item is known by its program: its tile is the kept one.
grep -q "^dock: tiles Finder[^|]*| Smoke Converter\*" "$R/lw.log" || { echo "FAIL: the Dock did not mark the converter running"; ok=1; }
grep -qxF "dock: launch Smoke Converter" "$R/lw.log" && [ $reopened -eq 1 ] ||
    { echo "FAIL: a click on the Dock did not start the converter"; ok=1; }
if [ -n "$GTK" ]; then
    [ -n "$dock_gtk" ] && grep -qix "dock: launch $GTK" "$R/lw.log" &&
        grep -qi "^dock: tiles .*| $GTK\*" "$R/lw.log" ||
        { echo "FAIL: a click on the Dock did not start $GTK and show it running"; ok=1; }
fi
if [ -n "$GTK" ]; then
    [ -n "$gtk_pid" ] && [ "$gtk_alive" -eq 0 ] || { echo "FAIL: open did not start $GTK, or it did not stay"; ok=1; }
    grep -qix "menubar: titles $GTK" "$R/lw.log" || { echo "FAIL: $GTK never came to the front"; ok=1; }
    [ "$pasted_into_gtk" = "37.5" ] ||
        { echo "FAIL: pasting into $GTK gave '$pasted_into_gtk', not the converter's 37.5"; ok=1; }
    grep -qxF "dock: switched to Smoke Converter" "$R/lw.log" ||
        { echo "FAIL: ⌘-Tab in the Dock did not go back to the converter"; ok=1; }
    grep -q "^converted 84.00$" "$R/lw.log" ||
        { echo "FAIL: the converter did not paste $GTK's 42"; ok=1; }
    grep -q "^converted 126.00$" "$R/lw.log" ||
        { echo "FAIL: $GTK's 42 did not outlive it"; ok=1; }
    [ "$kept_for_gtk" = "58" ] ||
        { echo "FAIL: after the converter quit, $GTK pasted '$kept_for_gtk', not its 58"; ok=1; }
fi
[ "$document" = "$H/Desktop/zz.log" ] ||
    { echo "FAIL: a document opened from the desktop reached its reader as '$document'"; ok=1; }
[ $shown -eq 0 ] && grep -qxF "finder: window Inner" "$R/lw.log" ||
    { echo "FAIL: open did not show a folder in the running Finder"; ok=1; }
grep -qxF "finder: ready" "$R/lw.log" && grep -qxF "finder: desktop Otorongo | Projects | zz.log" "$R/lw.log" ||
    { echo "FAIL: the Finder did not start with the desktop"; ok=1; }
[ "$browsed" = "window Projects;shows Inner;shows Projects;" ] && grep -qxF "finder: closed Projects" "$R/lw.log" ||
    { echo "FAIL: browsing in the Finder went '$browsed'"; ok=1; }
grep -qF "menubar: titles Finder | File | Edit | View | Go | Window | Help" "$R/lw.log" ||
    { echo "FAIL: the bar never showed the Finder's menus"; ok=1; }
[ $made -eq 1 ] || { echo "FAIL: no new folder, or it was not given its name"; ok=1; }
[ $thrown -eq 1 ] || { echo "FAIL: a file dragged to the Dock's Trash did not go in it"; ok=1; }
grep -qxF "finder: window Trash" "$R/lw.log" || { echo "FAIL: the Trash tile did not open the Trash"; ok=1; }
[ $emptied -eq 1 ] || { echo "FAIL: the Trash was not emptied"; ok=1; }
[ $named -eq 1 ] || { echo "FAIL: no folder made and named on the desktop"; ok=1; }
[ $across -eq 1 ] || { echo "FAIL: a folder was not dragged from the desktop into a window"; ok=1; }
[ "$(grep -cxF "finder: placed Projects" "$R/lw.log")" -eq 2 ] || { echo "FAIL: a desktop icon did not stay where it was put"; ok=1; }
[ $finder_stayed -eq 1 ] || { echo "FAIL: the Finder quit when asked"; ok=1; }
grep -q "^dock: tiles Finder\*" "$R/lw.log" || { echo "FAIL: the Dock's first tile is not the running Finder"; ok=1; }
grep -q "^converted 15.00$" "$R/lw.log" || { echo "FAIL: no conversion"; ok=1; }
for line in "claimed com.otorongo.SystemUIServer through bootstrapd" "titles CurrencyConverter | Edit | Window" \
            "chose Hide CurrencyConverter" "titles Finder" "key Log Out" "logging out"; do
    grep -qF "menubar: $line" "$R/lw.log" || { echo "FAIL: the bar never said: $line"; ok=1; }
done
grep -Eq "^menubar: extras .*[0-9]:[0-9][0-9] [AP]M$" "$R/lw.log" || { echo "FAIL: no clock in the bar"; ok=1; }
grep -q "log out requested" "$R/lw.log" || { echo "FAIL: loginwindow was not asked to log out"; ok=1; }
[ $left_running -eq 0 ] || { echo "FAIL: logging out from the bar did not end the session"; ok=1; }
[ -z "$(ls -A "$R/otorongo" 2>/dev/null)" ] || { echo "FAIL: sockets left behind"; ok=1; }
if ps -p "$LW_PID" >/dev/null; then echo "FAIL: loginwindow still running"; kill -9 "$LW_PID"; ok=1; fi
rm -rf "$R"
[ $ok -eq 0 ] && echo "session smoke: ok"
exit $ok
