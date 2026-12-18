<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: Graphite, composed from Blue

- Verdict: **composed, unverified** (REFERENCE-SCREENS §5, step 3). No Graphite reference exists:
  `~/.cache/otorongo/reference/macosx102/` has 98 captures, none of them Graphite
  (`appearance-1` and `-2` show the General pane's pop-up, not the look). Tiger captures are not Jaguar references.
- Date: 2026-12-17
- Code: `Packages/otorongo-appearance` (`Painter.recoloured`, `Color.graphite`, `Appearance.variant`),
  `Themes/Aqua/tokens/graphite.plist`, AppKit's `ColorVariantFollower.swift`, General's popup.

## Sources looked for

The gallery set (above); ADE's look is not a reference. The 2002 Aqua HIG says only that Graphite is
an alternative colour scheme. **Owed:** a capture of 10.2 with Graphite chosen (the installer or the PowerBook).

## What is composed

Graphite is Aqua Blue with its colour taken out: the same parts, the same geometry, the same gel and relief.
A part drawn in the `graphite` state resolves every colour through one rule (the numbers are in
`tokens/graphite.plist`): for hues from 205° to 310° (OKLCH; Aqua's blues sit at 240–265°, the disclosure
triangles run to ~300°, fading over 20° at each end) chroma is scaled to 0.16, lightness and alpha kept. Reds,
yellows and greens (the traffic lights) are outside the range and stay. A colour `graphite.<token>` would
replace `<token>` outright; there are none yet.

| Part | As composed |
|---|---|
| Default button, pressed button, pop-up and pull-down arrows, stepper | grey gel with a faint cool cast |
| Check mark and dash, radio dot, slider thumb | the same, grey |
| Scroll thumb and its track tint, progress bar and barber pole | grey |
| Menu and menu-bar highlight, list, browser and text selection, focus ring | grey (selection `#bfd8fa` becomes a pale grey-blue) |
| Disclosure triangles, list header sort, tab selection, segmented selection | grey |
| White buttons, fields, window pinstripe, title bars, traffic lights | unchanged |
| Icons, cursors, the Aqua Blue wallpaper | **not recoloured** (the variant does not touch lists in `icons/`, nor `wallpaper`) |

Renders: `Tests/AppearanceTests/Goldens/graphite/` (69, from `Goldens/graphite.plist`: each Blue golden's
part with the `graphite` state), reviewed side by side with the Blue goldens by eye on 2026-12-17.

## Deviations (from what 10.2 may have drawn)

- 10.2's Graphite artwork was drawn by hand, not derived: its greys may be a little lighter or warmer than a
  chroma scale gives, and its pressed or default buttons may differ in contrast. Unknown until a capture.
- The highlight-colour pop-up (General) is a separate choice and is not wired to the selection colour here.
- Title bars and the traffic lights were the same in Blue and Graphite as far as is known; not checked.

## How it is chosen

General's Appearance pop-up stores `AppleAquaColorVariant` (1 Blue, 6 Graphite) and posts
`AppleAquaColorVariantChanged` (object `blue` or `graphite`) through `notifyd`. A program takes the
preference when `NSApplication.finishLaunching` runs, follows the notification, and redraws its windows.
`Appearance.variant` is Blue until a program calls `followPreference()`, so tests and tools render Blue.
Programs that do not run `NSApplication` (the WindowServer's frames, Dock, menu bar) must call it themselves
and listen: **not done** here (their packages were not mine to edit).

## Tests

`GraphiteTests` (preference values; menu highlight loses its cast; default-button lightness kept; the close
light stays red) and the `graphite` golden group. Not covered by a test: the live notification and redraw.
