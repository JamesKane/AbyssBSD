# refcheck: a window's toolbar (`appkit-toolbar@menu-1`)

- Verdict: **PASS**, with the accepted traffic lights
- Date: 2026-11-30 (PHASE4 S5.4)
- Reference: `menu-1`, crop 14,0,595,80: System Preferences' title bar and
  toolbar
- The render is a live window: RefCheckApp's `toolbar` scene, an
  `NSToolbar` with System Preferences' labels

## Compared

The band's pinstripe, its foot line (#a3a3a3 at row 78), the title bar, the
toolbar button at its right, and what is between the items. Colour samples
beside the items match exactly.

## Not judged

- The icons (blank squares here), the labels and the title: Apple's art, and
  the substitute font. Masked.

## Deviations (deliberate)

- **Items stand by their labels' widths**, which are the substitute font's:
  "Show All" is a point narrower than Jaguar's, so the divider's dots are one
  column left of `menu-1`'s (70 for 71 in the crop). Their rows are the same,
  26 to 74, every third; seen in the two pictures, not in the scene, whose
  column check there would fail by that one column.

## Other screens

`mail-1`, a Cocoa application, has the same band and rows, disabled items
(faded icon, grey label) and a view item with its label under it. It was
measured and no scene made: its narrow items stand a few points wider apart
than ours would, perhaps by sizes of Mail's own. The Finder's toolbar
(`filemanager-2`) is its own parts (`finder.toolbar`; its dots are black,
not grey).
