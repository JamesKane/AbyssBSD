# ADR-0008: install layout; applications live in `/usr/local/Applications`

- Status: **Accepted** 2026-12-17 (owner, Phase 7 planning)
- Date: 2026-12-17

## Context

Packages install under the ports `PREFIX` (`/usr/local`). Mac developers and Jaguar users expect a top-level
`/Applications` ([ROADMAP §5](../ROADMAP.md) left the choice open). `lsd` searches `~/Applications`, `/Applications`
and `/System/Applications`; `loginwindow` finds its components beside itself; resources come from `Bundle`, never from
`.build/` ([ARCHITECTURE §6](../ARCHITECTURE.md)).

## Decision

- **Applications install in `/usr/local/Applications`**, inside `PREFIX`, so packages need no mtree entry or root-level
  directory. `lsd`'s default search path gains it; `OTO_APPLICATION_DIRS` still overrides. Finder presents the
  directory as the top-level Applications. `/Applications` is an optional symlink that a site may add; it is not
  shipped.
- Layout under `PREFIX`: `bin/` (user programs: `loginwindow`, `WindowServer`, `open`, `defaults`, `otorongo-bundle`),
  `libexec/otorongo/` (session components: Dock, SystemUIServer, Finder, `lsd`, `pbs`, `notifyd`, `bootstrapd`,
  `dbus-bridge`, `settings-helper`, `oto-lock`, `oto-greeter`, menu extras), `share/otorongo/` (themes, fonts, resource
  bundles), `Applications/` (bundles), `etc/` (defaults, `rc.d`, PAM service).
- `loginwindow` finds components in `libexec/otorongo` beside the `bin` it was started from (the layout, not its own
  directory); a development tree keeps working through the existing environment overrides.

## Consequences

A staged install (`tools/stage-install.sh`) must run the session with `.build/` absent. Ports plists are generated
from the staged tree. A site that wants `/Applications` makes the symlink; nothing in the code assumes it.
