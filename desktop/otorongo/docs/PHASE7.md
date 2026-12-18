# Phase 7: delivery

- Status: **Planned and approved by the owner, 2026-12-17.** Rulings P7.0a-d are in §3.
- Date: 2026-12-17
- Roadmap entry: [ROADMAP.md](ROADMAP.md) Phase 7
- Depends on: [PHASE6](PHASE6.md) (closed 2026-12-17), [PHASE2](PHASE2.md) (P2.0b, the metal run, still open),
  [ARCHITECTURE §6](ARCHITECTURE.md), [SERVICES-IPC-BUNDLES §5](design/SERVICES-IPC-BUNDLES.md),
  [ADR-0006](adr/0006-app-bundles-and-plists.md), [ADR-0008](adr/0008-install-layout.md), [ADR-0009](adr/0009-names.md)

**Evidence marks** as in PHASE4: **[V]** checked by reading or searching the tree, **[R]** reported in another doc and
not re-checked, **[I]** inferred.

## 1. Goal

The roadmap's exit: **`pkg install otorongo` on FreeBSD 15 gives the 1.0 described in [VISION §7](VISION.md)**: a login
window; a menu bar, Finder and Dock; Firefox and GIMP with Aqua frames and their menus in the bar; Finder, TextEdit,
Terminal, Preview, System Preferences and Activity Monitor; cut, copy and paste, drag and drop, and Services across
them; and a Mac developer can take a small Jaguar-era Swift/AppKit sample, build it with `swift build` plus a bundling
step, and run it as `Sample.app`.

Nothing installs today **[V]**: binaries run from `.build/`; `tools/make-*-app.sh` (six scripts) assemble bundles by
hand; `loginwindow` finds its components beside itself (`loginwindow/main.swift`); `lsd` searches `~/Applications`,
`/Applications` and `/System/Applications` (`LaunchServicesCore/ApplicationIndex.swift:40`); there is one sample
(`otorongo-samples/CurrencyConverter`); the only external SwiftPM dependency is swift-syntax
(`otorongo-appkit/Package.swift:22`), and ports build offline.

## 2. Scope and size

| Stage | Contents | Ends when | Size [I] |
|---|---|---|---|
| **S1. Install layout, staged install** | Spike: static Swift runtime or not; layout per ADR-0008; fix the hard-coded paths; `tools/stage-install.sh` (DESTDIR tree and `pkg-plist`); NAMES.md read by the scripts | `session.sh` and `systempreferences.sh` pass **from a staged tree with `.build/` absent**, on Linux and in the jail | L |
| **S2. `otorongo-bundle`** | SwiftPM command plugin and templates over the existing `BundleCore.Bundler`; document types for `lsd`; replace the six `make-*-app.sh` | The apps are built through it; tests in `otorongo-devtools` | M |
| **S3. Ports overlay** | `ports/` with one port per package and the `otorongo` meta-port, a Firefox policy port, the foreign themes, the `.desktop` to `.app` hook, an rc.d script, seatd and PAM wiring; swift-syntax vendored | `tools/ci/build-ports.sh` builds packages in the jail; `pkg install otorongo` in a **clean second jail** runs the smokes | L |
| **S4. Foreign apps** | Firefox policy verified (Aqua frame, tabs below, menus in the bar); GIMP; a Qt app; opt-in XWayland; the jail smokes that skipped | The XWayland smokes run in the jail; Firefox and GIMP checked | M |
| **S5. Documentation** | [COMING-FROM-COCOA](COMING-FROM-COCOA.md), the API coverage table, installing and building, man pages (`otorongo-bundle`, `defaults`, `open`), a desktop user guide | The documents exist and a reader can build a sample from them alone | M |
| **S6. Samples** | Three third-party-style apps from the public API only (a document app, a drawing and drag-and-drop app, a Services provider or menu extra); the two-SDK test run on the Mac Pro | Each builds with `swift build` plus the bundle tool and runs as `.app` on Otorongo; the Mac half of PHASE3's test is run or recorded as blocked | M |
| **S7. Phase 6 leftovers** | Hot corners; Dock auto-hide; RTF text direction; 2σ gates on effect lanes after 8 runs; GTK 3 menus and popovers | Each built or recorded | S |
| **S8. Metal run and exit** | PHASE2 P2.0b on abyss-build; the Jaguar user's checklist (PHASE6 §9) rerun from the installed package; Firefox and GIMP on metal; the full gates | §9 ticked | owner-gated |

S1 first: everything else installs from its result. S2 can run beside S1 (its own files). S3 needs S1. S4 needs S3 and
the owner's jail step. S5 and S6 can run beside S3. S7 is independent. S8 is last and needs the owner at the machine.

