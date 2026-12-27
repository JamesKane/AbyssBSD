# macOS applications and games (Darwin / XNU personality)

Status: designed, not built

Runs unmodified 64-bit applications and games built for macOS 14 or earlier (C, C++, Objective-C, Swift), and
supports developing Cocoa applications on AbyssBSD, on `x86_64` and `aarch64`, without Apple digital rights
management or cloud APIs (§1.2). It is a personality beside [linuxulator.md](linuxulator.md) and
[windows-games.md](windows-games.md), exploratory and not on the committed roadmap.

It covers the kernel personality (Mach ports and traps, XNU system calls, commpage, `ulock`, `workqueue`,
`IOSurface`), the user runtime (Mach-O, `dyld`, language runtimes, `libSystem`, `libdispatch`, Metal over Vulkan,
Foundation, AppKit, audio, controllers), the toolchain and SDK, and immutable runtime bundles. References: Apple's
published interfaces, Otorongo (`desktop/otorongo/README.md`) and its two designs for this
(`desktop/otorongo/docs/designs/macos-personality.md`, `desktop/otorongo/docs/designs/objective-c.md`), Tiqsi
(`https://github.com/JamesKane/Tiqsi`, its `docs/requirements/`), which is Foundation and CoreFoundation, and the
application survey: the imports of fourteen macOS programs (eight games, a Chromium browser and five other
applications), with what the games and the browser do when run on a Mac
(`~/Projects/OS/KaneBSD/docs/research/darwin-app-survey.md`). Its counts are minimums: an import list has no
Objective-C method and no symbol looked up at run time.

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
| G6 | BSD-2-Clause for AbyssBSD code: Rust for kernel, loader and services. The frameworks are Objective-C and C (Foundation and CoreFoundation from Tiqsi, AppKit from Otorongo) and Swift behind C interfaces (Otorongo's CoreGraphics and text engine) (§7.3); assembly where the Apple ABI demands. Any other language needs a decision. No GPL source. Apache-2.0 and APSL-2.0 upstream components need a policy decision (§8) |
| G7 | No silent stubs: unimplemented traps, syscalls and selectors fail and log once (`crate::firstuse`) |
| G8 | Cocoa development on device (edit, build, ad hoc sign, run, debug, test) with no Mac or Apple account, producing macOS 14 Mach-O. Otorongo's native Objective-C build is a second, earlier path (§5.4) |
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

#### Frameworks present by name

A program that links a framework outright does not start without it, even where it never calls it. The surveyed
programs link these so: GameKit, StoreKit, MultipeerConnectivity, MetalFX, MetricKit, ForceFeedback, WebKit, and in
Chromium's case about sixty libraries (printing, passkeys, Bluetooth, text recognition). So a framework that is
excluded, deferred or not yet built still has a bundle entry with the classes and symbols the reference
applications import, under the rule above: Apple's own "not available" answer where one exists, else a failure
that names the call. The bundle's manifest lists each framework as present, present by name, or absent. These
entries are needed from tier 1 (§7.1), before the framework they stand for.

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

SwiftUI (§10 Q8), a local Keychain (many applications need it; Touch ID is separate), MetalFX. WebKit is to be
reevaluated (§7.4).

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
- Of the surveyed programs, Baldur's Gate 3 asks for macOS 11 and the five applications for 13 or older.
  Cyberpunk 2077 asks for 15.5, above the ceiling (§10 Q13).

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
4. Give a file mapping zeros from the end of the file to the next 16 KiB boundary, where a 4 KiB mapping raises
   `SIGBUS`. In a shared mapping those zeros are part of a page every mapper sees, so one process's write there is
   read by another. Who owns that tail, that FreeBSD processes never see it, and what truncation does to it need a
   design in `sys/vm`.
5. Report in 16 KiB pages wherever a call counts pages (`mincore`, `task_info`, `mach_vm_region`).

### 4.3 System Call Placement (Kernel vs. Reflected)

As [windows-games.md](windows-games.md) §4.3, recorded in `lib/darwin-abi`:

| Placement | Calls |
|---|---|
| Kernel | `mach_msg`/`mach_msg2`, port, task, thread and VM traps, `ulock_wait`/`wake`, `kevent64`/`kevent_qos`, `workqueue`, BSD file, socket and process calls, `IOSurface` ioctls |
| Reflected to `libdarwinrt.so` | Exotic `sysctl`s, `csops`, `necp` |
| Open | The sandbox (§10 Q14) |
| Unimplemented | `ENOSYS` / `KERN_NOT_SUPPORTED`, logged once |

**Calls made past `libSystem`.** Some programs make system calls through `syscall()` or an instruction of their
own: Baldur's Gate 3 calls number 286 from its physics library as each thread starts, and Cyberpunk 2077 imports
`syscall`. So XNU's public numbers keep their meaning and answer as macOS does, also where our `libSystem` would
not use them.

**The sandbox.** Chromium compiles rules in Apple's sandbox language (`sandbox_compile_string`, `sandbox_apply`),
applies them to its own processes and passes extensions between them; an Electron application shares that code.
Such a program runs with `--no-sandbox`, which is a test and not a browser for use. A real sandbox is a policy a
process puts on itself, with a compiler for the rule language in the bundle, and rules that name files by path.

### 4.4 `sys/mach`: In-Kernel Mach Microkernel Primitives

A host-testable crate, sibling to `sys/ntobj`:

| Part | Content |
|---|---|
| Tasks and threads | Wrappers on `Process`/`UserThread`: `task_self_trap`, `thread_self_trap`, `task_for_pid` (credential-restricted), thread state |
| IPC space and ports | Per-task name table; rights `SEND`, `SEND_ONCE`, `RECEIVE`, `DEAD_NAME`, `PORT_SET`; reference counts, `MACH_NOTIFY_DEAD_NAME`, kernel-enforced transfer |
| `mach_msg`, `mach_msg2` | Queues with inline payloads, port descriptors, out-of-line memory (copy-on-write VM slices), audit trailers |
| Semaphores, clocks | `semaphore_wait`/`signal` on `sys/sched` queues; `mach_wait_until` on kernel timers |
| Exceptions | A fault becomes a message to the exception port and the thread waits for the reply, in the faulting process too: crash reporters use this |

**Semaphores come first, and are measured.** Baldur's Gate 3 keeps most of its threads in `semaphore_wait` and
`semaphore_timedwait`, and all but two of the surveyed arm64 programs import them. A wait or a signal pays nothing
that a message needs, and is measured beside `sys/umtx`. Of the eight games three import `mach_msg`; Chromium uses
ports as its own transport (port sets, notifications, memory entries, `bootstrap_check_in`), so it needs all of
this crate.

**Out-of-line memory from a shared mapping** cannot use fork's copy-on-write, which would make the sender's own
mapping private and cut it off from what it shares. Private memory is copied on write; pages of shared memory are
copied when the message is sent.

### 4.5 XNU BSD Subsystem Mapping

| XNU primitive | Backing | Notes |
|---|---|---|
| `__ulock_wait`/`wake`, `__ulock_wait2` | `sys/umtx` | Direct match (`UL_COMPARE_AND_WAIT`, `UL_UNFAIR_LOCK` with owner PI). Chromium calls the first two itself, so they are exported and not private to our `libpthread`. Source of the interface: §8 |
| `os_sync_wait_on_address` and its sisters | `sys/umtx`, in `libSystem` | Where Cyberpunk 2077's main thread waits |
| `posix_spawn` | `kernel/src/proc.rs` | A system call there. Baldur's Gate 3's bundle program replaces itself with `POSIX_SPAWN_SETEXEC`, picks an ISA with `posix_spawnattr_setbinpref_np`, and finds itself with `proc_pidpath` |
| `MAP_JIT`, `pthread_jit_write_protect_np` | `sys/vm` | Apple's CPUs make the memory writable for one thread and executable for the others. Ours cannot: the memory is both and the call does nothing, which is weaker and is documented |
| FSEvents | `sys/vfs`, `sys/event` | Changes anywhere below a directory, for one listener. Chromium, Zed, LM Studio and Affinity Photo import it; `kqueue` and `inotify` watch one directory at a time |
| Error numbers | `lib/darwin-abi` | 1 to 81 agree with FreeBSD's; later ones differ (`ECANCELED` is 89, `EOPNOTSUPP` is 102 and apart from `ENOTSUP`). Errors also reach programs as data (`SO_ERROR`, a `kevent`), so each such place translates |
| `kevent64`, `kevent_qos` | `kqueue` | 64-bit udata/ext fields, QoS hints |
| `bsdthread_*`, `workq_kernreturn` | `UserThread`, `sys/sched` | Kernel-managed worker pool for `libdispatch`. `libdispatch` also runs on a thread pool of its own, which serves until this is measured as needed |
| Commpage (`0x7fffffe00000` x86, `0x0000000fffffc000` arm64) | `shared_page.rs` | Feeds `mach_absolute_time` and CPU capabilities |
| Case-insensitive paths, `/compat/darwin` | `sys/vfs` | [linuxulator.md](linuxulator.md) §6 and [windows-games.md](windows-games.md) §6 |
| Extended attributes, `getattrlist` | `sys/vfs` | Resource forks (`com.apple.ResourceFork`), Finder info, birth time |
| `IOSurface` | `sys/drm`, dma-buf, `shm` | Zero-copy cross-process surfaces |
| Mach exceptions (`EXC_BAD_ACCESS`, `EXC_CRASH`) | `kernel/src/signal/` | Sent to the exception port if registered, else a BSD signal frame |

### 4.6 What an Application Asks of a Machine

A program uses CPU features without the kernel, so the bundle's manifest names, for each reference application,
the ISA, the CPU features and the memory it needs.

| Need | Seen in | Consequence |
|---|---|---|
| AVX2 on `x86_64`, asked with `CPUID` and `XGETBV` | Baldur's Gate 3, which refuses to start without it | The kernel enables and saves the wide registers per thread, and Darwin's signal frame carries them. The Mac Pro (Late 2013) has no AVX2 |
| The features of Apple's M1 on `aarch64` (ARMv8.5 with `lse`, `dotprod`, `fullfp16`, `jsconv`, `flagm`, `rcpc`, `sha3` among them), used unasked | Every `arm64` program: it is Apple's compiler default | Every CPU of a board must have them, checked per board before it is promised. QEMU's CPU model for the `aarch64` tests must have them too |
| Over 7 GB in the main menu | Baldur's Gate 3, Cyberpunk 2077 | Not the OptiPlex 3060 (8 GiB shared with its GPU) |
| One ISA only | Cyberpunk 2077 and the surveyed Chromium build (Brave) are `arm64` only; four of the games are `x86_64` only | The manifest says so; nothing translates (§1.2) |

Original Sin 2 carries an `x86_64h` (Haswell) slice beside the plain one. The plain slice is always there, so
slice choice may ignore `x86_64h`.

---

## 5. Loader, Language Runtimes & System Services

### 5.1 Mach-O Parsing & Launch (`lib/macho` + `darwinrun`)

- **`lib/macho`** (host-tested, `no_std`, no `unsafe`): 64-bit and fat headers (picks the host slice),
  `LC_SEGMENT_64`, `LC_MAIN` and the older `LC_UNIXTHREAD` (Grim Fandango starts by it), `LC_LOAD_DYLIB`,
  `LC_LOAD_WEAK_DYLIB`, `LC_RPATH`, both forms of fixups (`LC_DYLD_INFO`, which the five older surveyed games use
  throughout, and `LC_DYLD_CHAINED_FIXUPS` with `LC_DYLD_EXPORTS_TRIE`, which
  Chromium and four of the five applications use; Baldur's Gate 3 and Cyberpunk 2077 each need both),
  `LC_CODE_SIGNATURE` (parsed, not enforced: GOG adds files after signing, so two surveyed games have a bundle
  signature that does not hold). It rejects `cryptid != 0` as FairPlay, and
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
| `libobjc.A.dylib` | 64-bit non-fragile ABI: `objc_msgSend` in assembly, tagged pointers, ARC, `__objc_classlist`/`__objc_selrefs`, weak references, `@autoreleasepool`. The surveyed programs import about 95 of its entry points: message sends, reference counting, exceptions, properties, associated objects, class creation. Every framework of §7.3 runs on it, so its source (§10 Q1) gates them all |
| Swift runtime, standard library, concurrency | Apache-2.0 with Runtime Library Exception. Apps expect the ABI-stable Swift 5 runtime: `__swift5_types`, `__swift5_proto`, witness tables, calling conventions, ObjC interop. Apple-framework overlays are separate work, only as complete as the frameworks; unpublished ones must be written |
| C++ (`libc++`, `libc++abi`, `libunwind`, `compiler-rt`) | LLVM, built to the Darwin ABI. Unwinding handles compact unwind and DWARF; C++ and ObjC exceptions cross each other |
| `darwinlaunchd` | Per-session Mach bootstrap registry (`bootstrap_look_up`/`register`) for WindowServer, CoreAudio, `notifyd`, XPC. Off the IPC hot path, like `ntsessd` |

Otorongo already runs a session name service (`bootstrapd`) and designs pasteboard, notification and launch
services. Its proposed default, adopted as the recommendation, is one set of services per session, with
`darwinlaunchd` bridging Mach-O clients (`desktop/otorongo/docs/desktop/services.md`,
`desktop/otorongo/docs/designs/macos-personality.md` §7). Under another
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
| Output | FreeBSD ELF `.app` on `libobjc2`, no personality | Mach-O `.app` for macOS 14, runs on `Darwin64` and a Mac |
| Languages | Objective-C and C. Swift on FreeBSD cannot call Objective-C, so a Swift program has no AppKit there | C, C++, ObjC(++), Swift |
| Cocoa surface | What Otorongo and Tiqsi have | What the bundle implements |
| Availability | Designed, not built: Otorongo's AppKit is Swift today (`desktop/otorongo/docs/overview/roadmap.md`) | D2 command line, D3 windows, D7 complete |

**One source links them:** an Objective-C program for Otorongo builds on a Mac from the same source, and from the
same source as Mach-O for the personality. The kits themselves are that case (§7.3). Otorongo's Swift AppKit, its
two-SDK test and its action shim (`desktop/otorongo/samples/TWO-SDK.md`) last only until the Objective-C AppKit
replaces it.

**Swift programs against the kits** exist on the Mach-O side only. There Swift has Objective-C interoperation, so
a Swift program sees Foundation and AppKit as Objective-C classes through our headers and module maps, as it sees
Apple's. Foundation's Swift interface, which of the surveyed programs only the SwiftUI one imports, is not
designed.

**Host model (recommended):** compilers run as native AbyssBSD programs cross-targeting
`x86_64-apple-macos14` and `arm64-apple-macos14`, so they neither depend on the personality nor pay for it.
Running unmodified macOS toolchains is a compatibility test (D2), not a development dependency.

| Need | Plan | State |
|---|---|---|
| C-family compiler | Clang | Upstream |
| Swift compiler | `swiftc` with Darwin targets on AbyssBSD | Partly shown: a spike (`desktop/otorongo/spikes/objc-interop/`) built an AppKit slice for both Apple triples from a Linux host without Apple's SDK (Swift 6.3.1, own headers, swift.org's macOS stdlib, distribution `lld`). Static only, no Foundation. A FreeBSD host is unproven; there is no FreeBSD `aarch64` Swift package |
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

Some ports (Source 2 titles, Godot/Vulkan, DXVK-macOS) use Vulkan and ship `libMoltenVK.dylib`. A per-title
`libMoltenVK.dylib`/`libvulkan.1.dylib` override thunks straight to Mesa (`VK_KHR_wayland_surface`), at native
speed without Metal translation. **None of the eight surveyed games takes this path:** Baldur's Gate 3 among them
draws with Metal. It is a shortcut for the titles that have it, and no stage waits for it.

### Path B: Legacy OpenGL

A thin `OpenGL.framework` over Mesa OpenGL (Zink, RADV, panvk) on Wayland/EGL, translating only `CGL` and
`NSOpenGLContext` context creation and pixel formats. Four of the five older surveyed games draw this way, and two
of them (Pool of Radiance under DOSBox, Baldur's Gate: Enhanced Edition) use the old fixed functions (`glBegin`,
`glMatrixMode`), so Mesa's compatibility profile is needed and not only 4.1 core. The three newest games and all
five applications call no OpenGL. This path is a branch beside Path C, and neither waits for the other.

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

**The compiled format comes first.** All four surveyed Metal games that were looked into ship compiled `.metallib`
files (Baldur's Gate 3: 31,223 functions in three files, for version 2.2 of the shader language; Cyberpunk 2077:
21,366 blobs in two caches). Only Divinity: Original Sin 2 ships shader source as well, and whether it compiles
that source is not known. So the reader of AIR is the first part of Metal to build, and the source compiler waits
for a title that needs it.

**How much of Metal.** Baldur's Gate 3 names about 170 methods of Metal, with no ray tracing, mesh shaders,
tessellation, argument encoders or indirect command buffers among them; it does dispatch compute with indirect
arguments. Cyberpunk 2077's program names Metal 4, ray tracing and mesh shaders, and whether it uses them in play
is not known. A trace of a loaded game answers both.

Shader caches go in the title's writable layer, keyed by GPU driver and bundle version.

---

## 7. Windowing, Audio, Input & AppKit Scope

### 7.1 The Two-Tier Framework Split

| Tier | Workloads | Frameworks | Size |
|---|---|---|---|
| 1: game-viable | SDL, GLFW, Unity, Unreal, Godot, Metal games | Basic `Foundation`, `CoreFoundation`, minimal `AppKit` (run loop, one window/view, `NSEvent`, `NSScreen`, cursor lock, relative motion), `QuartzCore` (`CAMetalLayer`, `CVDisplayLink`), `CoreAudio`/`AudioToolbox`, `GameController`, `IOKit` HID (36 and 51 symbols in two of the older games), `Security` stubs, and the frameworks present by name (§1.2) | Large but bounded. Seven surveyed games import 2,352 symbols on `x86_64`: `libSystem` 732, `libc++` 349, CoreFoundation 149, OpenGL 135, AppKit 84 |
| 2: applications (after tier 1) | Editors, productivity, apps built on device | Full `Foundation`, `Core Data`, full `AppKit` (Auto Layout, bindings, nibs, tables, menus, text, documents, print, drag and drop, accessibility), `CoreGraphics` (including PDF), `CoreText` (HarfBuzz/FreeType), `CoreAnimation`, `CoreImage`, `AVFoundation` without FairPlay | Massive, multi-year; from Otorongo's kits (§7.3). One browser imports more than five games together (2,744 symbols, 357 of them AppKit's); the fourteen programs import 8,161 on `arm64`, a quarter of them for the one SwiftUI program |

