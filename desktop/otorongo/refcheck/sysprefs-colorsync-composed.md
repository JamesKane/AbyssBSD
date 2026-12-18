<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, ColorSync

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/ColorSyncPane.swift` (PHASE6 S2), pane id `colorSync`

## Sources looked for

The gallery set has no ColorSync pane (`references.tsv` lists none; the `settings` references are menu, appearance, display, screensaver, keyboard, mouse, timedate, international, accessibility and power). §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Tabs | Profiles, Workflow | tab view part |
| Pop-up | "RGB Default:" with sRGB and Generic RGB | pop-up part |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- Only the RGB default exists, kept in the defaults (`OtoColorSyncRGB`); there is no profile list, no CMYK, gray, input or output default, and no colour matching reads the choice. The Workflow tab says it is not built. (The registry lists ColorSync with no icon; it shows the generic one.)

Checked by tests (`HardwareInternetPanesTests` under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
