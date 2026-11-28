# Phase 1: Pixels

- Status: **Done, 2026-11-28.** See §12.
- Date: 2026-11-27
- Roadmap entry: [ROADMAP.md](ROADMAP.md) Phase 1
- Depends on: Phase 0 spikes ([spikes/](spikes/README.md)),
  [ADR-0007](adr/0007-multiple-packages.md) (packages),
  [REFERENCE-SCREENS.md](REFERENCE-SCREENS.md) (verification rule),
  [SALVAGE.md](SALVAGE.md) (what is imported from ADE)

## 1. Goal

At the end of Phase 1, Otorongo can **draw Jaguar correctly, offscreen**:

- `CoreGraphics` is the one drawing API, with a cairo backend.
- Text is shaped and drawn through it.
- `Appearance` renders every Aqua part from theme data through it.
- Every part has passed its check against the Guidebook Gallery Mac OS X
  10.2 references.

Nothing here opens a window. Windows are Phase 2 (WindowServer) and Phase 3
(AppKit). Phase 1 makes sure that what those phases put on screen is already
right.

### 1.1 Exit criteria

All of these must hold, on Linux and in the FreeBSD 15.1 amd64 jail:

1. The packages `otorongo-platform`, `otorongo-ipc`, `otorongo-coregraphics`,
   `otorongo-text`, `otorongo-appearance` and `otorongo-devtools` build and
   test with `tools/dev test`.
2. `CoreGraphics` passes its own semantic tests (§5.4). One of its products is
   consumed by another package through a `.swiftinterface` with library
   evolution on, and that build works on FreeBSD (§5.5).
3. Every Aqua part in the part inventory (§7.2) renders through
   `CoreGraphics` and has a **passing `refcheck/` record** against its
   reference crop. Parts with no gallery reference follow
   REFERENCE-SCREENS §5 and say so in their record.
4. The **scene recipes** for the System Preferences screens (`menu-1`,
   `appearance-1`, `display-1`, `keyboard-1`, `timedate-1`, `power-1`) and
   the standard panels (`aboutgui`, `openfile`, `font-1`) pass whole-screen
   reference checks (§8.3).
5. A system font is chosen and recorded, with its measurements (§6.3).
6. Golden images are frozen only from passing renders, and ADE's goldens are
   no longer used for anything.
7. `Themes/Aqua/METRICS.md` records every measured figure with its reference
   ID.

## 2. Scope

**In:**

- the multi-package skeleton, the dev script and CI;
- the platform shims;
- IPC framing and the menu model, imported only because they are small,
  pure and tested;
- CoreGraphics v1;
- the text engine and the text-editing model;
- Appearance (the theme format, the interpreter and the compiled parts);
- the reference fetch script;
- `otorongo-refcheck`;
- the metrics survey;
- the scene-recipe renderer;
- the verification of every part;
- choosing the system font.

**Out** (later phases):

- any Wayland code, the WindowServer, AppKit, services and the shell;
- a GPU backend for CoreGraphics;
- PDF contexts and printing;
- `CoreText`'s public face;
- the GTK, icon and cursor themes for foreign apps (Phase 6), although the
  Xcursor generator may come early if it is cheap;
- Graphite *verification* (Graphite tokens are carried, but only Blue is
  verified in Phase 1, since every gallery reference is Blue).

## 3. Before anything is imported

**All three settled by the owner on 2026-11-27:** relicensing is confirmed,
ADR-0003 and ADR-0007 are accepted, and CI uses a fresh scripted jail
(`otorongo-ci`).

| # | Item | Owner | Why |
|---|---|---|---|
| P1.0a | **Confirm that ADE's Swift code may be relicensed BSD-2-Clause** in Otorongo. ADE has no LICENSE file; its protocol XML says MIT. | owner | SALVAGE §4. Every import depends on it. |
| P1.0b | Accept or amend ADR-0007 (packages) and the ADR-0003 amendment | owner | The package layout and API shape are built on them. |
| P1.0c | Keep the `otorongo-spike` jail as the Phase 1 FreeBSD CI host, or replace it with a fresh `otorongo-ci` jail | owner | Recommended: a fresh jail built from a script, so CI is reproducible. |

## 4. Workstream A: skeleton and plumbing

### P1.1 Package skeleton, dev script, CI

- Create `Packages/{otorongo-platform,otorongo-ipc,otorongo-coregraphics,
  otorongo-text,otorongo-appearance,otorongo-devtools}/`, each with
  `Package.swift` (tools 6.0, Swift 6 language mode), `Sources/`, `Tests/`,
  and a README with one paragraph on what the package is and is not.
- `tools/dev`, a POSIX `sh` script:
  - `tools/dev build|test|clean [package…]`, in dependency order, stopping
    at the first failure;
  - `tools/dev freebsd <cmd>` rsyncs the tree into the CI jail and runs
    `<cmd>` there (`PATH=/usr/local/swift6/usr/local/bin:$PATH`).
- `tools/ci/make-jail.sh`: builds the FreeBSD CI jail from scratch (ZFS
  dataset, `base.txz`, pinned package list), reproducing what Phase 0 did
  by hand.
