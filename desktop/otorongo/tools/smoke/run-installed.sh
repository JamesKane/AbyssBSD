#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Run the smokes against the INSTALLED system (the packages, nothing from a .build directory), one after the other, and
# print one line each: pass, FAIL, or skipped (the smoke says so), with how long it took. Logs go to OUT/NAME.log.
#
#   tools/smoke/run-installed.sh [-o OUT] [NAME...]       run as the user the session would run as, not as root
#   default NAMEs: the session smokes, then the foreign-application smokes
#
# OTO_PREFIX (default /usr/local) names the install; OTO_SMOKE_TOOLS the helpers (install-helpers.sh). Each smoke gets
# a watchdog (OTO_SMOKE_TIMEOUT seconds, default 300; not timeout(1): on FreeBSD it waits for every process the smoke
# left behind). Programs of the install that outlive their smoke are reported ("left running") and stopped. Exit status:
# 0 when none failed.
set -u
HERE=$(cd "$(dirname "$0")/../.." && pwd)
OUT=${TMPDIR:-/var/tmp}/oto-smoke-results
[ "${1:-}" != -o ] || { OUT=$2; shift 2; }
OTO_PREFIX=${OTO_PREFIX:-/usr/local}; export OTO_PREFIX
[ $# -gt 0 ] || set -- session staged-session services greeter lock lock-trigger dockbounce dockhide effects finder-watch \
    hotcorner activitymonitor systempreferences systemprofiler terminal terminal-session textedit-files samples \
    xwayland xwayland-qt gtkchooser gtktheme
mkdir -p "$OUT"
fail=0
for name in "$@"; do
    script=$HERE/tools/smoke/$name.sh
    [ -f "$script" ] || { echo "$name: no such smoke"; fail=1; continue; }
    start=$(date +%s)
    # Daemons of the install that were already running (seatd, as rc started it) are not the smoke's to stop.
    before=$(pgrep -u "$(id -u)" -f "^$OTO_PREFIX/(bin|libexec|Applications)/" 2>/dev/null | tr '\n' ' ')
    if [ "$name" = staged-session ]; then
        env OTO_STAGED_PREFIX="$OTO_PREFIX" sh "$script" release >"$OUT/$name.log" 2>&1 &
    else
        sh "$script" >"$OUT/$name.log" 2>&1 &
    fi
    pid=$!
    ( sleep "${OTO_SMOKE_TIMEOUT:-300}"; kill "$pid"; sleep 5; kill -9 "$pid" ) >/dev/null 2>&1 &
    dog=$!
    wait "$pid"; rc=$?
    pkill -P "$dog" 2>/dev/null; kill "$dog" 2>/dev/null; wait "$dog" 2>/dev/null
    left=
    for p in $(pgrep -u "$(id -u)" -f "^$OTO_PREFIX/(bin|libexec|Applications)/" 2>/dev/null); do
        case " $before " in *" $p "*) ;; *) left="$left $p" ;; esac
    done
    if [ -n "$left" ]; then
        echo "$name: left running: $(ps -o pid=,args= -p "$(echo "$left" | tr ' ' ',' | sed 's/,$//')" | cut -c1-100 | tr '\n' ';')"
        kill $left 2>/dev/null; sleep 1; kill -9 $left 2>/dev/null
    fi
    secs=$(($(date +%s) - start))
    if [ $rc = 0 ] && grep -qi 'skipped' "$OUT/$name.log"; then
        echo "$name: skipped (${secs}s): $(grep -i skipped "$OUT/$name.log" | head -1)"
    elif [ $rc = 0 ]; then
        echo "$name: pass (${secs}s)"
    else
        echo "$name: FAIL rc=$rc (${secs}s): $(tail -1 "$OUT/$name.log")"; fail=1
    fi
done
exit $fail
