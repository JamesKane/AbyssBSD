# refcheck: popup@appearance-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `appearance-1`, crop 248,95,138,23
- Part: `popup`, state `normal`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 242 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `cbf6c61+dirty`
- Size: 138×23
- Differing pixels: 0.80 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 | 1→1 2→2 116→116 117→117 136→136 137→137 | [] | [] |
| row 3 | 1→1 2→2 3→3 116→116 117→117 125→125 126→126 135→135 137→137 | [] | [] |
| column 110 | 1→1 20→20 21→21 22→22 | [] | [] |
| column 122 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 110,1 | #fcfcfc | #fcfcfc | 0.00 |
| 110,4 | #eeeeee | #eeeeee | 0.00 |
| 110,9 | #e1e1e1 | #e1e1e1 | 0.00 |
| 110,12 | #ececec | #ececec | 0.00 |
| 110,17 | #fcfcfc | #fcfcfc | 0.00 |
| 110,20 | #4e4e4e | #4e4e4e | 0.00 |
| 110,21 | #c6c6c6 | #c8c8c8 | 0.62 |
| 121,1 | #dce0f3 | #dce0f3 | 0.00 |
| 121,5 | #94bdea | #94bdea | 0.00 |
| 121,9 | #64a8f2 | #64a8f2 | 0.00 |
| 121,14 | #93d2ff | #93d2ff | 0.00 |
| 121,19 | #bbffff | #bbffff | 0.00 |
| 116,10 (gradient) | #2a87e6 | #2a87e6 | 0.00 |
| 133,10 (gradient) | #64a7f3 | #5fa4ee | 1.17 |
| 135,5 (gradient) | #1f6eca | #3467c4 | 2.13 |
| 1,10 (gradient) | #bdbdbd | #bdbdbd | 0.00 |
| 3,10 (gradient) | #dedede | #dbdbdb | 0.92 |

## Deviations (deliberate)

- cap rim thickness: Jaguar's rim is ~1.5-2 px thick around the cap curves (openfile column 150 y45-48, y58-61; corners x151 y44-45, x152 y43-44); ours is a 1-px stroke. A corner-only 1.4 px rim improved the openfile cap ~9 % but broke this record's row-3 edge check, so it was not kept
- title and item image (the colour swatch and "Blue") are content, masked; the part draws the label left-aligned at x 10, baseline 15
