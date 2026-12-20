#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# A session from a staged install (ADR-0008, Phase 7 S1): tools/stage-install.sh puts the builds into a DESTDIR as the ports
# will, and `otorongo-session` (the installed launcher) starts loginwindow with the components from libexec. The session
# must come up: the menu bar, the Dock with the Finder first, the Finder's desktop; lsd must find the installed
# applications in PREFIX/Applications.
#
#   tools/smoke/staged-session.sh [debug|release]
#   OTO_STAGED_PREFIX=DIR   run the session from an install that already exists under DIR (a ports stage: tools/ci/build-ports.sh -s)
#       instead of staging the builds; DIR is the PREFIX directory, for example $WRKDIR/stage/usr/local
#   OTO_STAGE_HIDE_BUILD=1 tools/smoke/staged-session.sh   also moves every Packages/*/.build away while the session
#       runs, so nothing can be read from the build tree (SwiftPM's resource accessor falls back to it). Only for a
#       private copy of the tree, such as the jail's: a killed run leaves the builds in $R/hidden.
set -u
CONFIG=${1:-debug}
WT=$(cd "$(dirname "$0")/../.." && pwd)
# A short directory (socket paths hold about 100 bytes), on disk: /run/user where there is one (Linux), else /var/tmp (FreeBSD).
if [ -n "${OTO_SMOKE_DIR:-}" ]; then R=$OTO_SMOKE_DIR
else mkdir -p "/run/user/$(id -u)/oto" 2>/dev/null && R=/run/user/$(id -u)/oto/staged || R=/var/tmp/oto-staged-$$; fi
H=$R/home
rm -rf "$R"; mkdir -p "$H/.config" "$H/Desktop" "$R/agents"; chmod 700 "$R"
export TMPDIR=${TMPDIR:-/var/tmp}
if [ -n "${OTO_STAGED_PREFIX:-}" ]; then
    PREFIX=$OTO_STAGED_PREFIX
else
    "$WT/tools/stage-install.sh" -c "$CONFIG" "$R/stage" >"$R/stage.out" 2>&1 || { cat "$R/stage.out"; exit 1; }
    PREFIX=$R/stage/usr/local
fi
sed "s|@PREFIX@|$PREFIX|g" "$WT/tools/install/org.otorongo.lsd.plist.in" >"$R/agents/org.otorongo.lsd.plist"
mkdir -p "$H/Desktop/Projects"

hidden=
if [ -n "${OTO_STAGE_HIDE_BUILD:-}" ]; then
    hidden=$R/hidden; mkdir -p "$hidden"
    for b in "$WT"/Packages/*/.build; do mv "$b" "$hidden/$(basename "$(dirname "$b")")"; done
fi
restore() {
    [ -n "$hidden" ] || return 0
    for b in "$hidden"/*; do mv "$b" "$WT/Packages/$(basename "$b")/.build"; done
    hidden=
}
trap restore EXIT INT TERM

# The port registers lib/otorongo with ldconfig; a stage that is not installed names it through LD_LIBRARY_PATH instead.
env -i HOME="$H" PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR="$R" TMPDIR="$TMPDIR" \
    LD_LIBRARY_PATH="$PREFIX/lib/otorongo" OTO_PREFIX="$PREFIX" OTO_AGENTS="$R/agents" OTO_AUTOLOGIN=1 OTO_HEADLESS=1 \
    OTO_MENUBAR_TRACE=1 OTO_DOCK_TRACE=1 OTO_FINDER_TRACE=1 OTO_APPLICATION_DIRS="$PREFIX/Applications" \
    "$PREFIX/bin/otorongo-session" >"$R/lw.log" 2>&1 &
LW=$!
sleep "${OTO_SMOKE_WAIT:-8}"
ok=1
check() { grep -qE "$1" "$R/lw.log" || { echo "FAIL: $2"; ok=0; }; }
check '^finder: ready' "the installed Finder never came up"
check '^menubar: titles Finder \| File \| Edit' "the menu bar never showed the Finder's menus"
check '^dock: tiles Finder' "the Dock never showed its tiles with the Finder first"
check '^finder: desktop ' "the Finder did not list its desktop"
kill "$LW" 2>/dev/null
n=0; while kill -0 "$LW" 2>/dev/null && [ $n -lt 50 ]; do sleep 0.2; n=$((n + 1)); done
kill -9 "$LW" 2>/dev/null
restore
if [ $ok = 1 ]; then rm -rf "$R"; echo "staged-session: ok"; exit 0; fi
echo "staged-session: failed (kept in $R)"; tail -15 "$R/lw.log"; exit 1
