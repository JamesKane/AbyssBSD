# refcheck: progress-partial

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `copying-2`, crop 277,255,403,19
- Render: git `2c37412+dirty`
- Size: 403×19
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 7 | 2→2 22→22 23→23 | [] | [] |
| column 10 | 1→1 2→2 18→18 | [] | [] |
| column 100 | 1→1 15→15 16→16 18→18 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 4,7 | #5195e0 | #5093e1 | 0.62 |
| 100,7 | #dedede | #dedede | 0.00 |
| 10,2 | #82aee0 | #85addf | 0.40 |
| 10,14 | #7dcaff | #7ecaff | 0.09 |
| 100,17 | #bfbfbf | #bfbfbf | 0.00 |

## Deviations (deliberate)

- emulator-rendered reference; window background replaced by white for the shading rows (their colour is checked over white)
