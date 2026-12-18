<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the desktop

- Verdict: **compared by measurement and eye; no pixels judged.** The
  picture and the disk's icon are Otorongo's own and the label is in the
  substitute font, which leaves the tool nothing to judge.
- Date: 2026-12-01
- Reference: `empty` (REFERENCE-SCREENS §4.2)
- Render: `oto-finderscene --desktop out.png`; crops of both at 880,22
  144×100, side by side

## As measured

| What | `empty` | Otorongo |
|---|---|---|
| The disk picture's middle | 73 in from the right, 59 down | the same (a test pins it) |
| Its size | 48 points | 48 |
| The name | centred under it, white, bold, with a shadow below | the same, 12 points, baseline 37 under the picture's middle |

## Deviations (deliberate)

- the desktop picture is the theme's `wallpaper` (a plain sky blue), not
  Jaguar's photograph
- the disk is Tango's, with the Aqua pass
- the disk is named "Otorongo"; the render names it as the reference does
- the menu bar and the Dock are not in this render: they have their own
  records

## Composed, with no reference (REFERENCE-SCREENS §5)

A second icon and all after it (80 points from one down to the next, then a
column to the left, 100 over), what a selected icon looks like (a grey ground
behind the picture, the name on blue), and a long name (cut at its end).
