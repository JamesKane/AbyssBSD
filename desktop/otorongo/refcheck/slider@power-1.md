# refcheck: slider@power-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `power-1`, crop 147,168,347,25
- Part: `slider`, state `value=0.2,ticks=1,tickSpacing=22`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 140 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `5ae40a2+dirty`
- Size: 347×25
- Differing pixels: 0.18 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 6: edges moved (66→67, 83→82, 345→346)
- geometry: row 6: edges missing in the render at [2, 346]
- geometry: column 74: edges moved (20→21)
- colour: (66,6) #4f4f4f vs #585858, ΔE 3.28 > 2.0
- colour: (82,6) #4f4f4f vs #585858, ΔE 3.28 > 2.0

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 6 | 1→1 66→67 68→68 81→81 83→82 345→346 | [2, 346] | [] |
| row 22 | 8→8 9→9 30→30 31→31 52→52 53→53 74→74 75→75 96→96 97→97 118→118 119→119 140→140 141→141 162→162 163→163 184→184 185→185 206→206 207→207 228→228 229→229 250→250 251→251 272→272 273→273 294→294 295→295 316→316 317→317 338→338 339→339 | [] | [] |
| column 30 | 4→4 5→5 9→9 10→10 11→11 20→20 | [] | [] |
| column 74 | 1→1 2→2 3→3 19→19 20→21 | [] | [] |
| column 200 | 4→4 5→5 9→9 10→10 11→11 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 30,4 | #535353 | #535353 | 0.00 |
| 30,6 | #737373 | #737373 | 0.00 |
| 30,9 | #aeaeae | #afafaf | 0.32 |
| 30,10 | #cacaca | #cbcbcb | 0.31 |
| 74,3 | #96bbe1 | #96bae1 | 0.27 |
| 74,6 | #649cd8 | #5f99d6 | 1.04 |
| 74,10 | #77b7fd | #77b9fd | 0.54 |
| 74,14 | #aff2ff | #b5f5ff | 1.09 |
| 8,22 | #808080 | #808080 | 0.00 |
| 30,22 | #808080 | #808080 | 0.00 |
| 68,8 (gradient) | #4187d2 | #4589d7 | 0.98 |
| 66,6 | #4f4f4f | #585858 | 3.28 |
| 82,6 | #4f4f4f | #585858 | 3.28 |
| 74,0 | #e5e5e5 | #e3e3e3 | 0.61 |

## Deviations (deliberate)

- knob shadow: modelled as one blurred copy of the knob; Jaguar's is darker right beside the knob (the track 1 px either side: ΔE 3.3), so the knob's outer edge on row 6 pairs 1 px off
- track ends: Jaguar's rounded end caps carry a small inner highlight (columns 1-3 and w-3..w-1); ours are plain rounded ends, so those end edges are unpaired
- knob tip: Jaguar's bitmap tip is a crisp 1-px point at row 19, the tick starting directly under it; ours anti-aliases the apex, which moves that edge 1 px
