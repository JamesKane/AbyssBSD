# Windows games (NT personality and game runtime)

Status: designed, not built

Runs unmodified 64-bit Windows games: an NT process personality in the kernel on `x86_64` and `aarch64`, a user
runtime (loader, Wayland windowing, input, Vulkan, audio) and packaging that stops one title's state breaking
another's. Games needing a kernel anti-cheat driver are out of scope.

The kernel implements NT process semantics exactly, beside FreeBSD and Linux. A small runtime of ours connects
Windows code to the Wayland, Vulkan and sound interfaces FreeBSD userland uses. Everything above is an immutable,
versioned bundle that a title pins. Vulkan comes from the [graphics drivers](../graphics/overview.md) and audio
from [sound(4)](../devices/audio.md); both are prerequisites (§12).

---

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal |
|---|---|
| G1 | Unmodified 64-bit Windows games run from their installers or a store's files, when they need no kernel anti-cheat |
| G2 | A working title keeps working: updating kernel, runtime, Mesa or another title never changes what a pinned title sees |
| G3 | NT semantics are kernel semantics (handles, named objects, waits, sections, threads, file sharing) across processes, with no server on a hot path |
| G4 | Every user library is a replaceable unit; a title's manifest states bundle, overrides and settings |
| G5 | No cost to native processes: one more `Abi` variant behind feature `nt64` ([module model](../drivers/modules.md), [linuxulator.md](linuxulator.md) principle 2) |
| G6 | Each measured component at most 2% slower overall than Wine from FreeBSD 15.1 packages on the same machine, ideally much faster ([performance](../dev/performance.md), §11) |
| G7 | BSD-2-Clause Rust written from published documentation and recorded Windows behaviour |
| G8 | No silent success: unimplemented calls fail with the Windows "not implemented" status and log once per title ([compatibility](../overview/compatibility.md) §4) |

### 1.2 Non-goals

| Excluded | Detail |
|---|---|
| Kernel anti-cheat and copy protection | No Windows drivers are loaded; a title installing one fails there with a clear message |
| A general Windows desktop | Office, shell extensions, printing, full-Windows installers. What a game or launcher needs is in scope |
| 32-bit and 16-bit titles, first version | Conflicts with 64-bit only ([compatibility](../overview/compatibility.md)); §13 question 2 |
| x86-64 titles on `aarch64`, first version | Both ISAs build and test; `aarch64` runs Arm Windows programs. Translation is separate (§13 question 3) |
| Reimplementing Direct3D or a Vulkan driver | Mesa drives; Direct3D is existing translation libraries (§2.2) |
| Wine or Proton themselves | Still usable without this (§2.1); nothing depends on them |

---

## 2. What "native" adds, and where the code comes from

### 2.1 The two paths that already exist

| Path | Cost | Inherits |
|---|---|---|
| FreeBSD Wine packages | Only the FreeBSD ABI, graphics and sound | All Wine's fragility, plus port gaps (32-bit-in-64-bit mode lags) |
| Linux Proton through the Linux personality | [linuxulator.md](linuxulator.md) L4 and more | The same fragility over a second translation layer, tuned for Linux |

Both are fallbacks and the comparison (§11). Their fragility is structural, so neither meets G2 or G3.

### 2.2 Sources

We write what only we can write and reuse what is far beyond us, as [graphics](../graphics/overview.md) §2.

| Layer | Provider | Licence and rule |
|---|---|---|
| NT personality | AbyssBSD, Rust | BSD-2-Clause, from Microsoft's documentation, the PE specification and recorded behaviour (§10) |
| `ntdll`, `win32u`, `vulkan-1`, audio endpoint, socket provider | AbyssBSD, Rust | Same |
| Direct3D 8–11 | DXVK, unmodified | zlib (confirm at W0) |
| XAudio2, X3DAudio | FAudio, unmodified | zlib (confirm at W0) |
| Vulkan drivers | Mesa packages (Venus, panvk, RADV) | MIT |
| Direct3D 12 | vkd3d-proton, unmodified | LGPL (confirm at W0; §13 question 1) |
| Rest of Win32 (`kernelbase`, `user32`, `gdi32`, `advapi32`, COM, C runtime, …) | Undecided (§13 question 1) | |

