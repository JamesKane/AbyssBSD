# ADR-0009: user-visible names are working names, kept in one table

- Status: **Accepted** 2026-12-17 (owner, Phase 7 planning)
- Date: 2026-12-17

## Context

[ROADMAP §5](../ROADMAP.md) asks whether the shipped names may reuse Finder, Dock, Aqua and System Preferences.
Apple's API identifiers (`NSWindow`) are a separate, well-trodden question (GNUstep, Cocotron); this ADR is about the
shipped programs.

## Decision

- Packages, bundles and screens keep the Jaguar names (Finder, Dock, System Preferences, TextEdit, Terminal, Preview,
  Activity Monitor) as **working names**. The reference screens and the Mac-developer story depend on them.
- Every user-visible name sits in one table, [NAMES.md](../NAMES.md): the display name, the bundle identifier, the
  package and port names, and where each appears. A rename is a change to the table, a mechanical edit of the places it
  lists, and a refcheck rerun, not a search of the tree.
- The table is the answer to a trademark objection, not a legal opinion. No Apple logo, icon or sound ships
  ([the panther mark](../../Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua/Marks) replaces the Apple one).

## Consequences

`docs/NAMES.md` is owed by Phase 7 S1; ports and bundle scripts read their names from the table where they can.
