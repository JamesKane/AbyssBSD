# refcheck: appkit-checkbox-on@display-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `display-1`, crop 276,238,18,18
- Render: git `4c3a77b+dirty`
- Size: 18×18
- Differing pixels: 3.09 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 9: edge moved 1→2 — accepted: check mark and rim on the middle rows [checkbox-on@display-1]
- geometry: row 9: edge moved 2→3 — accepted: check mark and rim on the middle rows [checkbox-on@display-1]
- geometry: row 9: edge moved 3→6 — accepted: check mark and rim on the middle rows [checkbox-on@display-1]
- geometry: row 9: edge moved 6→7 — accepted: check mark and rim on the middle rows [checkbox-on@display-1]
- geometry: row 9: edge missing in the render at 7 — accepted: check mark and rim on the middle rows [checkbox-on@display-1]
- geometry: row 9: edge missing in the render at 17 — accepted: check mark and rim on the middle rows [checkbox-on@display-1]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 9 | 1→2 2→3 3→6 6→7 11→11 15→15 16→16 | [7, 17] | [] |
| column 9 | 2→2 3→3 4→4 7→7 8→8 9→9 11→11 12→12 13→13 15→15 16→16 17→17 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,9 | #000000 | #000000 | 0.00 |
| 4,9 | #5ca5ef | #5da5ee | 0.17 |

## Deviations (deliberate)

None recorded.