ReactOS is GPL and never consulted. The [licence rule](../dev/engineering.md) names only GPL, so whether LGPL
code may be shipped or read is open; until decided, LGPL sources are not consulted. The behaviour reference is
Windows; FreeBSD is the reference for what the personality is built on.

---

## 3. Fragility: each cause and what removes it

"Wine" means Wine on FreeBSD. Linux Wine has closed F1 (an NT sync driver), F7 (syscall interception) and, since
Wine 11, F10, which confirms these belong in the kernel; FreeBSD has none of them.

| # | Why Wine breaks | Mechanism here | Test |
|---|---|---|---|
| F1 | Sync objects emulated in user space or a server round trip; fast schemes lose semantics | Kernel objects with exact rules (wait-all, alertable, abandoned mutexes) in `sys/ntobj` (§5) | Host models; conformance against Windows |
| F2 | One server holds cross-process state; if it stalls or dies, all processes do | The kernel holds handles and objects. The one service (§7.3) is off hot paths, holds no handles and can restart | Kill and restart it under a running title |
| F3 | A mutable prefix mixes libraries, registry and saves; updates rewrite it | Read-only bundle plus a snapshottable writable layer per title (§8) | Update the bundle store; compare the title's view byte for byte |
| F4 | Overrides are scripted folklore | Declarative manifest (§8.2) | Rebuild an environment from the manifest on a clean machine |
| F5 | Loads whatever host libraries exist | Host boundary is four interfaces: kernel, Vulkan loader, Wayland, `sound(4)` (§7) | A bundle built on 15.1 runs unchanged on a later userland |
| F6 | One Wine for all titles | Side-by-side bundles; the NT interface is versioned and only grows (§4.4) | Old bundles stay in the test matrix |
| F7 | Direct syscalls and fixed-address data need missing kernel features | The personality answers `syscall` and maps the shared data page (§4.2, §4.3) | Direct-syscall conformance cases |
| F8 | Case-insensitive names, sharing, delete-on-close approximated | Case-insensitive `namei` and NT file rules in the kernel (§6) | `sys/vfs` host tests; conformance |
| F9 | Stubs return success | G8, with a per-title report of unimplemented calls | The report is a test artifact |
| F10 | 32-bit titles need 32-bit host libraries | No 32-bit host code under any option (§13 question 2) | At W6 |
| F11 | X11 focus, fullscreen and capture workarounds | Wayland-native windows with relative-pointer and pointer-constraints (§7.3) | Desktop harness lanes, extended |

---

## 4. The NT personality

### 4.1 `Abi::Nt64`

A variant of the enum of [linuxulator.md](linuxulator.md) §4.1, using the same seams (syscall entry/exit, fault
delivery, `execve`, core dumps), `crate::firstuse` and feature gating:

```rust
pub(crate) enum Abi {
    FreeBsd64,
    #[cfg(feature = "linux64")]
    Linux64(Arc<LinuxProcData>),
    #[cfg(feature = "nt64")]
    Nt64(Arc<NtProcData>), // handle table, object directory, session
}
```

If this work starts first, it builds that seam to the Linux design.

### 4.2 A process with two instruction-level interfaces

Mesa, `libwayland-client` and libc must share the address space with Windows code, or every draw call would cross
a process boundary. The kernel tells their system calls apart:

