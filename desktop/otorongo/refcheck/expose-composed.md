<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: Exposé and the window effects

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3). Mac OS X 10.2 has no Exposé
  (it arrived in 10.3), and the gallery set has no capture of a minimise, a sheet's
  slide or a menu fading, so none can be compared. Nothing here is accepted against a
  reference.
- Date: 2026-12-17
- Code: `Packages/otorongo-windowserver/Sources/WindowServerCore/Effects.swift`,
  `EffectsMath.swift`; docs/EFFECTS.md

## Sources looked for

The gallery's `macosx102/` has stills only. Tiger captures (`~/.cache/otorongo/reference/tiger-104/`)
are not Jaguar references and were not used. ADE's Ebb was read for behaviour only.

## What is composed

| Part | As composed | From |
|---|---|---|
| Slot outline | three points, Aqua selection blue (0.24, 0.45, 0.86) round the hovered slot | a choice; the window's own frame is untouched |
| Slot label | a white 88 % plate, 22 points high, with the title drawn by the theme's own `window.title` part (the title bar's text), centred under the slot | a choice |
| Layout | Ebb's grid: whole windows scaled down only, aspect kept, gap 24, a short last row centred | Ebb (behaviour) |
| Desktop | not dimmed | 10.3's Exposé shows the desktop as it is |
| Minimise | smoothstep over 250 ms, to the Dock | Jaguar's feel, from memory; unmeasured |
| Genie | 8 px strips, bottom edge leading | an approximation (no mesh in the renderer) |
| Sheet | slides down 200 ms from its resting top | Jaguar's feel; unmeasured |
| Menu | fades 150 ms | from the brief |

## Deviations

- The genie is stair-stepped (strips), not smooth.
- Exposé's label and outline have no Jaguar counterpart; they should be re-checked when
  a Panther/Tiger capture is taken as that big cat's seed (themes by big-cat version).
