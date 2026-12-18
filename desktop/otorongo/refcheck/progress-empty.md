# refcheck: progress-empty

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `copying-1`, crop 277,255,403,19
- Render: git `2c37412+dirty`
- Size: 403×19
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 7 |  | [] | [] |
| column 100 | 1→1 15→15 16→16 18→18 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 100,7 | #dedede | #dedede | 0.00 |
| 100,1 | #d2d2d2 | #d2d2d2 | 0.00 |
| 100,15 | #cecece | #cecece | 0.00 |
| 200,17 | #bfbfbf | #bfbfbf | 0.00 |

## Deviations (deliberate)

- emulator-rendered reference; shading checked over white
