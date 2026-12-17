#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 checklist rows 10 and 11, in a real (headless) session with the Dock, effects ON (OTO_REDUCE_EFFECTS is
# removed from the environment; the durations are the defaults, docs/EFFECTS.md). Two Finder windows are opened
# and the WindowServer's trace (OTO_WS_TRACE=1, a millisecond clock) is read:
#   row 10  a click on a window's minimise light: "minimised ID on", the scale effect starts and ends no sooner
#           than 150 ms later (250 ms is its duration; reduce-effects would give none), and the window is a
#           minimised tile in the Dock; a click on that tile restores it: "minimised ID off" and the scale effect
#           again (the effect, not a jump).
#   row 11  F9: "expose: 2 window(s)" with a slot for each; a click on the slot of the window behind picks it
#           ("expose pick ID"); F9 then Esc goes back ("expose close").
# No pixels are compared: the frame itself is the effects tests' and `oto-livescene`'s.
#
#   tools/smoke/effects.sh [tree]   (build otorongo-shell, -windowserver and -services first)
SMOKE=effects
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-realsession.sh"
OTO_SMOKE_DOCK=1
unset OTO_REDUCE_EFFECTS OTO_MINIMIZE_EFFECT
mkdir -p "$H/Desktop/Alpha" "$H/Desktop/Beta"
start_session
open_folder "$H/Desktop/Alpha"; wait_log '^finder: lists Alpha' 10 || fail "no Alpha window"
open_folder "$H/Desktop/Beta";  wait_log '^finder: lists Beta' 10 || fail "no Beta window"
wait_log 'WindowServer: trace [0-9]+ mapped [0-9]+ .*title=Beta' 5 || fail "the WindowServer never traced Beta mapping"
sleep 1
# "mapped ID app=N rect X Y W H title=T" -> the id and the frame's top-left.
mapped() { grep -E "WindowServer: trace [0-9]+ mapped [0-9]+ .* title=$1\$" "$LOG" | tail -1; }
field() { echo "$1" | sed -E "s/.* mapped ([0-9]+) app=[0-9]+ rect (-?[0-9]+) (-?[0-9]+) ([0-9]+) ([0-9]+) title=.*/\\$2/"; }
ms() { echo "$1" | sed -E 's/^WindowServer: trace ([0-9]+) .*/\1/'; }
A=$(mapped Alpha); B=$(mapped Beta)
[ -n "$A" ] && [ -n "$B" ] || fail "the windows' placement was not traced"
AID=$(field "$A" 1); BID=$(field "$B" 1)
# --- row 10: minimise Beta (the front one) by its light: the frame's minimise box is 30..45 by 3..18.
BX=$(field "$B" 2); BY=$(field "$B" 3)
from=$(($(lines) + 1))
click_at $((BX + 38)) $((BY + 11))
wait_log "WindowServer: trace [0-9]+ minimised $BID on" 5 "$from" || fail "the minimise light did not minimise Beta"
wait_log "WindowServer: trace [0-9]+ effect done scale $BID" 5 "$from" || fail "no scale effect ended for Beta"
s=$(ms "$(since "$from" "effect start scale $BID" | head -1)"); e=$(ms "$(since "$from" "effect done scale $BID" | head -1)")
[ -n "$s" ] && [ -n "$e" ] || fail "no scale effect for the minimise"
[ $((e - s)) -ge 150 ] || fail "the minimise took $((e - s)) ms: not the scale effect"
echo "minimise: scale effect $((e - s)) ms"
wait_log '^dock: tiles .*\[Beta\]' 5 "$from" || fail "the Dock has no minimised tile for Beta"
# --- restore from its tile: the tile's place from the Dock's own list, its x from the shelf line.
place=$(grep '^dock: tiles ' "$LOG" | tail -1 | sed 's/^dock: tiles //' |
    awk -F' [|] ' '{ for (i = 1; i <= NF; i++) if (substr($i, 1, 1) == "[") { print i - 1; exit } }')
[ -n "$place" ] || fail "no minimised tile in the Dock's list"
shelf=$(grep '^dock: shelf ' "$LOG" | tail -1)
x=$(echo "$shelf" | awk -v i="$place" -v w=$SCREEN_W '{ print int((w - $3) / 2) + $(5 + i) }')
from=$(($(lines) + 1))
click_at "$x" 735
wait_log "WindowServer: trace [0-9]+ minimised $BID off" 5 "$from" || fail "the Dock tile did not restore Beta (tile $place at x $x; $shelf)"
wait_log "WindowServer: trace [0-9]+ effect done scale $BID" 5 "$from" || fail "no scale effect ended for the restore"
s=$(ms "$(since "$from" "effect start scale $BID" | head -1)"); e=$(ms "$(since "$from" "effect done scale $BID" | head -1)")
[ $((e - s)) -ge 150 ] || fail "the restore took $((e - s)) ms: not the scale effect"
echo "restore: scale effect $((e - s)) ms"
sleep 0.3
# --- row 11: F9 (evdev 67), the slot of Alpha (behind Beta now) clicked.
from=$(($(lines) + 1))
echo "k 67" | keys
wait_log 'WindowServer: expose: 2 window\(s\)' 5 "$from" || fail "F9 did not show Exposé over two windows"
slot=$(since "$from" "expose slot $AID " | head -1 | sed -E 's/.*expose slot [0-9]+ (-?[0-9]+) (-?[0-9]+) ([0-9]+) ([0-9]+)$/\1 \2 \3 \4/')
[ -n "$slot" ] || fail "no Exposé slot for Alpha"
set -- $slot
sleep 0.6
click_at $(($1 + $3 / 2)) $(($2 + $4 / 2))
wait_log "WindowServer: trace [0-9]+ expose pick $AID " 5 "$from" || fail "a click on Alpha's slot ($slot) did not pick it"
wait_log 'WindowServer: trace [0-9]+ expose close' 5 "$from" || fail "Exposé did not close after the pick"
sleep 0.6
# F9 again, then Esc (evdev 1) returns without picking anything.
from=$(($(lines) + 1))
echo "k 67" | keys
wait_log 'WindowServer: expose: 2 window\(s\)' 5 "$from" || fail "F9 did not open Exposé a second time"
sleep 0.4
from2=$(($(lines) + 1))
echo "k 1" | keys
wait_log 'WindowServer: trace [0-9]+ expose close' 5 "$from2" || fail "Esc did not close Exposé"
since "$from2" 'expose pick' >/dev/null && fail "Esc picked a window"
finish_ok
