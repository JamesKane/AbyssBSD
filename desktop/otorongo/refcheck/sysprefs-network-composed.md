<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Network

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/NetworkPane.swift` (PHASE6 S2), pane id `network`

## Sources looked for

The gallery has no Network pane. §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| List | a bezeled scroll view with a table: Interface, Kind, Index | Activity Monitor's table |
| Configure | a pop-up (Using DHCP, Manually), dimmed | pop-up part, disabled state |
| Notes | 11 px labels | General |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- The list is read with `if_nameindex`; **changing a configuration is not built**, and nothing is written to the system.
- Jaguar's Show: pop-up and the TCP/IP, DNS, Proxies and Ethernet tabs are absent. Interface kinds are named from the interface name only (a guess: loopback, wireless, network).

Checked by tests (`NetworkPane`'s suite under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
