#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Backlog D42: System Profiler, as About This Computer's More Info… starts it: by its identifier, through lsd, from
# its bundle in Applications/Utilities. It must start, gather the facts (both tabs filled; OTO_PROFILER_TRACE), and,
# left alone, use next to no CPU. (The button's own path, that it asks for the identifier, is MenuBarCoreTests'.)
#
#   tools/smoke/systemprofiler.sh [tree]   (build the apps, windowserver, shell, services first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
# A short socket directory, on disk (not /tmp, which is memory on the development box).
if [ -n "${OTO_SMOKE_DIR:-}" ]; then R=$OTO_SMOKE_DIR
else mkdir -p "/run/user/$(id -u)/oto" 2>/dev/null && R=/run/user/$(id -u)/oto/pr-$$ || R=/var/tmp/oto-pr-$$; fi
H=$R/home
rm -rf "$R"; mkdir -p "$H" "$R/agents" "$R/Applications"; chmod 700 "$R"
. "$WT/tools/smoke/lib-products.sh"
LW=$(oto_product otorongo-shell loginwindow)
WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd)
LSD=$(oto_product otorongo-services lsd)
OPEN=$(oto_product otorongo-services open)
# Its bundle only, so that lsd can start nothing else; installed: the install's, linked in.
if [ -n "${OTO_PREFIX:-}" ]; then
    mkdir -p "$R/Applications/Utilities"
    ln -s "$OTO_PREFIX/Applications/Utilities/System Profiler.app" "$R/Applications/Utilities/System Profiler.app"
    LIBS=
else
    oto_app SystemProfiler "$R/Applications" make-systemprofiler-app.sh otorongo-apps >/dev/null || { echo "no bundle"; exit 1; }
    # A bundle from a build finds the kits beside the build's executables only; an install registers them with ldconfig.
    LIBS="LD_LIBRARY_PATH=$(oto_bundle_dir otorongo-apps)"
fi
cat >"$R/agents/org.otorongo.lsd.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>org.otorongo.lsd</string>
<key>ProgramArguments</key><array><string>$LSD</string></array>
<key>MachServices</key><dict><key>com.otorongo.lsd</key><true/></dict></dict></plist>
PL
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_APPLICATION_DIRS="$R/Applications" \
    OTO_PROFILER_TRACE="$R/trace" $LIBS \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
sleep 1
ok=1
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 \
    "$OPEN" -b com.otorongo.systemprofiler >"$R/open.out" 2>&1 || { echo "open -b failed: $(cat "$R/open.out")"; ok=0; }
pid() { pgrep -u "$(id -u)" -f "$R/Applications/Utilities/System Profiler.app" 2>/dev/null | head -1; }
i=0; while [ $i -lt 100 ] && [ -z "$(pid)" ]; do sleep 0.1; i=$((i + 1)); done
p=$(pid)
[ -n "$p" ] || { echo "lsd did not start System Profiler"; ok=0; }
# Both tabs, filled: the overviews and the devices (devinfo works for anyone; the disks need GEOM).
i=0; while [ $i -lt 100 ] && ! grep -q '^shown Devices and Volumes' "$R/trace" 2>/dev/null; do sleep 0.1; i=$((i + 1)); done
# On FreeBSD the overviews and the device tree; elsewhere (Linux has no sysctl names or devinfo) both tabs, shown.
if [ "$(uname -s)" = FreeBSD ]; then want1='^shown System Profile: Hardware Overview, Software Overview'; want2='^shown Devices and Volumes: Device Tree'
else want1='^shown System Profile'; want2='^shown Devices and Volumes'; fi
grep -q "$want1" "$R/trace" 2>/dev/null || { echo "the profile was not shown: $(cat "$R/trace" 2>/dev/null | tr '\n' '|')"; ok=0; }
grep -q "$want2" "$R/trace" 2>/dev/null || { echo "the devices were not shown: $(cat "$R/trace" 2>/dev/null | tr '\n' '|')"; ok=0; }
if [ -n "$p" ]; then
    cpu() { ps -o cputime= -p "$1" 2>/dev/null | tr -d ' '; }
    secs() { echo "$1" | awk -F'[:.]' '{ if (NF==3) print $1*60+$2; else print $1*3600+$2*60+$3 }'; }
    a0=$(secs "$(cpu $p)"); sleep 6; a1=$(secs "$(cpu $p)")
    kill -0 $p 2>/dev/null || { echo "System Profiler died"; ok=0; }
    [ $((a1 - a0)) -le 2 ] || { echo "System Profiler used $((a1 - a0)) s of CPU in 6 s"; ok=0; }
    kill $p 2>/dev/null
fi
kill $lw 2>/dev/null; wait $lw 2>/dev/null
cat "$R/trace" 2>/dev/null
if [ $ok = 1 ]; then echo "systemprofiler: ok"; exit 0; fi
echo "systemprofiler: failed"; tail -8 "$R/lw.log" 2>/dev/null; exit 1