### 7.2 Mapping to AbyssBSD Native Services

- **Windows.** `NSWindow` is a Wayland `xdg_toplevel`; `relative-pointer` and `pointer-constraints` capture the
  mouse; frame callbacks or `wp_presentation` drive `CVDisplayLink`. Darwin processes use standard Wayland only,
  so any compositor works. AppKit draws its own frames; Otorongo extensions (global menu, sheets, layering) are
  probed and degrade (`desktop/otorongo/docs/designs/macos-personality.md` §4).
- **Audio.** `AudioUnit`/`AudioQueue`/`AudioObject*`/`AVAudioEngine` on `sound(4)`, later native shared-memory
  streams ([audio](../devices/audio.md) §6.4).
- **Input.** `sys/evdev` and `sys/hid` with `devd` hotplug, into `GCController` and `IOHIDManager`.
- **Coverage** of tier 2 is measured against a declared list of reference applications (§10 Q10), built from
  source on device where possible.
- **Packaging.** `.app` runs from its directory; `.dmg` is unpacked or mounted read-only by a userspace tool. No
  in-kernel HFS+/APFS at first.

### 7.3 Otorongo: the Framework Source

Otorongo (`desktop/otorongo/README.md`) is AbyssBSD's desktop: a Mac OS X 10.2 (Jaguar) work-alike on Wayland with
a Cocoa-shaped SDK. It is native FreeBSD software needing no personality, and one of the desktops Darwin
applications run under. It is also **the planned source of the Cocoa frameworks above Foundation.** Foundation,
CoreFoundation and AppKit are designed as Objective-C and C, one source built twice: as ELF on `libobjc2`
natively, and as Mach-O on the personality's Apple-ABI runtime inside the runtime bundle
(`desktop/otorongo/docs/designs/objective-c.md`, `desktop/otorongo/docs/designs/macos-personality.md`).

