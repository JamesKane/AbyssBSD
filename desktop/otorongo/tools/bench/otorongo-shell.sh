#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# bench-needs: otorongo-services
#
# C6, "any shell response the user waits on shows within 2 frames", for
# opening a menu (PHASE4 S2.8), and for the Dock answering ⌘-Tab and
# magnifying under the pointer (S3.8).
#
# For the menu, the real menu bar, SystemUIServer, in a real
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
# For the Dock, a second session: the real Dock with magnification on, lsd,
# and two applications presenting, under the same hostile load. ⌘ is held and
# Tab pressed (then Esc, so nothing is activated); then the pointer crosses
# the tiles. The WindowServer times each Tab, and each motion over the Dock,
# to the flip showing what the Dock next draws (a reply wait of its own kind).
# Gated as the menu is, each kind apart. At most 8 s. That the next thing the
# Dock draws is its answer rests on its drawing nothing unasked: the load
# clients have no windows, so the Dock's tiles don't change under them. Shown
# by delaying the Dock's answers in a trial run, the fastest reply rose with
# the delay.
#
#   tools/bench/otorongo-shell.sh BUILD_DIR
set -u

B=${1:?usage: otorongo-shell.sh BUILD_DIR}
GATE_ROOT=$(cd "$(dirname "$0")/../.." && pwd)
. "$GATE_ROOT/tools/bench/gate.sh"
WSB=$GATE_ROOT/Packages/otorongo-windowserver/.build/release
WS=$WSB/WindowServer
SVB=$GATE_ROOT/Packages/otorongo-services/.build/release
CAP=6
OPENS=14
DOCK_CAP=8
TABS=12
MOVES=20
failed=0
note() { printf '%s\n' "$*"; }
for need in "$WS" "$WSB/oto-vpointer" "$WSB/oto-vkeyboard" "$WSB/oto-adversary" "$WSB/oto-present" \
    "$B/loginwindow" "$B/SystemUIServer" "$B/Dock" "$SVB/bootstrapd" "$SVB/lsd"; do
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

# judge KIND NAME SENT FIGURE: gate the WindowServer's replies of one kind
# (its report is in $dir/ws.out). Sets bad.
judge() {
    replies=$(sed -n "s/^ *$1 replies *\([0-9]*\)\$/\1/p" "$dir/ws.out")
    frames=$(sed -n "s/^ *$1 reply p99 *\([0-9]*\) frames\$/\1/p" "$dir/ws.out")
    ms=$(sed -n "s/^ *$1 reply p99 ms *\([0-9.]*\)\$/\1/p" "$dir/ws.out")
    if [ -z "$replies" ] || [ -z "$frames" ] || [ -z "$ms" ]; then
        note "   C6: no $2 replies were timed"; sed 's/^/   /' "$dir/ws.err"; bad=1
        return
    fi
    [ "$replies" -eq "$3" ] || { note "   C6: $replies of $3 $2 replies were timed"; bad=1; }
    [ "$frames" -le 2 ] || { note "   C6: $2 p99 is $frames frames (at most 2)"; bad=1; }
    echo "$4 $ms 5%" >>"$figures"
}

