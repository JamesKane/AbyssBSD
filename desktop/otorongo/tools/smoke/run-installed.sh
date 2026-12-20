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
# `timeout` (OTO_SMOKE_TIMEOUT seconds, default 300). Exit status: 0 when none failed.
set -u
HERE=$(cd "$(dirname "$0")/../.." && pwd)
OUT=${TMPDIR:-/var/tmp}/oto-smoke-results
[ "${1:-}" != -o ] || { OUT=$2; shift 2; }
OTO_PREFIX=${OTO_PREFIX:-/usr/local}; export OTO_PREFIX
[ $# -gt 0 ] || set -- session staged-session services greeter lock lock-trigger dockbounce dockhide effects finder-watch \
    hotcorner activitymonitor systempreferences terminal terminal-session textedit-files samples \
    xwayland xwayland-qt gtkchooser gtktheme
mkdir -p "$OUT"
fail=0
for name in "$@"; do
    script=$HERE/tools/smoke/$name.sh
    [ -f "$script" ] || { echo "$name: no such smoke"; fail=1; continue; }
    start=$(date +%s)
    if [ "$name" = staged-session ]; then
        env OTO_STAGED_PREFIX="$OTO_PREFIX" timeout "${OTO_SMOKE_TIMEOUT:-300}" sh "$script" release >"$OUT/$name.log" 2>&1
    else
        timeout "${OTO_SMOKE_TIMEOUT:-300}" sh "$script" >"$OUT/$name.log" 2>&1
    fi
    rc=$?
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
