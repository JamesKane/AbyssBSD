# Phase 0 spikes

| Spike | Question | Verdict |
|---|---|---|
| [A](A-foundation.md) | Is the toolchain's Foundation enough on FreeBSD? | **Yes.** Use stock Foundation. Preferences live in the XDG config home and are shown as `~/Library/Preferences`. |
| [B](B-macros.md) | Macros, swift-testing, and a portable action spelling? | **Yes, both work on FreeBSD 6.4.** Actions are `@IBAction` + `Selector("…")` + `@Responder`. |
| [C](C-objc-interop.md) | Can one Swift source become Apple-ABI ObjC classes? | **Option A works, on static evidence.** Option B is a working fallback. ADR-0003 is amended. |
| [D](D-ade-rebuild.md) | Does ADE's Swift tree build and pass on FreeBSD? | **amd64: yes.** 957 tests: 937 pass, 16 skipped, 4 environmental failures. aarch64 deferred. |

The [selector decision](selector-decision.md) settles which of the spikes'
`Selector` types and action tables AppKit adopts.

Environment: FreeBSD 15.1-RELEASE amd64, `swift6-6.4.0`, in the throwaway
jail `otorongo-spike` on `abyss-build` (`zroot/jails/otorongo-spike`). Linux:
Swift 6.3.1.
| [G](G-static-linking.md) | Static or shared Swift runtime for the packages (Phase 7) | done 2026-12-17 |
