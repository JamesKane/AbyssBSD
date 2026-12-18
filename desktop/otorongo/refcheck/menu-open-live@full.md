# refcheck: menu-open-live@full

- Verdict: **PASS**
- Date: 2026-11-30
- Reference: `full`, crop 45,22,205,177
- Render: git `b268499+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 205×177
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Deviations (deliberate)

- text is drawn in the substitute font (masked): widths differ by a few px
- rendered over white: the reference's menu lets the desktop tint it at the left (masked); the pointer in the reference is masked
