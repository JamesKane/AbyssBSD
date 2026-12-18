# refcheck: status.volume.3

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `empty`
- Render: git `2c37412+dirty`
- Size: 1024×768
- Differing pixels: 3.85 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- colour: (903,10) #1e1e1e vs #252525, ΔE 2.94 > 2.0

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 893,10 | #303030 | #303030 | 0.00 |
| 896,6 | #303030 | #303030 | 0.00 |
| 900,10 | #252525 | #252525 | 0.00 |
| 903,10 | #1e1e1e | #252525 | 2.94 |
| 906,10 | #272727 | #252525 | 0.83 |

## Deviations (deliberate)

- the three waves are one colour (#252525); the reference's run #1e1e1e-#272727 across them (dE up to 2.9). Geometry matches
