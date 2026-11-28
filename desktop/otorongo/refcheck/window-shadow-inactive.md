# refcheck: window-shadow-inactive

- Verdict: **no gallery reference** (REFERENCE-SCREENS §5), unverified
- Date: 2026-11-28
- Part: the WindowServer's window shadow for an inactive window, and the
  menu shadow (`ShadowArt.Kind.inactiveWindow`, `.menu`,
  `Packages/otorongo-windowserver/Sources/WindowServerCore/Art/ShadowArt.swift`)
- Checked by: `LiveSceneTests` (an inactive window's shadow is grey, lighter
  than the active `#9f9f9f` beside it), as a regression guard only

## Why there is no reference

Every Guidebook Gallery Mac OS X 10.2 window shot (`aboutgui`, `texteditor`,
`menu-1`, `openfile`, `font-1`, `calculator-1`, …) shows one window, active,
over white. Inactive windows appear only in the desktop shots (`full`,
`filemanager-*`, `copying-*`), where their shadows fall on the Aqua wallpaper
or on other windows, so the shadow cannot be separated from what is under
it. §5 step 1 (a second Jaguar source) and step 3 (compose from verified
parts) are what was used; step 2 (a capture from 10.2.8, a window shot of an
inactive window over a plain desktop) has not been done.

## Sources

- The active shadow, verified on three references (`texteditor-live`,
  `aboutgui-live`; METRICS.md "Window shadow").
- Apple, *Aqua Human Interface Guidelines* (2002), and period Jaguar
  behaviour: the active window's shadow is larger and darker than an
  inactive window's, which is how the front window stands out.

## What was drawn

- **Inactive window:** the active shadow's shape (a blurred rectangle,
  nothing above the window) at σ 4.5, 5 down, top edge 1.5 above that,
  50 % black: roughly two-thirds of the active shadow's reach and opacity.
- **Menu:** σ 2, 1 right and 2 down, 48 % black, matching METRICS.md "Menu
  shadow" (`#999999` just under the menu, to the right and below) at its
  darkest pixel only.

## Deviations (deliberate)

- the inactive window shadow is composed from the verified active shadow, smaller and lighter; its figures are not measured (no reference shows it on a plain background)
- the menu shadow matches only METRICS.md's single "Menu shadow" figure; its falloff is not measured
