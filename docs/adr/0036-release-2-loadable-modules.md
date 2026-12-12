# ADR-0036: Loadable modules in Release 2, for drivers, OpenZFS and pf

- Status: Accepted (the owner, 2026-12-12)
- Date: 2026-12-12

## Context

[ADR-0021](0021-driver-selection-and-modules.md) chose per-ISA driver tables, done, and loadable
modules for large, rarely present drivers, to land before the first native GPU driver. The modules
were not built, [ADR-0033](0033-release-2-scope.md) does not list them, and the GPU drivers are
linked into every kernel: about 470 KB of x86_64 text and 590 KB of aarch64 text that most machines
never run ([MODULES.md](../MODULES.md) §2.1). Those drivers also use kernel crates directly, so the
cost of moving them behind a module boundary grows with each change.

Release 2 adds OpenZFS and `pf`, which FreeBSD ships as `zfs.ko` and `pf.ko`. RELEASE2.md §2 has
ZFS linked into the kernel. Neither is written, so deciding now costs no rework.

## Decision

1. **Loadable modules are part of Release 2** (amends ADR-0033), as MODULES.md §10's steps S2 to S8.
2. **A module need not be a driver.** `zfs` and `pf` are modules, with a module context that owns
   their registrations so that unload stays the framework's work (MODULES.md §5.4). This widens
   ADR-0021 decision 2.
3. **The boundary is checked before it is built.** A spike on `panthor` compares ADR-0021
   decision 3 (no kernel symbols) with symbol linking, and proves C in a module. Decision 3 stands
   unless the spike's result changes it, by another ADR.
4. **This is decided before the OpenZFS ADR**, which then designs ZFS as a module.

## Consequences

- ADR-0005 is further amended: OpenZFS is loaded, not linked in.
- A ZFS root needs the loader to preload `zfs.ko`, so preload moves from "when something needs it"
  into Release 2.
- A UFS system carries no ZFS code, and a system without `pf_enable` no `pf`.
- `drmn` splits by vendor, and the GPU drivers are reworked for the boundary.
- M-Z waits on the module loader for its ZFS root, not for its porting work, which can be built
  linked in first (MODULES.md G6 is the same for it).
- The release has one more subsystem to finish.
