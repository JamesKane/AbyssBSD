# refcheck: textfield-selection@keyboard-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `keyboard-1`, crop 229,248,162,2
- Part: `textfield.selection`, state `normal`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 222 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `4bb81de+dirty`
- Size: 162×2
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 0 |  | [] | [] |
| row 1 |  | [] | [] |
| column 0 |  | [] | [] |
| column 80 |  | [] | [] |
| column 161 |  | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 0,0 | #bfd8fa | #bfd8fa | 0.00 |
| 80,0 | #bfd8fa | #bfd8fa | 0.00 |
| 161,1 | #bfd8fa | #bfd8fa | 0.00 |

## Deviations (deliberate)

None recorded.
