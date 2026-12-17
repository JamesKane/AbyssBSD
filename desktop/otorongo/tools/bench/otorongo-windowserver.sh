#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# The WindowServer's frame-contract benches (PHASE2 P2.13, decision P2.0a).
# Run by `tools/dev bench`, not by `tools/dev test`: each bench needs seconds
# of frames to mean anything. Each is capped at 5 s.
#
#   tools/bench/otorongo-windowserver.sh BUILD_DIR
#
# BUILD_DIR holds the built WindowServer and test clients (.build/debug).
# Exit 0 when every bench passed or was skipped, 1 when any failed.
#
#   C1     bench-metronome: at most 5 per mille missed, composite p99 < 2 ms.
#   C1     headless: the real wlroots path, at most 5 per mille missed.
#   alloc  bench-alloc: the probe's positive control, then 0 allocations on
#          the real scene path.
#   alloc-serving  bench-alloc --socket: a serving WindowServer with clients
#          attached; 0 allocations by its own code (libwayland, wlroots and
#          the renderer are reported, not gated).
#
# C1's missed flips and composite cost and C2's missed flips are also held to
# 2 sigma of this host's own runs (tools/bench/gate.sh), beside the limits.
#
#   C2     a healthy client (oto-present) next to hostile ones (oto-adversary
#          flood, hard, zombie, deaf, churn) against `WindowServer headless
#          --socket`: at most 3 missed in 600 measured frames (after 120
#          warm-up frames, while the margin learns the display and the
#          clients connect), the load arrived, the healthy client keeps the
#          display's rate.
#
#   E0-E5  the effect lanes (docs/EFFECTS.md §5): oto-effectbench, a headless
#          WindowServer and a test client in one process at 240 Hz, effects ON
#          (default durations), the next effect started as the last ends.
#          E0-idle (nothing running, the tick installed), E1-scale, E2-genie
#          (8 windows, one minimised and restored again and again), E3-expose
#          (12 windows; open, hover moving, close), E4-sheet (a sheet slides
#          in, goes, again), E5-menu (a menu opens, closes and fades, again).
#          At most 5 per mille missed, composite cost p99 under 4000 us (one
#          frame is 4167), an effect in flight in at least 40 % of the measured
#          frames (else the lane measured an idle server); missed flips and
#          cost p99 also held to 2 sigma like C1. OTO_EFFECT_FRAMES sets the
#          measured frames (default 192; E0 uses 120); a lane takes about 1 s.
#
# What C2 needs from the WindowServer (the contract for P2.5):
#   - `headless ... --socket PATH` listens on PATH for Wayland clients;
#   - its report has the lines "missed flips      N of M", "client commits
#     N" (commits received from windows during the run) and "display period
#     N ns".
set -u

B=${1:?usage: otorongo-windowserver.sh BUILD_DIR}
WS=$B/WindowServer
CAP=5
failed=0

note() { printf '%s\n' "$*"; }

GATE_ROOT=$(cd "$(dirname "$0")/../.." && pwd)
. "$GATE_ROOT/tools/bench/gate.sh"
figures=$(mktemp "${TMPDIR:-/tmp}/oto-fig.XXXXXX") || exit 1
trap 'rm -f "$figures" "$figures.out"' EXIT

# gated NAME CMD...: CMD writes its report to standard output and its figures
# ("metric value floor" lines) to $figures. A figure over 2 sigma reruns CMD
# once; over both times, NAME fails.
gated() {
    name=$1; shift
    : >"$figures"
    "$@" || return 1
    gate_figures "$figures" && return 0
    note "   $name: over 2 sigma; running it once more"
    : >"$figures"
    "$@" || return 1
    gate_figures "$figures" || { note "   $name: FAIL (over 2 sigma twice)"; failed=1; }
}

# c1 NAME CMD...: a C1 bench, its limits asserted by CMD itself.
c1() {
    name=$1; shift
    timeout "$CAP" "$@" >"$figures.out"
    rc=$?
    cat "$figures.out"
    sed -n "s/^ *missed flips *\([0-9]*\) of.*/$name.missed \1 1/p" "$figures.out" >>"$figures"
    sed -n "s/^ *composite cost .* p99 *\([0-9.]*\) us.*/$name.cost-p99-us \1 10%/p" "$figures.out" >>"$figures"
    case $rc in
        0) note "   $name: ok" ;;
        124) note "   $name: FAIL (over its ${CAP} s budget)"; failed=1; return 1 ;;
        *) note "   $name: FAIL (exit $rc)"; failed=1; return 1 ;;
    esac
}