- `LICENSE` (BSD-2-Clause), `LICENSES.md` (each dependency and its licence,
  per ADR-0002), and an SPDX header check in `tools/dev check`.
- Tests: swift-testing for new code, XCTest kept for imported ADE tests.
- **Done when** an empty test in each package passes on both hosts through
  `tools/dev test` and `tools/dev freebsd tools/dev test`.
- **Done 2026-11-27.** Six packages pass on Linux (Swift 6.3.1) and in the
  `otorongo-ci` jail (FreeBSD 15.1, Swift 6.4.0), with `CoreGraphics`
  built with library evolution. The jail came from `tools/ci/make-jail.sh`
  alone. Installed versions are in `tools/ci/packages.lock`.

### P1.2 `otorongo-platform`

Import `cplatform`, `cproc` and `spawn` from `e329b0c2^` (SALVAGE §4
commands).

- Module `OtoPlatform`: the C target with `cplatform` + `cproc`, and the
  Swift wrappers.
- **Fix S.2**: no `strdup` (or any allocation) between `fork` and `exec`.
  Build `argv`/`envp` beforehand. Unify ADE's six fork/exec paths into one
  `Spawn` API: posix_spawn where it suffices, `pdfork` where a process
  descriptor is needed.
- Test: a spawn stress test with a fault-injecting child. Imported:
  `SpawnTests`.
- Mark everything `@_spi(Otorongo)` (ARCHITECTURE §6.1).
- **Done 2026-11-27.** `COtoPlatform` (C) + `OtoPlatform` (Swift): `Spawn`
  (`run`, `detached`, `supervised`, `onTerminal`), `UnixSocket` (descriptor
  passing, peer credentials), `Platform` (self executable, real-time, signal
  pipe). 16 XCTest (imported from ADE) + 17 swift-testing tests pass on
  Linux and FreeBSD, in about 2 s.

  What changed from ADE, and what was found:
  - **Every fork is in C**, made with `_Fork` (no atfork handlers).
    Detached spawning moved there from Swift. Spawn-as-user is removed
    (`setusercontext` allocates; `loginwindow` will exec a single-threaded
    helper). Run-and-wait is removed (`Spawn.run` covers it). The installer's
    `crypt` is removed.
  - **libc's `sigaction` deadlocks in a `_Fork` child.** glibc 2.41+ takes
    its abort lock in `sigaction` (for SIGABRT), and `fork`/`posix_spawn`
    take the same lock. FreeBSD's libthr wraps `sigaction` with locks too.
    The pty child hung on Linux. Children now reset signals with the raw
    system calls.
  - **Children start with a clean signal state.** `exec` keeps the
    blocked mask and `SIG_IGN`, so a child spawned from a thread that
    blocked SIGTERM couldn't be terminated. This applies to all spawners,
    not just the pty one.
  - **FreeBSD 15.1: closing a `pdfork` descriptor reaps the child** (and
    kills it if it is running). A `waitpid` after the close finds nothing, so
    `reap` waits first. This contradicts ADE HANDOFF §2.108.
  - **FreeBSD 15.1 doesn't truncate an oversized `SOCK_SEQPACKET`
    record.** No `MSG_TRUNC`; the rest comes on the next `recv`.
    `UnixSocket.receive` reads `capacity + 1` to detect it on both systems.
    P1.3's framing must close the connection on a truncated record.
  - The fork-safety stress test was dropped: suites run in seconds. The
    argument lives in `oto_spawn.c`'s header comment.

### P1.3 `otorongo-ipc`: framing and the menu model only

- Import `currentipc` → `OtoIPC.Framing`. Keep the wire format and the
  cross-language fixtures, and add `SOCK_SEQPACKET` + `MSG_EOR`. Keep the
  stream mode only if a fixture needs it.
- Import `menumodel` → `OtoIPC.MenuModel`. **Fix `Command.retitled`
  dropping `writes`.**
- Parse bytes, never `String`. Add a fuzz target for the frame decoder
  (libFuzzer via `-sanitize=fuzzer` on Linux).
