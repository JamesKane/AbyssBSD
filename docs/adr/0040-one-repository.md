# ADR-0040: One repository for the kernel and the desktop

- Status: Proposed. Would amend [ADR-0026](0026-desktop-scoria.md) and
  [ADR-0039](0039-installer-from-the-monorepo.md)
- Date: 2026-12-16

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

## Consequences

- One commit identifies a release: kernel, loader, modules, desktop and medium.
- Scoria no longer has `scoria-greetd`, `scoria-greet` or `scoria-dbus-bridge`, and depends on a
  package of common services.
- The loader gains FreeBSD's `nextboot.conf` and a way to be told its root.
- The Radxa Dragon Q8B's FreeBSD work continues only in the fork's repository.
- The build server stays on FreeBSD.
