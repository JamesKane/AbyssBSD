<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the Services menu

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-appkit/Sources/AppKit/NSServices.swift`,
  `TextEditMenus.app()` (PHASE5 T6)

## Sources looked for

The gallery has no open Services submenu; `full` shows the application menu
without it open. §5's first two steps (a second Jaguar source; captures from
10.2 itself) are **not done**: the menu stands at step 3 and is to be replaced
when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| The item | "Services" in the application menu after the separator that follows the About item, before Hide, with a submenu arrow | where Jaguar has it (the application menu's order, `full`) |
| The submenu | an ordinary `NSMenu`, drawn by `MenuTracker` | [menu-open-live@full.md](menu-open-live@full.md), [menu.md](menu.md) |
| Its items | the registry's titles, sorted; a title with `/` becomes a submenu named by the part before it (`TextEdit/New Window Containing Selection`) | Apple's documented `NSMenuItem` title form |
| An item that can't act now | disabled (grey), as any disabled menu item | [menu.md](menu.md) |
| A submenu | disabled when everything in it is | the same rule |
| An empty list | one disabled item, "No Services Apply" | Apple's wording |
| When it is filled | as the menu opens, from a registry kept 10 s and asked for within 0.5 s | a choice; Jaguar's menu was filled as it opened too |

The metrics, the type and the arrows are the menu parts' own, which are PASS.

## Deviations

- No key equivalents are shown (Jaguar shows the ones a service declares);
  none of ours declares one.
- The order is alphabetical by full title; Jaguar's is not documented.
- Jaguar groups by the provider's name in a submenu only when a provider says
  so in the title; ours does exactly that and no more.

Checked by tests and by `tools/smoke/services.sh` (a real round trip), not by
pixels.