- **`x86_64`** (both use `syscall` and `rax`). Every mapping in an `Nt64` process has an **origin**, set by the
  kernel at creation: made through the FreeBSD table (including `rtld`'s later `mmap` of Mesa) is native; through
  the NT table is Windows. No process-maintained list can go stale. A syscall from a native mapping uses the
  FreeBSD table; any other uses NT. It is one map lookup, only for `Nt64`. Generated code inherits the origin of
  the mapping it is written into.
- **`aarch64`**: FreeBSD uses `svc #0` with `x8`; Windows encodes the number in the `svc` immediate (record at
  W0). The immediate separates them, with a range check for the ambiguous value.

**Thread state.** FreeBSD uses `FS` (`TPIDR_EL0`). The Windows thread environment block uses `GS` on `x86_64`,
which FreeBSD userland leaves free and the tree already carries per thread (`AMD64_SET_GSBASE`, signal context,
`wrgsbase`). On `aarch64` Windows uses `x18`. The kernel preserves it across traps, but FreeBSD userland is not
built with it reserved (only the kernel is, `sys/conf/kern.mk`; libc assembly uses it as scratch). So `x18` is
**reloaded on every return to Windows code**: by thunks from native TLS, and by the kernel for exceptions and
asynchronous procedure calls.

Calls between worlds go through generated thunks that convert conventions and switch stacks. The conventions
differ on `x86_64` and nearly match on `aarch64`.

### 4.3 The system-call table and its placement

Each NT call has a placement in a generated table in `lib/nt-abi`:

| Placement | Meaning | Examples |
|---|---|---|
| Kernel | `kernel/src/nt/` over native subsystems | Waits, sync objects, handles, virtual memory, threads, file I/O, sections, completion ports |
| Reflected | The kernel returns the call to the process's native runtime | Locale tables, system information, most of the registry client |
| Unimplemented | Fails and logs once | |

A call can start reflected (easy to write and debug) and move to the kernel when measurement or cross-process
correctness demands, invisibly. `ntdll` stubs and direct calls take the same path.

The personality presents **one Windows build's identity** (version, syscall numbers, the shared data page at its
fixed address, fed from the `shared_page` timehands). Which build is §13 question 5.

### 4.4 Interface stability

The NT table is versioned and only grows within a version. A bundle records its version. An old bundle on a new
kernel is supported and tested.

### 4.5 Starting a process

- `ntrun`, a native program, enters the personality by a new `procctl` request, registers its reflection entry,
  maps `ntdll` (marked as Windows code by the same request) and jumps through it. Running a `.exe` by name uses
  `imgact_binmisc` (`binmiscctl(8)`), which the tree lacks and must add (§9, §12).
- The kernel does not parse PE images. `lib/pe` (host-tested, no `unsafe`) serves the user-space loader. `ntdll`
  maps images through NT section calls, backed by file and anonymous mappings: the reflected half computes the
  layout, and the kernel checks only ranges and protections.
- Windows process creation is `fork` plus `execve` of `ntrun`, with handle inheritance by the kernel, so launchers
  can start, wait on and read the exit code of games.

---

## 5. Objects, handles, and waits (`sys/ntobj`)

A host-testable crate for the part that must be exact:

| Part | Content |
|---|---|
| Handle table (per process) | Typed entries, access masks, inheritance, kernel duplication across processes |
| Object directory (per session) | Named events, mutexes, semaphores, sections, timers, private to the session (§8.3) |
| Wait engine | Any/all over events (manual and auto reset), mutexes (ownership, recursion, abandonment), semaphores, timers, threads, processes, files, completion ports; alertable waits deliver APCs. Wait-all is atomic or acquires none, so `sys/umtx` alone cannot build it |
| Reuse | Sleep queues, priorities, timeouts from `sys/sched` and callouts; `sys/umtx` for `WaitOnAddress`, SRW locks, condition variables; `sys/event` under completion ports |
| FreeBSD objects | A file handle wraps a `File`, a process handle a process descriptor, a section a VM object (`shm`), so native code passes descriptors to Mesa and Wayland without copies |

