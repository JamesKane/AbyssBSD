# macOS applications and games (Darwin / XNU personality)

Status: designed, not built

Runs unmodified 64-bit applications and games built for macOS 14 or earlier (C, C++, Objective-C, Swift), and
supports developing Cocoa applications on AbyssBSD, on `x86_64` and `aarch64`, without Apple digital rights
management or cloud APIs (§1.2). It is a personality beside [linuxulator.md](linuxulator.md) and
[windows-games.md](windows-games.md), exploratory and not on the committed roadmap.

It covers the kernel personality (Mach ports and traps, XNU system calls, commpage, `ulock`, `workqueue`,
`IOSurface`), the user runtime (Mach-O, `dyld`, language runtimes, `libSystem`, `libdispatch`, Metal over Vulkan,
Foundation, AppKit, audio, controllers), the toolchain and SDK, and immutable runtime bundles. References: Apple's
published interfaces, Otorongo (`desktop/otorongo/README.md`) and its personality bridge
(`desktop/otorongo/docs/PERSONALITY-BRIDGE.md`).

> [!IMPORTANT]
> Linux has POSIX, ELF and Mesa; Windows has DXVK, vkd3d-proton, FAudio and decades of Win32 work. **macOS GUI
> apps and Metal games on another OS are largely greenfield.** The kernel side is an advantage: XNU's BSD half is
> related to FreeBSD, and Mach IPC can live in the kernel. The userland (Metal and shader translation,
> Objective-C and Swift frameworks, AppKit, CoreGraphics) is far larger than for Windows. So the order is: CLI
> tools and toolchain, then game-viable Cocoa with Metal and Vulkan, then Cocoa desktop applications and building
> them on device. All three are goals. SwiftUI is not yet one (§10 Q8).

---

## 1. Goals and Non-goals

### 1.1 Goals

| # | Goal |
|---|---|
| G1 | Unmodified 64-bit Mach-O binaries for macOS 14 or earlier run on both ISAs: universal and single-slice, from downloads, Steam/GOG/itch.io, CLI toolchains |
| G2 | Mach and BSD semantics in the kernel (`sys/mach`, `kernel/src/darwin/`): ports, rights, `mach_msg`/`mach_msg2`, `ulock`, `workqueue`, XNU syscalls. No server on a hot path (as [windows-games.md](windows-games.md) G3) |
| G3 | No cost to FreeBSD processes: `Abi::Darwin64` behind `feature = "darwin64"` |
| G4 | Games first (the small Cocoa, CoreAudio, GameController and Metal surface of Unity, Unreal, Godot, SDL, Feral/Aspyr ports), then the wider Cocoa surface (§7.1). This is an order, not a scope limit |
| G5 | Immutable versioned bundles and per-app jails for `.app` bundles, as [windows-games.md](windows-games.md) §8 |
| G6 | BSD-2-Clause for AbyssBSD code: Rust for kernel, loader and services; Swift for frameworks from Otorongo (§7.3); assembly, C or Objective-C where the Apple ABI demands. Anything beyond Rust and approved Swift needs a decision. No GPL source. Apache-2.0 and APSL-2.0 upstream components need a policy decision (§8) |
| G7 | No silent stubs: unimplemented traps, syscalls and selectors fail and log once (`crate::firstuse`) |
| G8 | Cocoa development on device (edit, build, ad hoc sign, run, debug, test) with no Mac or Apple account, producing macOS 14 Mach-O. Otorongo's native Swift build is a second, earlier path (§5.4) |
| G9 | C, C++, Objective-C(++) and Swift as peers, mixed targets included, at run and build time |
| G10 | Follow the retired release, not the current one (§1.3): a target that stopped changing can be finished |

### 1.2 Non-goals

#### Permanent exclusions: Apple digital rights management and cloud APIs

Out of scope in every phase:

| Area | Excluded |
|---|---|
| FairPlay | Encrypted Mac App Store binaries (`LC_ENCRYPTION_INFO_64`) are rejected at load with a diagnostic; streaming content keys |
| Commerce and checks | StoreKit, receipt validation, DeviceCheck, App Attest |
| Accounts and cloud | Apple ID, Sign in with Apple, iCloud (documents, key-value, Keychain), CloudKit, push notifications, Game Center, frameworks fronting Apple services (MusicKit, WeatherKit, Apple-served MapKit) |
| Developer services | Developer ID, notarization, provisioning profiles, TestFlight, App Store submission |

Linking an excluded framework must not stop an app launching, so the bundle carries the symbols. Each call fails
with the real API's "unavailable" or "signed out" result where one exists, else an explicit error, and logs once.
Nothing reports a purchase, entitlement or sync as successful. The exclusion covers only Apple's mechanisms: a
third party's protection or online service is ordinary application code, neither excluded nor promised.

#### Other non-goals