**Foundation and CoreFoundation are Tiqsi's** (`https://github.com/JamesKane/Tiqsi`): a project of its own, which
depends on neither Otorongo nor AbyssBSD and ships both builds as dynamic libraries. Its requirements are its
`docs/requirements/`: the surface in the order the surveyed programs need it, the binary interface, and a Mac as
the oracle for every test. AppKit stays Otorongo's, on Tiqsi. Tiqsi is not in this tree; how the bundle's build
takes it is §10 Q17.

None of the Objective-C kits is built. Otorongo's AppKit is
Swift today, on the toolchain's Foundation, and that source with its tests is the description of the Objective-C
one. This document does not schedule Otorongo's work.

| Need | From Otorongo, or from Tiqsi where named | Stays here |
|---|---|---|
| Foundation, CoreFoundation | Tiqsi's, in Objective-C and C: toll-free bridged, with the classes of the constants each ABI's compiler lays out, and a C interface by which another kit registers a CoreFoundation type | Core Data; the frameworks beside them (`CFNetwork`, `Security`, `CoreServices`) |
| AppKit | Its AppKit in Objective-C | The macOS 14 surface beyond it |
| CoreGraphics | Kit in Swift on cairo, behind Apple's own C interface (`CGContextRef` and its functions). Its types are CoreFoundation objects, registered with Tiqsi's CoreFoundation: programs call `CFRetain` on a `CGImageRef` and keep a `CGColorRef` in an `NSArray` | Nothing for the face: Mach-O programs import that same interface |
| CoreText | Its text engine in Swift, behind a C interface | The `CoreText` face on the same functions |
| QuartzCore | Display link (designed) | `CAMetalLayer`, CoreAnimation |
| Services (§5.2) | `bootstrapd`, `pbs`, `notifyd`, `lsd` | The Mach bridge |
| `libobjc` with Apple's binary interface, `dyld`, `libSystem`, Metal, GameController, CoreAudio | None | All (sharing CoreAudio is open) |