Virtual memory uses `sys/vm` with NT rules in the personality: separate reserve and commit, 64 KiB granularity,
guard pages, write watches (some garbage collectors), placement. `MAP_FIXED`, `MAP_EXCL`, `MAP_GUARD`, aligned
mappings and ASLR control exist; reserve/commit and write watches are new.

A fault in Windows code goes through the signal seam to `ntdll`'s dispatcher with a Windows context record;
native faults stay signals. Structured exception handling and unwinding are `ntdll`'s job.

---

## 6. Files and names

| Area | Design |
|---|---|
| Namespace | Per-session table of drive letters and devices to paths inside the title's root (§8); no symlink farm |
| Case | A `namei` flag for this personality only: exact match first, then a per-directory folded-name index in the name cache, invalidated with the directory. Names differing only by case resolve by a fixed documented rule. The tree has no case-insensitive lookup today (`_PC_CASE_INSENSITIVE` is 0) |
| File objects | NT sharing modes, delete-on-close, delete-pending, byte-range locks, rename-over-open among `Nt64` processes, on the vnode |
| Async I/O | Overlapped I/O and completion ports on `sys/aio` and `sys/event` |
| Pipes, sockets | Named pipes are a message-framed file type over UNIX-domain sockets; Winsock reaches `sys/socket` through the runtime |
| Extended attributes | Hidden and system attributes, creation time where missing |

---

## 7. The user runtime

### 7.1 Shape

```
 Windows code       game.exe · bundle: Direct3D translation, audio, Win32 libraries
 our system libs    ntdll · win32u · vulkan-1 · audio endpoint · socket provider
                    ── NT system calls ── thunks (convention, stack) ──
 native runtime     libntrt.so: reflected calls · Wayland · Vulkan loader · sound(4) · evdev, hid
 host boundary      kernel (FreeBSD + NT tables) · libvulkan + Mesa · Wayland · sound(4)
 kernel             kernel/src/nt · sys/ntobj · sys/vfs · sys/vm · umtx · event · aio · socket · drm
```

### 7.2 Loader and `ntdll`

`ntdll` is ours: syscall stubs from `lib/nt-abi`, the image loader (imports, delayed imports, TLS, API-set
redirection, side-by-side manifests), heap and run-time library, a PE library in `no_std` Rust. The pinned
toolchain links PE for UEFI; whether it can produce Windows DLLs with built-in targets and the bundled linker
([toolchain rule](../dev/engineering.md)) is to be shown at W0.

### 7.3 Windows, input, and the session service

- **Windows** are `xdg_toplevel`s. Fullscreen and mode changes scale in the compositor and never change the
  display mode. Relative motion, confinement and clipboard use standard protocols.
- **`ntsessd`** (one per session) holds what the Windows window manager owns: window tree, cross-process message
  routing, clipboard, registry store. It is the only service, holds no handles or sync state, never carries
  in-process queues, and its state can be rebuilt, so a restart keeps the session.
- **Registry:** read-only base hive from the bundle plus a writable hive in the title layer. Whether hot reads
  belong in the kernel is a measurement question.
- **Controllers** come from `sys/evdev` and `sys/hid`, mapped to XInput and game-input, with `devd` hotplug.

### 7.4 Graphics

- `vulkan-1` thunks to the host loader, implements the Windows surface extension on the Wayland one, and
  translates only what differs (surface creation, structures with handles).
- DXVK (Direct3D 8–11) and vkd3d-proton (12) need only Vulkan and a little Win32, and are replaceable per title.
- Presentation uses explicit sync and dma-buf. Variable refresh and HDR are not built.
- Pipeline and shader caches live in the title layer, keyed by driver and bundle.

### 7.5 Audio

The Windows audio session endpoint (beneath all other Windows audio APIs) is ours, over `sound(4)`'s OSS device
with its virtual channels. XAudio2 is FAudio on it; older APIs are thin layers. It later moves to a native stream
([audio](../devices/audio.md) §6.4) for shared-memory I/O, event wakes and low latency.

