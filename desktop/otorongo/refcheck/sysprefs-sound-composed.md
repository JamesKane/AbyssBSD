<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Sound

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/SoundPane.swift` (PHASE6 S2), pane id `sound`

## Sources looked for

The gallery has no Sound pane. `volume` is the volume menu extra, not this pane, and is not used. §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Tabs | Sound Effects, Output, Input | tab view part (Phase 3) |
| Slider | "Output volume:" horizontal slider and a Mute check box | slider and check box parts |
| Rule | etched separator | General |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- Only the output volume and mute exist, kept in the defaults (`OtoOutputVolume`, `OtoOutputMuted`). Nothing reads them yet; the pane says so.
- The Sound Effects and Input tabs hold an honest "not built" text (Jaguar's alert list and input meter are absent); there is no "Show volume in menu bar".

Checked by tests (`SoundPane`'s suite under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