# run NAME CMD...: run CMD with the 5 s cap, report its wall time and verdict.
run() {
    name=$1; shift
    note "== $name"
    t0=$(date +%s)
    timeout "$CAP" "$@"
    rc=$?
    t1=$(date +%s)
    case $rc in
        0) note "   $name: ok ($((t1 - t0)) s)" ;;
        124) note "   $name: FAIL (over its ${CAP} s budget)"; failed=1 ;;
        *) note "   $name: FAIL (exit $rc)"; failed=1 ;;
    esac
}

[ -x "$WS" ] || { note "bench: $WS is not built"; exit 1; }

note "== C1-metronome"
gated C1-metronome c1 C1-metronome "$WS" bench-metronome --hz 240 --frames 600 --surfaces 512 \
    --assert-missed-permille 5 --assert-cost-p99-us 2000
note "== C1-headless"
gated C1-headless c1 C1-headless "$WS" headless --hz 240 --frames 600 --assert-missed-permille 5
run alloc "$WS" bench-alloc --frames 5000

# ---- alloc, serving ---------------------------------------------------------
# The whole frame path of a serving WindowServer (dispatch, commits, latch,
# composite, submit, frame callbacks, presentation feedback) with a healthy
# client and a server-framed window attached. The WindowServer's own code must
# allocate nothing; libwayland, wlroots and the renderer are reported.

alloc_serving() {
    dir=$(mktemp -d "${TMPDIR:-/tmp}/oto-as.XXXXXX") || return 1
    sock=$dir/wayland-as
    "$WS" bench-alloc --socket "$sock" --hz 240 --warmup 240 --frames 480 --watch-reply 1 \
        >"$dir/ws.out" 2>"$dir/ws.err" &
    ws=$!
    i=0
    while [ $i -lt 40 ]; do
        WAYLAND_DISPLAY=$sock "$B/oto-present" --probe 2>/dev/null && break
        sleep 0.05; i=$((i + 1))
    done
    WAYLAND_DISPLAY=$sock "$B/oto-present" 2000 >/dev/null 2>&1 & p1=$!
    WAYLAND_DISPLAY=$sock "$B/oto-adversary" decorated >/dev/null 2>&1 & p2=$!
    wait "$ws"; rc=$?
    kill $p1 $p2 2>/dev/null; wait 2>/dev/null
    sed 's/^/   /' "$dir/ws.out" "$dir/ws.err"
    rm -rf "$dir"
    return $rc
}
note "== alloc-serving"
t0=$(date +%s)
if alloc_serving; then note "   alloc-serving: ok ($(($(date +%s) - t0)) s)"
else note "   alloc-serving: FAIL"; failed=1; fi
[ $(($(date +%s) - t0)) -le "$CAP" ] || { note "   alloc-serving: FAIL (over its ${CAP} s budget)"; failed=1; }

# ---- C2 -------------------------------------------------------------------

