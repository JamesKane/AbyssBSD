# ADR-0004: standard Wayland protocols first; Otorongo protocols optional

- Status: Proposed
- Date: 2026-11-27

## Context

Otorongo apps, and later the personality's Mach-O apps, may run under
Otorongo's WindowServer, Scoria's `scoriad`, Sway or other compositors. ADE
relied on its own `abyss-menu-v1`/`abyss-window-v1` protocols and on
server-side decorations.

## Decision

- Everything AppKit needs to work correctly uses standard protocols only.
- AppKit draws its Aqua theme frame **client-side**. The WindowServer draws
  Aqua frames only for foreign windows that request server-side decorations.
- `otorongo-menu-v1`, `otorongo-window-v1` (sheets, drawers, levels, lower)
  and `otorongo-shell-v1` are probed enhancements. Without them, menus become
  an in-window strip and sheets become centred modal panels. So is
  `otorongo-application-v1` (proposed): without it, hiding an application
  only takes its windows down.
- Shell-only protocols are offered only on a privileged socket.

## Consequences

- Otorongo apps look right under any compositor, and act fully like Jaguar
  only under Otorongo's.
- There are two decoration paths (client for native, server for foreign),
  and both draw from the same theme data.
