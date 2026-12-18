# refcheck: appkit-button@openfile

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `openfile`, crop 272,333,82,23
- Render: git `4c3a77b+dirty`
- Size: 82×23
- Differing pixels: 1.45 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: edge missing in the render at 2 — accepted: cap rim anti-aliasing (Cancel, left cap) [button-regular@shutdownwindow-1]
- colour: (3,11) #d3d3d3 vs #cccccc, ΔE 2.16 > 2.0 — accepted: cap rim anti-aliasing (Cancel, left cap) [button-regular@shutdownwindow-1]
- colour: (78,11) #d3d3d3 vs #cccccc, ΔE 2.16 > 2.0 — accepted: cap rim anti-aliasing (Cancel, right cap) [button-regular@shutdownwindow-1]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 1→1 80→80 81→81 | [2] | [] |
| column 41 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 3,11 | #d3d3d3 | #cccccc | 2.16 |
| 78,11 | #d3d3d3 | #cccccc | 2.16 |
| 41,1 | #f6f6f6 | #f3f3f3 | 0.90 |

## Deviations (deliberate)

None recorded.
