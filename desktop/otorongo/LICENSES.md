# Licences of what Otorongo uses

Otorongo's own code is BSD-2-Clause ([LICENSE](LICENSE), [ADR-0002](docs/adr/0002-licence.md)).
Every dependency is listed here **before** it is added.

| Dependency | Licence | Used by | How |
|---|---|---|---|
| Swift runtime, stdlib, Foundation, Dispatch, XCTest, swift-testing | Apache-2.0 with Runtime Library Exception | all | toolchain |
| swift-syntax | Apache-2.0 with Runtime Library Exception | `otorongo-appkit` macros (build time only) | SwiftPM dependency |
| cairo | LGPL-2.1 or MPL-1.1 (used under MPL-1.1) | `otorongo-coregraphics` backend | dynamic link |
| pixman | MIT | `otorongo-coregraphics` | dynamic link |
| FreeType | FreeType License (FTL) | `otorongo-text` | dynamic link |
| HarfBuzz | MIT ("Old MIT") | `otorongo-text` | dynamic link |
| fontconfig | MIT-style | `otorongo-text` | dynamic link |
| libxkbcommon | MIT | later: AppKit, WindowServer | dynamic link |
| libwayland, wayland-protocols | MIT | later: AppKit, WindowServer | dynamic link |
| wlroots 0.20 | MIT | later: WindowServer | dynamic link |
| ADE (AbyssBSD desktop) Swift code, `e329b0c2^` | relicensed BSD-2-Clause by its owner (2026-11-27) | imports listed in [SALVAGE.md](docs/SALVAGE.md) | source |
| ADE protocol XML (`abyss-*-v1.xml`) | MIT | later: WindowServer, AppKit | source, MIT header kept |
| DejaVu fonts, Noto Sans (CI only) | Bitstream Vera / OFL-1.1 | tests | installed in CI |

Not used: anything GPL; GNUstep (LGPL; pending AbyssBSD-Rust's policy); Apple
APSL sources (pending the personality's Q1); Apple artwork, fonts or
screenshots.
