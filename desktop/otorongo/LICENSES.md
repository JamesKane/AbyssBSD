# Licences of what Otorongo uses

Otorongo's own code is BSD-2-Clause ([LICENSE](LICENSE), [ADR-0002](docs/adr/0002-licence.md)).
Every dependency is listed here **before** it is added.

| Dependency | Licence | Used by | How |
|---|---|---|---|
| Swift runtime, stdlib, Foundation, Dispatch, XCTest, swift-testing | Apache-2.0 with Runtime Library Exception | all | toolchain |
| swift-syntax | Apache-2.0 with Runtime Library Exception | `otorongo-appkit` macros (build time only) | SwiftPM dependency |
| cairo | LGPL-2.1 or MPL-1.1 (used under MPL-1.1) | `otorongo-coregraphics` backend | dynamic link |
| libjpeg-turbo | IJG licence and BSD-3-Clause (the SIMD parts are zlib); permissive, attribution in documentation | `otorongo-coregraphics` (`CGJPEG`, JPEG decoding for Preview, PHASE5 P5.0c) | dynamic link |
| libpng | libpng licence (zlib-style, permissive) | reached only through cairo's PNG reader | dynamic link, by way of cairo |
| pixman | MIT | `otorongo-coregraphics` | dynamic link |
| FreeType | FreeType License (FTL) | `otorongo-text` | dynamic link |
| HarfBuzz | MIT ("Old MIT") | `otorongo-text` | dynamic link |
| fontconfig | MIT-style | `otorongo-text` | dynamic link |
| libxkbcommon | MIT | `otorongo-windowserver`; later AppKit | dynamic link |
| libwayland, wayland-protocols | MIT | `otorongo-windowserver`; later AppKit | dynamic link; protocol XML copied into `Protocols/upstream` (xdg-shell, xdg-decoration, xdg-activation, ext-session-lock, ext-data-control, ext-foreign-toplevel-list, idle-inhibit, pointer-constraints, relative-pointer, text-input v3; 1.50) for the in-process test client |
| wlroots 0.20 | MIT | `otorongo-windowserver` | dynamic link |
| AppKit's client protocol XML: fractional-scale-v1, viewporter, cursor-shape-v1, ext-idle-notify-v1 (the idle lock), tablet-v2 (wayland-protocols 1.50; tablet-v2 because cursor-shape names its tool), plus xdg-shell, xdg-decoration and xdg-activation from `Protocols/upstream` | MIT (each file's header) | `otorongo-appkit` (`WaylandClient`, generated into `CWaylandProtocols`) | source, `Protocols/appkit`, headers kept |
| wlr-protocols XML (layer shell, output management, screencopy, foreign toplevel) | MIT / HPND (each file's header) | `otorongo-windowserver` | source, `Protocols/wlr`, headers kept |
| Test-client protocol XML: xdg-shell, presentation-time, xdg-decoration, ext-session-lock (wayland-protocols 1.50); wlr virtual pointer and virtual keyboard (from wlroots' tree) | MIT (each file's header) | `otorongo-windowserver` test clients (`oto-*`) | source, `Protocols/clients`, headers kept |
| libinput, libseat (seatd), libdrm, Mesa | MIT | `otorongo-windowserver`, through wlroots | dynamic link (wlroots's dependencies) |
| ADE (AbyssBSD desktop) Swift code, `e329b0c2^` | relicensed BSD-2-Clause by its owner (2026-11-27) | imports listed in [SALVAGE.md](docs/SALVAGE.md) | source |
| ADE protocol XML (`abyss-*-v1.xml`) | MIT | later: WindowServer, AppKit | source, MIT header kept |
| Otorongo's own protocol XML (`Protocols/otorongo-*-v1.xml`) | MIT | `otorongo-windowserver`; later the shell and AppKit | source, MIT header in each file |
| Noto Sans Regular, Bold 2.015 (system font) | OFL-1.1 | `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua/Fonts` | vendored, licence beside it |
| DejaVu Sans Mono 2.37 (monospace font) | Bitstream Vera + Arev | `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua/Fonts` | vendored, licence beside it |
| DejaVu Sans, Sans Bold 2.37 (fallback for missing glyphs; tests) | Bitstream Vera + Arev | Appearance `Themes/Fallback`, OtoText tests | vendored, licence beside it |
| Tango Icon Library 0.8.90 (icon sources) | Public domain (COPYING; per-file CC public domain dedication) | icon draw lists in `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua/icons/` (via `tools/icons/build-icons.sh`) | converted at build time; sources not vendored |

Not used: anything GPL; GNUstep (LGPL; pending AbyssBSD-Rust's policy); Apple
APSL sources (pending the personality's Q1); Apple artwork, fonts or
screenshots.

**Picture formats (PHASE5 P5.0c).** PNG goes through cairo (libpng), JPEG through
libjpeg-turbo, and GIF and TIFF are read by Otorongo's own code from the
format's published layout (no giflib, no libtiff), so no further library is
linked. LZW is unpatented (the patents ended in 2004).
