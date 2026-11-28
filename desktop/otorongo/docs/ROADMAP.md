# Otorongo: roadmap

- Status: Draft, coarse. Each phase gets its own `PHASE<n>.md` when it starts.
- Date: 2026-11-27

Phases are ordered so that each one ends with something a person can run,
and so that the framework work follows the order in which Otorongo's own apps
need it.

**Every exit criterion that involves a visible screen also requires that
screen to pass its reference check** ([REFERENCE-SCREENS.md](REFERENCE-SCREENS.md)).
A screen without a passing `refcheck/` record is not done.

## 1. Phases

| Phase | Work | Exit criterion |
|---|---|---|
| **0. Ground** | Repo, licence and the multi-package skeleton (`Packages/*`, `tools/dev`, ADR-0007). Pin the toolchain (`swift6` 6.4.0). **Spikes:** (a) the FreeBSD toolchain's Foundation (RunLoop fd sources, binary plist, FileManager, aarch64 Mutex fix) and the **Foundation ownership decision** (FRAMEWORKS §2.2); (b) swift-syntax macros on the FreeBSD toolchain, and the portable spelling of action methods (no `@objc`/`#selector` off Apple platforms); (c) the **ObjC-interop spike** (PERSONALITY-BRIDGE §3.2); (d) rebuild the ADE Swift tree at `e329b0c2^` on FreeBSD amd64 and aarch64. | All four spikes are written up ([docs/spikes/](spikes/)); ADR-0003 is confirmed or amended; CI is green on Linux and on FreeBSD amd64. *aarch64 deferred (no FreeBSD swift6 package for it yet).* |
| **1. Pixels** ([plan](PHASE1.md); done 2026-11-28, closing FreeBSD run pending) | Import `textmodel`, `menumodel`, `currentipc` and the platform shims. Build `CoreGraphics` (cairo backend) and `Appearance` (aquadraw retargeted), as separate packages; confirm library evolution and `.swiftinterface` consumption across packages on FreeBSD. Text engine (ctext) with the first `NSFont`. Choose the system font. | `otorongo-refcheck` and the reference fetch script exist; every Aqua part renders through `CoreGraphics` and **passes its check against the Guidebook Gallery references** (starting with window chrome and System Preferences). Goldens are frozen from the passing renders. |
| **2. WindowServer** | `undertow` subset → WindowServer: DRM, headless and nested backends; scene; frame contract C1/C2/C5/C6; standard protocols; Aqua SSD for foreign windows; privileged socket. `loginwindow` (session leader only, autologin for development). | Firefox and a GTK app run with Aqua frames on FreeBSD hardware (amd64 and an aarch64 board); frame-time benchmarks gate the build. |
| **3. AppKit core** | `WaylandClient` (from `surface`); `NSApplication`/run loop, `NSWindow` with the client-side theme frame, `NSView`, responder chain, `NSEvent`, `Selector` tables, controls and cells for buttons, text fields, sliders and pop-ups; `NSMenu` → MenuWire; `otorongo-menu-v1`; `bootstrapd`. | A Jaguar-era "Currency Converter"-style sample passes the **two-SDK test**: one source, built on a Mac and on Otorongo, with the documented action shim. |
| **4. Shell** | SystemUIServer (menu bar, Apple menu, menu extras), Dock, Finder (desktop and browser windows, icon and list views), `lsd`, `pbs`, `notifyd`, `.desktop` → `.app` synthesis, the `dbus-bridge` GTK menus. | A full Jaguar session: log in, launch from the Dock, browse in Finder, copy and paste between a native and a GTK app, with GTK menus in the bar. |
| **5. Real apps** | `NSScrollView`, `NSTableView`/`NSOutlineView`/`NSBrowser` (column view), the text system to `NSTextView`, `NSDocument`/undo, panels (open/save/alert/colour/font), sheets and drawers (`otorongo-window-v1`), drag and drop, Services. Apps: TextEdit, Terminal, Preview, Activity Monitor. | TextEdit edits, saves and undoes RTF and plain text; Terminal runs a shell; Services → "Make New Sticky Note"-class round trip works. |
| **6. Settings and polish** | System Preferences and panes with `settings-helper`; login window greeter with PAM; screen lock; Exposé (from ADE's Ebb); genie, sheets and Dock effects within budgets; Graphite; foreign-app GTK theme, icons and cursors; Qt menus and XWayland if accepted. | A Jaguar user's checklist (to be written) passes on both ISAs. |
| **7. Delivery** | Ports overlay and packages; documentation for Mac developers ("Coming from Cocoa"); the `otorongo-bundle` tool; the first third-party sample apps. | `pkg install otorongo` on FreeBSD 15 gives the 1.0 described in VISION §7. |
| **8. Personality foundation** | With AbyssBSD-Rust's D2/D3 underway: the ObjC face (option A or B) for `AppKit`/`CoreGraphics`; the `CoreText` face; `bootstrapd` ↔ `darwinlaunchd` bridge; shared `lsd` index. | A Mach-O Tier-1 AppKit test app runs under the personality using Otorongo-built frameworks. |

Keyed `.nib` loading, a PDF context, printing and a GPU `CoreGraphics`
backend are scheduled when an app needs them, not before.

## 2. Risks

| Risk | Phase | Mitigation |
|---|---|---|
| ObjC interop does not compile from our toolchain | 0 | Option B (engine + facade); the API shape does not change |
| FreeBSD Swift lags upstream (6.4.0 packaged as of Nov 2026) | all | Pin 6.4.0; upstream fixes; keep Linux as a second dev host |
| No FreeBSD aarch64 Swift package | before 1.0 | Build swift6 from ports for aarch64 (and offer it upstream); keep code ISA-neutral until then |
| AppKit scope creep | 3–5 | The Jaguar class list is the boundary; build only what the next app needs |
| GPU driver quirks on FreeBSD (amdgpu page-flip delay seen in ADE) | 2 | Headless C2 is not hardware C2: measure on metal early |
| Foreign-app expectations of a D-Bus session bus | 4 | Per-app compatibility list; narrow bridges; never a general bus |

## 3. Out of the roadmap

These are non-goals (VISION §6) unless a later decision adds them:
Classic/Carbon, AppleScript, an installer, riscv64, and any post-Jaguar
*visual* style (brushed metal, unified gray, flat).

Later *features* that are in scope, drawn in Jaguar Aqua: Exposé (Phase 6,
from ADE's Ebb), Spotlight (after 1.0 unless pulled earlier: needs the `mds`
service and importers), and Fast User Switching (candidate).

## 4. Open questions for the owner

1. **The framework strategy.** Option A (recompile with ObjC interop) is the
   default, with option B (engine + facade) as fallback, to be settled by
   the Phase 0 spike. Is committing the public API to an ObjC-ready shape
   now acceptable?
2. **XWayland and Qt menus.** Both are recommended *on* (opt-in XWayland,
   restore Qt dbusmenu), reversing ADE.
3. **Fidelity scope.** *Settled 2026-11-27:* the line is visual, not
   functional. The style stops at Jaguar's Aqua, with no brushed metal and
   no later flat styles. Later features such as Exposé and Spotlight are fair
   game, drawn in that style.
4. **Licence.** BSD-2-Clause is proposed, so that AbyssBSD-Rust can adopt
   the code.

## 5. Other open points

- ~~Foundation ownership~~: settled, stock Foundation (spike A).
- **`/Applications`** at the filesystem root sits outside the ports
  `PREFIX`. Keep it (Mac-like), or use `/usr/local/Applications` with Finder
  presenting it at the top level?

- **Naming and trademarks.** Can the shipped names reuse Finder, Dock, Aqua
  and System Preferences? Using Apple's API identifiers (`NSWindow`) is a
  separate and well-trodden question (GNUstep, Cocotron).
- Whether menu extras run out of process (proposed) or in process (Jaguar).
- The system font choice (Phase 1).
- Finder metadata: extended attributes plus a fallback file (proposed).
- `CoreAudio` sharing with the personality (PERSONALITY-BRIDGE §7).
