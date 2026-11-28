# refcheck: appkit-radio-off@appearance-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `appearance-1`, crop 247,217,18,17
- Render: git `4c3a77b+dirty`
- Size: 18×17
- Differing pixels: 0.33 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 8: edge moved 2→3 — accepted: middle-row rim anti-aliasing (left) [radio-off@appearance-1]
- geometry: row 8: edge moved 16→17 — accepted: middle-row rim anti-aliasing (right) [radio-off@appearance-1]
- geometry: row 8: edge missing in the render at 3 — accepted: middle-row rim anti-aliasing (left) [radio-off@appearance-1]
- geometry: row 8: edge missing in the render at 17 — accepted: middle-row rim anti-aliasing (right) [radio-off@appearance-1]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 8 | 1→1 2→3 15→15 16→17 | [3, 17] | [] |
| column 9 | 1→1 14→14 15→15 16→16 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,8 | #f1f1f1 | #f0f0f0 | 0.30 |
| 4,8 | #e5e5e5 | #e2e2e2 | 0.91 |

## Deviations (deliberate)

None recorded.
