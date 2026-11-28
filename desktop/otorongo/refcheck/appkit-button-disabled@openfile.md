# refcheck: appkit-button-disabled@openfile

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `openfile`, crop 366,333,74,23
- Render: git `4c3a77b+dirty`
- Size: 74×23
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: extra edge in the render at 1 — accepted: disabled cap rim (Open, left cap) [button-disabled@openfile]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 |  | [] | [1] |
| column 37 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 3,11 | #e8e8e8 | #e4e4e4 | 1.21 |
| 70,11 | #e8e8e8 | #e4e4e4 | 1.21 |
| 37,1 | #efefef | #efefef | 0.00 |

## Deviations (deliberate)

None recorded.