---

## 8. Bundles, titles, and isolation

### 8.1 Runtime bundles

A read-only, content-addressed tree: Windows system directory (our libraries, Win32, Direct3D and audio), base
hive, fonts, and a manifest naming the NT interface version. Installed by `pkg`, never modified, collected when no
title pins it.

### 8.2 Titles

A manifest plus one writable layer:

```toml
[title]
name    = "Example Game"
bundle  = "nt-runtime-2027.1"        # pinned; changing it is explicit and reversible
windows = "10.0.19045"

[overrides]                          # stated, not scripted
"d3d11.dll" = "bundle:dxvk-2.5"

[redistributables]
install = ["vcrun2022"]
```

The title root is the bundle with the writable layer over it (`unionfs`, or `nullfs` mounts with a private system
directory: settle at W5). Saves, registry hive and caches are in the layer. Snapshot before changing bundle or
override; roll back by discarding. Titles share nothing writable.

### 8.3 Sessions and jails

Each running title is an NT session (own object directory, service, drive table) in a jail
(`kernel/src/prison.rs`) whose file system is the title root and whose devices are the render node, sound and the
input devices the desktop grants. The desktop does not jail programs, so this is the runtime's own model. A game
reads the home directory only if the manifest grants a path.

---

## 9. Crates

| Crate / module | Contents | Tested | `unsafe` |
|---|---|---|---|
| `lib/nt-abi` | Syscall table with placements and versions, status codes and `Errno` mapping, `#[repr(C)]` structs for both ISAs | host | forbidden |
| `lib/pe` | PE parsing, relocations, imports, exception tables | host, fuzzed | forbidden |
| `sys/ntobj` | Handles, directories, wait engine, APC queues | host models, kernel | small (queue links) |
| `sys/vfs` (extended) | Case flag and index, sharing and delete state | host | none added |
| `sys/vm` (extended) | Reserve/commit, write watches | host, kernel | yes |
| `kernel/src/exec.rs` (extended) | `imgact_binmisc` and `kern.binmisc`, as FreeBSD | kernel, QEMU | none |
| `kernel/src/nt/` | `Abi::Nt64`, dispatch, origin, reflection, exceptions, files, sections, completion ports, sessions | `#[ktest]`, QEMU | minimal |
| `arch/*` (extended) | NT register convention, context records, exception frames | QEMU | arch boundary |
| Runtime (new tree, named at W0) | `ntdll`, `win32u`, `vulkan-1`, audio endpoint, `libntrt.so`, `ntrun`, `ntsessd` | conformance | thunks only |

No code is loaded into the kernel at run time.

---

## 10. Verification

| Layer | Method |
|---|---|
| Layouts and tables | `lib/nt-abi` against layouts recorded from Windows, both ISAs |
| Wait engine, handles | Host models: random schedules against a reference, including wait-all atomicity and abandonment |
| Conformance | Our Rust test programs built for Windows, run on Windows for ground truth, then on AbyssBSD. Timing cases are excluded with a `timing:` reason |
| Direct syscalls | Cases bypassing `ntdll` |
| Isolation | The F3, F4, F6 tests |
| Graphics, audio | Our Vulkan program (W3); Vulkan CTS subsets and `vkcube` (W4); Direct3D samples; audio loopback through `snd_dummy` |
| Title corpus | Freely redistributable games and demos, scripted to a known frame with screenshot comparison, on Venus and reference machines |
| Robustness | Fuzz `lib/pe` and NT syscall entry: hostile input never panics |

---

## 11. Performance

Each component ([performance](../dev/performance.md)) is compared with FreeBSD 15.1's Wine on the same machine,
where FreeBSD drives the GPU (RDNA2 in the X870E and Z690-A, `drm-kmod`):

