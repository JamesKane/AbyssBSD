# refcheck: the system menu (where Jaguar's Apple menu is)

- Verdict: **composed, not verified** (REFERENCE-SCREENS §5, step 3)
- Date: 2026-11-30 (PHASE4 S2.9)
- Render: `oto-barshot system` (the real `MenuBar` and `MenuTracker`, drawn
  offscreen); not kept in the tree

## Sources

| §5 step | State |
|---|---|
| 1. A second Jaguar source | **Not searched** for this record. The `macosx102` set Otorongo has fetched shows no open Apple menu |
| 2. Our own capture from 10.2.8 | None: no such system is available here |
| 3. Composed from verified parts | Done: `menubar`, `menubar.highlight`, `menu`, `menu.highlight`, `menu.separator`, `menu.submenu`, with the metrics `menu-open-live@full` passes |

`menubar.system` is Otorongo's **placeholder mark**; the owner supplies or
approves one (PHASE4 P4.0e).

## What was reviewed against `full`

The menu hangs under its title, 19 px rows, 12 px separators, text 21 px in,
submenu arrows at the right: as the open application menu in `full`.

## Unverified

- The items and their order (from memory and ADE's menu), and their wording.
- The grey of disabled rows (no reference shows one), and that a disabled
  row's submenu arrow stays dark, as drawn here.
- Which items Jaguar enables with nothing running.
- Everything but About This Computer and Log Out is disabled because it
  isn't built (D13), not because Jaguar disables it.
