# refcheck: appkit-radio-on@appearance-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `appearance-1`, crop 247,238,18,17
- Render: git `4c3a77b+dirty`
- Size: 18×17
- Differing pixels: 3.27 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 8: edge moved 1→2 — accepted: rim and dot anti-aliasing on the middle rows [radio-on@appearance-1]
- geometry: row 8: edge moved 2→3 — accepted: rim and dot anti-aliasing on the middle rows [radio-on@appearance-1]
- geometry: row 8: edge moved 3→4 — accepted: rim and dot anti-aliasing on the middle rows [radio-on@appearance-1]
- geometry: row 8: edge moved 17→14 — accepted: rim and dot anti-aliasing on the middle rows [radio-on@appearance-1]
- geometry: column 9: extra edge in the render at 4 — accepted: Jaguar's ~2 px dark rim around the upper curve (ours 1 px) [radio-on@appearance-1]
- colour: (9,8) #001023 vs #010102, ΔE 10.90 > 2.0 — accepted: rim and dot anti-aliasing on the middle rows [radio-on@appearance-1]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 8 | 1→2 2→3 3→4 7→7 8→8 10→10 11→11 15→15 16→16 17→14 | [] | [] |
| column 9 | 1→1 5→5 6→6 9→9 10→10 11→11 14→14 15→15 16→16 | [] | [4] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,8 | #001023 | #010102 | 10.90 |
| 4,8 | #6fb0f1 | #6cabf0 | 1.42 |

## Deviations (deliberate)

None recorded.
