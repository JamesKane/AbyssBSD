#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE7 S6: the three third-party-style samples (Packages/otorongo-samples) run as .app bundles made by
# otorongo-bundle, in a real (headless) session, started by lsd as a user would:
#   Tally      `open x.tally` finds the document type in its Info.plist (made by --document-type); a name is typed and Return pressed
#              (an undoable change), File > Save is run over MenuWire and the file read back; Undo likewise.
#   Scribble   a drag over its canvas draws a shape, Undo takes it back.
#   TextTools  a requestor (oto-servicessmoke) chooses "Make Uppercase" from its Services menu: lsd starts the
#              app from its NSServices entry and the text comes back changed.
# Not exercised here: dropping onto Scribble's canvas (a Wayland drag needs a drag source; the decision it makes
# is unit-tested) and the Dock menu of TextTools (the Dock's own smokes cover the mechanism; the menu's shape is
# unit-tested).
#
#   tools/smoke/samples.sh [tree]
#   OTO_SAMPLES_BUILD=DIR   the samples' debug build directory (default: the package's .build/debug)
#   OTO_BUNDLE=PATH         the otorongo-bundle executable (default: otorongo-devtools' .build/debug)
#   OTO_SERVICESSMOKE=PATH  oto-servicessmoke built with OTO_SERVICE_ITEM support (default: otorongo-apps' .build/debug)
#   (the session's builds: OTO_WS_BUILD, OTO_SHELL_BUILD, OTO_SVC_BUILD, as in lib-realsession.sh)
SMOKE=samples
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-realsession.sh"
if [ -n "${OTO_PREFIX:-}" ]; then   # installed: the samples are among the smoke helpers (install-helpers.sh)
    SB=${OTO_SAMPLES_BUILD:-${OTO_SMOKE_TOOLS:-$OTO_PREFIX/libexec/otorongo-smoke}}
else
    SB=${OTO_SAMPLES_BUILD:-$WT/Packages/otorongo-samples/.build/debug}
fi
BUNDLE=${OTO_BUNDLE:-$(oto_product otorongo-devtools otorongo-bundle)}
SSMOKE=${OTO_SERVICESSMOKE:-$(oto_product otorongo-apps oto-servicessmoke)}
OM=$(oto_product otorongo-services otomenu)
# lsd indexes the bundles made here (installed: they are not in PREFIX/Applications).
OTO_SMOKE_APPDIRS=$R/Applications
for f in "$SB/Tally" "$SB/Scribble" "$SB/TextTools" "$BUNDLE" "$SSMOKE" "$OM"; do
    [ -x "$f" ] || { echo "$SMOKE: not built: $f"; exit 1; }
done

# The bundles, as a person building them would: product, identifier, and the flags that used to be Info.plist starts.
mkdir -p "$R/Applications"
bundle() { "$BUNDLE" --build-dir "$SB" --output "$R/Applications" "$@" >/dev/null || fail "otorongo-bundle failed for $2"; }
bundle --product Tally --identifier org.otorongo.samples.tally \
    --document-type "name=Tally List;ext=tally;role=Editor;class=Tally.TallyDocument"
bundle --product Scribble --identifier org.otorongo.samples.scribble
# Mixed case on purpose: NSServices slugs the identifier the way MenuWire.serviceName does (MenuWire.servicePrefix),
# so a provider with a mixed-case identifier is found (the smoke found it was not, 2026-12-17).
TT="send=public.utf8-plain-text;return=public.utf8-plain-text;port=TextTools;timeout=5000"
bundle --product TextTools --identifier org.otorongo.samples.TextTools \
    --service "message=makeUppercase;menu=TextTools/Make Uppercase;$TT" \
    --service "message=makeLowercase;menu=TextTools/Make Lowercase;$TT" \
    --service "message=sortLines;menu=TextTools/Sort Lines;$TT" \
    --service "message=countWords;menu=TextTools/Count Words;send=public.utf8-plain-text;port=TextTools;timeout=5000"
T=$R/trace; mkdir -p "$T"
OTO_SMOKE_ENV="OTO_TALLY_TRACE=$T/tally OTO_SCRIBBLE_TRACE=$T/scribble OTO_TEXTTOOLS_TRACE=$T/texttools"
# An app that asked about unsaved changes (Tally, after the undo) outlives the quit request; stop what this session started.
trap 'pkill -f "$R/Applications/" 2>/dev/null' EXIT
start_session