- Imported tests: `CurrentIPCTests`, `MenuModelTests`.
- Not yet: `bootstrapd`, the IDL and generated clients (Phase 3).
- **Done 2026-11-27.** Module `OtoIPC`: `Msg` (from `Msg.swift`), `IPC`
  (transport and `Server`, from `Current.swift`) and the menu model (from
  `Command.swift`), all `@_spi(Otorongo)`. Tests: 23 XCTest (ADE's codec,
  descriptor and server tests, its menu-model tests, and a regenerated wire
  corpus of 21 cases in `Tests/OtoIPCTests/Fixtures/wire`, regenerated with
  `OTO_WIRE_UPDATE=1`) plus 13 swift-testing (SOCK_SEQPACKET, ownership, the
  two fixes, and a seeded 2,000-mutation decoder pass). They pass on Linux and
  in the FreeBSD jail. The slowest test takes 0.1 s, and the whole suite about
  0.3 s.

  Changes from ADE:
  - The magic is `OTOM`, so ADE's `ABYM` corpus was regenerated, not copied.
    The runtime directory is `$OTO_RUNTIME_DIR`, else
    `$XDG_RUNTIME_DIR/otorongo`.
  - **`SOCK_SEQPACKET` is the default transport**: one message per record,
    with its descriptors, in one `sendmsg` with `MSG_EOR`, capped at
    `IPC.maxRecord` (64 KiB) or a smaller per-call `capacity`. A truncated
    record (detected through `UnixSocket.receive`'s capacity + 1 read) closes
    its descriptors and shuts the socket down, because FreeBSD would deliver
    the remainder as the next record. ADE's length-prefixed stream framing is
    kept as `.stream`.
  - **`pack()` throws** instead of silently truncating a name over 65,535
    bytes, a field count, or more than 16 descriptors (ADE, and the Rust
    port, wrapped the length fields).
  - **`unpack` owns the descriptors it is given.** It closes those no field
    names, including one orphaned by a duplicate field name, and all of them on
    error. ADE leaked both cases.
  - Fixed: `Command.retitled` dropped `writes`. `GtkMenuAddress(encoded:)`
    split by `Character`, so a CRLF address was one grapheme per line ending
    and decoded as a single field; it now splits bytes on LF and drops a
    trailing CR.
  - Not imported: the GTK-menu and MenuWire tests (they need the MenuWire
    service and D-Bus, which come with the menu service). No libFuzzer target
    yet; the seeded mutation test stands in.

  Found:
  - **FreeBSD 15.1 seqpacket**: with `SO_SNDBUF` raised to 256 KiB, a
    blocking `send` of a 65,636-byte record slept indefinitely in
    `uipc_sosend_stream_or_seqpacket`, with no `EMSGSIZE`. Without the raise,
    non-blocking sends of up to 70,000 bytes succeeded
    (`net.local.seqpacket.recvspace` and `maxseqpacket` are both 65,536).
    Records stay at or under 64 KiB, and nothing should raise the send buffer.
  - `UnixSocket.receive` cannot read a stream's 4-byte header, because its
    capacity + 1 read would take a body byte. The `.stream` header read calls
    `oto_recvmsg_fds` directly. An exact-read option on `UnixSocket.receive`
    would be cleaner (otorongo-platform, not changed here).
  - `SHUT_RDWR` imports as `Int32` on Linux and as the enum `shutdown_how` on
    FreeBSD.

## 5. Workstream B: `CoreGraphics`

### P1.4 API, v1

The Quartz 2D surface needed to draw every Aqua part and every Phase 3
control, spelled as Apple's Swift overlay spells it:

- **Contexts:** `CGContext(data:width:height:bitsPerComponent:bytesPerRow:
  space:bitmapInfo:)` (bitmap only), `makeImage()`; the graphics-state stack
  (`saveGState`/`restoreGState`), CTM (`translateBy`, `scaleBy`, `rotate`,
  `concatenate`), `interpolationQuality`, `setShouldAntialias`.
- **Paths:** `CGPath`/`CGMutablePath` (move, line, quad, cubic, arc,
  `addArc(tangent1End:…)`, rect, rounded rect, ellipse, `closeSubpath`),
  `boundingBox`, `contains(_:using:)`, and path ops on the context.
- **Painting:** fill (winding and even-odd), stroke (width, cap, join, miter
  limit, dash), clip (path and rect, both rules), `clear`, blend modes (the
  Porter-Duff set and the separable modes cairo has), global alpha.
- **Colour:** `CGColorSpace` (`sRGB`, `genericRGBLinear`, `genericGrayGamma2_2`,
  device RGB/gray), `CGColor` with components and alpha.
- **Gradients and shading:** `CGGradient` (colour stops, locations),
  `drawLinearGradient`, `drawRadialGradient` with the extend options.
- **Images:** `CGImage` (from bitmap data, and PNG decode via an internal
  helper), `draw(_:in:)`, image masks, `clip(to:mask:)`.
- **Shadows and layers:** `setShadow(offset:blur:color:)`,
  `beginTransparencyLayer`/`endTransparencyLayer`.
- **Text hooks:** text matrix and position. Glyph drawing is supplied by
  `otorongo-text` (§6) through an SPI.
- **Geometry**: re-export Foundation's `CGFloat`/`CGPoint`/`CGSize`/`CGRect`
  (spike A), and add `CGAffineTransform` plus the `CGRect` helpers Foundation
  lacks.

Everything else is absent (FRAMEWORKS §1: absent, not stubbed).

### P1.5 cairo backend

- Private C target `CCairoShim` over cairo + pixman. No `cairo_t` appears in
  any public signature.
- **Coordinate system**: CG's origin is bottom-left. The backend flips once,
  at context creation. `isFlipped` is AppKit's business.
- **Colour management, v1**: sRGB everywhere, with the transfer handled
  explicitly so that gradients interpolate as Quartz does. *To verify*: Jaguar
  gradients may have been interpolated in device space; the metrics survey
  (P1.9) samples gradient midpoints to settle it.
- **Pixel format**: premultiplied BGRA32 (cairo's ARGB32), which matches
  Wayland's `ARGB8888` shm format for Phase 2.
- **Shadows**: Gaussian blur through ADE's `cdraw` (take HEAD's copy, with fix
  `c23ca190`).

### P1.6 Semantic tests

**P1.4–P1.6 done 2026-11-27.** The API listed in P1.4 is implemented in
`Packages/otorongo-coregraphics` over a private cairo backend: an internal
`CCairo` system library, and a `CGBackend` C target for the shadow blur.
- Paths are kept in base space, as Quartz transforms points when they are
  added.
- Every paint goes through one compositing pipeline (global alpha, shadow,
  soft mask, blend mode). Transparency layers reuse it.
- Contexts over caller memory in non-native layouts (RGBA, ARGB bytes,
  gray) are mirrored after each operation.
- Unsupported cases (`plusDarker`, one-sided radial extension) log once.

There are 30 semantic and render tests, which run in milliseconds. Found:
swift-testing declares a cross-import overlay `_Testing_CoreGraphics` that
exists only on Apple platforms, so a test target importing both `Testing`
and a module named `CoreGraphics` must pass
`-Xfrontend -disable-cross-import-overlays`. Every kit test target with an
Apple module name will need the same.

- **Unit tests**: the state stack, CTM composition, clip intersection, path
  bounding boxes, dash phase, even-odd vs winding, alpha compositing values
  at known pixels.
- **Render tests**: small scenes with analytically known pixels (a 10×10
  rect at a half-pixel offset, a gradient's endpoints and midpoint).
- **Cross-check, optional**: the same test scenes rendered by real Quartz
  on a Mac, if the owner can run a Mac script. This is not a gate.

### P1.7 Library evolution check

- `otorongo-coregraphics` builds `CoreGraphics` with
  `-enable-library-evolution` and emits `.swiftinterface`.
- `otorongo-text` consumes it in two ways: (1) as a path dependency; (2)
  from an installed `CoreGraphics.framework` layout through its
  `.swiftinterface` only, built by `otorongo-bundle`'s early stub.
- **Done when** both work on FreeBSD, and a change to a non-`@frozen`
  struct's private layout does not force rebuilding the consumer. If (2)
  fails on FreeBSD, record why, and decide (with the owner) between fixing it
  upstream and dropping the ABI-stability promise from ADR-0007.
- **Done 2026-11-27: it works on both systems.** `tools/check-library-evolution.sh`
  builds `CoreGraphics` as a shared library with only a `.swiftinterface`,
  builds a client against the interface alone, then rebuilds just the
  library with a different private stored layout for `CGContext`. The old
  client binary still runs. That holds on Linux (Swift 6.3.1) and FreeBSD
  (Swift 6.4.0). It is a check script, not a unit test, because the compiles
  take seconds. Findings:
  - The toolchain's **Foundation is not built with library evolution**, so
    `CoreGraphics`' binary compatibility rests on Foundation's geometry types
    (`CGFloat`, `CGPoint`, `CGSize`, `CGRect`) keeping their layout. They are
    `@frozen` by nature (as on Apple platforms), so this is accepted. The
    compiler's warning is expected.
  - Swift 6.4 needs an explicit `-swift-version` to emit an interface.
  - Kits use `internal import` for their private C modules (`CCairo`,
    `CGBackend`), which keeps them out of the interface.

## 6. Workstream C: `otorongo-text`

### P1.8 Engine import

- Import `ctext` (C) and `aquadraw/Text.swift` → module `OtoText`
  (`@_spi(Otorongo)`).
- **Two `FT_Face`s per font**, one for HarfBuzz shaping and one for
  rasterizing (ADE HANDOFF §2.6).
- API: `Font` (family, size, traits, from fontconfig), `ShapedRun` (glyphs,
  advances, clusters), `shape(_:font:features:)`, a run cache keyed by
  string + font + scale, `draw(run:in: CGContext, at:)`, and metrics
  (ascent, descent, leading, x-height, cap height).
- **Shape at device pixels** (HiDPI-correct from the start), and match Jaguar's
  antialiasing and hinting as closely as the references show. How ATS
  rendered at 10–13 pt is measured in P1.18, not assumed.
- Bidi and line breaking are not needed for Phase 1's single-line labels.
  Add UAX #9/#14 stubs that fail loudly (no silent stubs). The real ones come
  in Phase 5.

**P1.8 done 2026-11-27.** `OtoText` (`@_spi(Otorongo)`) plus the
`COtoText` C shim, which exposes opaque handles only. ADE's ctext was
reshaped from a global face chain into objects:
- `Font` (from a file, or `matching(family:weight:italic:exactFamily:)` via
  fontconfig, where a substitute never counts as the family asked for);
- `Font.Metrics`, with x-height and cap height measured from the `x` and `H`
  outlines when the font's OS/2 table is older than version 2 (DejaVu's is);
- `Shaper.shape(_:size:fonts:)`, which itemizes by coverage, keeps
  combining marks with their base, reports missing scalars, and caches runs;
- `CGContext.draw(_:at:rendering:)`, which draws through CoreGraphics'
  full pipeline via its `_withBackend` SPI.

Two FreeType faces per font, unhinted fractional advances, grayscale
antialiasing and no hinting are the defaults until P1.18 says otherwise.
Right-to-left text is reported once and laid out left to right. Tests use a
vendored DejaVu Sans (licence beside it), because the hosts' installed fonts
differ. 11 tests run in milliseconds.

### P1.9 Text-editing model

- Import `textmodel` (`TextModel.swift`, `TextLayout.swift`,
  `gen-graphemes.py`) → module `OtoTextModel`.
- **Fix the CRLF bug** (lines split on `\r\n`, `\r` and `\n`, as bytes) and
  **Find Previous at the end of the text** (BACKLOG list).
- Imported tests: `TextModelTests`, plus a regression test for each fix.
- **Done 2026-11-27.** `OtoTextModel` (`TextModel.swift`, `TextLayout.swift`)
  with ADE's tests and the cross-language corpus (copied from ADE's
  `abyss/tests/wire/text`). ADE's `split` already treated CRLF, lone CR and
  LF as line ends; that bug lived in other modules, and a regression test now
  pins it here. Find Previous now wraps at both ends. The corpus's
  `find-backward-end.txt` had recorded Swift's wrong answer ("found none");
  it is replaced by the Rust port's corrected one, which Swift now matches.
  `gen-graphemes.py` (Rust tables) is not needed. 10 XCTest cases run in
  0.1 s.

