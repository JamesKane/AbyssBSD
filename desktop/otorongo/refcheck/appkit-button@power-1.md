# refcheck: appkit-button@power-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `power-1`, crop 444,311,120,23
- Render: git `4c3a77b+dirty`
- Size: 120×23
- Differing pixels: 1.23 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: edge missing in the render at 1 — accepted: cap rim anti-aliasing (left cap) [button-regular@power-1]
- geometry: row 11: edge missing in the render at 2 — accepted: cap rim anti-aliasing (left cap) [button-regular@power-1]
- geometry: row 11: edge missing in the render at 119 — accepted: cap rim anti-aliasing (right cap) [button-regular@power-1]
- colour: (3,11) #d3d3d3 vs #cccccc, ΔE 2.16 > 2.0 — accepted: cap rim anti-aliasing (left cap) [button-regular@power-1]
- colour: (116,11) #d3d3d3 vs #cccccc, ΔE 2.16 > 2.0 — accepted: cap rim anti-aliasing (right cap) [button-regular@power-1]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 118→118 | [1, 2, 119] | [] |
| column 60 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 3,11 | #d3d3d3 | #cccccc | 2.16 |
| 116,11 | #d3d3d3 | #cccccc | 2.16 |
| 60,1 | #f5f5f5 | #f3f3f3 | 0.60 |

## Deviations (deliberate)

None recorded.
