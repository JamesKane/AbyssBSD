# Otorongo: roadmap

- Status: Phases 0 and 1 done; Phase 2 complete headless and nested, with its hardware exit open ([PHASE2 §12](PHASE2.md)); Phase 3 complete on Otorongo, with the Mac half of its two-SDK test waiting for the owner ([PHASE3 §12](PHASE3.md)), 2026-11-28. Phase 4 is built through S7 (2026-12-02, [PHASE4](PHASE4.md)). Phase 5 is under way: its scope is ruled and T1, the text system, T2, containers and controls with the Finder's column view, and T3, documents, panels and sheets, are built (2026-12-02, [PHASE5 §10](PHASE5.md); T1's and T2's reference checks pass, T3's Open panel passes with masks and its sheets, colour and font panels are unverified). Phase 5 is complete (2026-12-17; the sheets, Save form and colour panel stay composed and unverified until a Jaguar capture exists). Phase 6 is complete (2026-12-17, [PHASE6](PHASE6.md): the jail run and every smoke are green; the XWayland smokes wait for `xmessage` in the jail). Phase 7 is built except what needs the owner (2026-12-17, [PHASE7](PHASE7.md) §9: S1–S3, S5–S7 done and pushed; S4 waits for packages in the jail, S8 for the metal run). Each phase gets its own `PHASE<n>.md` when it starts.
- Date: 2026-11-27, updated 2026-11-28

Phases are ordered so that each one ends with something a person can run,
and so that the framework work follows the order in which Otorongo's own apps
need it.

**Every exit criterion that involves a visible screen also requires that
screen to pass its reference check** ([REFERENCE-SCREENS.md](REFERENCE-SCREENS.md)).
A screen without a passing `refcheck/` record is not done.

## 1. Phases

