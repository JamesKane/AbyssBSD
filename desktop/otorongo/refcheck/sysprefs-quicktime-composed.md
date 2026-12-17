<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, QuickTime

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/QuickTimePane.swift` (PHASE6 S2), pane id `quickTime`

## Sources looked for

The gallery set has no QuickTime pane (`references.tsv` lists none; the `settings` references are menu, appearance, display, screensaver, keyboard, mouse, timedate, international, accessibility and power). §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Tabs | Plug-In, Connection, Streaming, Media Keys | tab view part |
| Controls | "Play movies automatically when they are loaded" check box; "Connection Speed:" pop-up | check box and pop-up parts |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- Only autoplay and the connection speed are kept (`OtoQuickTimeAutoplay`, `OtoQuickTimeSpeed`); Streaming and Media Keys say they are not built; the media player does not read the values yet and the pane says so.

Checked by tests (`HardwareInternetPanesTests` under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