## 3. Decisions (all ruled by the owner, 2026-12-17)

| # | Decision | Ruling |
|---|---|---|
| P7.0a | Where applications install | `/usr/local/Applications`, inside PREFIX; Finder presents it as the top-level Applications; `/Applications` an optional symlink ([ADR-0008](adr/0008-install-layout.md)) |
| P7.0b | Package split | **Amended 2026-12-17:** SwiftPM path dependencies compile dependencies from source, so one port per package would rebuild everything below it. The overlay in `./ports` is a **runtime + devel pair from one source**: `x11/otorongo` (desktop, apps, runtime), `devel/otorongo-devel` (SDK: swiftmodules/swiftinterfaces and `otorongo-bundle`), and `x11/otorongo-foreign` (Firefox policy, GTK and Qt themes); swift-syntax vendored as a distfile; verified by `make stage`/`check-plist` against a ports tree cloned into the jail user's home (package creation and a clean-jail install stay the owner's root step) |
| P7.0c | Hardware | The metal run (PHASE2 P2.0b) is a Phase 7 gate: 1.0 is not claimed on headless evidence alone |
| P7.0d | Names | Jaguar names are working names, kept in [NAMES.md](NAMES.md) so a rename is mechanical ([ADR-0009](adr/0009-names.md)) |

## 4. Inherited debt

From PHASE6 §10: the XWayland smokes have not run in the jail (it lacks `xmessage` and `kcalc`; `xmessage` is in
`tools/ci/packages.txt`); hot corners act (the WindowServer watches the pointer; `tools/smoke/hotcorner.sh`; the pane offers only the effect and "never", Exposé is a hand-set 3, and a "never" corner holds the idle lock back while the pointer is in it); the Dock's auto-hide is
built (S7: `tools/smoke/dockhide.sh`); RTF does not save text direction; GTK 3 menus and popovers, and Qt on Wayland without KDE's
integration, are unchecked; Graphite and the Highlight Color tints are composed (no Jaguar capture); the effect lanes'
2σ gates begin after 8 recorded runs; aarch64 stays deferred until a FreeBSD swift6 aarch64 package exists. From
PHASE3: the Mac half of the two-SDK test. From PHASE2: the metal run.

## 5. Risks

| Risk | Mitigation |
|---|---|
| Static linking of Swift and Foundation on FreeBSD may not work, and `pkg install otorongo` must not drag in the ~700 MB `swift6` toolchain | S1's spike decides first; fallback: a lean runtime package |
| Offline ports builds; swift-syntax's build time and memory under port-build limits | Vendor it as a distfile; build in the jail first; measure |
| Root-level changes on the build host (`pkg install` in the jail) | The owner's step; recorded in the progress log |
| The metal run needs the owner at the machine | S8 is last; everything before it runs headless and in jails |
| The trademark question stays open | The rename table; no Apple logo, icon or sound ships |
| Jaguar captures for sheets and Graphite are still missing | Composed records stand until a capture exists |

## 6. Verification

Per stage: unit tests under a second, the smokes, refcheck scenes unchanged, `tools/dev check`. S1: the session smokes
from the staged tree. S3: the smokes from `pkg install otorongo` in a clean jail. S6: the samples build and run on the
Mac Pro and in the jail. S8: a recorded metal session and the checklist ticked row by row. Gates: all package tests on
Linux and the jail, library evolution, the jail bench (2σ), all reference scenes.

## 7. Jaguar user's checklist at 1.0

The PHASE6 §9 checklist, rerun against the installed package, plus: the person runs `pkg install otorongo`, enables the
login service, logs in, opens Firefox and GIMP, builds a sample with `otorongo-bundle`, and opens it from Finder.

## 8. Exit checklist (to be ticked)

- [ ] The staged install runs the session with `.build/` absent, on Linux and in the jail
- [ ] `otorongo-bundle` builds every app; the six `make-*-app.sh` scripts are gone
- [ ] The ports overlay builds in the jail; `pkg install otorongo` in a clean jail passes the smokes
- [ ] Firefox (with the policy) and GIMP run with Aqua frames and their menus in the bar
- [ ] COMING-FROM-COCOA, the API coverage table, the man pages and the user guide exist
- [ ] Three new samples build and run; the two-SDK test is run on a Mac or recorded as blocked
- [ ] The Phase 6 leftovers in §4 are built or recorded as moved
- [ ] The metal run (P2.0b) is done; the checklist in §7 passes on hardware
- [ ] Every package's tests, library evolution, the bench and every reference scene pass on Linux and in the jail

## 9. Progress

