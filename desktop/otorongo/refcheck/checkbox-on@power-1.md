# refcheck: checkbox-on@power-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `power-1`, crop 64,222,18,18
- Render: git `0675571+dirty`
- Theme: `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 18×18
- Differing pixels: 0.48 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 12 | 2→2 3→3 8→8 9→9 10→10 15→15 | [] | [] |
| column 4 | 2→2 3→3 6→6 7→7 8→8 13→13 | [] | [] |
| column 9 | 2→2 3→3 4→4 7→7 8→8 9→9 11→11 12→12 13→13 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 4,3 | #c6d5ee | #c1d0ec | 1.50 |
| 4,5 | #92bae4 | #90b9e5 | 0.43 |
| 4,8 | #4d95e2 | #4e96e2 | 0.30 |
| 4,11 | #7ec3ff | #7fc4ff | 0.30 |
| 4,13 | #a1f1ff | #a5f2ff | 0.51 |
| 12,14 | #bcffff | #b9ffff | 0.32 |
| 12,9 | #5da4ed | #5da5ee | 0.28 |
| 3,9 (gradient) | #529eec | #559be9 | 0.83 |

## Deviations (deliberate)

- check mark: Jaguar's hand-tuned glyph leaves column 4 light at row 7 (a 1-px anti-aliasing gap where the left stroke begins); our 2-px stroke covers it. Every colour sample passes; only that one edge in column 4 differs
- disabled and checked (2026-12-17, `international-5`'s U.S.): Jaguar draws a dimmed checked box as the plain unchecked box with a grey check; the part draws the checked blue box under the disabled veil, so the box is a light blue where Jaguar's is grey-white. Not fixed here: the theme is another agent's file; the fix is a `when disabled` repaint of the box in the plain look in `checkbox` (controls.dl). Accepted by `sysprefs-intl-5` for the one box

## Notes

- Method: the part over the reference crop. The translucent outer shadow
  (the two columns at each side and the rows below the box) is masked here,
  because that method counts translucency twice (refcheck/parts-controls.md);
  it is judged over a real background by the live AppKit checks
  `appkit-checkbox-on@power-1` and `appkit-checkbox-on@display-1`, which pass
  with no accepted differences.
- 2026-11-28 (PHASE3 §12 review): the check mark was a 2-px stroked line and
  failed here; it is now Jaguar's glyph as a polygon fitted to both
  references (which show the same glyph). The inner side band's alpha was
  refitted (0.55/0.25 → 0.23/0.09 at its top) and the side shadow became the
  vertical gradient both references show. No deviation remains.