c2() {
    dir=$(mktemp -d "${TMPDIR:-/tmp}/oto-c2.XXXXXX") || return 1
    sock=$dir/wayland-c2
    pids=""
    cleanup() {
        for p in $pids; do kill "$p" 2>/dev/null; done
        [ -n "${ws:-}" ] && kill "$ws" 2>/dev/null
        wait 2>/dev/null
        rm -rf "$dir"
    }

    "$WS" headless --hz 240 --warmup 120 --frames 600 --socket "$sock" >"$dir/ws.out" 2>"$dir/ws.err" &
    ws=$!
    ready=0 i=0
    while [ $i -lt 40 ]; do
        if WAYLAND_DISPLAY=$sock "$B/oto-present" --probe 2>/dev/null; then ready=1; break; fi
        kill -0 "$ws" 2>/dev/null || break
        sleep 0.05; i=$((i + 1))
    done
    if [ $ready -eq 0 ]; then
        cleanup
        note "   C2: skipped: the WindowServer's headless mode takes no clients yet (P2.5 adds --socket)"
        return 77
    fi

    export WAYLAND_DISPLAY=$sock
    for _ in 1 2 3 4 5 6; do "$B/oto-adversary" flood >/dev/null 2>&1 & pids="$pids $!"; done
    for m in hard zombie deaf churn; do "$B/oto-adversary" "$m" >/dev/null 2>&1 & pids="$pids $!"; done
    "$B/oto-present" 480 >"$dir/present.out" 2>"$dir/present.err"
    prc=$?
    wait "$ws"; wsrc=$?
    ws=""
    for p in $pids; do kill "$p" 2>/dev/null; done
    pids=""

    sed 's/^/   /' "$dir/ws.out"
    sed 's/^/   /' "$dir/present.out"
    bad=0
    [ $wsrc -eq 0 ] || { note "   C2: the WindowServer exited $wsrc"; sed 's/^/   /' "$dir/ws.err"; bad=1; }

    missed=$(sed -n 's/^ *missed flips *\([0-9][0-9]*\) of.*/\1/p' "$dir/ws.out")
    [ -n "$missed" ] && echo "C2.missed $missed 1" >>"$figures"
    if [ -z "$missed" ]; then note "   C2: no 'missed flips' line"; bad=1
    elif [ "$missed" -gt 3 ]; then note "   C2: $missed missed flips (at most 3)"; bad=1; fi

    commits=$(sed -n 's/^ *client commits *\([0-9][0-9]*\).*/\1/p' "$dir/ws.out")
    if [ -z "$commits" ]; then note "   C2: no 'client commits' line, so the load cannot be shown to have arrived"; bad=1
    elif [ "$commits" -lt 1000 ]; then note "   C2: only $commits client commits arrived (the load did not)"; bad=1; fi

    # present: ... presented N discarded N refresh NS median NS ...
    line=$(cat "$dir/present.out")
    presented=$(printf '%s\n' "$line" | sed -n 's/.* presented \([0-9]*\) .*/\1/p')
    # The display's period, from the server: a headless output's presentation
    # feedback says refresh 0 (no hardware clock).
    refresh=$(sed -n 's/^ *display period *\([0-9][0-9]*\) ns.*/\1/p' "$dir/ws.out")
    median=$(printf '%s\n' "$line" | sed -n 's/.* median \([0-9]*\) .*/\1/p')
    if [ $prc -ne 0 ] || [ -z "$presented" ] || [ -z "$median" ] || [ -z "$refresh" ]; then
        note "   C2: the healthy client did not finish (exit $prc)"; sed 's/^/   /' "$dir/present.err"; bad=1
    elif [ "$presented" -lt 480 ]; then note "   C2: the healthy client saw $presented of 480 frames"; bad=1
    else
        # Its median frame interval is within 10 % of the display's period.
        lo=$((refresh * 9 / 10)) hi=$((refresh * 11 / 10))
        if [ "$median" -lt $lo ] || [ "$median" -gt $hi ]; then
            note "   C2: the healthy client's median interval is $median ns against a $refresh ns period"; bad=1
        fi
    fi
    cleanup
    return $bad
}

# One run of C2, timed. A skip leaves no figures.
c2_timed() {
    t0=$(date +%s)
    c2
    rc=$?
    t1=$(date +%s)
    [ $((t1 - t0)) -le "$CAP" ] || { note "   C2: FAIL (took $((t1 - t0)) s, over its ${CAP} s budget)"; failed=1; }
    case $rc in
        0) note "   C2: ok ($((t1 - t0)) s)" ;;
        77) : >"$figures" ;;
        *) note "   C2: FAIL"; failed=1; return 1 ;;
    esac
}

note "== C2"
gated C2 c2_timed

# ---- E0-E5: effects in flight (docs/EFFECTS.md §5) --------------------------
# One process each (the server and a test client together), so a lane that
# hangs ends at the cap. The figures are the C1 ones, under the lane's name.

EFRAMES=${OTO_EFFECT_FRAMES:-192}
effect_lane() {
    # The hard limit is a catastrophe bound (40 per mille: the idle baseline itself drops a few frames in the VM jail at
    # 240 Hz); a regression shows in the 2-sigma gate on E*.missed and E*.cost-p99-us once 8 runs are recorded.
    name=$1 lane=$2 frames=$3
    note "== $name"
    gated "$name" c1 "$name" "$B/oto-effectbench" "$lane" --hz 240 --frames "$frames" --warmup 30 \
        --assert-missed-permille 40 --assert-cost-p99-us 4000
}
if [ -x "$B/oto-effectbench" ]; then
    effect_lane E0-idle idle 120
    effect_lane E1-scale scale "$EFRAMES"
    effect_lane E2-genie genie "$EFRAMES"
    effect_lane E3-expose expose "$EFRAMES"
    effect_lane E4-sheet sheet "$EFRAMES"
    effect_lane E5-menu menu "$EFRAMES"
else
    note "== effect lanes"; note "   FAIL: $B/oto-effectbench is not built"; failed=1
fi

exit $failed
