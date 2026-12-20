# refcheck: the Dock's click-and-hold menu

- Verdict: **rows verified** against the 2002 HIG (2026-12-20); **look composed, not verified** (REFERENCE-SCREENS §5, step 3)
- Date: 2026-11-30 (PHASE4 S3.6)
- Render: none kept. It runs in the session smoke run, which chooses Quit in it

## Sources

| §5 step | State |
|---|---|
| 1. A second Jaguar source | **Found (2026-12-20):** Apple, *Aqua Human Interface Guidelines* (June 2002), chapter 3, "Dock Menus" (p. 43) and Figure 3-2, "The iTunes Dock menu": a running iTunes, its menu open above its tile. The `macosx102` set Otorongo has fetched shows no Dock menu |
| 2. Our own capture from 10.2.8 | None: no such system is available here |
| 3. Composed from verified parts | The rows are now as the source; the look is still an ordinary menu (`menu`, `menu.highlight`, `menu.separator`, as `menu-open-live@full` passes them). **Not reviewed as a picture** |

The figure (not kept here: §3 handling rules) shows, top to bottom: the one window, "iTunes", with a
small window glyph before its title; a separator; the application's items "Play", "Next Song", "Previous
Song" (dimmed); a separator; "Show In Finder"; "Quit". The guidelines' text: "The menu lists the
application's open windows and contains the Show In Finder and Quit commands. If the tile has not been
permanently added to the Dock, the command Keep In Dock also appears", and "Application-specific items
appear above the standard Dock menu items." It opens "when a user presses and holds the mouse button on
your application's tile".

## Verified (rows)

- Order: the windows, then the application's items, then the Dock's: separators between the groups.
- Wording and capitals: "Keep In Dock", "Show In Finder", "Quit".
- Keep In Dock only for a tile not kept.

## Deviations and what is still unverified

- **Its look (a recorded deviation).** Figure 3-2's menu is a balloon: square-cornered at the top, with a
  pointer at the bottom centre aiming at the tile, and the tile's running triangle below it. Ours is the
  ordinary menu with its left edge on the tile's. The balloon is not drawn yet; nor is the window glyph
  before each window's title.
- "Remove from Dock" for a kept tile and "Open" for one not running: no source shows them (Jaguar's way to
  take a tile out is to drag it off, which the Dock cannot do yet). Kept until that exists.
- Where Keep In Dock sits among the Dock's rows (put first, before Show In Finder): the text names it, the
  figure (a kept tile) does not show it.
- The Finder's tile: no Quit, no Keep or Remove, no Show In Finder (it would show itself). What Jaguar's
  Finder tile offers with no window open is not in the source; ours has no menu then.
- The Trash's tile has no menu; minimised windows' tiles have none.
- The half second a button is held for it; the dimming of a pressed tile's icon.

## An application's own items (`applicationDockMenu`, PHASE6 S5, 2026-12-17)

Where they sit is now verified by the HIG's Figure 3-2 (above).

- Superseded 2026-12-20: the application's items were put first, from memory. Figure 3-2
  puts them between the windows and the Dock's own rows, which is now the order.
- Submenus open as in any menu; a disabled item is dimmed; a checkmark shows.
- Not drawn: item images (the wire carries them; the Dock's menu does not show them yet),
  key equivalents (a Dock menu shows none).
- The application is asked each time the menu opens, and the Dock waits at most half a
  second for it: a slow application costs the menu that moment, never its standard rows.
- Tests: `ApplicationDockMenuTests` (order, enablement, ask-and-show, choose) and
  `DockMenuTests` (AppKit) and `DockMenuWireTests` (wire).
