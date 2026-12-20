# SPDX-License-Identifier: BSD-2-Clause
#
# Shared by the PHASE6 "Jaguar user's checklist" smokes (finder-watch.sh, effects.sh, gtktheme.sh): a
# headless loginwindow session with the real WindowServer, bootstrapd, lsd, the Finder and, when asked, the
# Dock. Sourced, not run. The caller sets WT (the tree) first and, to start the Dock, OTO_SMOKE_DOCK=1.
#
# Build directories can be named with OTO_WS_BUILD, OTO_SHELL_BUILD and OTO_SVC_BUILD (the debug
# directories of otorongo-windowserver, otorongo-shell and otorongo-services).
set -u
. "$WT/tools/smoke/lib-products.sh"
# SHB, WSB and SVB are the build directories of the shell, the windowserver and the services (empty when installed).
SHB=$(oto_bundle_dir otorongo-shell); WSB=$(oto_bundle_dir otorongo-windowserver); SVB=$(oto_bundle_dir otorongo-services)
LW=$(oto_product otorongo-shell loginwindow); WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd); LSD=$(oto_product otorongo-services lsd); OPEN=$(oto_product otorongo-services open)
VK=$(oto_product otorongo-windowserver oto-vkeyboard); VP=$(oto_product otorongo-windowserver oto-vpointer)
DOCK=${OTO_DOCK:-$(oto_product otorongo-shell Dock)}
FINDER_EXE=$(oto_product otorongo-shell Finder)
SCREEN_W=1024; SCREEN_H=768
for f in "$LW" "$WS" "$BS" "$LSD" "$OPEN" "$VK" "$VP" "$FINDER_EXE"; do
    [ -x "$f" ] || { echo "$SMOKE: not built: $f"; exit 1; }
done
# A short socket directory (about 100 bytes at most), on disk, not in /tmp (memory on the development box).
UIDN=$(id -u)
if [ -z "${OTO_SMOKE_DIR:-}" ]; then
    mkdir -p "/run/user/$UIDN/oto" 2>/dev/null && R=/run/user/$UIDN/oto/$SMOKE-$$ || R=/var/tmp/oto-$SMOKE-$$
else
    R=$OTO_SMOKE_DIR
fi
H=$R/home
export TMPDIR=${TMPDIR:-${XDG_CACHE_HOME:-$HOME/.cache}/otorongo-tmp}
mkdir -p "$TMPDIR"
rm -rf "$R"; mkdir -p "$H/.config" "$H/Desktop" "$R/agents"; chmod 700 "$R"
LOG=$R/lw.log
lw=

fail() { echo "$SMOKE: FAILED: $*"; echo "--- tail of $LOG (kept in $R)"; tail -${OTO_SMOKE_TAIL:-12} "$LOG" 2>/dev/null; stop_session; exit 1; }

stop_session() {
    [ -n "$lw" ] && { kill "$lw" 2>/dev/null; wait "$lw" 2>/dev/null; lw=; }
}
finish_ok() { stop_session; echo "$SMOKE: ok"; [ -n "${OTO_SMOKE_KEEP:-}" ] || rm -rf "${R:?}"; exit 0; }

# start_session: lsd by agent plist, the Finder from a bundle, the Dock if OTO_SMOKE_DOCK=1; waits for the Finder.
start_session() {
    FINDER=$(oto_app Finder "$R/Applications" make-finder-app.sh otorongo-shell) || { echo "$SMOKE: no Finder bundle"; exit 1; }
    APPDIRS=${OTO_SMOKE_APPDIRS:-$(oto_apps_dir "$R/Applications")}
    cat >"$R/agents/org.otorongo.lsd.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>org.otorongo.lsd</string>
<key>ProgramArguments</key><array><string>$LSD</string></array>
<key>MachServices</key><dict><key>com.otorongo.lsd</key><true/></dict></dict></plist>
PL
    dock_arg=
    [ "${OTO_SMOKE_DOCK:-0}" = 1 ] && dock_arg="--shell-service com.otorongo.Dock=$DOCK"
    # shellcheck disable=SC2086
    env -i HOME="$H" PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR="$R" TMPDIR="$TMPDIR" OTO_WS_TRACE=1 \
        OTO_FINDER_TRACE=1 OTO_DOCK_TRACE=1 OTO_APPLICATION_DIRS="$APPDIRS" ${OTO_SMOKE_ENV:-} \
        "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" \
        --shell-service "com.otorongo.Finder=$FINDER" $dock_arg >"$LOG" 2>&1 &
    lw=$!
    wait_log '^finder: ready' 20 || fail "the Finder never said ready"
    [ "${OTO_SMOKE_DOCK:-0}" = 1 ] && { wait_log '^dock: shelf ' 10 || fail "the Dock never drew its shelf"; }
    sleep 0.5
}

# wait_log REGEX SECONDS [FROM-LINE]: waits for a line of the log (from line FROM, default 1) matching REGEX.
wait_log() {
    n=0; max=$(($2 * 10))
    while [ $n -lt $max ]; do
        tail -n "+${3:-1}" "$LOG" 2>/dev/null | grep -Eq "$1" && return 0
        kill -0 "$lw" 2>/dev/null || return 1
        sleep 0.1; n=$((n + 1))
    done
    return 1
}
lines() { wc -l <"$LOG" | tr -d ' '; }
# The log's lines matching REGEX from line FROM on.
since() { tail -n "+$1" "$LOG" | grep -E "$2"; }

point() { env XDG_RUNTIME_DIR="$R" WAYLAND_DISPLAY="$R/otorongo/wayland-0" "$VP" $SCREEN_W $SCREEN_H >/dev/null 2>&1; }
keys() { env XDG_RUNTIME_DIR="$R" WAYLAND_DISPLAY="$R/otorongo/wayland-0" "$VK" >/dev/null 2>&1; }
click_at() { { sleep 0.3; printf 'm %s %s\np\nr\n' "$1" "$2"; sleep 0.4; } | point; }
# Open a folder in the Finder (a new window), as `open` does from a shell.
open_folder() { env XDG_RUNTIME_DIR="$R" "$OPEN" "$1" >/dev/null 2>&1; }