| Phase | Work | Exit criterion |
|---|---|---|
| **0. Ground** (done 2026-11-27, [spikes](spikes/README.md)) | Repo, licence and the multi-package skeleton (`Packages/*`, `tools/dev`, ADR-0007). Pin the toolchain (`swift6` 6.4.0). **Spikes:** (a) the FreeBSD toolchain's Foundation (RunLoop fd sources, binary plist, FileManager, aarch64 Mutex fix) and the **Foundation ownership decision** (FRAMEWORKS §2.2); (b) swift-syntax macros on the FreeBSD toolchain, and the portable spelling of action methods (no `@objc`/`#selector` off Apple platforms); (c) the **ObjC-interop spike** (PERSONALITY-BRIDGE §3.2); (d) rebuild the ADE Swift tree at `e329b0c2^` on FreeBSD amd64 and aarch64. | All four spikes are written up ([docs/spikes/](spikes/)); ADR-0003 is confirmed or amended; CI is green on Linux and on FreeBSD amd64. *aarch64 deferred (no FreeBSD swift6 package for it yet).* |
| **1. Pixels** (done 2026-11-28, [plan and results](PHASE1.md)) | Import `textmodel`, `menumodel`, `currentipc` and the platform shims. Build `CoreGraphics` (cairo backend) and `Appearance` (aquadraw retargeted), as separate packages; confirm library evolution and `.swiftinterface` consumption across packages on FreeBSD. Text engine (ctext) with the first `NSFont`. Choose the system font. | `otorongo-refcheck` and the reference fetch script exist; every Aqua part renders through `CoreGraphics` and **passes its check against the Guidebook Gallery references** (starting with window chrome and System Preferences). Goldens are frozen from the passing renders. |
| **2. WindowServer** (headless and nested complete 2026-11-28; hardware exit open, [plan and results](PHASE2.md)) | `undertow` subset → WindowServer: DRM, headless and nested backends; scene; frame contract C1/C2/C5/C6; standard protocols; Aqua SSD for foreign windows; privileged socket. `loginwindow` (session leader only, autologin for development). | Firefox and a GTK app run with Aqua frames on FreeBSD hardware (amd64; *aarch64 deferred with the aarch64 build*); frame-time benchmarks gate the build (C1, C2; C6 moves to Phase 4, when there is a shell to measure). [Plan](PHASE2.md). |
| **3. AppKit core** (complete on Otorongo 2026-11-28; Mac run pending, [plan and results](PHASE3.md)) | `WaylandClient` (from `surface`); `NSApplication`/run loop, `NSWindow` with the client-side theme frame, `NSView`, responder chain, `NSEvent`, `Selector` tables, controls and cells for buttons, text fields, sliders and pop-ups; `NSMenu` → MenuWire; `otorongo-menu-v1`; `bootstrapd`. | A Jaguar-era "Currency Converter"-style sample passes the **two-SDK test**: one source, built on a Mac and on Otorongo, with the documented action shim. |
| **4. Shell** | SystemUIServer (menu bar, Apple menu, menu extras), Dock, Finder (desktop and browser windows, icon and list views), `lsd`, `pbs`, `notifyd`, `.desktop` → `.app` synthesis, the `dbus-bridge` GTK menus. | A full Jaguar session: log in, launch from the Dock, browse in Finder, copy and paste between a native and a GTK app, with GTK menus in the bar. |
| **5. Real apps** | `NSScrollView`, `NSTableView`/`NSOutlineView`/`NSBrowser` (column view), the text system to `NSTextView`, `NSDocument`/undo, panels (open/save/alert/colour/font), sheets and drawers (`otorongo-window-v1`), drag and drop, Services. Apps: TextEdit, Terminal, Preview, Activity Monitor. | TextEdit edits, saves and undoes RTF and plain text; Terminal runs a shell; Services → "Make New Sticky Note"-class round trip works. |
| **6. Settings and polish** | System Preferences and panes with `settings-helper`; login window greeter with PAM; screen lock; Exposé (from ADE's Ebb); genie, sheets and Dock effects within budgets; Graphite; foreign-app GTK theme, icons and cursors; Qt menus and XWayland if accepted. | A Jaguar user's checklist (to be written) passes on both ISAs. |
| **7. Delivery** | Ports overlay and packages (including a Firefox `distribution/policies.json` with `browser.tabs.inTitlebar` = 0, so Firefox gets an Aqua frame; PHASE2 P2.0c); documentation for Mac developers ("Coming from Cocoa"); the `otorongo-bundle` tool; the first third-party sample apps. | `pkg install otorongo` on FreeBSD 15 gives the 1.0 described in VISION §7. |
| **8. Personality foundation** | With AbyssBSD-Rust's D2/D3 underway: the ObjC face (option A or B) for `AppKit`/`CoreGraphics`; the `CoreText` face; `bootstrapd` ↔ `darwinlaunchd` bridge; shared `lsd` index. | A Mach-O Tier-1 AppKit test app runs under the personality using Otorongo-built frameworks. |

### What Phase 2 inherits from Phase 1

- `Appearance` + `CoreGraphics` draw the Aqua frame for foreign windows
  (title bars, the 13×14 traffic lights, utility-window lights, the resize
  grip), already verified against the references.
- Window shadows are the compositor's: 14 px at the sides and 23 px below,
  none above ([Themes/Aqua/METRICS.md](../Themes/Aqua/METRICS.md)).
  The scene checks masked them, so Phase 2 verifies them.
- `OtoPlatform` provides spawning (`Spawn.supervised` for session children)
  and fd passing; `OtoIPC` provides the framing for the privileged socket's
  services.
- `otorongo-refcheck` compares real screenshots of the running session
  (screencopy on the privileged socket in Phase 2; `otorongo-capture-v1`
  later) against the same references.

Keyed `.nib` loading, a PDF context, printing and a GPU `CoreGraphics`
backend are scheduled when an app needs them, not before.

### What Phase 3 inherits from Phase 2

- A WindowServer that serves `xdg_shell` windows, popups, layer surfaces
  and the standard protocols, with Jaguar placement, focus and app
  grouping. AppKit windows draw their own frames (client-side), so they
  take the WindowServer's shadow but not its title bar.
- `otorongo-shell-v1` on the privileged socket for the shell (Phase 4),
  with `focused` carrying an empty menu address until `otorongo-menu-v1`.
- The test clients, `oto-livescene` and live reference checks, so AppKit's
  windows are checked on the real screen as the WindowServer's were.
- `loginwindow` to start a session with the WindowServer and shell
  processes.

## 2. Risks

| Risk | Phase | Mitigation |
|---|---|---|
| ObjC interop does not compile from our toolchain | 0 → 8 | Spike C showed option A works on static evidence; a real ObjC runtime test waits for the personality's libobjc. Option B (engine + facade) remains the fallback |
| FreeBSD Swift lags upstream (6.4.0 packaged as of Nov 2026) | all | Pin 6.4.0; upstream fixes; keep Linux as a second dev host |
| No FreeBSD aarch64 Swift package | before 1.0 | Build swift6 from ports for aarch64 (and offer it upstream); keep code ISA-neutral until then |
| AppKit scope creep | 3–5 | Build only what the next app needs (the Jaguar line is visual: ADR-0003, 2026-11-29 amendment) |
| GPU driver quirks on FreeBSD (amdgpu page-flip delay seen in ADE) | 2 | Headless C2 is not hardware C2: measure on metal early |
| cairo's software rasterizer is too slow for full-window repaints | 3 | Damage-limited redraw first; the GPU backend is planned for when profiling says so (the backend is private to `CoreGraphics`) |
| Unverified parts (no gallery reference: Graphite, the barber pole, cursors, small and mini sizes, sheets, several pressed and disabled states) | 3–6 | REFERENCE-SCREENS §5: secondary sources (the 2002 Aqua HIG) or captures from 10.2.8 before each is relied on |
| Foreign-app expectations of a D-Bus session bus | 4 | Per-app compatibility list; narrow bridges; never a general bus |

## 3. Out of the roadmap

These are non-goals (VISION §6) unless a later decision adds them:
Classic/Carbon, AppleScript, an installer, riscv64, and any post-Jaguar
*visual* style (brushed metal, unified gray, flat).

Later *features* that are in scope, drawn in Jaguar Aqua: Exposé (Phase 6,
from ADE's Ebb), Spotlight (after 1.0 unless pulled earlier: needs the `mds`
service and importers), and Fast User Switching (candidate).

## 4. Open questions for the owner

1. ~~The framework strategy~~: *settled 2026-11-27*, ADR-0003 accepted with
   the Phase 0 amendment (option A, class-based and selector-shaped).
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
- ~~The system font choice~~: settled 2026-11-28, Noto Sans and DejaVu Sans Mono ([decisions/system-font.md](decisions/system-font.md)).
- Finder metadata: extended attributes plus a fallback file (proposed).
- `CoreAudio` sharing with the personality (PERSONALITY-BRIDGE §7).