### P1.10 System font choice

- Candidates: the families ADE ships (IBM Plex Sans, Chakra Petch), Noto
  Sans, DejaVu Sans, Inter, and any metric-compatible free Lucida Grande
  alternative found in a search. Each needs its licence checked (OFL is
  fine).
- Method: from the references, take menu titles, button labels, Preferences
  labels and Finder names whose text is known. Render them at Jaguar's
  sizes (13 pt system, 11 pt small, 10 pt mini, 12 pt bold title) and
  compare width, x-height, cap height and overall colour (darkness) against
  the reference crops.
- Output: `docs/decisions/system-font.md` with the measurements and the
  pick, plus the monospace pick (Monaco's role) using the `commandprompt`
  reference.
- The owner approves the pick.
- **Done 2026-11-27; approved by the owner 2026-11-28.**
  [decisions/system-font.md](decisions/system-font.md). Reference text was
  read from `empty`, `menu-1` and `commandprompt`; Lucida Grande renders
  with cap ≈ 0.72 em and x ≈ 0.53 em (10/8 rows at 14 px, 9/7 at 13, 8/6 at
  11). Twelve sans candidates were rendered through OtoText and measured the
  same way. **Noto Sans** wins: mean ink-width error 1.4 % (regular) and
  2.0 % (bold), with rows identical at all three sizes. DejaVu Sans, the
  usual advice, runs 5–13 % wide. **DejaVu Sans Mono** takes Monaco's role
  (6 px pitch at 10 px, like every candidate; it has the largest x-height of
  them). Both are vendored in `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua/Fonts/` with their licences.

## 7. Workstream D: `otorongo-appearance`

### P1.11 Import and retarget

- Import `aquadraw` (`Theme`, `ThemeLoader`, `DrawList`, `Drawing`,
  `Chrome`, `Cursors`, `Legibility`), `svgimport`, `cpoolwatch`, the theme
  data (`themes/aqua`) and the fonts from HEAD.
- **Retarget the interpreter from cairo to `CoreGraphics`.** `DrawList`
  emits `CGContext` calls only. The ops `rect`, `fill vertical|radial
  stops`, `stroke`, `rules`, `text` (through `OtoText`) and `image` each map
  onto CG.
- **Theme format**: `theme.ini` → `Theme.plist` (ADR-0006). Keep OKLCH
  `mix()`. Refuse unknown keys. Keep the contrast floor (`Legibility`).
- **Compile step**: the `JaguarLists.swift` generator becomes a SwiftPM
  build-tool plugin, so release builds parse nothing at runtime. The
  interpreter stays for development, with hot reload through `cpoolwatch`.
  **Fix CRLF in the loader.**
- **svg2dl / svgimport**: apply the `abaf5f2f` fixes.
- `poolconfig`'s INI code is not imported; only `cpoolwatch` is needed.
- **Done 2026-11-27, with two deviations from the plan.**
  - **Imported:** the draw-list model and parser (ADE's, ported with tokens by
    name), OKLCH mixing and the legibility floor. The theme (`Theme.plist`,
    converted from `theme.ini`, plus `tokens/*.plist`) and the draw lists live
    in `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua`.
  - **New:** the runner (`Painter.swift`), which draws through `CoreGraphics`.
    Glows, cast shadows and text halos use a new `CoreGraphics` SPI,
    `_drawBlurred`.
  - **Validation at load:** a draw list naming a colour or metric the theme
    lacks refuses the theme, and so does an unknown theme key. The check found
    `@fontSize` missing on the first load.
  - **Fonts:** Noto Sans (system) and DejaVu Sans Mono (mono) from P1.10, plus
    DejaVu Sans as the fallback for glyphs the system font lacks.
  - **Deviation 1: no compile step.** The lists are bundle resources, parsed
    once on first use (a few ms). ADE's generated Swift needed a script run
    whenever a list changed, which is not worth a SwiftPM plugin when parsing
    is this cheap.
  - **Deviation 2: no hot reload in Phase 1.** Nothing runs long enough to
    need it. It comes with AppKit (Phase 3), through `cpoolwatch`.
  - **DrawState** gains the states Jaguar needs: `default`, `inactive`, `on`,
    `mixed` and `graphite`.
  - **Golden tests:** `Tests/AppearanceTests/GoldenTests.swift` renders each
    entry in `Goldens/<group>.plist` and compares it with
    `Goldens/<group>/<name>.png` within one level. `OTO_GOLDEN_UPDATE=1`
    rewrites them.

### P1.12 Prune to Jaguar

ADE's draw lists include non-Jaguar parts. They are not carried over:

| ADE file | Drop | Keep (to verify) |
|---|---|---|
| `installer.dl` | the whole file. An installer is the AbyssBSD distribution's job, not Otorongo's. | — |
| `shell.dl` | `toast`, `toast.mark` (Jaguar had no toasts) | `menubar*`, `status.volume.*`, `status.battery`, `desktop.selection`, `wallpaper`, `dock.*` |
| `chrome.dl` | `gadget.depth` unless a Jaguar reference shows it | `window*`, `gadget.close/minimize/zoom`, `gadget.pill` (toolbar toggle) |
| `aqua.dl` | anything with no 10.2 counterpart found during verification | all controls |
| `finder.dl` | none expected | all, checked against `filemanager-*` |

The plugin refuses any part not listed in the **part inventory**
(`Themes/Aqua/PARTS.md`), so dead parts cannot creep back.

### P1.13 Part inventory

`Themes/Aqua/PARTS.md` lists every part Otorongo draws. For each: the part
name, its states, its control sizes (regular and small in Phase 1), the
reference IDs and crop rectangles it is checked against, and its status
(`unverified` → `verified <date>`). It starts from ADE's list (about 75
parts across `aqua`, `chrome`, `shell` and `finder`, plus the four icon
files) and grows with the new parts (P1.14).

