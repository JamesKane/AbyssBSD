<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Sharing

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/SharingPane.swift` (PHASE6 S2), pane id `sharing`

## Sources looked for

The gallery has no Sharing pane. §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Computer Name | a field and a Set button | text field and push button |
| Services | a primary box holding a Remote Login check box and its description | box and check box parts |
| Notes | 11 px labels | General |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- System-wide: the name goes to `settings-helper` as `.setHostName`, Remote Login as `.setSharing(.remoteLogin, enabled:)`, through an injected sender, and only while the padlock is open (`isUnlocked`). A name the helper would refuse is not sent.
- The helper does not apply `setSharing` yet (it answers `failed`); the pane shows that answer and puts the box back. The state is not read back from the system.
- Jaguar's Services table with Start/Stop, and the Firewall and Internet tabs, are absent.

Checked by tests (`SharingPane`'s suite under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
