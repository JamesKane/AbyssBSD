<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the Dock preferences pane

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/DockPane.swift`,
  `Tests/SystemPreferencesPanesTests/DockPaneTests.swift` (PHASE6 S2)

## Sources looked for

The gallery has no Dock pane. §5's first two steps (a second Jaguar source; a capture from
10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a
source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| The window and the caption column | 595 wide, right-aligned 13 px captions ending at x 240, controls from x 248 | [sysprefs-general.md](sysprefs-general.md) (General's rhythm) |
| "Dock Size:", "Magnification:" sliders | the slider without ticks; "Small"/"Large" and "Min"/"Max" in 11 px under the ends; the magnification slider dim until its box is checked | [appkit-slider@power-1.md](appkit-slider@power-1.md) |
| "Magnification: On" | the check box | [appkit-checkbox-on@display-1.md](appkit-checkbox-on@display-1.md) |
| "Position on screen:" | three radios side by side (Left, Bottom, Right) | [appkit-radio-on@appearance-1.md](appkit-radio-on@appearance-1.md) |
| "Minimize using:" | the pop-up, Genie Effect and Scale Effect | [appkit-popup@appearance-1.md](appkit-popup@appearance-1.md) |
| "Animate opening applications", "Automatically hide and show the Dock" | check boxes under the pop-up | as above |
| The rule | the separator | [appkit-separator@appearance-1.md](appkit-separator@appearance-1.md) |

## What it keeps

In the Dock's own domain, `org.otorongo.dock`, under Jaguar's `com.apple.dock` names as
remembered (unverified): `tilesize` (16 to 128), `magnification`, `largesize`,
`orientation` (`left`, `bottom`, `right`), `mineffect` (`genie`, `scale`), `launchanim`,
`autohide`. The Dock program (`Sources/Dock/main.swift`) reads `magnification` and
`largesize` at start; the rest waits for the effects work (PHASE6 S4).

## Deviations

- Jaguar's pane drew small and large Dock pictures at the slider's ends; here they are words.
- Whether the checkbox for magnification sat beside its slider or above it is not known;
  here the slider sits under it.
- Changes reach a running Dock only when it is next started: there is no notification yet.

Checked by tests, not by pixels.
