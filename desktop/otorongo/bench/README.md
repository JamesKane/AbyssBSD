# Bench results

`tools/dev bench` writes `<host>-<date>.txt` here (PHASE2 P2.13). The result
files are not committed; numbers that matter are copied into the phase
document (for example PHASE2 §12).

## Lanes

`tools/dev bench` runs, per package, `tools/bench/<package>.sh` in a release build
(30 s for the whole lane). The WindowServer's: C1-metronome, C1-headless, alloc,
alloc-serving, C2, and the effect lanes `E0-idle`, `E1-scale`, `E2-genie`, `E3-expose`,
`E4-sheet`, `E5-menu` (docs/EFFECTS.md §5): each gives missed flips and composite cost
p99 with an effect in flight, at the 2σ gate against this host's `<host>-history.txt`
(under 8 prior runs of a figure, nothing is gated; its metrics are `E1-scale.missed`,
`E1-scale.cost-p99-us`, and so on). One lane by hand, after a release build:

    Packages/otorongo-windowserver/.build/release/oto-effectbench scale --hz 240 --frames 192 \
        --assert-missed-permille 5 --assert-cost-p99-us 4000
