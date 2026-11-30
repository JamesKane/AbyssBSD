# refcheck: dock-live@full

- Verdict: **PASS**
- Date: 2026-11-30
- Reference: `full`, crop 9,715,46,47
- Render: git `b268499+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 46×47
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 3 | 4→4 | [] | [] |
| row 45 | 4→4 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 4,3 | #8b9bbf | #8b9bbe | 0.15 |
| 5,4 | #7387b1 | #7387b0 | 0.16 |
| 5,27 | #7286b0 | #7387b0 | 0.33 |
| 6,39 | #7489b3 | #7387b0 | 0.66 |
| 3,27 | #112e68 | #132f6a | 0.51 |
| 4,0 | #14306c | #132f6a | 0.46 |

## Deviations (deliberate)

- icons are Tango's, not Apple's (LICENSES.md), masked from y718 to y761; the running marks under them are checked by position in DockCoreTests
- drawn over the flat colour of full's desktop beside the Dock's left end, which darkens downward below y762
