# refcheck: part-utility-lights

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `font-1`
- Render: git `4bb81de+dirty`
- Size: 312×232
- Differing pixels: 1.75 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 8: edges moved (23→24, 59→60)
- geometry: row 8: edges missing in the render at [6, 24, 60]
- content: 6 px differ in 0,16,6,1 (extra or missing)
- content: 5 px differ in 0,0,5,1 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 8 | 13→13 15→15 22→22 23→24 31→31 42→42 49→49 51→51 58→58 59→60 | [6, 24, 60] | [] |
| column 18 | 1→1 3→3 4→4 5→5 6→6 8→8 12→12 13→13 14→14 15→15 16→16 | [] | [] |
| column 36 | 1→1 3→3 4→4 12→12 14→14 16→16 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 18,4 | #f9f9f9 | #f6f6f6 | 0.90 |
| 18,6 | #bdbdbd | #bebebe | 0.31 |
| 18,8 | #e8e8e8 | #e8e8e8 | 0.00 |
| 18,10 | #ffffff | #ffffff | 0.00 |
| 18,13 | #636363 | #646464 | 0.35 |
| 13,8 | #858585 | #858585 | 0.00 |
| 36,6 | #e4e4e4 | #e4e4e4 | 0.00 |
| 36,10 | #ffffff | #ffffff | 0.00 |
| 54,8 | #e8e8e8 | #e8e8e8 | 0.00 |

## Regions that differ

- 0,16,6,1: 6 px
- 0,0,5,1: 5 px

## Deviations (deliberate)

- the ring's faint 1 px outer antialiasing (#e2e2e2 against #e6e6e6) is not drawn; utility title bar corner pixels are the window.titlebar.utility part's (recorded there); active (key panel) colours have no reference