| Excluded | Detail |
|---|---|
| Releases above the ceiling (§1.3) | Rejected with a diagnostic |
| `arm64e` (pointer authentication) | Apple reserves it for its own binaries; third parties ship `arm64`. Out unless hardware PAC is enabled later |
| 32-bit (`i386`, `ppc`) | Apple dropped it in 10.15 |
| Cross-ISA execution in v1 | Binary translation is a separate layer. Building for the other ISA is unaffected |
| `.kext` and DriverKit | No Apple drivers. Userland IOKit queries (`IOServiceMatching`, HID, GPU/display properties) are answered by shims |
| iOS, iPadOS, watchOS, tvOS, visionOS | Including simulators and Mac Catalyst |

#### Deferred (not excluded, not yet scheduled)

SwiftUI (§10 Q8), WebKit, a local Keychain (many applications need it; Touch ID is separate), MetalFX.

### 1.3 Target Release Policy

**The ceiling is the newest macOS major release Apple has stopped servicing.**

- **Ceiling: macOS 14 (Sonoma).** Its last release on [Apple's security releases page](https://support.apple.com/en-us/100100)
  is 14.8.9; Apple still updates 15, 26 and 27.
- A binary runs if its minimum OS (`LC_BUILD_VERSION` `minos` or `LC_VERSION_MIN_MACOSX`) is 14.x or lower; its
  build SDK does not matter. Newer weak symbols resolve to null; `@available` answers for 14.
- Darwin processes see the final macOS 14 release in `sysctl` (`kern.osproductversion`, `kern.osrelease` =
  Darwin 23.x; exact number to confirm at D0), `uname`, `SystemVersion.plist` and availability checks.
- API baseline: the macOS 14.5 SDK of [Xcode 15.4](https://developer.apple.com/support/xcode/) (Swift 5.10) is
  the reference for coverage, not redistributed (§8). A newer Swift that deploys to 14 is allowed, but each bundle
  pins one version, because the compiler must match the macOS standard library's binary modules exactly
  (rebuilding from textual interfaces is untested).
- When Apple stops servicing macOS 15 (third parties estimate autumn 2027), moving is a deliberate decision with
  an API gap survey and a new bundle. Old bundles stay for rollback.

---

## 2. Reality Check: Why macOS Differs from Linux & Windows

Darling (Linux) and ravynOS/Airyx (FreeBSD) are prior art.

| Layer | Linux | Windows | macOS |
|---|---|---|---|
| Kernel gap | Small | Medium-high (NT objects, wait-all, sections) | Medium: related BSD half, plus Mach IPC |
| Calling convention | None | High on `x86_64` (MS ABI) | Minimal (SysV / AAPCS64; `arm64` variadics, `x18`) |
| Executable and runtime ABI | ELF, C/C++ | PE, C++, COM | Complex: Mach-O, fat binaries, shared cache, ObjC non-fragile ABI, Swift ABI |
| Graphics | Native Mesa | Mature (DXVK, vkd3d-proton) | Greenfield: `Indium`/`Iridium` early; no mature open MSL compiler |
| Frameworks | Wayland, GTK, Qt | Wine | Mostly unbuilt: Otorongo has a first AppKit and CoreGraphics (§7.3); GNUstep and Cocotron cover a fraction |

### AbyssBSD's Structural Advantages Over Darling (on Linux)

1. `kqueue`/`kevent64`, `sysctl`, BSD sockets, `posix_spawn` and `umtx` map far more directly than onto Linux.
2. Mach ports and `mach_msg2` can be in the kernel (`sys/mach`). Darling needs a userspace `darlingserver`.
3. The other personalities provide the seams needed: `Process::abi`, `altroot`, case-insensitive `namei`,
   `imgact_binmisc`, mapping-origin dispatch, `shared_page`, `sys/drm` and dma-buf, `sound(4)` streams.

---

## 3. Architectural Overview

```mermaid
flowchart TB
    subgraph User["macOS process (Abi::Darwin64)"]
        App["Mach-O app or game"]
        Frameworks["Runtime bundle (read-only): dyld · libSystem · libobjc · libdispatch · Swift · Foundation · Metal→Vulkan · AppKit · CoreAudio · GameController"]
        Thunks["libdarwinrt.so: reflected calls · Wayland · Vulkan loader · sound(4) · evdev/hid"]
    end
    subgraph Kernel["Kernel (feature darwin64)"]
        Dispatch["Dual-ABI dispatch"]
        Mach["sys/mach: tasks · ports · mach_msg2 · semaphores"]
        Glue["kernel/src/darwin: ulock · kevent_qos · workqueue · IOSurface · commpage"]
        Native["sys/vfs · sys/vm · sys/event · sys/umtx · sys/drm · sound(4)"]
    end
    App --> Frameworks --> Thunks
    Frameworks -->|"XNU syscall / svc #0x80"| Dispatch
    Thunks -->|"FreeBSD syscall / svc #0"| Dispatch
    Dispatch --> Mach --> Native
    Dispatch --> Glue --> Native
```

---

## 4. The Darwin / XNU Kernel Personality (`Abi::Darwin64`)

### 4.1 `Process` Personality & Dual-ABI Address Space

```rust
pub(crate) enum Abi {
    FreeBsd64,
    #[cfg(feature = "linux64")]
    Linux64(Arc<LinuxProcData>),
    #[cfg(feature = "nt64")]
    Nt64(Arc<NtProcData>),
    #[cfg(feature = "darwin64")]
    Darwin64(Arc<DarwinProcData>), // Mach task port, IPC space, workqueue, commpage
}
```

As with `Nt64`, one address space holds Mach-O code and native FreeBSD ELF code (`libdarwinrt.so`, Mesa,
`libwayland-client`, `libc`), so GPU and Wayland calls cross no process boundary.

**`x86_64` dispatch.** Both sides use `syscall` with the number in `rax`. The per-mapping origin (`Native` or
`Darwin`) of [windows-games.md](windows-games.md) §4.2 selects FreeBSD's `SYSENT` or XNU dispatch, which decodes
the class bits:

| `rax` | Class | Result |
|---|---|---|
| `0x2000000 \| nr` | BSD syscall | `rax`; error with CF=1, as FreeBSD |
| `0x1000000 \| nr` | Mach trap | `kern_return_t` in `rax`, CF=0 |
| `0x3000000 \| nr` | Machdep (e.g. `thread_fast_set_cthread_self` for `GSBASE`) | |

**`aarch64` dispatch.** The instruction separates them (one compare on `ESR_EL1.ISS`): FreeBSD uses `svc #0`
with `x8`; XNU uses `svc #0x80` with `x16` (positive BSD, negative Mach, `-2147483648`/special Machdep).

**Thread registers.**

| Register | Use |
|---|---|
| `x86_64` | FreeBSD uses `FSBASE`, Darwin `libpthread` uses `GSBASE`: no conflict |
| `aarch64` TLS | FreeBSD uses `TPIDR_EL0`; XNU uses `TPIDRRO_EL0` (set by the kernel on `thread_set_tsd_base`): no conflict |
| `aarch64` `x18` | Reserved by Apple's ABI; FreeBSD libc may clobber it, so `libdarwinrt.so` thunks save and restore it |

### 4.2 The ARM64 16 KiB Page Size Problem

Apple Silicon uses 16 KiB pages, AbyssBSD `aarch64` 4 KiB. This direction is tractable: each segment maps onto
4 KiB pages. The personality must:

1. Report `vm_page_size = 16384`, `vm_page_shift = 14` in the commpage and `hw.pagesize`.
2. Round all Darwin `mmap` and `mach_vm_allocate/protect/deallocate` ranges to 16 KiB.
3. Enforce 16 KiB segment alignment in `dyld`.

### 4.3 System Call Placement (Kernel vs. Reflected)

As [windows-games.md](windows-games.md) §4.3, recorded in `lib/darwin-abi`:

| Placement | Calls |
|---|---|
| Kernel | `mach_msg`/`mach_msg2`, port, task, thread and VM traps, `ulock_wait`/`wake`, `kevent64`/`kevent_qos`, `workqueue`, BSD file, socket and process calls, `IOSurface` ioctls |
| Reflected to `libdarwinrt.so` | Exotic `sysctl`s, `csops`, `necp` and `sandbox_ms` (Seatbelt) stubs |
| Unimplemented | `ENOSYS` / `KERN_NOT_SUPPORTED`, logged once |

### 4.4 `sys/mach`: In-Kernel Mach Microkernel Primitives

A host-testable crate, sibling to `sys/ntobj`:

| Part | Content |
|---|---|
| Tasks and threads | Wrappers on `Process`/`UserThread`: `task_self_trap`, `thread_self_trap`, `task_for_pid` (credential-restricted), thread state |
| IPC space and ports | Per-task name table; rights `SEND`, `SEND_ONCE`, `RECEIVE`, `DEAD_NAME`, `PORT_SET`; reference counts, `MACH_NOTIFY_DEAD_NAME`, kernel-enforced transfer |
| `mach_msg`, `mach_msg2` | Queues with inline payloads, port descriptors, out-of-line memory (copy-on-write VM slices), audit trailers |
| Semaphores, clocks | `semaphore_wait`/`signal` on `sys/sched` queues; `mach_wait_until` on kernel timers |

### 4.5 XNU BSD Subsystem Mapping

| XNU primitive | Backing | Notes |
|---|---|---|
| `__ulock_wait`/`wake` | `sys/umtx` | Direct match (`UL_COMPARE_AND_WAIT`, `UL_UNFAIR_LOCK` with owner PI) |
| `kevent64`, `kevent_qos` | `kqueue` | 64-bit udata/ext fields, QoS hints |
| `bsdthread_*`, `workq_kernreturn` | `UserThread`, `sys/sched` | Kernel-managed worker pool for `libdispatch` |
| Commpage (`0x7fffffe00000` x86, `0x0000000fffffc000` arm64) | `shared_page.rs` | Feeds `mach_absolute_time` and CPU capabilities |
| Case-insensitive paths, `/compat/darwin` | `sys/vfs` | [linuxulator.md](linuxulator.md) §6 and [windows-games.md](windows-games.md) §6 |
| Extended attributes, `getattrlist` | `sys/vfs` | Resource forks (`com.apple.ResourceFork`), Finder info, birth time |
| `IOSurface` | `sys/drm`, dma-buf, `shm` | Zero-copy cross-process surfaces |
| Mach exceptions (`EXC_BAD_ACCESS`, `EXC_CRASH`) | `kernel/src/signal/` | Sent to the exception port if registered, else a BSD signal frame |

---

## 5. Loader, Language Runtimes & System Services

### 5.1 Mach-O Parsing & Launch (`lib/macho` + `darwinrun`)

- **`lib/macho`** (host-tested, `no_std`, no `unsafe`): 64-bit and fat headers (picks the host slice),
  `LC_SEGMENT_64`, `LC_MAIN`, `LC_LOAD_DYLIB`, `LC_LOAD_WEAK_DYLIB`, `LC_RPATH`, `LC_DYLD_CHAINED_FIXUPS`,
  `LC_DYLD_EXPORTS_TRIE`, `LC_CODE_SIGNATURE` (parsed, not enforced). It rejects `cryptid != 0` as FairPlay, and
  binaries above the ceiling, naming the version needed.
- **Activation:** the kernel does not parse Mach-O. `imgact_binmisc` sends the magics (`0xFEEDFACF`,
  `0xCFFAEDFE`, `0xCAFEBABE`/`0xBEBAFECA`) to `darwinrun`, which enters `Darwin64` via `procctl`, maps `dyld` as
  Darwin code and jumps to it.
- **Shared cache:** apps expect system libraries in Apple's shared cache. The bundle provides real dylibs and
  frameworks under `/compat/darwin`; a generated cache may come later for startup speed.

### 5.2 Language Runtimes (The Foundation Every App Touches)

| Component | Requirement |
|---|---|
| `libSystem.B.dylib` | Re-exports `libsystem_kernel`, `_c`, `_pthread`, `_malloc`, `_platform`, `libdispatch`, `libdyld`, `libxpc` |
| `libdispatch` | Apache-2.0 upstream, on `kevent_qos` and `workqueue` |
| `libobjc.A.dylib` | 64-bit non-fragile ABI: `objc_msgSend` in assembly, tagged pointers, ARC, `__objc_classlist`/`__objc_selrefs`, weak references, `@autoreleasepool` |
| Swift runtime, standard library, concurrency | Apache-2.0 with Runtime Library Exception. Apps expect the ABI-stable Swift 5 runtime: `__swift5_types`, `__swift5_proto`, witness tables, calling conventions, ObjC interop. Apple-framework overlays are separate work, only as complete as the frameworks; unpublished ones must be written |
| C++ (`libc++`, `libc++abi`, `libunwind`, `compiler-rt`) | LLVM, built to the Darwin ABI. Unwinding handles compact unwind and DWARF; C++ and ObjC exceptions cross each other |
| `darwinlaunchd` | Per-session Mach bootstrap registry (`bootstrap_look_up`/`register`) for WindowServer, CoreAudio, `notifyd`, XPC. Off the IPC hot path, like `ntsessd` |

Otorongo already runs a session name service (`bootstrapd`) and designs pasteboard, notification and launch
services. Its proposed default, adopted as the recommendation, is one set of services per session, with
`darwinlaunchd` bridging Mach-O clients (`desktop/otorongo/docs/design/SERVICES-IPC-BUNDLES.md`). Under another
desktop, those services must still be started for Darwin processes.

### 5.3 What "Support" Means per Language

| Language | Run time | On-device build |
|---|---|---|
| C | `libSystem` | Clang |
| C++ | `libc++`, `libc++abi`, `libunwind` | Clang |
| Objective-C(++) | `libobjc`, ARC | Clang, Apple runtime ABI |
| Swift | Runtime, standard library, overlays | `swiftc`, Package Manager, C/ObjC/C++ interop |

Other Mach-O languages may work but are not goals.

### 5.4 On-Device Cocoa Development

Both paths are wanted:

| | Native Otorongo | macOS target (G8) |
|---|---|---|
| Output | FreeBSD ELF `.app`, no personality | Mach-O `.app` for macOS 14, runs on `Darwin64` and a Mac |
| Languages | Swift (Cocoa API); no ObjC interop | C, C++, ObjC(++), Swift |
| Cocoa surface | What Otorongo has | What the bundle implements |
| Availability | In progress on amd64 (`desktop/otorongo/docs/ROADMAP.md`) | D2 command line, D3 windows, D7 complete |

The **two-SDK test** links them: one Swift source builds against Apple's SDK on a Mac and against Otorongo. The
documented differences are action methods and selectors (`@IBAction`, `Selector("…")`, `@Responder`) and the
package dependency (`desktop/otorongo/samples/TWO-SDK.md`).

**Host model (recommended):** compilers run as native AbyssBSD programs cross-targeting
`x86_64-apple-macos14` and `arm64-apple-macos14`, so they neither depend on the personality nor pay for it.
Running unmodified macOS toolchains is a compatibility test (D2), not a development dependency.

| Need | Plan | State |
|---|---|---|
| C-family compiler | Clang | Upstream |
| Swift compiler | `swiftc` with Darwin targets on AbyssBSD | Partly shown: spike C (`desktop/otorongo/docs/spikes/C-objc-interop.md`) built an AppKit slice for both Apple triples from a Linux host without Apple's SDK (Swift 6.3.1, own headers, swift.org's macOS stdlib, distribution `lld`). Static only, no Foundation. A FreeBSD host is unproven; there is no FreeBSD `aarch64` Swift package |
| Linker and binary tools | `lld`, `llvm-lipo`, `llvm-ar`, `dsymutil` | Upstream; check chained fixups and Swift/ObjC metadata at D0 |
| macOS SDK (headers, module maps, Swift interfaces, `.tbd`) | Our own, describing the bundle (§8, §10 Q9) | Large new work, growing per framework |
| Build systems | `make`, CMake, Package Manager, `.app` bundling | Xcode projects open (§10 Q7) |
| Interface and resource compilers | Replace `ibtool`, `actool`, `momc`, plus framework loaders | Apple's are closed; new work (survey at D0) |
| Metal compiler | The §6 MSL pipeline, ahead of time | After D4/D5 |
| Signing | Ad hoc only | Needed for `arm64` output to run on a Mac |
| Debugger, profiler | LLDB over Mach exception ports and thread state | Kernel needs `task_for_pid` policy, thread state, VM region queries |
| Testing | XCTest-compatible | Evaluate `swift-corelibs-xctest`; ObjC needs more |
| Editor | Any, with `clangd` and SourceKit-LSP | Xcode.app open (§10 Q7) |

Programs built with this SDK should run on a real Mac of the same ISA. The conformance suite checks this: it is
the strongest test that the SDK matches the ABI.

---

## 6. Graphics & Metal-to-Vulkan (The Hardest Technical Mountain)

macOS games use one of three paths.

### Path A: Vulkan-Passthrough Shortcut (High-Value Early Win)

Many ports (Source 2 titles, Baldur's Gate 3, Godot/Vulkan, DXVK-macOS) use Vulkan and ship
`libMoltenVK.dylib`. A per-title `libMoltenVK.dylib`/`libvulkan.1.dylib` override thunks straight to Mesa
(`VK_KHR_wayland_surface`), giving native-speed gaming before Metal translation exists.

### Path B: Legacy OpenGL 4.1 Core

A thin `OpenGL.framework` over Mesa OpenGL (Zink, RADV, panvk) on Wayland/EGL, translating only `CGL` context
creation and pixel formats.

### Path C: Native Metal 2 / Metal 3 → Vulkan (The Main Challenge)

Unity, Unreal, RE Engine and Apple-native titles use `Metal`, `MetalKit` and `CAMetalLayer`. Two problems:

**API translation.** `MTLDevice`, command queues, buffers and encoders, `MTLBuffer`, `MTLTexture`, `MTLHeap`,
`MTLArgumentEncoder` are ObjC objects backed by Vulkan handles through `libdarwinrt.so`.

| Mismatch | Mapping |
|---|---|
| Unified memory (`MTLStorageModeShared`) vs. discrete VRAM | Host-visible BAR and staging management |
| Argument buffers, bindless | `VK_EXT_descriptor_indexing` / `descriptor_buffer` |
| Load/store actions, tile shaders | Dynamic rendering and subpasses |
| Coordinates | Depth `[0,1]` matches; flip Y with a negative viewport (`VK_KHR_maintenance1`) |
| `CAMetalLayer` drawables | `IOSurface`/dma-buf swapchain to the Wayland compositor with explicit sync |

**Shader translation** (the biggest gap).

| Input | Needs |
|---|---|
| Precompiled `.metallib` (AIR, customized LLVM bitcode with `air.*` intrinsics) | AIR → SPIR-V: a clean-room Rust bitcode reader and lowering, or a permissive translator such as `Iridium` (evaluate at D0) |
| Runtime MSL source (`newLibraryWithSource:`; a C++14 dialect) | No mature open MSL → SPIR-V compiler (Naga and Tint only emit MSL). Either (a) a Clang MSL frontend to AIR and then our backend, or (b) a Rust frontend for the subset games use |

Shader caches go in the title's writable layer, keyed by GPU driver and bundle version.

---

## 7. Windowing, Audio, Input & AppKit Scope

### 7.1 The Two-Tier Framework Split

| Tier | Workloads | Frameworks | Size |
|---|---|---|---|
| 1: game-viable | SDL, GLFW, Unity, Unreal, Godot, Metal games | Basic `Foundation`, `CoreFoundation`, minimal `AppKit` (run loop, one window/view, `NSEvent`, `NSScreen`, cursor lock, relative motion), `QuartzCore` (`CAMetalLayer`, `CVDisplayLink`), `CoreAudio`/`AudioToolbox`, `GameController`, `IOKit` HID, `Security` stubs | Large but bounded (hundreds of classes and selectors) |
| 2: applications (after tier 1) | Editors, productivity, apps built on device | Full `Foundation`, `Core Data`, full `AppKit` (Auto Layout, bindings, nibs, tables, menus, text, documents, print, drag and drop, accessibility), `CoreGraphics` (including PDF), `CoreText` (HarfBuzz/FreeType), `CoreAnimation`, `CoreImage`, `AVFoundation` without FairPlay | Massive, multi-year; from Otorongo's kits (§7.3), subject to §10 Q12 |

### 7.2 Mapping to AbyssBSD Native Services

- **Windows.** `NSWindow` is a Wayland `xdg_toplevel`; `relative-pointer` and `pointer-constraints` capture the
  mouse; frame callbacks or `wp_presentation` drive `CVDisplayLink`. Darwin processes use standard Wayland only,
  so any compositor works. AppKit draws its own frames; Otorongo extensions (global menu, sheets, layering) are
  probed and degrade (`desktop/otorongo/docs/adr/0004-standard-protocols-first.md`).
- **Audio.** `AudioUnit`/`AudioQueue`/`AudioObject*`/`AVAudioEngine` on `sound(4)`, later native shared-memory
  streams ([audio](../devices/audio.md) §6.4).
- **Input.** `sys/evdev` and `sys/hid` with `devd` hotplug, into `GCController` and `IOHIDManager`.
- **Coverage** of tier 2 is measured against a declared list of reference applications (§10 Q10), built from
  source on device where possible.
- **Packaging.** `.app` runs from its directory; `.dmg` is unpacked or mounted read-only by a userspace tool. No
  in-kernel HFS+/APFS at first.

### 7.3 Otorongo: the Framework Source

Otorongo (`desktop/otorongo/README.md`) is AbyssBSD's desktop: a Mac OS X 10.2 (Jaguar) work-alike in Swift on
Wayland with a Cocoa-shaped SDK. It is native FreeBSD software needing no personality, and one of the desktops
Darwin applications run under. It is also **the planned source of the Cocoa frameworks**: its kits are rebuilt as
Mach-O with an Objective-C face inside the runtime bundle
(`desktop/otorongo/docs/PERSONALITY-BRIDGE.md`). This document does not schedule Otorongo's work.

| Need | From Otorongo | Stays here |
|---|---|---|
| AppKit | `AppKit` kit | The macOS 14 surface beyond it |
| CoreGraphics | Kit on cairo | A C interface for Mach-O callers |
| CoreText | Its text engine | The `CoreText` face |
| QuartzCore | Display link (planned) | `CAMetalLayer`, CoreAnimation |
| Services (§5.2) | `bootstrapd` and designs | The Mach bridge |
| Foundation, CoreFoundation, Core Data | None (natively the toolchain's Foundation, not ObjC-bridged) | All |
| `libobjc`, `dyld`, `libSystem`, Metal, GameController, CoreAudio | None | All (sharing CoreAudio is open) |

**Coverage.** It is not a finished AppKit: it starts from Jaguar's classes and grows with its applications; its
phase documents are authoritative. Its API-shape decision (`desktop/otorongo/docs/adr/0003-framework-api-shape.md`)
limits visual style, not API version, superseding the class-list boundary in its framework design. Auto Layout,
bindings, CoreAnimation and TextKit 2 are not built, and core members are missing or differ
(`desktop/otorongo/docs/reviews/2026-11-30-cocoa-compatibility.md`).

**One source for both.** Otorongo's "option A" recompiles the Swift framework source for Apple targets with ObjC
interop; "option B", the fallback, is C-callable engines with ObjC facades. Spike C showed Swift classes exporting
Apple class names and selectors in Mach-O (nothing ran). Dependencies it established:

- **Foundation blocks it.** Public `String` members are not exported without an ObjC-bridged Foundation, and
  `swift-corelibs-foundation` is not one. §10 Q1 therefore gates Otorongo's ObjC face as well as D2.
- Every Darwin app loading these kits also loads the Swift and concurrency runtimes, even pure ObjC ones.
- Public classes, selectors, enums and option sets follow the API-shape decision.

> [!WARNING]
> **Subclassing is unproven and could limit option A.** Cocoa apps subclass `NSView`, `NSWindowController`,
> `NSDocument` and others. Swift maintainers have said subclassing a Swift class from ObjC is unsupported
> ([forum thread](https://forums.swift.org/t/cannot-subclass-a-class-with-objc-subclassing-restricted-attribute/5674/)),
> but that error is a compile-time header attribute, which binaries built against Apple's headers never saw. The
> run-time questions are whether the framework's own Swift calls go through the ObjC runtime to an override, and
> whether the subclass's layout holds. This probably affects Swift apps too, which see AppKit as ObjC classes.
> Spike C did not test it (its one subclass is of `NSObject`). It is the first thing to test (§10 Q12). Outcomes:
> option A works; works under source rules (e.g. `@objc dynamic` on overridable members); or subclassable classes
> need real ObjC implementations over Swift engines (option B), far more work for AppKit.

**Appearance.** Otorongo draws Aqua. Unchanged, macOS 14 apps get Jaguar's look and control metrics; fixed
layouts or custom drawing that assume modern metrics, dark mode or visual-effect views may render wrongly. Apple
fonts and symbol art cannot ship. Which later metrics to honour is decided per need on the reference
applications.

---

## 8. Licensing & Provenance

[The licence rule](../dev/engineering.md) requires BSD-2-Clause and forbids GPL sources. macOS adds APSL-2.0 and
Apache-2.0.

| Component | Source and licence | Status |
|---|---|---|
| Kernel (`sys/mach`, `kernel/src/darwin/`, `lib/macho`, `lib/darwin-abi`) | Ours, BSD-2-Clause | Clean |
| `libdarwinrt.so`, `darwinrun`, `darwinlaunchd`, Metal, CoreAudio, GameController | Ours, BSD-2-Clause | Clean |
| `libdispatch`, `libswiftCore`, `swift-corelibs-{foundation,xctest}`, Swift compiler and Package Manager | Apache-2.0 with Runtime Exception | Permissive (confirm at D0) |
| Clang, `lld`, LLDB, `libc++`, `libc++abi`, `libunwind`, `compiler-rt` | Apache-2.0 with LLVM Exception | Permissive (confirm at D0) |
| Apple's macOS SDK | Proprietary (Xcode and Apple SDKs Agreement) | Recommended not to ship or require it (§10 Q9). The agreement appears to limit use to Apple hardware (confirm at D0) |
| AbyssBSD macOS SDK | Ours from public documentation, plus allowed headers keeping their licences | Provenance rules needed first (§10 Q9) |
| `dyld`, `objc4`, `CoreFoundation`, `libsystem` | Apple Open Source, APSL-2.0 (file-level copyleft, not GPL) | Policy decision required (§10 Q1) |
| Otorongo kits | Ours, BSD-2-Clause (decision still marked proposed) | Clean; `desktop/otorongo/LICENSES.md` travels with the bundle: cairo (under MPL-1.1), pixman, FreeType, HarfBuzz, fontconfig, Wayland, fonts |
| Cocotron | MIT | Permissive |
| GNUstep | LGPL-2.1+ | Same open LGPL question as [windows-games.md](windows-games.md) §13 Q1 |
| Darling | GPL-3.0 | Never consulted |
| Indium / Iridium | Darling ecosystem, probably GPL/MIT mix | Do not consult until verified at source |

---

## 9. Crates, Verification & Phasing

### 9.1 Proposed Crates

| Crate / module | Contents | Tested | `unsafe` |
|---|---|---|---|
| `lib/darwin-abi` | Generated XNU and Mach trap tables, placements, structs (`mach_msg_header`, `kevent64_s`, commpage, `stat64`), errno/signal maps | host | forbidden |
| `lib/macho` | Mach-O/fat parser, fixups, export trie, rejections | host, fuzzed | forbidden |
| `sys/mach` | Tasks, ports, rights, sets, `mach_msg`, semaphores | host models, kernel | small (wait queues) |
| `kernel/src/darwin/` | Dispatch, commpage, `ulock`, `kevent_qos`, `workqueue`, `IOSurface`, exceptions | `#[ktest]`, QEMU | minimal |
| `arch/*` (extended) | `svc #0x80`, `x16`, `TPIDRRO_EL0`, `GSBASE`, 16 KiB hooks | QEMU, both | arch boundary |
| Darwin Runtime (new tree) | `darwinrun`, `darwinlaunchd`, `libdarwinrt.so`, `dyld`, `libSystem`, `libobjc`, C++/Swift runtimes, Metal and shader compiler, Foundation, AppKit, CoreGraphics (§7.3), CoreAudio, GameController, unavailable-service frameworks (§1.2) | conformance suite | thunks, `objc_msgSend` |
| Darwin SDK (new tree) | Headers, module maps, Swift interfaces, `.tbd`, toolchain packaging, resource compilers, ad hoc signing | conformance, including on a Mac | none expected in our Rust tools |

### 9.2 Prerequisites

| Needs | From | For |
|---|---|---|
| `Abi` seam, `altroot` | [linuxulator.md](linuxulator.md) L1 | D1 |
| Mapping-origin dispatch, case-insensitive `namei`, `imgact_binmisc`, bundles and jails | [windows-games.md](windows-games.md) W1–W5 | D1, D5 |
| Venus, dma-buf, explicit sync, RADV/panvk | [graphics](../graphics/overview.md) M-G.3/5/6 | D3, D4 |
| `sound(4)` and native streams | [audio](../devices/audio.md) | D4 |
| Clang/LLVM running on AbyssBSD | Self-hosting | D2 |
| A Swift compiler on AbyssBSD targeting macOS | FreeBSD `swift6` (amd64) natively; spike C targeted Apple from Linux. The combination and any `aarch64` FreeBSD Swift are unshown, a risk to both-ISA exits | D2, D7 |
| Otorongo's ObjC face (its Phase 8, which expects D2/D3 underway) | `desktop/otorongo/docs/ROADMAP.md` | D3 |
| Otorongo Phase 5 (tables, text, documents, panels) and keyed nib loading (when needed) | Same | D6, D7 |

### 9.3 Proposed Phasing (D0–D7)

| Stage | Work | Exit criterion |
|---|---|---|
| D0 | Corpus scanner of imports, selectors, frameworks; licence audit; AIR vs. runtime MSL survey; spike building all four languages for macOS 14 without Apple's SDK; subclassing experiment; resource-compiler survey; reference apps; decisions including bundle languages (G6) | §10 Q1, Q2, Q7–Q12 settled |
| D1 | `Darwin64`, `darwin-abi`, `macho`, `sys/mach`, commpage, `ulock`, version identity, `darwinrun`, minimal `libSystem` | CLI hello and Mach IPC/`ulock`/`kqueue` conformance on both ISAs in QEMU, against macOS 14 ground truth |
| D2 | `dyld`, `libdispatch`, `workqueue`, `libobjc`, C++ and Swift runtimes, `darwinlaunchd`, first SDK slice, cross toolchain, signing, command-line LLDB | Stock CLI tools (Swift, ObjC, Rust, C++, Homebrew) run; all four languages, including a mixed program, are built and debugged on device |
| D3 | Minimal AppKit, CoreAudio, controllers, MoltenVK shim, OpenGL shim, SDK slice | SDL2/Vulkan and OpenGL apps render with sound and input (QEMU Venus and hardware); a no-XIB AppKit app in ObjC and Swift is built and run on device |
| D4 | Metal over Vulkan, AIR → SPIR-V | Metal samples and first precompiled-shader games reach scripted frames on RADV/panvk |
| D5 | Runtime MSL, bundles, manifests, jails, launcher integration (Otorongo Launch Services or another desktop's) | First engine Metal games run reliably with rollback |
| D6 | CoreGraphics, CoreText, CoreAnimation, full Foundation, Core Data, broader AppKit, excluded-API behaviour | Reference Cocoa apps run, including older builds; apps linking excluded frameworks launch |
| D7 | XIB/storyboard, asset and model compilers, XCTest, bundling, debugger and language server, Xcode decision | On a clean install, an ObjC and a Swift app with interface files and assets are built, tested, debugged and run; the builds run on a macOS 14 Mac |

---

## 10. Open Questions

1. **APSL-2.0 policy.** May bundles ship Apple's `dyld`, `objc4`, `CoreFoundation`, `libsystem_c` unmodified, or
   must the runtime be clean-room BSD/Apache? Shipping them cuts years off D2; clean-room keeps provenance
   uniform.
2. **Runtime MSL.** How common is it against precompiled `.metallib` in target games? If common, a Clang MSL
   frontend is far more realistic than a Rust C++14 parser.
3. **Version identity** (settled): the newest unserviced release, macOS 14 (§1.3).
4. **General GUI apps** (settled): Cocoa applications and building them on device are goals, after games.
5. **Ground-truth oracle.** Apple's licence restricts virtualization to Apple hardware, so recording truth (and
   the D7 check) needs a macOS 14 Mac per ISA compared. A Mac Pro (2013) is in hand; Apple's last release for it
   is macOS 12 (confirm). The two-SDK test is a second oracle; its Mac half is partly run (record that Mac's
   version).
6. **16 KiB edge cases.** Do `arm64` games rely on 16 KiB fault granularity (guard pages, JIT/GC write barriers)
   that needs protection grouping in `sys/vm`?
7. **Xcode.** Does development need Xcode.app, or the §5.4 toolchain with any editor (assumed here)? Xcode is
   huge, uses private frameworks and is licensed for Apple hardware. Must `.xcodeproj` build, or are Package
   Manager, CMake and `make` enough at first?
8. **SwiftUI.** A goal after D7, or a non-goal? It is closed and would be written from nothing.
9. **SDK provenance.** Recommended: our own SDK. The alternative, a user-supplied Apple SDK, is far less work but
   appears unlicensed on non-Apple hardware and ties development to Apple downloads. If ours: which sources
   (public docs, APSL/Apache headers, MIT), whether symbol lists observed from binaries or a Mac may be used, and
   how each file's origin is recorded. Depends on Q1. Precedent:
   `desktop/otorongo/docs/adr/0002-licence.md`.
10. **Reference applications** for D3–D7: redistributable or obtainable without the App Store; some Cocoa ones
    with source.
11. **Native libraries from Mach-O.** Do the rebuilt kits call cairo, HarfBuzz, FreeType, fontconfig and
    `libwayland` as ELF through thunks (§4.1), or as Mach-O builds? Thunks need every call, callback and allocator
    crossing right; Mach-O builds suit immutability but duplicate the stack.
12. **Subclassing** (§7.3). Settle on a Mac at D0 (the personality has no ObjC runtime before D2): ObjC and Swift
    subclasses, built as against an ObjC framework, of a class in a Swift framework. Check that framework calls
    reach overrides and added ivars survive, with plain and `@objc dynamic` members, with and without library
    evolution (which Otorongo uses). Repeat on the personality's runtime at D2. If all fail, which classes become
    ObjC facades, and what changes in the API-shape decision?
