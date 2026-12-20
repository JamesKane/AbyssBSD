#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE5 T6, the real-process half of the Services exit: "a Services round
# trip works from one application to another". A real (headless) session:
# loginwindow starts the WindowServer, bootstrapd and (on first look-up) lsd,
# which indexes TextEdit.app, whose Info.plist declares a service. A requestor
# (oto-servicessmoke) selects text, fills its Services menu from lsd, and
# chooses "TextEdit/New Window Containing Selection". TextEdit is not
# running: lsd starts it, the request goes to it over its menu service, and
# the proof is TextEdit's own Window menu gaining a window it did not have.
#
#   tools/smoke/services.sh [tree]     (build the apps, windowserver, shell, services first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
R=${OTO_SMOKE_DIR:-/var/tmp/oto-svc-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H" "$R/agents" "$R/Applications"; chmod 700 "$R"
B=$WT/Packages
LW=$(oto_product otorongo-shell loginwindow)
WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd)
LSD=$(oto_product otorongo-services lsd)
OM=$(oto_product otorongo-services otomenu)
SMOKE=$(oto_product otorongo-apps oto-servicessmoke)
oto_app TextEdit "$R/Applications" make-textedit-app.sh otorongo-apps >/dev/null || exit 1
cat >"$R/agents/org.otorongo.lsd.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>org.otorongo.lsd</string>
<key>ProgramArguments</key><array><string>$LSD</string></array>
<key>MachServices</key><dict><key>com.otorongo.lsd</key><true/></dict></dict></plist>
PLIST
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_APPLICATION_DIRS="$(oto_apps_dir "$R/Applications")" \
    OTO_TEXTEDIT_TRACE="$R/textedit.trace" \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
sleep 1
ok=1
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 \
    "$SMOKE" "services round trip" >"$R/requestor.out" 2>&1 || { echo "the requestor failed:"; cat "$R/requestor.out"; ok=0; }
sleep 1
# TextEdit says what it did (OTO_TEXTEDIT_TRACE); it started with one untitled
# window, and the service made a second, holding the selection.
trace=$(cat "$R/textedit.trace" 2>/dev/null)
[ -n "${OTO_SMOKE_DEBUG:-}" ] && echo "trace: $trace"
[ "$trace" = "service newWindowContainingSelection: 19 characters, 2 documents" ] ||
    { echo "TextEdit did not run the service as expected: '$trace'"; ok=0; }
pkill -P $lw 2>/dev/null
for p in $(pgrep -u "$(id -u)" -f "$(oto_apps_dir "$R/Applications")/TextEdit.app" 2>/dev/null); do kill $p 2>/dev/null; done
kill $lw 2>/dev/null; wait $lw 2>/dev/null
if [ $ok = 1 ]; then echo "services: ok"; exit 0; fi
echo "services: failed"; tail -8 "$R/lw.log" "$R/requestor.out" 2>/dev/null; exit 1
