<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Manual pages

Written in mdoc. Read one with `man ./otorongo-bundle.1` (or `mandoc`/`groff -mandoc -Tutf8 FILE`).

| Page | About |
|---|---|
| [otorongo-bundle(1)](otorongo-bundle.1) | make `Name.app` from a SwiftPM product |
| [defaults(1)](defaults.1) | read and write preference domains |
| [open(1)](open.1) | start an application, open a document or show a folder |
| [otorongo-session(8)](otorongo-session.8) | start a desktop session (the page is the installed script's, `@PREFIX@` is its install prefix) |

`defaults(1)` reads and writes the preference domains, `~/.config/<domain>.plist` ([ADR-0006](../adr/0006-app-bundles-and-plists.md)).

`otorongo-bundle`'s flags may grow; its page describes the interface of December 2026, and `otorongo-bundle --help` prints
the current one.