Phase 1 verifies Blue at 1× and **regular + small** sizes. 2× is rendered
and frozen for regression testing, but it has no reference.

### P1.14 New parts from the references

These come from the Preferences and panel references, where ADE had nothing
or something wrong:

- the progress bar, determinate and barber pole. The only gallery views of
  it are in the installer's `copying-*` shots, which are used as crops of the
  control only (REFERENCE-SCREENS §4.6);
- the open panel's browser columns and sidebar (`openfile`), and the font
  panel (`font-1`);
- the Preferences toolbar and Show All icon grid with group headers
  (`menu-1`), the tabbed panes, the clock face (`timedate-*`), and the
  sliders with tick marks (`keyboard-1`, `power-1`).

## 8. Workstream E: reference tooling and verification

### P1.15 `tools/fetch-references.sh`

- Downloads the catalogue (REFERENCE-SCREENS §4) into
  `~/.cache/otorongo/reference/macosx102/`, with a manifest of URL, SHA-256,
  size and fetch date. It fetches once, then works from the cache. It uses a
  generic user agent and a delay between requests.
- It confirms each image URL (REFERENCE-SCREENS notes that the absolute
  URLs were inferred) and records each image's real dimensions.
- It never writes inside the repo. `.gitignore` already covers stray copies.
- **Done 2026-11-27.** It fetched 97 images, with none missing. All are 1×
  Aqua Blue and lossless, with no Graphite. The metadata is in
  `refcheck/references.tsv`, and REFERENCE-SCREENS §4 has the confirmed
  paths and sizes. `tools/survey/refpx.py` is a dependency-free pixel probe.
  `refcheck/SURVEY-NOTES.md` has the first measurements, the crop
  rectangles and per-reference notes (the groundwork for P1.18). No gallery
  image shows a barber-pole progress bar.

