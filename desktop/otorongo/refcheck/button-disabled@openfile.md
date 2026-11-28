# refcheck: button-disabled@openfile

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `openfile`, crop 366,333,74,23
- Part: `button`, state `disabled`, size regular, label "Open"
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 358 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `2c37412+dirty`
- Size: 74×23
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 |  | [] | [] |
| column 37 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 20,1 | #efefef | #efefef | 0.00 |
| 20,4 | #eeeeee | #ededed | 0.30 |
| 20,8 | #e1e1e1 | #e8e8e8 | 2.13 |
| 20,12 | #ececec | #efefef | 0.90 |
| 20,17 | #f4f4f4 | #f5f5f5 | 0.30 |
| 20,19 | #ffffff | #ffffff | 0.00 |
| 20,20 | #a4a4a4 | #a8a8a8 | 1.29 |
| 20,21 | #cfcfcf | #cecece | 0.31 |
| 20,22 | #ebebeb | #ececec | 0.30 |
| 0,10 | #d8d8d8 | #d9d9d9 | 0.31 |
| 2,10 (gradient) | #d9d9d9 | #dadada | 0.31 |
| 5,10 (gradient) | #e4e4e4 | #e3e3e3 | 0.30 |
| 66,10 (gradient) | #e8e8e8 | #e8e8e8 | 0.00 |

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (label masked; ink box within 1 px)
- disabled = the enabled button at about 50 % (Jaguar's bitmap measures 0.49-0.52 throughout); draw lists have no group alpha, so each paint is halved, and the shadow is clipped to outside the body
- cap rim: Jaguar's rim runs ~1 px further along the top and bottom of each cap (columns 7-9 from either end); not on the checked scan lines
