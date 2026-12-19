# ADR-0040: One repository for the kernel and the desktop

- Status: **Superseded** (2026-12-18) by [ADR-0041](0041-otorongo-is-the-desktop.md) and the v2
  migration plan (`MIGRATION-V2.md`, decided 2026-12-17). Decisions 1 and 2 were replaced by the plan
  (see [Revision](#revision-2026-12-18)); decisions 3 and 4 were withdrawn by ADR-0041; decision 5
  (test machines need no FreeBSD partition) stands and is carried by
  [ONE-REPOSITORY.md](../ONE-REPOSITORY.md) §5. The text below is kept as history. It would have
  amended [ADR-0026](0026-desktop-scoria.md) and [ADR-0039](0039-installer-from-the-monorepo.md)
- Date: 2026-12-16; revised 2026-12-18

## Context

ADR-0039 makes the AbyssBSD monorepo's installer and desktop (ADE) part of Release 2. That leaves the
product in two repositories, with one pinning commits of the other. The monorepo also carries forks
of FreeBSD, `drm-kmod` and its firmware, from when the product was a FreeBSD fork. This kernel uses
none of them. Scoria's design repeats several services ADE already has. The scope and its evidence
are in [ONE-REPOSITORY.md](../ONE-REPOSITORY.md).

## Decision

1. **This tree is merged into the monorepo at its root**, with its history and commit IDs unchanged.
   `AbyssBSD-Rust` is then archived.
2. **The forks leave the tree:** the `src`, `kmod/drm` and `firmware` submodules and the in-tree
   `kmod/drm-msm`. Their repositories are archived, with tags on the commits we cite. History is not
   rewritten. This tree's rules on GPL code apply to the whole repository.
3. **ADE is an option at install time**, beside the tiling desktop and no desktop.
4. **System services are written once.** Login, the D-Bus bridge and portals, system settings,
   application jails and hardware facts are ADE's, used by either desktop over CurrentIPC.
   Compositors, toolkits, shells and configuration stay separate.
5. **Test machines need no FreeBSD partition.** A known-good AbyssBSD is the firmware's default and
   the system under test is started once. Stock FreeBSD for performance runs is on removable media.

## Revision (2026-12-18)

The owner's migration plan (`MIGRATION-V2.md`, written 2026-12-17, with a rehearsal script) changes where
the tree goes. Decisions 1 and 2 become:

1. **A new repository, v2, is built; the old monorepo is not merged into.** This tree is its root, with
   history and commit IDs unchanged. Otorongo (the new desktop) comes in under `desktop/otorongo/`, with
   its history rewritten under that prefix, so its commit IDs change. The old monorepo, `AbyssBSD-Rust`
   and Otorongo are archived with a pointer. Only `docs/boards/` and the part of `ports/` Release 2 still
   needs come over from the old monorepo. The migration runs after the ZFS and desktop work in flight has
   landed.
2. **The forks are not carried**, as before: tag the cited commits (`f12c9f4ee6` in `freebsd-src`,
   `e90c912900` in `drm-kmod`) and archive the repositories. `kmod/drm-msm` is not carried either. No
   history is rewritten here.

**Settled afterwards.** ADE is not imported (it stays in the archived monorepo, as a reference), and on
2026-12-18 [ADR-0041](0041-otorongo-is-the-desktop.md) deprecated it, made Otorongo the desktop and
deferred Scoria. Decisions 3 and 4 name ADE's installer and services, and are withdrawn; the installer
is built in the new repository. Decision 5 is unaffected.

**Rehearsed 2026-12-18** (clones only; nothing pushed): Rust `main` is an ancestor of v2 `main`, all seven
tags keep their IDs, the tree outside `desktop/otorongo/` is byte-identical to Rust `main`, Otorongo's 502
commits and file set carry over, `Package.swift` paths resolve, and `git fsck` is clean. The path
rewrites the move needs (93 lines, in about 70 files) are done by `tools/migrate/rewrite-paths.sh`.

## Consequences

- One commit identifies a release: kernel, loader, modules, desktop and medium. (In v2, the desktop is
  Otorongo; see the revision above for what happens to ADE's installer.)
- Scoria no longer has `scoria-greetd`, `scoria-greet` or `scoria-dbus-bridge`, and depends on a
  package of common services.
- The loader gains FreeBSD's `nextboot.conf` and a way to be told its root.
- The Radxa Dragon Q8B's FreeBSD work continues only in the fork's repository.
- The build server stays on FreeBSD.
