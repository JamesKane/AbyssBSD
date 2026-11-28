# refcheck: checkbox-on@display-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `display-1`, crop 276,238,18,18
- Render: git `4c3a77b+dirty`
- Size: 18×18
- Differing pixels: 7.41 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- content: 12 px differ in 3,16,12,1 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 9 | 1→1 2→2 3→3 6→6 7→7 11→11 15→15 16→16 17→17 | [] | [] |
| column 9 | 2→2 3→3 4→4 7→7 8→8 9→9 11→11 12→12 13→13 15→15 16→16 17→17 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,3 | #d4e1f4 | #d4e1f4 | 0.00 |
| 9,14 | #bcffff | #b9ffff | 0.32 |
| 4,9 | #5ca5ef | #5da5ee | 0.17 |

## Regions that differ

- 3,16,12,1: 12 px

## Deviations (deliberate)

- check mark anti-aliasing: Jaguar's hand-tuned glyph is softer along the left stroke (row 9, x6: #365e87 against ours #1e354d) and the inner rim column x3 is about 6 levels lighter (#529eec against #5094e5); the same glyph difference checkbox-on@power-1 records, at row 9 here; placement exact (best offset 0,0 by RMSE)
- bottom shadow row (y16): the part check composites over the reference crop, counting the translucent shadow twice (refcheck/parts-controls.md); the live AppKit check (appkit-checkbox-on@display-1) judges it over a real background