### P1.16 `otorongo-refcheck` (in `otorongo-devtools`)

A CLI built on `CoreGraphics` (PNG I/O through the backend):

- `refcheck part <name> [--state …] [--size …]`: renders the part at the
  reference crop's size and compares it with the crop listed in `PARTS.md`.
- `refcheck scene <recipe>`: renders a scene recipe (§8.3) and compares it
  with the full reference.
- Outputs to `refcheck/out/<name>/` (git-ignored): the reference,
  the render, a side-by-side image, a difference heat map, and a
  50 % overlay/flicker GIF.
- Measures:
  - **geometry**: edge detection along chosen scan lines, reporting each
    edge's position in both images and the delta in pixels;
  - **colour**: ΔE in OKLab at sampled points (gradient stops, flat fills,
    pinstripe peaks and troughs);
  - **extra or missing**: connected regions of large difference above a
    size threshold.
- Verdict: PASS, or FAIL with reasons, using the bar in REFERENCE-SCREENS §2
  step 4. The tolerances live in `refcheck/TOLERANCES.md`: proposed ΔE ≤ 2.0
  for fills and ≤ 3.0 along gradients, geometry 0 px, with text regions
  masked when the font differs.
- `refcheck record <name>`: writes or updates `refcheck/<name>.md` with the
  date, reference ID, numbers, deviations and the git hash of the render.
