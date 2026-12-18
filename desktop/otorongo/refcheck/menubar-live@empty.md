# refcheck: menubar-live@empty

- Verdict: **PASS**
- Date: 2026-11-30
- Reference: `empty`, crop 0,0,1024,22
- Render: git `b268499+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 1024×22
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Deviations (deliberate)

- text is drawn in the substitute font (masked): widths differ by a few px; each title's ink starts within 2 px of the reference
- system menu: a placeholder mark, not Apple's (P4.0e), masked
- extras hang from the right, so the narrower clock puts the volume 4 px right; masked here, its drawing is status.volume.3
