# ADR-0002: BSD-2-Clause and clean provenance

- Status: Proposed
- Date: 2026-11-27

## Context

To be adoptable by AbyssBSD-Rust, Otorongo must meet that project's ADR-0007
(BSD-2-Clause; GPL never consulted) and its personality design's licence
table (§8), which leaves APSL-2.0 and LGPL open.

## Decision

- Otorongo code is **BSD-2-Clause**, with SPDX headers on every file.
- MIT inputs (ADE's protocol XML, Wayland protocol files) keep their
  headers.
- **Never consulted:** GPL sources, Darling in particular.
- **Not consulted until AbyssBSD-Rust decides:** GNUstep (LGPL) and Apple's
  APSL-2.0 sources (CF, objc4, AppKit-adjacent open source).
- **Allowed references:** Apple's public documentation, the shape of the
  public API as published (class, method and constant names, declared
  behaviour), Cocotron (MIT), and the author's own ADE code.
- **Dependencies by linking** are permissive or weak-copyleft system
  libraries: wlroots (MIT), libwayland (MIT), cairo (LGPL-2.1/MPL-1.1, used
  under MPL), pixman (MIT), FreeType (FTL), HarfBuzz (MIT), fontconfig
  (MIT), xkbcommon (MIT), the Swift runtime and Foundation (Apache-2.0 with
  Runtime Library Exception), mDNSResponder (Apache-2.0), CUPS (Apache-2.0).
- No Apple artwork, fonts or screenshots are shipped. The fonts actually
  shipped (Noto Sans, OFL-1.1; DejaVu, Bitstream Vera and Arev) and the icon
  sources (Tango 0.8.90, public domain) are recorded in
  [LICENSES.md](../../LICENSES.md), which is the dependency register.

## Consequences

- Each new dependency's licence is recorded in `LICENSES.md` before it is
  added.
- The personality's choice on APSL-2.0 may later allow (but never require)
  consulting Apple's open source.

## Amendment (2026-11-30): LGPL, dynamically linked

The owner, asked whether the LGPL-licensed GTK menu protocol file may be read:
"Dynamically linked LGPL is fine. It doesn't infect our code with GPL
disease."

How it is applied to `gtk_shell1` (the lead's reading, for the owner to
correct): a protocol file isn't a library, and code generated from it would
be compiled into whatever includes it. So the XML, the code generated from it
and the C that includes that code go in **a directory and a shared library of
their own, under the LGPL, linked dynamically**. BSD-2-Clause code calls the
library's exported functions and includes none of the generated headers. The
library is recorded in `LICENSES.md` before it is added.

**GPL is still never consulted**, including the GPL compositors that implement
this protocol. Qt's and KDE's menu protocols aren't covered: they stay out.
GNUstep is still not consulted.
