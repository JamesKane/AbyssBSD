# refcheck: timedate-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `timedate-1`
- Render: git `f05de9e+dirty`
- Size: 623×530
- Differing pixels: 0.02 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: column 300: edge moved 348→349 — accepted: Revert button right cap rim antialiasing [button-regular@shutdownwindow-1]
- geometry: column 300: edge moved 349→350 — accepted: Revert button right cap rim antialiasing [button-regular@shutdownwindow-1]
- geometry: column 300: edge missing in the render at 350 — accepted: Revert button right cap rim antialiasing [button-regular@shutdownwindow-1]
- geometry: column 300: extra edge in the render at 360 — accepted: Revert button right cap rim antialiasing [button-regular@shutdownwindow-1]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 78 |  | [] | [] |
| row 115 | 14→14 38→38 39→39 581→581 582→582 | [] | [] |
| row 353 | 14→14 38→38 39→39 230→230 231→231 232→232 300→300 301→301 302→302 314→314 315→315 316→316 384→384 385→385 386→386 581→581 582→582 | [] | [] |
| row 422 | 14→14 38→38 39→39 234→234 235→235 236→236 378→378 379→379 380→380 581→581 582→582 | [] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 86→86 87→87 109→109 110→110 112→112 113→113 114→114 115→115 116→116 117→117 348→349 349→350 412→412 413→413 432→432 433→433 434→434 446→446 448→448 449→449 | [350] | [360] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 | [] | [] |
| column 40 | 1→1 22→22 23→23 78→78 79→79 109→109 110→110 112→112 113→113 114→114 115→115 116→116 117→117 446→446 449→449 | [] | [] |
| column 420 | 1→1 22→22 23→23 78→78 79→79 86→86 87→87 109→109 110→110 112→112 113→113 114→114 115→115 116→116 117→117 155→155 157→157 175→175 176→176 446→446 448→448 449→449 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 120,115 | #6c6c6c | #6c6c6c | 0.00 |
| 500,115 | #6c6c6c | #6c6c6c | 0.00 |
| 300,140 | #f1f1f1 | #f1f1f1 | 0.00 |
| 590,300 | #eeeeee | #eeeeee | 0.00 |

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- masked: icons and the padlock (own artwork; refcheck/parts-icons.md)
- masked: traffic lights, pill and title-bar corner pixels (recorded part deviations: gadget.close-active.md, gadget.pill.md, window.titlebar-active.md)
- masked: calendar, clock face and month/year arrows (no part: AppKit-level views, Phase 5)
- Revert button right cap (column 300, y348-360): cap rim antialiasing 1 px (button-regular@shutdownwindow-1.md)
