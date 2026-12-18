# Salvage plan: the ADE Swift tree

- Status: Phase 1's imports are done (§0). The rest waits for Phases 2–6.
- Date: 2026-11-27, updated 2026-11-28
- Source: `https://github.com/JamesKane/AbyssBSD` (git), commit **`e329b0c2^`** (= `5966f355`).
  This is the peak of the Swift desktop: 86,017 Swift lines, 119 SwiftPM
  targets, and no Foundation imports. Commit `e329b0c2` ("Rust R7h: Swift
  leaves") deleted it.
- Evidence: on 2026-11-27 an unmodified scratch extract built with Swift 6.3.1
  **on Linux** and passed 957 tests (1 skipped, 0 failed). It has **not** been
  rebuilt on FreeBSD for this plan. ADE's own docs report 62/62 on FreeBSD 15
  with `swift6` 6.3.2 at an earlier point. Spike D then rebuilt it on FreeBSD
  15.1 amd64 with Swift 6.4.0: 957 tests, 937 passed, 16 skipped, and the 4
  failures environmental ([spikes/D-ade-rebuild.md](spikes/D-ade-rebuild.md)).

## 0. What Phase 1 imported, and how it turned out

| ADE module | Now | Outcome |
|---|---|---|
| `cplatform`, `cproc`, `spawn` | `otorongo-platform` (`COtoPlatform`, `OtoPlatform`) | Imported and reshaped. Every fork is in C, made with `_Fork`, and every child resets signals with raw syscalls. Spawn-as-user, run-and-wait and `crypt` were dropped. Fixed S.2 (`strdup` after `fork`). Found: libc `sigaction` deadlocks a `_Fork` child; FreeBSD 15.1 reaps a child when its process descriptor closes; oversized `SOCK_SEQPACKET` records aren't flagged `MSG_TRUNC`. |
| `currentipc`, `menumodel` | `otorongo-ipc` (`OtoIPC`) | Imported, with the wire format kept and the corpus regenerated (`OTOM` magic). Now `SOCK_SEQPACKET`, where a truncated record closes the connection. Fixed `Command.retitled` and CRLF in GTK addresses. `pack()` no longer wraps oversized lengths. |
| `textmodel` | `otorongo-text` (`OtoTextModel`) | Imported as is, with its tests and the cross-language corpus. Find Previous fixed (Swift now matches the Rust port's corrected fixture). |
| `ctext`, `aquadraw/Text.swift` | `otorongo-text` (`OtoText`, `COtoText`) | Reshaped from a global face chain into font objects. Same techniques: two FreeType faces per font, fallback by coverage. |
| `aquadraw` (DrawList, Theme, Legibility) | `otorongo-appearance` | The parser and OKLCH mixing were kept; the runner was rewritten over `CoreGraphics`; the schema became named tokens in plists. **ADE's draw lists were rewritten from measurements, and its colour values dropped**: its look was similar to Jaguar but visibly wrong. `JaguarLists.swift`, `Drawing.swift`, `Chrome.swift` and ADE's theme were not imported. |
| `svgimport`, `svg2dl` | `otorongo-devtools` (`SVGImport`, `svg2dl`) | Imported with the Rust port's fixes, extended for Inkscape SVGs (`href` gradients, `gradientTransform`, even-odd fills), plus an Aqua pass. Used to build the icons from Tango 0.8.90. |
| ADE icons (`icons/*.dl`) | replaced | Rebuilt from Tango 0.8.90 (public domain). ADE's cursors are kept, unverified (no reference). |
| `cdraw` | not imported | `CoreGraphics` has its own three-pass blur (`CGBackend`); noise tiles are made in Swift. |
| `poolconfig`, `cpoolwatch` | not yet | Preferences use Foundation's `UserDefaults` (spike A). Hot reload of themes waits for AppKit. |

## 1. Verdicts

| Module (`desktop/de/…`) | LOC | Verdict | Becomes | Why |
|---|---|---|---|---|
| `aquadraw` (Theme, ThemeLoader, `DrawList`, `JaguarLists`, Cursors, Drawing, Chrome, Legibility) | 5.6 k | **Adapt: the machinery, not the look** | `Appearance` | The theme format, the interpreter and the build step are the best assets in the tree. The draw lists' *values* (geometry, gradients, colours) are **not trusted**: ADE's look is similar to Jaguar but visibly wrong. Every part is re-verified against the Guidebook Gallery references ([REFERENCE-SCREENS.md](REFERENCE-SCREENS.md)) before it is kept. Retarget from raw cairo to `CoreGraphics` (APPEARANCE §3). |
| `aquadraw/Text.swift` + `ctext` (C) | ~1.1 k | **Adapt** | text engine core | HarfBuzz/FreeType/fontconfig shaping, with a narrow C API. Build `NSLayoutManager` on top. |
| `cdraw` (C) | 87 | As-is (from HEAD) | `Appearance` | Noise and blur. Take HEAD's copy, which has the `c23ca190` fix. |
| `surface` | 4.1 k | **Adapt** | `WaylandClient` | A tested libwayland client with the listener-lifetime rules built in. Its delegate API is where `NSWindow` attaches. |
| `undertow`, `undertowbin`, `cwlroots` | 10 k + 1.9 k C | **Adapt** (subset) | `WindowServer` | Keep Backend, Seat, Scene, Metronome, decorations, layer shell, session lock, pointer constraints, explicit sync and output management. Keep Ebb as the basis for Exposé. Drop islands, shoals, and the agent and jail plumbing. |
| `textmodel` | 488 | **As-is** (+ CRLF fix) | text editing core | Pure and well tested. |
| `menumodel` | 280 | **As-is** (+ `retitled` fix) | menu vocabulary model | Dependency-free. |
| `menuwire` + `abyss-menu-v1.xml` | 585 | Adapt | menu service; `otorongo-menu-v1` | Rename. Fix the stalled-subscriber block. |
| `dbusmenus`, `dbus`, `dbusbridge`, `dbusportal` | ~3.1 k | Adapt | `dbus-bridge` | Needed for foreign menus and portals. Fix the reader bugs. Qt's `com.canonical.dbusmenu` code is at `894c55a9^`. |
| `currentipc` | 647 | **Adapt** (renamed; framing as-is) | service IPC framing | Small, clean, with cross-language fixtures. Move to `SOCK_SEQPACKET` (SERVICES §3). |
| `poolconfig`, `cpoolwatch` | 607 | Adapt | file watching, theme loading | Preferences move to plists, but the mmap/atomic-rename/kqueue-watch core is reusable. CRLF fix. |
| `spawn`, `pty`, `cplatform`, `cproc` | ~1.3 k | Adapt | `OtoPlatform`, Terminal | Unify the six fork/exec paths into one. Fix S.2 (`strdup` after `fork`). |
| `login`, `cpam` | 1.2 k | Adapt | `loginwindow` greeter | PAM shim and VT handling. |
| `anchor` | 993 | Reference | `loginwindow` session leader | The supervision `Policy` rules and the pdfork usage are worth copying; the plan format is not. |
| `portal` | 502 | Adapt | portal service | Descriptor-returning file chooser. |
| `vents`, `cvents`, `systemfacts`, `volumes`, `fathom` | ~2.5 k | Adapt as needed | menu extras, System Profiler, Disk Utility | devd, sysctl, battery, mixer, sndstat. |
| `settings`, `settingswire`, `settingsrun` | ~1.9 k | Adapt | `settings-helper` | Typed-plan root helper. CRLF fix. |
| `terminal` | 1 k | Adapt | Terminal.app's emulator core | VT parsing and key encoding. The UI is rewritten on AppKit. |
| `appbundles` | 382 | Adapt | `.desktop` → `.app` | Now writes `Info.plist` (ADR-0006). |
| `svgimport`, `svg2dl` | 664 | Adapt | theme build tools | Apply the `abaf5f2f` fixes. |
| `aquademo` | 414 | Adapt | golden/smoke driver | |
| **`aqua`** (toolkit + every app) | 19.7 k | **Reference only** (behaviour, not looks) | behavioural spec for menu bar, Dock, Finder, Preferences, TextEdit | It has no view, responder or control hierarchy: each scene is an enum case painted procedurally. That is the wrong architecture for AppKit, but it is the best spec for what each screen does. |
| `model`, `agent`, `fetch`, `vocab`, `jails`, `jaild`, `jailkeeper`, `install*` | ~6 k | Discard | none | AbyssBSD product features outside Otorongo's scope. |
| `Tests/*` | 16 k | With their modules | | XCTest. TextModel, MenuModel, CurrentIPC, PoolConfig and the theme/draw-list parts of AquaTests carry over directly. |

Still-current **data** at HEAD: `desktop/themes/aqua` (theme.ini, `draw/*.dl`,
icons), `desktop/fonts/`, `desktop/protocols/*.xml`,
`desktop/abyss/tests/golden/{linux,freebsd}` (105 PNGs). The goldens record
what ADE drew, not what Jaguar drew. They are useful for regression testing
while porting, and never as the fidelity reference.

## 2. The rules that come with the code

These are ADE `HANDOFF.md` §2.x, at `e329b0c2^:desktop/docs/HANDOFF.md`:

- §2.2/2.3: listener structs outlive their proxies, and every event at
  the bound version gets a handler.
- §2.4: strict concurrency vs globals: `nonisolated(unsafe)` only for
  single-threaded caches, documented.
- §2.6: two `FT_Face`s per font (shaping vs cairo).
- §2.11: protocol-extension-only methods dispatch statically, so do not rely
  on them for overriding. This matters for AppKit's API shape (ADR-0003).
- §2.66: SwiftPM does not recompile across `@_exported import`. Import
  directly.
- §2.93: bind interfaces through `*_iface` pointer values, never
  `withUnsafePointer` (release builds hand over a stack copy).
- §2.94: wlroots signal data may be NULL.
- §2.114: VT switches destroy DRM outputs, and re-entrant callbacks inside
  the event wait cause access-conflict traps.

## 3. Known bugs to re-apply

The Rust port found 17 bugs in the Swift code. 13 were fixed only in Rust
(listed in `desktop/docs/BACKLOG.md` around line 203), and 4 were fixed in
`abaf5f2f`. Every resurrected module must check this list, using the Rust
crate at HEAD as the corrected reference.

- CRLF files read as one line: PoolConfig, Settings editors, Keymaps,
  Fathom, SystemFacts.
- D-Bus reader hung or crashed by a peer; `dbusbridge` failing every
  descriptor.
- `MenuService` blocking on a stalled subscriber; `Command.retitled`
  dropping `writes` *(the latter fixed in Phase 1)*.
- The jail plan's `hasPrefix` comparing by `Character`.
- undertow forgetting a self-closed window's place.
- Installer trapping on wire sizes.
- Find Previous missing at the end of the text. *(Fixed in Phase 1.)*
- SWIFT-6.4 S.2: `Seat.spawnDetached` calling `strdup` after `fork`. *(Fixed in
  Phase 1: every fork is now in `COtoPlatform`.)*

## 4. How to import

Import one module at a time, with its tests, into the Otorongo package. The
commit message names the source commit and path, so provenance is traceable.
**Relicensing confirmed by the owner (2026-11-27):** imported ADE code is
relicensed BSD-2-Clause with SPDX headers. ADE's MIT protocol XML keeps its
MIT headers.

```sh
R=~/Projects/OS/AbyssBSD; DEST=~/Projects/desktop/Otorongo/import
# Swift sources of a module, excluding the Rust port files that sat alongside:
git -C $R ls-tree -r --name-only 'e329b0c2^' -- desktop/de/textmodel \
  | grep -vE '/(src|examples|tests)/|Cargo\.toml$|build\.rs$' \
  | xargs git -C $R archive 'e329b0c2^' | tar -x -C $DEST --strip-components=2
git -C $R archive 'e329b0c2^' desktop/Tests/TextModelTests | tar -x -C $DEST
# Qt dbusmenu (removed earlier):
git -C $R archive '894c55a9^' desktop/de/dbusmenus desktop/Tests/MenuModelTests | tar -x -C $DEST/qt
# Current data:
git -C $R archive HEAD desktop/themes desktop/fonts desktop/protocols desktop/abyss/tests/golden | tar -x -C $DEST
```

Import order follows the roadmap. `textmodel`, `menumodel`, `currentipc`, the
platform shims, `aquadraw`'s parser and `ctext` are done (§0). Next are the
`undertow` subset (Phase 2) and `surface` (Phase 3).
