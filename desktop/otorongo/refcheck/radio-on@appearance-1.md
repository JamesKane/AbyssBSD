# refcheck: radio-on@appearance-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `appearance-1`, crop 247,238,18,17
- Part: `radio`, state `on`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 240 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `b940e11+dirty`
- Size: 18×17
- Differing pixels: 3.59 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 7: edge moved 1→2
- geometry: row 7: edge moved 2→3
- geometry: row 7: edge moved 3→4
- geometry: row 7: edge moved 8→11
- geometry: row 7: edge moved 11→14
- geometry: row 7: edge missing in the render at 10
- geometry: row 7: edge missing in the render at 17
- geometry: column 9: extra edge in the render at 4

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 7 | 1→2 2→3 3→4 7→7 8→11 11→14 15→15 16→16 | [10, 17] | [] |
| column 9 | 1→1 5→5 6→6 9→9 10→10 11→11 14→14 15→15 16→16 | [] | [4] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,1 | #c6c6e6 | #c6c6e7 | 0.14 |
| 9,3 | #99b6e6 | #99b7e6 | 0.27 |
| 9,7 | #000000 | #000000 | 0.00 |
| 9,10 | #9fe3fa | #9fe3fa | 0.00 |
| 9,12 | #c6ffff | #c8ffff | 0.22 |
| 9,15 | #d1d1d1 | #d1d1d1 | 0.00 |
| 4,7 (gradient) | #59a0e8 | #5ea1e5 | 0.74 |
| 13,7 (gradient) | #5ca3e9 | #5ea1e5 | 0.70 |

## Deviations (deliberate)

- rim and dot anti-aliasing: Jaguar's selected radio has a ~2 px dark rim around the upper curve and a softer dot edge; ours uses a 1-px gradient stroke and a 2-px-radius dot, so edge pairing on the mid row (rim, dot) differs by 1-3 px. All colour samples pass
