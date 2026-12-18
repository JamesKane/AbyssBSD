# refcheck: disclosure@tasks-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `tasks-1`, crop 34,411,11,11
- Part: `disclosure`, state `normal`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 31 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `4bb81de+dirty`
- Size: 11×11
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 5 | 1→1 2→2 4→4 5→5 6→6 | [] | [] |
| row 7 | 1→1 2→2 3→3 4→4 5→5 6→6 | [] | [] |
| column 1 | 1→1 2→2 8→8 9→9 10→10 | [] | [] |
| column 3 | 3→3 4→4 6→6 7→7 8→8 9→9 10→10 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 1,3 | #ccccff | #ccccff | 0.00 |
| 2,4 | #9999ff | #9999ff | 0.00 |
| 4,5 | #6666cc | #6666cc | 0.00 |
| 5,6 | #808080 | #7f7f7f | 0.34 |
| 6,6 | #bfbfbf | #bfbfbf | 0.00 |
| 1,8 | #9999ff | #9999ff | 0.00 |

## Deviations (deliberate)

- open state (pointing down): checked against `tasks-2` (x30-40, y415-421), where the glyph matches to within antialiasing of two edge pixels; Activity Monitor places it 4 px left of and 4 px below the closed one, which is the window's layout, not the part's
