# Otorongo: vision

- Status: Draft
- Date: 2026-11-27

*Otorongo* is the Quechua word for the jaguar.

## 1. One line

**The Mac OS X 10.2 Jaguar desktop, rebuilt in Swift on FreeBSD and Wayland,
with a Cocoa-shaped SDK, and built to become the framework layer of
AbyssBSD-Rust's macOS personality.**

## 2. Who it is for

**The user who remembers the PowerPC Mac.** This is someone who used a G3 or
G4 iBook, a Quicksilver tower or an iMac G4 around 2002–2003, and misses a
desktop that was calm, legible and complete. They want the one menu bar at
the top of the screen, the Apple menu, a Finder that shows the files, a Dock
that magnifies, gel buttons and pinstripes, sheets that slide out of title
bars, and System Preferences with one pane per subject. They also want it on
a machine they own today, running the software that exists today: Firefox,
GIMP, Inkscape, LibreOffice, a terminal and the FreeBSD ports collection.

"PowerPC era" describes the *experience*. It is not the instruction set:
Otorongo runs on amd64 and aarch64, and running PowerPC binaries is a
non-goal.

**The developer with a Mac background.** This is someone who knows
`NSWindow`, the responder chain, target–action, delegates, `Info.plist`,
`.app` bundles, `defaults` and `open`. On Otorongo they write applications
with the same concepts and, as far as Jaguar's API reaches, the same
spellings, in Swift. What they learn transfers both ways. Code written for
Otorongo's frameworks is code written for the frameworks AbyssBSD-Rust's macOS
personality will carry ([PERSONALITY-BRIDGE.md](PERSONALITY-BRIDGE.md)).

## 3. The five commitments

1. **A work-alike, not an homage.** Jaguar's *behaviour* is the
   specification: menu semantics, window layering, sheets and drawers, Finder's
   browser and spatial modes, the Dock, the Services menu, Force Quit, Get
   Info, keyboard equivalents, and the pixel geometry of the Aqua controls.
   Where Jaguar did something, we do the same thing unless a section of the
   docs explains why not. (This is stricter than ADE, which treated 10.2 as
   "an aesthetic target, not a functional one".)

   **The Jaguar line is about the look, not the feature list.** Later
   features are fair game when they are drawn in Jaguar's Aqua and behave in
   its spirit: Exposé (10.3), Spotlight (10.4), Fast User Switching, and the
   like. What stops at 10.2 is the *visual style*. There is no brushed metal
   spreading from iTunes into Finder and everything else (10.3 onward), no
   unified/"Unibody" gray chrome of later releases, and no flat style of
   10.10 onward. A later feature arrives wearing pinstripes and gel.
2. **The machine you have, the apps that exist.** Otorongo is a Wayland
   desktop on stock FreeBSD 15.x. Existing GTK and Qt applications run
   unmodified, wear Aqua window frames, and put their menus in the global menu
   bar wherever their toolkit allows it
   ([design/FOREIGN-APPS.md](design/FOREIGN-APPS.md)). Compatibility with the
   ports collection beats purity.
3. **Cocoa concepts, honestly.** The SDK is not a skin over GTK. It has a
   real view hierarchy, a responder chain, a run loop, target–action, the
   document architecture and undo. Its public API is shaped so that the same
   source can later be compiled with an Objective-C face for Mach-O programs
   ([ADR-0003](adr/0003-framework-api-shape.md)). The test of honesty is the
   *two-SDK test*: Jaguar-era Swift AppKit code compiles both on a Mac and
   on Otorongo, with one documented shim for how actions are declared
   (Swift has no `@objc` off Apple platforms).
4. **Calm, legible, fast.** Every frame on time. Animation can be
   interrupted and never holds up input. Themes are data, not code. Text is
   shaped properly, and the type is chosen for legibility. Nothing nags: no
   pop-up stream, and no notification centre (Jaguar had none).
5. **Upstream-shaped and adoptable.** BSD-2-Clause. No GPL code consulted.
   No message bus. The same binaries run on FreeBSD and on AbyssBSD-Rust.
   Services are the kind that map onto Mach bootstrap ports later.

## 4. What it is made of

