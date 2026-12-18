# ADR-0041: Otorongo is the desktop; ADE is deprecated; Scoria is deferred

- Status: Accepted (the owner, 2026-12-18). Amends [ADR-0026](0026-desktop-scoria.md) and
  [ADR-0039](0039-installer-from-the-monorepo.md), and withdraws decisions 3 and 4 of
  [ADR-0040](0040-one-repository.md)
- Date: 2026-12-18

## Context

Three desktops were in play: ADE, the old monorepo's Swift desktop (ADR-0018, ADR-0039); Scoria, a
Rust tiling desktop planned in this workspace (ADR-0026); and Otorongo, a Mac OS X 10.2 work-alike in
Swift that has been built since (a separate repository, to become `desktop/otorongo/` in v2, see
`MIGRATION-V2.md`). The Sway profile (ADR-0039) already gives the tiling user a working desktop from
stock packages.

## Decision

1. **ADE is deprecated.** It stays in the archived old repository as a reference. It is not imported
   into v2 and is not a release target.
2. **Otorongo is the desktop**, and is far enough along for the project's goals.
3. **Scoria is deferred indefinitely.** The Sway profile does enough for the user class Scoria was for.
   No `scoria/` directory is created, and nothing in the roadmap waits on Scoria. `DESKTOP.md` stays as a
   draft design.

## Consequences

- ADR-0040's decision 3 (ADE as an install-time option) and 4 (services written once, ADE's, shared with
  Scoria) are withdrawn: neither desktop they name is carried. Its decision 5 (test machines without a
  FreeBSD partition) and its fork removal (decision 2) are unaffected.
- **The installer is built in the new repository** (the owner, 2026-12-18), not taken from ADE
  (ADR-0039's `Installer` and `abyss-install`). Its design starts from `INSTALLER.md` and the
  `cargo xtask install` flow already used for test machines.
- **Left open, not settled here:** which login screen the Sway profile and Otorongo use, since ADE's
  login daemon goes (`ly` is the earlier fallback). Spikes S1 to S3 of `ONE-REPOSITORY.md` §3 were about
  ADE and are void.
- Documents that still describe Scoria or ADE as the plan (`DESKTOP.md`, `INSTALLER.md`, `RELEASE2.md`,
  `ROADMAP.md` §M-D, ADR-0018, ADR-0026) are not rewritten by this record; each should be read with it.
