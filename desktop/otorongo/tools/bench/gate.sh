#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# The benches' 2-sigma gate (PHASE4 §11, S2.8; the owner, 2026-11-30: "gate
# tests like this on being 2 standard deviations off typical prior runs").
# Sourced by the bench scripts. The absolute limits stay beside it.
#
# Each host keeps its own history, bench/<host>-history.txt (not committed,
# and not synced to or from the CI jail): one line a figure,
#   <commit> <metric> <value>
# Every valid run is recorded, a bad one too. The gate looks at the last 30
# values of a metric from committed trees (a commit ending -dirty is recorded
# and not looked at), and with fewer than 8 gates nothing. A value fails when
# it is over mean + 2 * max(standard deviation, floor): only worse counts. The
# floor stops a figure that hardly varies (missed flips are nearly all 0) from
# failing on the least step: a number, or "N%" of the mean.
#
# A healthy run still fails now and then, so a caller reruns a bench once
# when a value is over, and fails only if the rerun is over too.

GATE_MINIMUM=8
GATE_WINDOW=30
GATE_HISTORY=${OTO_BENCH_HISTORY:-${GATE_ROOT:?gate.sh needs GATE_ROOT}/bench/$(hostname -s 2>/dev/null || hostname)-history.txt}
GATE_COMMIT=${OTO_COMMIT:-unknown-dirty}

# gate_check METRIC VALUE FLOOR: say how VALUE stands. 1 when it is over.
gate_check() {
    [ -f "$GATE_HISTORY" ] || : >"$GATE_HISTORY"
    awk -v metric="$1" -v value="$2" -v floor="$3" -v need="$GATE_MINIMUM" -v window="$GATE_WINDOW" '
        $2 == metric && $1 !~ /-dirty$/ { v[++n] = $3 }
        END {
            first = n > window ? n - window + 1 : 1
            m = n - first + 1
            if (n < need) {
                printf "   2-sigma %-22s %s: not gated (%d of %d prior runs)\n", metric, value, n, need
                exit 0
            }
            for (i = first; i <= n; i++) sum += v[i]
            mean = sum / m
            for (i = first; i <= n; i++) sq += (v[i] - mean) ^ 2
            sd = sqrt(sq / (m - 1))
            low = floor ~ /%$/ ? mean * substr(floor, 1, length(floor) - 1) / 100 : floor + 0
            if (sd < low) sd = low
            limit = mean + 2 * sd
            over = value + 0 > limit + 1e-9
            printf "   2-sigma %-22s %s: %s %.2f (mean %.2f, spread %.2f, %d runs)\n", metric, value,
                over ? "OVER" : "within", limit, mean, sd, m
            exit over
        }' "$GATE_HISTORY"
}

# gate_record METRIC VALUE
gate_record() {
    printf '%s %s %s\n' "$GATE_COMMIT" "$1" "$2" >>"$GATE_HISTORY"
}

# gate_figures FILE: FILE holds "metric value floor" lines from one run.
# Check each against the history before recording any. 1 when one is over.
gate_figures() {
    _over=0
    while read -r _m _v _f; do gate_check "$_m" "$_v" "$_f" || _over=1; done <"$1"
    while read -r _m _v _f; do gate_record "$_m" "$_v"; done <"$1"
    return $_over
}
