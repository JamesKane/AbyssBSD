# refcheck: the Dock's click-and-hold menu

- Verdict: **composed, not verified** (REFERENCE-SCREENS §5, step 3)
- Date: 2026-11-30 (PHASE4 S3.6)
- Render: none kept. It runs in the session smoke run, which chooses Quit in it

## Sources

| §5 step | State |
|---|---|
| 1. A second Jaguar source | **Not searched** for this record. The `macosx102` set Otorongo has fetched shows no Dock menu |
| 2. Our own capture from 10.2.8 | None: no such system is available here |
| 3. Composed from verified parts | Done: it is an ordinary menu (`menu`, `menu.highlight`, `menu.separator`, as `menu-open-live@full` passes them), with no part of its own. **Not reviewed as a picture** |

## Unverified

- Its look. Jaguar's Dock menu may well differ from a menu bar's (shape,
  tail toward the tile, translucency): nothing here says it doesn't.
- Where it opens: above the tile, its left edge on the tile's.
- The rows, their order and wording: the windows' titles, "Keep in Dock" or
  "Remove from Dock", "Quit" or "Open". "Show In Finder" waits for the Finder.
- The half second a button is held for it.
- The dimming of a pressed tile's icon.

## An application's own items (`applicationDockMenu`, PHASE6 S5, 2026-12-17)

Still **composed, not verified**: the `macosx102` set shows no Dock menu, so there is
no reference for where the application's items sit.

- Composed rule: the application's items first, then a separator, then the Dock's own
  rows (windows, Keep in Dock / Remove, Quit / Open). Mac OS X of that era put an
  application's items at the top of its tile's menu (from memory, unverified); the
  look of every row is the ordinary menu's (`menu`, `menu.highlight`, `menu.separator`).
- Submenus open as in any menu; a disabled item is dimmed; a checkmark shows.
- Not drawn: item images (the wire carries them; the Dock's menu does not show them yet),
  key equivalents (a Dock menu shows none).
- The application is asked each time the menu opens, and the Dock waits at most half a
  second for it: a slow application costs the menu that moment, never its standard rows.
- Tests: `ApplicationDockMenuTests` (order, enablement, ask-and-show, choose) and
  `DockMenuTests` (AppKit) and `DockMenuWireTests` (wire).
