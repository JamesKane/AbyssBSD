#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 checklist row 9, in a real (headless) session: a folder made by another program (a plain mkdir, here in the
# shell) appears in an open Finder window without a poll. The Finder polls every 10 s as a fallback
# (FinderApp.watchInterval); the folder watcher must answer in well under that, so the run counts only a
# `finder: changed` and a re-read listing within 4 s of the mkdir. With OTO_FINDER_TRACE=1 the Finder says so:
#   finder: changed N                    the watcher fired
#   finder: lists TITLE: a | b | c       the window read its folder again
#
#   tools/smoke/finder-watch.sh [tree]   (build otorongo-shell, -windowserver and -services first)
SMOKE=finder-watch
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-realsession.sh"
mkdir -p "$H/Desktop/Watched/Existing"
start_session
open_folder "$H/Desktop/Watched"
wait_log '^finder: lists Watched: .*Existing' 10 || fail "no Finder window listed Watched"
sleep 0.5
from=$(($(lines) + 1))
mkdir "$H/Desktop/Watched/FromAnotherProgram" || fail "mkdir"
wait_log '^finder: changed ' 4 "$from" || fail "the Finder's watcher did not fire within 4 s of the mkdir (a 10 s poll would be the only way)"
wait_log '^finder: lists Watched: .*FromAnotherProgram' 4 "$from" || fail "the window did not list the new folder after the change"
# Removing it is seen the same way.
from=$(($(lines) + 1))
rmdir "$H/Desktop/Watched/FromAnotherProgram"
wait_log '^finder: lists Watched: Existing$' 4 "$from" || fail "the window did not drop the removed folder"
finish_ok