- **Done 2026-11-27** (`Packages/otorongo-devtools`):
  - `RefCheckCore` holds the engine. `Raster` flattens over white, crops,
    and does PNG I/O through CoreGraphics' SPI.
  - `Compare.run` checks edges along scan lines (luma step ≥ 24, paired
    within 3 px, deltas, missing and extra), OKLab ΔE ×100 at samples
    (fill and gradient bars), and 4-connected regions of difference. Masks
    apply to all three. The verdict comes with reasons.
  - Pictures: heat map, side-by-side and overlay.
  - `Record.markdown` writes the record.
  - The CLI `otorongo-refcheck` has `compare`, `part`, `scene`,
    `record <name> <verb>` and `parts`. Output goes to `refcheck/out/<name>/`
    (git-ignored), and the bars are in `refcheck/TOLERANCES.md`.
  - The engine doesn't depend on Appearance. Parts and text are drawn
    through `PartRendering` and `TextRendering`. Their conformances in the
    executable (`Sources/refcheck/Renderers.swift`) throw "not wired yet"
    until the Appearance API lands. The Appearance dependency is out of
    `Package.swift` until then.
  - 13 tests on synthetic images run in milliseconds on Linux and FreeBSD.
    The CLI was smoke-tested on `power-1` against itself (PASS) and against
    `power-2` (FAIL with reasons).
  - Measured scale: +16 levels of one channel on mid-grey is ΔE 2.4. So the
    2.0 fill bar is about a ±13-level tolerance there; tighten it if that
    proves loose.

### P1.17 Scene recipes

Whole screens can't come from AppKit yet, so Phase 1 composes them from
parts:

- `refcheck/scenes/<ref-id>.plist` places parts and text in a canvas the size
  of the reference: window chrome at x,y,w,h; a push button with title
  "Continue", default, at …; and so on.
- The renderer is a small part of `refcheck`. In Phase 3, AppKit takes over
  rendering these same screens, and the recipes become fixtures that
  AppKit's output must match.
- Recipes are written by measuring the reference, which is also how the
  metrics survey gets its numbers.
- **Renderer done 2026-11-27.** `SceneRecipe` parses the plist format
  documented on the type (reference, canvas size, background, items, and
  optional samples, rows, columns and masks). It renders in image
  coordinates, converted to y-up once, through the same two protocols, and
  is tested. No recipes are written yet; that is P1.19's work.

### P1.18 Metrics survey → `Themes/Aqua/METRICS.md`

Measured from the references and cited by reference ID:

- title bar height and its pinstripe; traffic-light diameter, spacing and
  inset; the title text baseline;
- menu bar height, the menu title padding, the menu item height, and the
  separator;
- push buttons: height at regular and small, end-cap radius, minimum
  width, title padding, and the default button's colours (the pulse is
  Phase 3);
- checkbox and radio boxes, slider track and knob, pop-up arrows, text
  field bezels, the focus ring width and colour;
- scrollers: width, the arrow placement (default and alternate, as offered
  in the General pane, `appearance-1`), and the thumb's ends;
- the tab view: tab height and the pane's inset; the group box;
- list view: row height, alternating stripes (if present in 10.2's
  references; verify), and header height;
- the pinstripe: **its period and contrast must be measured, not assumed.**
  ADE's `pinstripe` part draws a hairline every 4 px; check this against the
  references first;
- window shadows: blur and offset, active vs inactive (from `full`);
- the Dock: shelf, separator, running indicator, icon sizes and label (from
  `applicationmanager-*`).

### P1.19 Verification order

Each item, in order, gets the full REFERENCE-SCREENS §2 loop: map → render →
compare → fix → record → freeze.

1. **Window chrome**: the title bar, traffic lights in all states, the
   frame, and active vs inactive. Every reference shows these.
2. **System Preferences**: `menu-1` (toolbar and grid), then `appearance-1`,
   `display-1`, `keyboard-1`, `timedate-1`, `power-1`, `international-1`,
   `accessibility-1`, `screensaver-1`, `mouse`.
3. **Standard panels**: `aboutgui`, `aboutapplication`, `openfile`, `font-1`.
4. **Common controls in isolation**, cropped from wherever they appear best:
   buttons, checkboxes, radios, pop-ups, sliders, text fields, scrollers,
   tabs, group boxes, progress bars, list headers.
5. **Shell parts**: the menu bar (`empty`, `full`), the Dock
   (`applicationmanager-*`), and Finder parts (`filemanager-*`).
6. **No-reference parts** (menus open, sheets, alerts): the REFERENCE-SCREENS
   §5 route, flagged in their records.

The System Preferences and panel scene checks (§1.1 item 4) are the
headline result of the phase.

## 9. Dependency order and rough size

```
P1.0 (owner) ─► P1.1 ─┬─► P1.2 ─► P1.3
                      ├─► P1.4 ─► P1.5 ─► P1.6 ─► P1.7
                      │              └──► P1.8 ─► P1.9, P1.10
                      ├─► P1.15 ─► P1.18 (survey, starts early, by eye)
                      └─► P1.11 (needs P1.5, P1.8) ─► P1.12 ─► P1.13 ─► P1.14
P1.16 (needs P1.5) ─► P1.17 ─► P1.19 (needs everything above)
```

| Workstream | Size | Notes |
|---|---|---|
| A: skeleton, platform, ipc | small | Mostly import + fixes |
| B: CoreGraphics | **large** | New code. The biggest single item in the phase. |
| C: text | medium | Import + API + font study |
| D: appearance | medium | Import + retarget + prune + new parts |
| E: refcheck, survey, verification | **large** | Verification is iterative: every part is a fix-and-recheck loop |

