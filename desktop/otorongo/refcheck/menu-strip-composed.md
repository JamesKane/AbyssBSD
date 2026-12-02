<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the in-window menu strip

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-01
- Code: `Packages/otorongo-appkit/Sources/AppKit/MenuStrip.swift` (PHASE4 S6.3,
  ADR-0004)

## Sources looked for

None: Jaguar has no in-window menus. A native application shows them in a
strip across its document windows only where the compositor offers no
`otorongo_menu_manager_v1`, so that no menu bar shows them (sway, labwc,
Hyprland). §5's first two steps cannot apply; it is composed from the menu
bar's verified parts, as SystemUIServer draws the bar.

## What is composed

| Part of the strip | As composed | From |
|---|---|---|
| The band | `menubar`, 22 high, the window's width; drawn 6 px wider each side and clipped, so its black screen corners don't show | [menubar.md](menubar.md), [menubar-live@empty.md](menubar-live@empty.md) |
| A title | 14-point chrome type, 9 before the text and 11 after, baseline 16 down; the titles touch | the bar's title metrics, [menubar-title-live@full.md](menubar-title-live@full.md) |
| The application's menu | its name in bold (the bundle's `CFBundleName`, else the process name), first | the bar, `full` |
| An open title | `menubar.highlight` over the title's slot, the words white | [menubar.highlight.md](menubar.highlight.md) |
| An open menu | `MenuTracker`'s, hung from the title's bottom-left corner | [menu-open-live@full.md](menu-open-live@full.md) |
| Where | under the title bar, above a toolbar; the content keeps its size and the frame grows | a choice (the toolbar's rule) |

The metrics are the theme's (`tokens/menubar.plist`), the same values as
MenuBarCore's `MenuBarMetrics`. Every record cited above is a PASS.

## Reviewed against `full`

A strip with `full`'s titles (Address Book, File, Edit, View, Card, Window,
Help; Address Book open), rendered offscreen 475 wide, was stacked by eye
under `full`'s bar from x=45 (where Address Book begins, after the Apple
menu), 22 rows each. The band, its two rules, the open title's blue and its
white bold words, the baseline and the weights agree. The titles' places
differ by a few pixels either way (Address Book is 115 wide here and 117 in
`full`; Help begins about 4 px later): the substitute font's widths, which
the bar has too
([menubar-title-live@full.md](menubar-title-live@full.md)). Nothing moved, so
the golden stands. The renders: `OTO_STRIP_PNG=<prefix> swift test --filter
MenuStripTests` writes the open, menu and inactive states; the golden is
`Tests/AppKitTests/Goldens/appkit/menu-strip.png` (the title bar and the
strip, active).

## Deviations (deliberate, or not yet done)

- **No Apple menu**: it is the shell's, and there is no shell here.
- **The first title starts 9 px from the window's left edge**, where the
  bar's starts after the Apple menu's slot. A choice.
- **Dimmed when behind**: when its window is neither key nor main, or the
  application isn't active, the titles are grey (`menubar.inactiveText`,
  #808080, the grey of a disabled menu item, itself unverified). Jaguar's
  bar never dims, so there is nothing to check this against. The band
  itself is unchanged: `menubar` has no `inactive` state, and its verified
  list is not edited for a screen Jaguar doesn't have. Also grey while a
  modal window runs, when the strip takes no press.
- **Highlight on press only**: as in the bar, a title is highlighted while
  its menu is open, not when the pointer is merely over it.
- **Titles that don't fit** run off the window's right edge, clipped; no
  overflow menu.
- **No menu extras**, no clock: the strip has the application's menus only.