**Why Objective-C.** Each reason is from what the surveyed programs do:

- They subclass the kits: 57 classes of AppKit and 11 of Foundation, down to the cells of tables and combo boxes.
  A Swift class survives that only while four rules are kept in every class (overridable members `dynamic`, all
  others `final` or private, no stored field whose size another library decides, no class member reached through
  `type(of:)`), and breaking one is a crash in the program, not a build error. Objective-C needs no rule.
- They hold objects whose layout the compiler fixed (constant strings in every `arm64` program; constant numbers,
  arrays and dictionaries), with a class reference Foundation must supply.
- They use the runtime directly: classes made while running, exchanged implementations, associated objects,
  categories on Foundation's classes, `NSException`, key-value observing.
- Foundation cannot be Swift even with interoperation: Swift exports a `String` member only through a Foundation
  that already bridges it to `NSString`.

**What follows for the personality:**

- **The Apple-ABI runtime gates every framework.** `libobjc2` has another binary interface than the one unmodified
  programs were compiled for, so the Mach-O build needs `libobjc.A.dylib` (§5.2), and where it comes from is §10 Q1.
- **Foundation's order of work** is what the programs import: 82 classes of Foundation, 25 bridged classes, 334 C
  symbols of CoreFoundation (`CFRunLoop` and `CFString` the largest groups). Tiqsi's `docs/requirements/surface.md`
  sorts them into tiers, with the lists for each symbol. What every program needs comes first (strings,
  collections, the run loop, bundles, user defaults); then what a large game adds (`NSURLSession`, `NSTask`,
  `NSOperationQueue`, JSON and property lists); then what applications add (keyed archiving, key-value coding and
  observing, formatters, Apple events).