| Layer | What | Jaguar analogue |
|---|---|---|
| Shell | Finder, Dock, menu bar & menu extras, loginwindow, System Preferences, a few bundled apps | Finder, Dock, SystemUIServer, loginwindow, System Preferences, TextEdit, Terminal |
| Frameworks | `AppKit`, `CoreGraphics`, the text system, `CoreFoundation`-style services, built on the toolchain's Foundation | Cocoa, ApplicationServices (Quartz 2D, ATS) |
| Services | bootstrap registry, pasteboard, distributed notifications, Launch Services, preferences, menus | `mach_init`/bootstrap, `pbs`, `notifyd`, Launch Services, `CFPreferences` |
| WindowServer | A Swift Wayland compositor on wlroots | Quartz Compositor / WindowServer with Quartz Extreme |
| OS | FreeBSD 15.x (or AbyssBSD-Rust) on amd64 and aarch64 | Darwin 6 |

[ARCHITECTURE.md](ARCHITECTURE.md) has the full picture.

## 5. What we borrow, and from where

- **From ADE** (the AbyssBSD desktop, `https://github.com/JamesKane/AbyssBSD/tree/7fd8e016698e/desktop`), a
  working Jaguar-style Wayland desktop whose Swift implementation (86 k lines,
  957 tests) survives in git history at `e329b0c2^`. We take:
  - the theme-as-data system and its draw-list language. ADE's *look* is not
    taken on trust: it is similar to Jaguar but visibly different, so every
    screen is checked against real 10.2 screenshots
    ([REFERENCE-SCREENS.md](REFERENCE-SCREENS.md));
  - the compositor skeleton on wlroots;
  - the libwayland client runtime;
  - the text-editing model;
  - the menu-vocabulary protocol;
  - CurrentIPC framing;
  - the hard-won lessons in `HANDOFF.md`.

  [SALVAGE.md](SALVAGE.md) lists the verdict for each module.
- **From AbyssBSD-Rust**: the licence and provenance rules, the no-bus rule,
  feature probing, the no-silent-stubs rule, and the personality design
  itself.
- **From Apple**: the public documentation of Mac OS X 10.2 and its API as
  published. No Apple artwork, fonts or source code is used.

What we deliberately **do not** borrow from ADE:

- the one-binary, scene-enum toolkit (Otorongo has a real AppKit, and its
  apps live outside it);
- Islands and Shoals (ADE's own inventions). Ebb is different: it is ADE's
  Exposé, and it is salvaged as Otorongo's Exposé;
- the agents, model and jail product;
- the installer (Otorongo is a package set installed on FreeBSD).

## 6. Non-goals

- **Scoria.** It is a separate personality with its own tenets. Otorongo
  shares nothing with it except standard Wayland protocols.
- **riscv64, powerpc64, 32-bit.** Swift has no FreeBSD riscv64 port and the
  macOS personality is 64-bit amd64/aarch64 only; this is accepted
  ([ADR-0001](adr/0001-swift-amd64-arm64.md)).
- **Running Mac binaries.** Native Otorongo runs FreeBSD ELF programs. Mach-O
  belongs to the AbyssBSD-Rust personality, which Otorongo feeds but does not
  contain.
- **Classic, Carbon, AppleScript, Sherlock, iChat, iTunes.** Out of scope.
  Some may return as later "Jaguar parity" items, implemented as ordinary
  apps.
- **An OS distribution or installer.** Otorongo is packages and a session
  on FreeBSD.
- **A pixel copy of Apple's artwork.** The look is re-drawn from scratch as
  data. Lucida Grande and Apple's icons are not shipped.

## 7. What "done" looks like for 1.0

A person installs `otorongo` from packages on FreeBSD 15 and logs in at a
Jaguar-style login window. They get:

- a desktop with a menu bar, Finder and Dock;
- Firefox and GIMP running with Aqua frames and their menus in the bar;
- Otorongo's own Finder, TextEdit, Terminal, Preview, System Preferences and
  Activity Monitor, written against Otorongo's AppKit;
- cut, copy and paste, drag and drop, and Services working across all of
  them.

A Mac developer can take a small Jaguar-era Swift/AppKit sample, build it with
`swift build` plus a bundling step, and run it as `Sample.app`. The same
binaries run on AbyssBSD-Rust.