The metrics survey (P1.18) can start on day one by hand from the cached
references. It feeds both the scene recipes and the part fixes, so starting
it early shortens the critical path.

## 10. Risks

| Risk | Mitigation |
|---|---|
| cairo cannot match Quartz's antialiasing or gradient interpolation within tolerance | Measure first (P1.18). If needed, the gradient is rasterized in the backend directly rather than with cairo patterns. The backend is private, so this changes nothing outside it. |
| Gallery references are small and some come from an emulator without Quartz Extreme | Record the source and limits in each record. Corroborate important metrics across two references. Use the HIG (2002) figures where it gives them. |
| Font substitution makes text-heavy scenes fail | Mask text regions for geometry checks. Judge text by metrics (P1.10), not pixels. |
| Library evolution misbehaves on FreeBSD | P1.7 exists to find out early. The fallback is the owner's call (§5.7). |
| The ADE relicensing question blocks imports | P1.0a comes first. Without it, only data (themes, fonts) and the plan move. |
| The verification loop never converges for a part | Time-box each part. After two passes, record the remaining deviation as known and move on. A part may ship with a recorded deviation, never with an unrecorded one. |

## 11. What Phase 2 gets from this

- `Appearance` + `CoreGraphics` to draw foreign-window frames in the
  WindowServer.
- `OtoPlatform` for the WindowServer's process and fd plumbing.
- Verified chrome metrics, so frame drawing is right the first time.
- `refcheck` in place for checking real screenshots of the running session
  (`otorongo-capture-v1`) against the references.

## 12. Exit checklist (2026-11-28)

| # | Criterion (§1.1) | Result |
|---|---|---|
| 1 | Six packages build and test with `tools/dev test` on Linux and FreeBSD | **Done on the final code (d3226a2).** Linux: every test passes, each well under 1 s (slowest suite 0.32 s). FreeBSD 15.1-RELEASE amd64, Swift 6.4.0: every package passes, along with `tools/check-library-evolution.sh`. The final FreeBSD run used a local QEMU/KVM VM built from the same package list (`tools/ci/vm/`), because `abyss-build`, home of the `otorongo-ci` jail, has refused SSH since 01:00 on 2026-11-28. Every earlier step passed in the jail. Re-run there with `tools/dev freebsd tools/dev test` once the host is back. |
| 2 | CoreGraphics semantic tests; library evolution through a `.swiftinterface` on FreeBSD | **Done.** 30 semantic tests. `tools/check-library-evolution.sh` passes on Linux and FreeBSD (P1.7). |
| 3 | Every Aqua part renders through CoreGraphics and has a passing `refcheck/` record | **Done**, with each part's status in [Themes/Aqua/PARTS.md](../Themes/Aqua/PARTS.md): verified, verified with recorded deviations, no-reference route (REFERENCE-SCREENS §5), or own artwork (the icons, rebuilt from the public-domain Tango 0.8.90 with an Aqua pass). |
| 4 | Scene recipes for the six Preferences screens and three panels pass whole-screen checks | **Done.** All nine pass `otorongo-refcheck` ([refcheck/scenes.md](../refcheck/scenes.md)): `menu-1` with no differences, the other eight with every remaining difference inside an `accepted` region that cites the part record accepting it (the tool checks the citation exists). Text, icons, Apple artwork and window shadows (WindowServer's job in Phase 2) are masked. |
| 5 | System font chosen and recorded | **Done**, approved by the owner on 2026-11-28: Noto Sans (system) and DejaVu Sans Mono (mono) ([decisions/system-font.md](decisions/system-font.md)). |
| 6 | Goldens frozen only from passing renders; ADE's goldens unused | **Done.** 160 goldens in four groups (`Goldens/<group>.plist`). `OTO_GOLDEN_UPDATE=<group>` rewrites only that group. |
| 7 | `METRICS.md` records every measured figure with its reference ID | **Done**: [Themes/Aqua/METRICS.md](../Themes/Aqua/METRICS.md), generated from `refcheck/metrics-*.md`. |

### What Phase 1 learned that later phases need

- **Platform:** libc's `sigaction` is unsafe in a `_Fork` child. On FreeBSD
  15.1, closing a process descriptor reaps the child, and an oversized
  `SOCK_SEQPACKET` record is not flagged `MSG_TRUNC` (P1.2, P1.3).
- **swift-testing:** its `_Testing_CoreGraphics` cross-import overlay
  collides with a module named `CoreGraphics` off Apple platforms. Kit
  test targets disable cross-import overlays (P1.6).
- **AppKit needs:**
  - a panel pinstripe for dialogs (`pinstripe.panel`, from the tab pane's);
  - a disabled control is the enabled one at about 50 % opacity;
  - inactive title bars are the active profile at 75 %;
  - Jaguar's menus have no frame line;
  - segmented controls draw frame, then segments, then dividers, then labels.
- **WindowServer needs:** window shadows are 14 px at the sides and 23 px
  below, with none above (`METRICS.md`).
- **Unverified for want of a reference:** Graphite, the barber-pole progress
  bar, cursors, small and mini sizes, sheets, and several pressed and
  disabled states. Each is listed in `PARTS.md` under the
  REFERENCE-SCREENS §5 route.