- **Each symbol is exported from the library the programs import it from.** The bridged classes, and with them
  `NSException`, `NSInvocation`, `NSRunLoop`, `NSTimer` and `NSUserDefaults`, are CoreFoundation's exports. And
  `NSObject` is imported from `libobjc` by every program and from CoreFoundation by two of the older games, so the
  personality's `libobjc` and Tiqsi's CoreFoundation make it reachable under both names. How is not designed.
- **Tiqsi's Mach-O build is tested on a Mac before the personality has a runtime:** the same tests run against
  Apple's Foundation, against Tiqsi's Mach-O build on Apple's `libobjc` and `libSystem`, and against its ELF
  build. Whether a process on a Mac can do without Apple's CoreFoundation is unproven. If it can, the frameworks
  have run on an Apple-ABI runtime before D2 ends.
- **The Swift runtime is still in every process that uses the kits,** because CoreGraphics and the text engine
  are Swift. The bundle pins one Swift version for them and for its Swift runtime.
- **The native libraries below them** (cairo, HarfBuzz, FreeType, fontconfig, `libwayland`) are reached as §10 Q11
  decides.
- **The evidence is small.** A framework of three classes on `libobjc2`, subclassed by a program, with a later
  release of the framework under the same program binary, on Linux and FreeBSD amd64. The same sources compile to
  Mach-O for both ISAs, and are neither linked nor run. The exit of the shared work is a Mach-O AppKit test
  application that runs under the personality on frameworks built from Otorongo's and Tiqsi's source.

