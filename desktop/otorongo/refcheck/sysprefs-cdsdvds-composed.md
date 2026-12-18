<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, CDs & DVDs

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/CDsDVDsPane.swift` (PHASE6 S2), pane id `cdsDvds`

## Sources looked for

The gallery set has no CDs & DVDs pane (`references.tsv` lists none; the `settings` references are menu, appearance, display, screensaver, keyboard, mouse, timedate, international, accessibility and power). §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Pop-ups | "When you insert a music CD / picture CD / video DVD:", each Ask what to do, Open Finder or Ignore | pop-up part, 13 px labels |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- Jaguar's choices name applications (iTunes, iPhoto, DVD Player) that do not exist here; the three actions are generic. Choices are kept in the defaults (`OtoDiscMusic`, `OtoDiscPicture`, `OtoDiscVideo`); no disc service reads them yet and the pane says so.

Checked by tests (`HardwareInternetPanesTests` under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