| Component | Measures |
|---|---|
| `nt.sync` | Contended and uncontended waits, any/all, cross-process events |
| `nt.mem` | Reserve, commit, protect, free; write-watch scans |
| `nt.file` | Case-mismatched open, read, overlapped I/O through a completion port |
| `nt.call` | Kernel and reflected syscalls; thunks each way |
| `nt.frame` | Corpus frame times (mean, 99th percentile) |
| Native components | Rerun with `nt64` on, for G5 |

Without a FreeBSD graphics driver (panvk on Sky1) results are recorded and do not gate, under the rule the
graphics comparison settles. Windows on the same hardware is a diagnostic only.

---

## 12. Prerequisites and phasing

| Needs | From | For |
|---|---|---|
| `Abi` seam | [linuxulator.md](linuxulator.md) L1 or built here | W1 |
| Venus, dma-buf, explicit sync | M-G.3 | W3 |
| `sound(4)` with a hardware driver, then native streams | [audio](../devices/audio.md) | W4 |
| RADV on RDNA2 | M-G.6 | W4 hardware |
| `nullfs` or `unionfs` | `nullfs` exists; `unionfs` does not | W5 |

| Stage | Work | Exit criterion |
|---|---|---|
| W0 | Tool ranking the Win32 surface a title corpus imports; licences at source; toolchain question; Windows build; decisions recorded | §13 questions 1, 2, 5 decided |
| W1 | `Abi::Nt64`, dispatch, `nt-abi`, `pe`, `ntobj`, `ntrun`, `imgact_binmisc`, minimal `ntdll` | Console hello and sync conformance match Windows, both ISAs in QEMU |
| W2 | Loader, threads, exceptions, VM rules, files and case, pipes, completion ports, process creation, reflection | Non-graphical conformance and a multi-process stress program pass |
| W3 | `win32u` on Wayland, input, `ntsessd`, `vulkan-1` | Our Windows-built Vulkan program, using only `ntdll`, `win32u`, `vulkan-1`, draws in Sway on Venus and takes keyboard and pointer |
| W4 | Chosen Win32 libraries, DXVK, audio and FAudio, controllers | Windows `vkcube` runs; first titles reach their frame with sound on X870E RADV; `nt.*` measured |
| W5 | Bundles, manifests, layers, jails, launcher | F3, F4, F6 pass; install, update and rollback need no manual step |
| W6 | Per decisions: 32-bit, x86-64 on `aarch64`, Direct3D 12, store clients | |

---

## 13. Open questions

1. **Who provides the rest of Win32** (the largest decision, and first a policy one):

   | Option | Trade-off |
   |---|---|
   | (a) Write it in Rust, in W0 order | Clean and well fitted; years before the long tail runs |
   | (b) Ship Wine's Windows-side libraries over our `ntdll`/`win32u` | Fast breadth. Needs an LGPL shipping ruling; learning their private interfaces without reading LGPL source may be impossible; bundles follow Wine releases |
   | (c) Both: (b) first, (a) replacing it library by library | Bundles make the mix legal per title |

   Leaning: (a) for anything called every frame, (c) overall if the ruling allows.
2. **32-bit titles.** The fitting mechanism is Windows's own: 32-bit code in a 64-bit process with thunks. Kernel
   share is small (a 32-bit code segment on `x86_64`, `MAP_32BIT`); no 32-bit syscall table or host libraries. It
   is still an exception to "no 32-bit" and needs the user's decision.
3. **x86-64 on `aarch64`.** Needs an in-process binary translator; candidates and licences unsurveyed.
4. **Store clients and user-mode anti-cheat**, including vendor builds made to detect Wine.
5. **Which Windows build to present** (§4.3), and how often to change it.
6. **Where to record Windows ground truth** (likely a bhyve guest on the build server) and what its licence allows.
7. **Registry placement** and whether any window-manager state needs the kernel for latency.
8. **Media playback** for cutscenes: codecs and a media design.
9. **Default:** is `nt64` on in desktop kernels after W2?
