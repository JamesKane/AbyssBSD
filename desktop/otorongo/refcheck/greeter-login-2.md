# refcheck: greeter-login-2

- Verdict: **PASS**
- Date: 2026-12-17
- Reference: `login-2`, crop 272,208,480,352
- Render: git `a069062+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 480×352
- Differing pixels: 0.02 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Deviations (deliberate)

- Composed where the references have no part: the product mark and name (the owner supplies the mark: PHASE4 P4.0e), the person's picture, the round glass buttons (drawn by hand in GreeterWindow.swift, no part yet) and their captions, and the computer name are masked. Judged: the pinstripe panel, its size and position, and the WindowServer's shadow.