c6_dock() {
    dir=$(mktemp -d /tmp/oto-c6.XXXXXX) || return 1
    mkdir -p "$dir/home/.config"
    cat >"$dir/home/.config/org.otorongo.dock.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>magnification</key><true/></dict></plist>
EOF
    cat >"$dir/ws.sh" <<EOF
#!/bin/sh
exec "$WS" "\$@" --hz 60 --warmup 90 --frames 270 >"$dir/ws.out" 2>"$dir/ws.err"
EOF
    chmod +x "$dir/ws.sh"
    pids=""
    env -i HOME="$dir/home" PATH=/usr/bin:/bin XDG_RUNTIME_DIR="$dir" OTO_DOCK_TRACE=1 \
        "$B/loginwindow" --autologin --headless --windowserver "$dir/ws.sh" --bootstrapd "$SVB/bootstrapd" \
        --service "com.otorongo.lsd=$SVB/lsd" --shell-service "com.otorongo.Dock=$B/Dock" >"$dir/lw.log" 2>&1 &
    lw=$!
    i=0
    while [ $i -lt 60 ] && ! grep -q "^dock: ready" "$dir/lw.log"; do sleep 0.05; i=$((i + 1)); done
    bad=0
    if ! grep -q "^dock: ready" "$dir/lw.log"; then
        note "   C6: the Dock never became ready"; sed 's/^/   /' "$dir/lw.log"; bad=1
    else
        export WAYLAND_DISPLAY="$dir/otorongo/wayland-0" XDG_RUNTIME_DIR="$dir"
        # Two applications to switch between.
        for _ in 1 2; do "$WSB/oto-present" 600 >/dev/null 2>&1 & pids="$pids $!"; done
        for _ in 1 2 3 4 5 6; do "$WSB/oto-adversary" flood >/dev/null 2>&1 & pids="$pids $!"; done
        for m in hard zombie deaf churn; do "$WSB/oto-adversary" "$m" >/dev/null 2>&1 & pids="$pids $!"; done
        # Past the warm-up, in which the Dock draws its tiles.
        sleep 1.4
        shelf=$(grep '^dock: shelf ' "$dir/lw.log" | tail -1)
        tiles=$(echo "$shelf" | awk '{ print NF - 4 }')
        if [ "${tiles:-0}" -lt 3 ]; then
            note "   C6: the Dock shows ${tiles:-no} tiles, not two applications and the Trash"
            sed 's/^/   /' "$dir/lw.log"; bad=1
        else
            # ⌘ held, Tab by Tab, and Esc to leave things as they are.
            {
                sleep 0.2; echo "h 64"
                n=0
                while [ $n -lt $TABS ]; do echo "k 15"; sleep 0.07; n=$((n + 1)); done
                echo "k 1"; echo "h 0"; sleep 0.1
            } | "$WSB/oto-vkeyboard" >/dev/null 2>&1
            # Across the resting shelf, first tile to last, a new place each
            # time and at least 3 frames apart; then off the Dock.
            {
                echo "$shelf" | awk -v n=$MOVES '{
                    left = int((1024 - $3) / 2); first = $5; last = $NF
                    for (i = 0; i < n; i++) printf "%d\n", left + first + (last - first) * i / (n - 1) }' |
                    while read -r x; do printf 'm %s 735\n' "$x"; sleep 0.07; done
                printf 'm 512 300\n'; sleep 0.2
            } | "$WSB/oto-vpointer" 1024 768 >/dev/null 2>&1
        fi
    fi
    i=0
    while [ $i -lt 100 ] && kill -0 "$lw" 2>/dev/null; do sleep 0.05; i=$((i + 1)); done
    kill -TERM "$lw" 2>/dev/null
    for p in $pids; do kill "$p" 2>/dev/null; done
    wait 2>/dev/null

    if [ $bad -eq 0 ]; then
        sed 's/^/   /' "$dir/ws.out"
        commits=$(sed -n 's/^ *client commits *\([0-9]*\).*/\1/p' "$dir/ws.out")
        note "   Tabs sent         $TABS"
        note "   motions sent      $MOVES"
        judge switch "⌘-Tab" $TABS C6.switch-p99-ms
        judge pointer "magnification" $MOVES C6.pointer-p99-ms
        grep -qx "dock: magnified" "$dir/lw.log" || { note "   C6: the Dock never magnified"; bad=1; }
        if [ -z "$commits" ] || [ "$commits" -lt 1000 ]; then
            note "   C6: only ${commits:-no} client commits arrived (the load did not)"; bad=1
        fi
    fi
    rm -rf "$dir"
    return $bad
}

# once SESSION CAP: one run, timed.
once() {
    : >"$figures"
    t0=$(date +%s)
    "$1" || { note "   C6: FAIL"; return 1; }
    t1=$(date +%s)
    [ $((t1 - t0)) -le "$2" ] || { note "   C6: FAIL (took $((t1 - t0)) s, over its $2 s budget)"; return 1; }
    note "   C6: within its limits ($((t1 - t0)) s)"
}

# gated SESSION CAP: run it; over 2 sigma runs it once more.
gated() {
    if once "$@"; then
        if ! gate_figures "$figures"; then
            note "   C6: over 2 sigma; running it once more"
            if once "$@"; then gate_figures "$figures" || { note "   C6: FAIL (over 2 sigma twice)"; failed=1; }
            else failed=1; fi
        fi
    else
        failed=1
    fi
}

note "== C6 menu open"
gated c6 $CAP
note "== C6 the Dock: ⌘-Tab and magnification"
gated c6_dock $DOCK_CAP
rm -f "$figures"
[ $failed -eq 0 ] && note "   C6: ok"
exit $failed
