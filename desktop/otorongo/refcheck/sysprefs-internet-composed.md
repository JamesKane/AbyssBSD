<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Internet

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/InternetPane.swift` (PHASE6 S2), pane id `internet`

## Sources looked for

The gallery set has no Internet pane (`references.tsv` lists none; the `settings` references are menu, appearance, display, screensaver, keyboard, mouse, timedate, international, accessibility and power). §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Tabs | iTools, Email, iDisk, Web | tab view part |
| Fields | "Email Address:" and "Home Page:" | text field part, 13 px labels |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- iTools and iDisk are Apple's online services: those tabs say they are not available. The e-mail address and the home page are kept in the defaults (`OtoInternetEmail`, `OtoInternetHomePage`) and saved when Return ends editing. The pane makes no network access.

Checked by tests (`HardwareInternetPanesTests` under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