# trace NAME REGEX SECONDS: waits for a line of the app's trace.
trace_has() {
    n=0; max=$(($3 * 10))
    while [ $n -lt $max ]; do grep -Eq "$2" "$T/$1" 2>/dev/null && return 0; sleep 0.1; n=$((n + 1)); done
    return 1
}
# win_rect TITLE: sets WX WY WW WH from the WindowServer's trace of the window mapped with that title (its frame,
# title bar included); the window's content is the lower WH-23 tall part.
# It waits up to OTO_SMOKE_WINDOW_WAIT seconds (default 10) for the window: an emulated CPU maps it later than a native one.
win_rect() {
    t=$1; w=0
    while :; do
        set -- $(sed -n "s/.*mapped [0-9]* app=[0-9]* rect \([0-9]*\) \([0-9]*\) \([0-9]*\) \([0-9]*\) title=$t.*/\1 \2 \3 \4/p" "$LOG" | tail -1)
        [ -n "${1:-}" ] && break
        [ $w -lt $((${OTO_SMOKE_WINDOW_WAIT:-10} * 10)) ] || return 1
        sleep 0.1; w=$((w + 1))
    done
    WX=$1; WY=$2; WW=$3; WH=$4
}
app_running() { XDG_RUNTIME_DIR=$R "$OM" list 2>/dev/null | grep -qi "^$1"; }

echo "--- Tally: open a .tally file"
printf '%s' '{"format":"org.otorongo.samples.tally","items":[{"name":"Apples","quantity":3},{"name":"Pears","quantity":1}],"version":1}' >"$H/fruit.tally"
env XDG_RUNTIME_DIR="$R" "$OPEN" "$H/fruit.tally" >/dev/null 2>&1
trace_has tally '^read 2 items' 10 || fail "Tally did not read fruit.tally ($(cat "$T/tally" 2>/dev/null))"
sleep 1
win_rect fruit || fail "the document window was not mapped"
# A click in the name field (content 16,62, 262 x 22; the title bar is 23 high), which has the keyboard anyway.
click_at $((WX + 16 + 131)) $((WY + 23 + 320 - 62 - 11))
{ sleep 0.5; echo "t Plums"; sleep 0.3; echo "k 28"; sleep 0.5; } | keys
trace_has tally '^added Plums, 3 items' 5 || fail "Typing a name and Return did not add an item ($(cat "$T/tally"))"
XDG_RUNTIME_DIR=$R "$OM" run tally save: >"$R/save.out" 2>&1
sleep 1
grep -q Plums "$H/fruit.tally" || fail "Save did not write the new item: $(cat "$H/fruit.tally") / $(cat "$R/save.out")"
grep -q '"version":1' "$H/fruit.tally" || fail "the saved file is not in the format: $(cat "$H/fruit.tally")"
XDG_RUNTIME_DIR=$R "$OM" run tally undo: >"$R/undo.out" 2>&1
trace_has tally '^removed 1, 2 items' 5 || fail "Undo did not take the item back ($(cat "$T/tally") / $(cat "$R/undo.out"))"
XDG_RUNTIME_DIR=$R "$OM" run tally terminate: >/dev/null 2>&1
sleep 1

echo "--- Scribble: draw, undo"
env XDG_RUNTIME_DIR="$R" "$OPEN" "$R/Applications/Scribble.app" >/dev/null 2>&1
trace_has scribble '^launched' 10 || fail "Scribble did not start"
sleep 1
win_rect Scribble || fail "Scribble's window was not mapped"
x=$((WX + 100)); y=$((WY + 23 + 80))
{ sleep 0.3; printf 'm %s %s\np\nm %s %s\nm %s %s\nm %s %s\nr\n' $x $y $((x + 40)) $((y + 20)) $((x + 80)) $((y + 30)) $((x + 120)) $((y + 60)); sleep 0.4; } | point
trace_has scribble '^stroke Pencil [0-9]+ points, 1 shapes' 5 || fail "dragging did not draw a shape ($(cat "$T/scribble"))"
XDG_RUNTIME_DIR=$R "$OM" run scribble undo: >"$R/undo2.out" 2>&1
trace_has scribble '^removed last, 0 shapes' 5 || fail "Undo did not remove the shape ($(cat "$T/scribble") / $(cat "$R/undo2.out"))"
XDG_RUNTIME_DIR=$R "$OM" run scribble terminate: >/dev/null 2>&1
sleep 1

echo "--- TextTools: a service from another application"
app_running texttools && fail "TextTools is running before anything asked for it"
out=$(env XDG_RUNTIME_DIR="$R" WAYLAND_DISPLAY="$R/otorongo/wayland-0" OTO_SERVICE_ITEM="Make Uppercase" "$SSMOKE" "hello jaguar" 2>&1)
echo "$out" | grep -q 'text is "HELLO JAGUAR"' || fail "the service did not return the text in capitals: $out ($(cat "$T/texttools" 2>/dev/null))"
trace_has texttools '^service makeUppercase: Make Uppercase: 12 characters' 5 || fail "TextTools did not log the request ($(cat "$T/texttools"))"
XDG_RUNTIME_DIR=$R "$OM" run texttools terminate: >/dev/null 2>&1
finish_ok