**What programs ask of AppKit** beyond classes and selectors:

- A program may never return from the notice that its launch has finished, and run its whole life inside it
  (DOSBox, Original Sin 2, Baldur's Gate 3). That notice itself arrives through an Apple Event.
- A program may run its own loop in `main` and take AppKit's events itself (Grim Fandango).
- Chromium and Electron subclass `NSThemeFrame` and `NSNextStepFrame`, which Apple never documented. They exist
  by name.
- Nibs are keyed archives: four programs import `NSKeyedUnarchiver`, and Affinity Photo brings 507 nib files. Auto
  Layout, bindings, nib loading and CoreAnimation are not designed in Otorongo.

**Appearance.** Otorongo draws Aqua. Unchanged, macOS 14 apps get Jaguar's look and control metrics; fixed
layouts or custom drawing that assume modern metrics, dark mode or visual-effect views may render wrongly. Apple
fonts and symbol art cannot ship. Which later metrics to honour is decided per need on the reference
applications.

### 7.4 WebKit: to be Reevaluated

WebKit is open source, and programs use it as a framework. Baldur's Gate 3's launcher is a web page in a
`WKWebView` (the argument `-NoLauncher 1` goes past it), and Affinity Photo links WebKit outright. Until this is
decided, WebKit is present by name (§1.2), which starts both.

The reevaluation is whether WebKit is built for real, once, for two uses:

| Use | What it gives |
|---|---|
| A `WebKit.framework` in the runtime bundle | Launchers, sign-in pages, help and the many applications that embed a web view work, where a framework present by name only lets them start |
| A browser of our own for Otorongo | The desktop's browser, on the same engine. ADE, Otorongo's predecessor, considered one on WebKit |

What it has to weigh:

- **The other browser route.** Chromium's source is open and FreeBSD's ports carry it. A back end of its
  window-system layer for the desktop gives a native browser that needs neither the personality nor AppKit, and
  serves no Mach-O program that links WebKit. Whether that port builds without X11, D-Bus and GTK is not checked.
- **Which port of WebKit.** The Mac port stands on AppKit, CoreGraphics, CoreText, CoreAnimation and CFNetwork,
  so it is a test of the frameworks as much as a user of them. The ports FreeBSD carries stand on GTK or on a
  small embedding library, and give neither `WKWebView`'s interface nor Otorongo's look.
- **Processes.** WebKit runs a process for content and one for the network, and macOS started three more for the
  launcher's one view. The Mac port joins them with XPC and Mach ports and confines them with the sandbox
  (§10 Q14).
- **JIT.** JavaScriptCore runs without it, and with it needs `MAP_JIT` (§4.5).
- **Licence.** WebCore and JavaScriptCore are LGPL-2.1, the rest BSD-2-Clause (confirm per directory at D0). LGPL
  libraries are linked dynamically only (`desktop/otorongo/docs/dev/engineering.md` §2.2), which a framework is.

It is decided at D0 with the reference applications (§10 Q10, Q15).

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
| `dyld`, `objc4`, `libsystem` | Apple Open Source, APSL-2.0 (file-level copyleft, not GPL) | Policy decision required (§10 Q1). If used, APSL files stay in the runtime's tree, unmixed with BSD-licensed files. XNU's source is not read by those who write the kernel side |
| Otorongo's kits | Otorongo's, BSD-2-Clause, from Apple's public documentation and observed behaviour | Clean; `desktop/otorongo/LICENSES.md` travels with the bundle: cairo (under MPL-1.1), pixman, FreeType, HarfBuzz, fontconfig, Wayland, fonts |
| Tiqsi: Foundation and CoreFoundation | Tiqsi's own code is BSD-2-Clause, from Apple's public documentation and behaviour observed on a Mac; Apple's binaries are never taken apart. Allowed as sources, each file checked by its header and staying under its own licence: the C CoreFoundation inside `swift-corelibs-foundation` (Apache-2.0), Apple's published CoreFoundation (APSL-2.0), Cocotron's Foundation (MIT) | No file is checked or taken yet. Tiqsi's `LICENSES.md` travels with the bundle, with the notices of every Apache-2.0 and APSL file in the libraries |
| `libobjc2` | MIT | Linked, native build only. Not Apple's binary interface |
| Interfaces absent from the public SDK: `ulock` (`__ulock_wait2`), `psynch`, `kevent_qos`, `EVFILT_WORKLOOP`, the private calls Chromium makes (`CGSSetWindowAlpha`, `SLSGetDisplayLink`, `responsibility_…`) | Each needs a source by name before it is built: published code under a permissive licence (LLVM's libc++ declares `__ulock_wait` and `__ulock_wake`), or a clean-room specification | Without one it is left out, and our own libraries do without it. Private calls we do have are on a published list; the rest fail by name |
| WebKit | LGPL-2.1 and BSD-2-Clause | Dynamic linking only; §7.4 |
| Cocotron | MIT | Permissive |
| GNUstep | LGPL-2.1+ | In Otorongo, `gnustep-base` may be linked dynamically as a native stand-in while Tiqsi's Foundation is incomplete; its sources are not read and nothing ships on it. In the bundle: the same open LGPL question as [windows-games.md](windows-games.md) §13 Q1 |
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
| An Apple-ABI Objective-C runtime | §10 Q1 | D2, and every framework after it |
| Tiqsi's Foundation and CoreFoundation, as far as what every program needs | Tiqsi, `docs/requirements/surface.md` §4.1 | D3 |
| Otorongo's small AppKit in Objective-C, on Tiqsi | `desktop/otorongo/docs/designs/objective-c.md` | D3 |
| Tiqsi's keyed archiving, key-value coding and observing, formatters | Tiqsi, `docs/requirements/surface.md` §4.3 | D6 |
| Otorongo's full AppKit in Objective-C (tables, text, documents, panels) and nib loading | `desktop/otorongo/docs/designs/objective-c.md` | D6, D7 |

### 9.3 Proposed Phasing (D0–D7)

| Stage | Work | Exit criterion |
|---|---|---|
| D0 | The application survey, kept current with the reference applications, and extended by the Objective-C selectors each program calls (they are in its sections, and need no run) and by a trace of Metal in a loaded game; licence audit, with a source by name for each interface absent from the public SDK (§8); spike building all four languages for macOS 14 without Apple's SDK; the M1 feature check of each `aarch64` board and of QEMU's CPU model (§4.6); resource-compiler survey; the WebKit reevaluation (§7.4) | §10 Q1, Q7–Q11, Q13–Q15 settled |
| D1 | `Darwin64`, `darwin-abi`, `macho` with both entry forms and both fixup forms, `sys/mach` with semaphores first, commpage, `ulock`, 16 KiB pages, `posix_spawn`, Darwin's signal frame, version identity, `darwinrun`, minimal `libSystem` | CLI hello and Mach semaphore/IPC/`ulock`/`kqueue` conformance on both ISAs in QEMU, against macOS 14 ground truth; a semaphore wait and signal measured beside `sys/umtx` |
| D2 | `dyld`, `libdispatch`, `workqueue`, `libobjc`, C++ and Swift runtimes, `darwinlaunchd`, first SDK slice, cross toolchain, signing, command-line LLDB | Stock CLI tools (Swift, ObjC, Rust, C++, Homebrew) run; all four languages, including a mixed program, are built and debugged on device |
| D3 | Foundation and CoreFoundation for what every program needs, minimal AppKit, frameworks present by name, CoreAudio, controllers, IOKit HID, OpenGL shim with the compatibility profile, MoltenVK shim, SDK slice | `DOSBox -version` runs, then SDL2 and OpenGL apps render with sound and input (QEMU Venus and hardware), the first OpenGL game of the reference list among them; a no-XIB AppKit app in ObjC and Swift is built and run on device |
| D4 | Metal over Vulkan, AIR → SPIR-V. It does not wait for the OpenGL shim | Metal samples and the first precompiled-shader games of the reference list reach scripted frames on RADV/panvk |
| D5 | Bundles, manifests with each application's machine needs (§4.6), jails, launcher integration (Otorongo Launch Services or another desktop's); runtime MSL when a reference title needs it | First engine Metal games run reliably with rollback |
| D6 | CoreGraphics, CoreText, CoreAnimation, full Foundation, Core Data, broader AppKit with keyed archives and nibs, FSEvents, the sandbox if §10 Q14 says so | Reference Cocoa apps run, including older builds |
| D7 | XIB/storyboard, asset and model compilers, XCTest, bundling, debugger and language server, Xcode decision | On a clean install, an ObjC and a Swift app with interface files and assets are built, tested, debugged and run; the builds run on a macOS 14 Mac |

---

## 10. Open Questions

1. **APSL-2.0 policy, and the Objective-C runtime above all.** May bundles ship Apple's `dyld`, `objc4` and
   `libsystem_c` unmodified, or must the runtime be clean-room BSD/Apache? Foundation and CoreFoundation are out
   of the question: they are Tiqsi's, under its own rules for sources (§7.3, §8). What is left decides the
   critical path, because every framework runs on an Objective-C runtime with Apple's binary interface, `objc4` is
   the only one that exists, and `libobjc2` has another interface. Shipping `objc4` cuts years off D2; a
   clean-room runtime keeps provenance uniform and is a large work of its own before any framework runs.
2. **Runtime MSL** (settled by the survey): compiled `.metallib` first. All four Metal games looked into ship it,
   and one ships source as well (§6). If a source compiler is needed, a Clang MSL frontend is far more realistic
   than a Rust C++14 parser.
3. **Version identity** (settled): the newest unserviced release, macOS 14 (§1.3).
4. **General GUI apps** (settled): Cocoa applications and building them on device are goals, after games.
5. **Ground-truth oracle.** Apple's licence restricts virtualization to Apple hardware, so recording truth (and
   the D7 check) needs a macOS 14 Mac per ISA compared. A Mac Pro (2013) is in hand; Apple's last release for it
   is macOS 12 (confirm). The two-SDK test is a second oracle; its Mac half is partly run (record that Mac's
   version). The application survey ran on macOS 27.2.1 on Apple silicon, with Rosetta for
   `x86_64`: it shows what programs import and do, and is not ground truth for macOS 14.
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
   `desktop/otorongo/docs/dev/engineering.md` §2.
