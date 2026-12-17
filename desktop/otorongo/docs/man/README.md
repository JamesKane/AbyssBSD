<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Manual pages

Written in mdoc. Read one with `man ./otorongo-bundle.1` (or `mandoc`/`groff -mandoc -Tutf8 FILE`).

| Page | About |
|---|---|
| [otorongo-bundle(1)](otorongo-bundle.1) | make `Name.app` from a SwiftPM product |
| [open(1)](open.1) | start an application, open a document or show a folder |
| [otorongo-session(8)](otorongo-session.8) | start a desktop session (the page is the installed script's, `@PREFIX@` is its install prefix) |

**There is no `defaults(1)` page, because there is no `defaults` tool.** [ADR-0006](../adr/0006-app-bundles-and-plists.md)
says `defaults(1)` is provided and [ADR-0008](../adr/0008-install-layout.md) lists it in `bin/`, but no package defines an
executable of that name and `tools/stage-install.sh` installs none (December 2026). Preferences are plists in
`~/.config/<domain>.plist`; read and write them with `UserDefaults`, or edit the XML. The page will be written with
the tool.

`otorongo-bundle`'s flags may grow; its page describes the interface of December 2026, and `otorongo-bundle --help` prints
the current one.
