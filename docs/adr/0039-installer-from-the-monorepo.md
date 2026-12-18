# ADR-0039: The installer and desktop are the monorepo's; the tiling choice is Sway, then Scoria

- Status: Accepted (the owner, 2026-12-14). Amends [ADR-0026](0026-desktop-scoria.md) and
  [ADR-0033](0033-release-2-scope.md). **2026-12-18:** ADE is deprecated
  ([ADR-0041](0041-otorongo-is-the-desktop.md)), so the installer is built in the new repository
  instead; the Sway profile stands
- Date: 2026-12-14

## Context

The AbyssBSD monorepo (`https://github.com/JamesKane/AbyssBSD`, `desktop/`) has a working installer: an unprivileged
graphical interface (`Installer`, Swift) that builds a plan, a root service (`abyss-install`) that
checks and carries it out, and a live medium (`abyss/mk/live-image.sh`), tested by installing and
booting what it installed. ADR-0026 replaced it with Scoria components to be written here, and
ADR-0033 then gave Release 2 a new text installer. The owner has ruled that both were a
misalignment: the installer exists, and Scoria is one of the things it can install.

## Decision

1. **The installer is the monorepo's**, for Release 2 and after. It is realigned to this kernel and
   FreeBSD 15.1's userland there. No installer is written in this workspace: no text installer, and
   no `scoria-install` or `scoria-installd`.
2. **The live medium is built by the monorepo's recipe**, from this workspace's kernel, modules,
   `linker.hints` and loader, pinned to one commit. `cargo xtask` still makes this workspace's own
   images and runs its tests.
3. **The release's desktop is the monorepo's (ADE)**, a traditional desktop. The installer offers
   a tiling one beside it: RELEASE2.md §3's Sway profile, which stands in for Scoria until Scoria is
   ready and then gives way to it. Sway logs in with `ly`; Scoria keeps its own greeter and login
   daemon (`scoria-greetd`, `scoria-greet`).
4. **The loader stays here** (`boot/loader-efi`, ADR-0006), with INSTALLER.md §3's design.

## Consequences

- [INSTALLER.md](../INSTALLER.md) keeps the loader, and what an installed disk must hold. Its
  Scoria installer design is withdrawn.
- The installer is graphical and runs in a live ADE session. So its exit needs the monorepo's
  compositor to run on this kernel (on `gop-kms` at least), and Swift's runtime and FreeBSD's
  packages of its libraries on the medium. None of that has been tried on this kernel.
- Its plan is in the monorepo: `desktop/docs/INSTALLER-STRATEGY.md`.
- The monorepo's recipe and installer are amd64 only, so RELEASE2.md §5's aarch64 half is work
  not yet done or checked.
- A person installing chooses between a traditional desktop and a tiling one. The Sway profile
  is not written yet.
