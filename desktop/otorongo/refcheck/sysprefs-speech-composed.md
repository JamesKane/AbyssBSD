<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Speech

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/SpeechPane.swift` (PHASE6 S2), pane id `speech`

## Sources looked for

The gallery set has no Speech pane (`references.tsv` lists none; the `settings` references are menu, appearance, display, screensaver, keyboard, mouse, timedate, international, accessibility and power). §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Tabs | Speech Recognition, Text to Speech | tab view part |
| Controls | "Voice:" pop-up (Default, Female, Male) and "Speaking Rate:" slider | pop-up and slider parts |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- Speech recognition is not built (its tab says so). The voice and rate are kept in the defaults (`OtoSpeechVoice`, `OtoSpeechRate`); there is no synthesiser, so nothing speaks, and the pane says so. Jaguar's voice names (Victoria, Fred…) are not used.

Checked by tests (`HardwareInternetPanesTests` under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