- **S1 spike, static or shared runtime (2026-12-17):** see [spikes/G-static-linking.md](spikes/G-static-linking.md). Static
  linking works only with explicit Foundation archives and is 93 MB per program; a shared runtime is 21 MB per program
  plus about 85 MB once. Recommended: a small runtime port with an `$ORIGIN` rpath, and kits built as shared libraries.
- **S1 staged install (2026-12-17):** `tools/stage-install.sh` stages the layout of ADR-0008 into a DESTDIR (bin, libexec/otorongo,
  one copy of the resource bundles linked from the apps, `share/otorongo/LaunchAgents`, `Applications`, `pkg-plist`);
  `tools/install/otorongo-session.in` is the installed launcher; `lsd`'s default search path gains
  `/usr/local/Applications` (test added). `tools/smoke/staged-session.sh` runs a session from the stage: ok on Linux, and ok
  in the jail **with every `Packages/*/.build` moved away** (`OTO_STAGE_HIDE_BUILD=1`). Not yet: the shared runtime and
  dynamic kits (spike G), `NAMES.md` read by the scripts, the rc.d script (S3).
- **S2 (2026-12-17):** `otorongo-bundle` builds `Contents/<platform>` bundles (document types, `--service`, linked resources), has a SwiftPM
  plugin (Linux/6.3.1 only; the CLI is the supported path), and the six `make-*-app.sh` are thin wrappers.
- **S3 (2026-12-17):** `ports/` holds `x11/otorongo`, `devel/otorongo-devel`, `x11/otorongo-foreign`; in the jail all three pass
  `make stage`, `check-plist`, `stage-qa`, and the session smoke runs from the port's stage. **Open:** a clean-jail
  `pkg install` (the unprivileged `.pkg` files carry no inter-port dependencies; poudriere or the owner's root step),
  no `distinfo` until a release tag, PAM service name (`login` is read, the shipped `pam.d/otorongo` is not), SDK ships
  `.swiftmodule` not `.swiftinterface`, `.desktop` hook unbuilt. See docs/PORTS.md.
- **S5, S6 (2026-12-17):** docs and three samples landed; the Mac Studio ran the two-SDK test (the Mac Pro's Swift 5.7 cannot read
  tools-version 6.2). Gaps they found (defaults tool, Undo/Redo via the window, service slug, Applications place,
  System Preferences menu item, bundle `--service`) are fixed.
- **Remaining:** S4 (foreign apps in the jail; needs the owner's `pkg install xmessage kcalc`), S7, S8 (metal, owner-gated).
- **S7 (2026-12-17):** hot corners (WindowServer, 0.3 s dwell; effect → lock, Exposé from a hand-set value 3; the pane offers no Exposé choice yet,
  and a "never" corner holds the idle lock back while the pointer is in it), Dock auto-hide (state machine, strip, slide, all three edges), and RTF
  writing direction (`\rtlpar`/`\ltrpar`, `\rtlch`/`\ltrch`) are built with tests and smokes (`hotcorner.sh`, `dockhide.sh`) on Linux.
  The effect-lane 2σ gates still wait for 8 recorded runs; GTK 3 menus and popovers stay unchecked (no GIMP in the jail).
- **S7 gates (2026-12-17):** Linux: `tools/dev check` and every package suite pass (one load-only flake in `WireMenuCallsTests`, which passes alone and on rerun). Jail: build, all tests, bench (C1/C2/C6/E0–E5, 28 s of 30), and the smokes `hotcorner`, `dockhide`, `session`, `systempreferences`, `samples`, `staged-session` (with `.build` hidden) pass; the jail has no `/run/user`, so it runs `hotcorner` and `staged-session` with `OTO_SMOKE_DIR=/var/tmp/...`.
- **Follow-ups (2026-12-17):** the greeter and the lock screen ask the PAM service `otorongo` when its file is installed, else `login`
  (`PAM.defaultService`); `devel/otorongo-devel` ships `.swiftinterface` files (`tools/build-sdk.sh`, `--build-system native`,
  `OtoAttributeValue` module renamed `OtoAttributes`, a few closed enums `@frozen`), checked by `tools/smoke/sdk-client.sh` on
  Linux (6.3.1) and on the port's stage in the jail (6.4).
- **S7 closed (2026-12-17):** the effect lanes' 2σ gates are live (nine more jail bench runs recorded, E0–E5 now report "within … 9–10 runs"); a hot corner set to "never"
  inhibits idle while the pointer is in it (`Idle.heldByCorner`, tested); GTK 3 menus and popovers are checked in `gtktheme.sh` on Linux and in the jail
  (a colour check against the theme's paper; the WindowServer traces `popup mapped rect`). Still open, and not S7: GTK menus exported to the bar,
  Qt-on-Wayland-without-KDE menus, Jaguar captures for the Graphite and Highlight tints.
