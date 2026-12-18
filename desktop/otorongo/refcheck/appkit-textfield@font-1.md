# refcheck: appkit-textfield@font-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `font-1`, crop 259,48,45,23
- Render: git `4c3a77b+dirty`
- Size: 45×23
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: extra edge in the render at 44 — accepted: the reference's right edge lacks the side line (clipped by the panel) [textfield@font-1]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 1→1 | [] | [44] |
| column 22 | 1→1 2→2 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 3,11 | #ffffff | #ffffff | 0.00 |
| 41,11 | #ffffff | #ffffff | 0.00 |
| 22,1 | #c3c3c3 | #c3c3c3 | 0.00 |

## Deviations (deliberate)

None recorded.
