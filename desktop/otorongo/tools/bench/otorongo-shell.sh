#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# C6, "any shell response the user waits on shows within 2 frames", for
# opening a menu (PHASE4 S2.8). The real menu bar, SystemUIServer, in a real
# session (loginwindow, headless at 60 Hz) under C2's hostile load: the
# system menu is opened and closed with the virtual pointer, and the
# WindowServer times each press to the flip showing the menu's first content
# (Stage.expectReply, armed when a bar's popup first commits).
#
# Gated: every press sent gives a sample; their 99th percentile (nearest
# rank: with fewer than 100 samples, the worst) is at most 2 frames; and the
# 99th percentile in milliseconds is within 2 sigma of this host's runs
# (gate.sh). Run by `tools/dev bench`, after the WindowServer's, whose release
# build it needs. At most 6 s.
#
#   tools/bench/otorongo-shell.sh BUILD_DIR
set -u

B=${1:?usage: otorongo-shell.sh BUILD_DIR}
GATE_ROOT=$(cd "$(dirname "$0")/../.." && pwd)
. "$GATE_ROOT/tools/bench/gate.sh"
WSB=$GATE_ROOT/Packages/otorongo-windowserver/.build/release
WS=$WSB/WindowServer
CAP=6
OPENS=14
failed=0
note() { printf '%s\n' "$*"; }
for need in "$WS" "$WSB/oto-vpointer" "$WSB/oto-adversary" "$WSB/oto-present" "$B/loginwindow" "$B/SystemUIServer"; do
    [ -x "$need" ] || { note "C6: $need is not built (bench otorongo-windowserver first)"; exit 1; }
done
figures=$(mktemp "${TMPDIR:-/tmp}/oto-fig.XXXXXX") || exit 1

c6() {
    # Short: Unix socket paths are limited to about 108 bytes.
    dir=$(mktemp -d /tmp/oto-c6.XXXXXX) || return 1
    mkdir "$dir/home"
    # loginwindow is the WindowServer's parent, as its privileged socket
    # needs; this passes it the bench's flags and keeps its report.
    cat >"$dir/ws.sh" <<EOF
#!/bin/sh
exec "$WS" "\$@" --hz 60 --warmup 45 --frames 210 >"$dir/ws.out" 2>"$dir/ws.err"
EOF
    chmod +x "$dir/ws.sh"
    pids=""
    # Not the extras: only what the bar needs to open its own menu.
    env -i HOME="$dir/home" PATH=/usr/bin:/bin XDG_RUNTIME_DIR="$dir" OTO_MENUBAR_TRACE=1 OTO_MENUBAR_EXTRAS= \
        "$B/loginwindow" --autologin --headless --windowserver "$dir/ws.sh" --no-bootstrapd \
        --shell "$B/SystemUIServer" >"$dir/lw.log" 2>&1 &
    lw=$!
    i=0
    while [ $i -lt 60 ] && ! grep -q "^menubar: ready" "$dir/lw.log"; do sleep 0.05; i=$((i + 1)); done
    bad=0
    if ! grep -q "^menubar: ready" "$dir/lw.log"; then
        note "   C6: the bar never became ready"; sed 's/^/   /' "$dir/lw.log"; bad=1
    else
        export WAYLAND_DISPLAY="$dir/otorongo/wayland-0" XDG_RUNTIME_DIR="$dir"
        for _ in 1 2 3 4 5 6; do "$WSB/oto-adversary" flood >/dev/null 2>&1 & pids="$pids $!"; done
        for m in hard zombie deaf churn; do "$WSB/oto-adversary" "$m" >/dev/null 2>&1 & pids="$pids $!"; done
        "$WSB/oto-present" 600 >/dev/null 2>&1 & pids="$pids $!"
        # Past the warm-up, then open the system menu (at the bar's left end)
        # and close it again.
        {
            sleep 0.9
            n=0
            while [ $n -lt $OPENS ]; do
                printf 'm 27 10\np\nr\n'; sleep 0.09
                printf 'p\nr\n'; sleep 0.06
                n=$((n + 1))
            done
            sleep 0.3
        } | "$WSB/oto-vpointer" 1024 768 >/dev/null 2>&1
    fi
    # The WindowServer ends after its frames, and the session with it.
    i=0
    while [ $i -lt 60 ] && kill -0 "$lw" 2>/dev/null; do sleep 0.05; i=$((i + 1)); done
    kill -TERM "$lw" 2>/dev/null
    for p in $pids; do kill "$p" 2>/dev/null; done
    wait 2>/dev/null

    if [ $bad -eq 0 ]; then
        sed 's/^/   /' "$dir/ws.out"
        grep DBG "$dir/ws.err" | head -60 | sed 's/^/   /'
        opened=$(grep -c "^menubar: open 0$" "$dir/lw.log")
        replies=$(sed -n 's/^ *menu replies *\([0-9]*\)$/\1/p' "$dir/ws.out")
        frames=$(sed -n 's/^ *menu reply p99 *\([0-9]*\) frames$/\1/p' "$dir/ws.out")
        ms=$(sed -n 's/^ *menu reply p99 ms *\([0-9.]*\)$/\1/p' "$dir/ws.out")
        commits=$(sed -n 's/^ *client commits *\([0-9]*\).*/\1/p' "$dir/ws.out")
        note "   menus sent        $OPENS, opened by the bar $opened"
        if [ -z "$replies" ] || [ -z "$frames" ] || [ -z "$ms" ]; then
            note "   C6: no menu replies were timed"; sed 's/^/   /' "$dir/ws.err"; bad=1
        else
            [ "$opened" -eq $OPENS ] || { note "   C6: the bar opened $opened of $OPENS menus"; bad=1; }
            [ "$replies" -eq $OPENS ] || { note "   C6: $replies of $OPENS menus were timed"; bad=1; }
            [ "$frames" -le 2 ] || { note "   C6: p99 is $frames frames (at most 2)"; bad=1; }
            echo "C6.menu-p99-ms $ms 5%" >>"$figures"
        fi
        if [ -z "$commits" ] || [ "$commits" -lt 1000 ]; then
            note "   C6: only ${commits:-no} client commits arrived (the load did not)"; bad=1
        fi
    fi
    rm -rf "$dir"
    return $bad
}

# One run, timed; over 2 sigma runs it once more.
once() {
    : >"$figures"
    t0=$(date +%s)
    c6 || { note "   C6: FAIL"; return 1; }
    t1=$(date +%s)
    [ $((t1 - t0)) -le $CAP ] || { note "   C6: FAIL (took $((t1 - t0)) s, over its ${CAP} s budget)"; return 1; }
    note "   C6: within its limits ($((t1 - t0)) s)"
}

note "== C6 menu open"
if once; then
    if ! gate_figures "$figures"; then
        note "   C6: over 2 sigma; running it once more"
        if once; then gate_figures "$figures" || { note "   C6: FAIL (over 2 sigma twice)"; failed=1; }
        else failed=1; fi
    fi
else
    failed=1
fi
rm -f "$figures"
[ $failed -eq 0 ] && note "   C6: ok"
exit $failed