10. **Reference applications** for D3–D7: redistributable or obtainable without the App Store; some Cocoa ones
    with source. The survey's order is the candidate list. OpenGL: Pool of Radiance (the smallest real game),
    Baldur's Gate: Enhanced Edition, Grim Fandango. Metal: Return to Monkey Island, Baldur's Gate 3, Divinity:
    Original Sin 2. Applications: Zed (subclasses `NSView` alone and draws with Metal), Blender, a Chromium
    browser and an Electron application, Affinity Photo (the test of AppKit: 45 subclassed classes, 507 nibs). A
    Chromium browser without a window, GPU, sandbox or JIT is a test of processes, Mach messages and libraries
    that can run beside the first of them.
11. **Native libraries from Mach-O.** Do the kits call cairo, HarfBuzz, FreeType, fontconfig and `libwayland`
    as ELF through thunks (§4.1), or as Mach-O builds? Thunks need every call, callback and allocator crossing
    right; Mach-O builds suit immutability but duplicate the stack. The same question holds for Mesa under Metal
    and OpenGL. It is decided before the Mach-O build of the kits, since CoreGraphics and AppKit's Wayland client
    stand on these libraries.
12. **Subclassing** (settled): the kits that programs subclass are Objective-C (§7.3).
13. **The ceiling and the newest games.** Cyberpunk 2077 asks for macOS 15.5 and is `arm64` only; Baldur's Gate 3
    fits the ceiling on both ISAs. Is a title above the ceiling a reason to move it before Apple stops servicing
    macOS 15, or does such a title wait (§1.3)? And are these two games primary targets here, which puts Metal
    ahead of OpenGL?
14. **The sandbox.** Is Apple's sandbox, put on by a process itself, in scope (§4.3)? Without it Chromium and
    Electron applications run only unconfined, which is a compatibility test and not safe use. With it the kernel
    needs a policy of that kind and a way from a file to its path, and the bundle a compiler for the rule
    language. A native browser (§7.4) removes the need for browsing, not for Electron applications.
15. **WebKit** (§7.4): present by name only, or built once as the bundle's `WebKit.framework` and the engine of a
    browser for Otorongo; and which browser the desktop ships.
16. **Code signatures.** Checked, or only reported? A broken bundle signature cannot refuse a program (§5.1), and
    `arm64` programs are always signed, at least by the linker. What `csops` answers for a program whose
    signature was not checked must not be a false "valid".
17. **How the bundle takes Tiqsi.** As a second submodule beside `desktop/otorongo`, built by this tree's tools
    with the Darwin toolchain, or as frameworks that Tiqsi's own build installs. Otorongo has the same question
    for the ELF build, and one answer should serve both. And which Mac runs Tiqsi's tests for the bundle's
    release is Q5 again.
