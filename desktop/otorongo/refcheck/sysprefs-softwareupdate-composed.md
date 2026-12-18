<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Software Update

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/SoftwareUpdatePane.swift` (PHASE6 S2), pane id `softwareUpdate`

## Sources looked for

The gallery has no Software Update pane. §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Tabs | Update Software, Installed Updates | tab view part |
| Controls | "Update software automatically" and Check Now, dimmed | check box and push button |
| Message | "Software Update is not available." and a line saying nothing uses the network | 13 and 11 px labels |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- No update service and **no network access**: the controls are dimmed and both tabs say updates are not available. Jaguar's schedule pop-up and the installed-updates list are absent.

Checked by tests (`SoftwareUpdatePane`'s suite under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
