# Spike (a): the toolchain's Foundation on FreeBSD

- Date: 2026-11-27
- Question: is the Foundation that ships with the FreeBSD Swift toolchain
  complete enough for Otorongo's core services, and who should own the types
  Otorongo must change (FRAMEWORKS §2.2)?
- Probe: [`spikes/foundation`](../../spikes/foundation) (one executable,
  printing PASS/FAIL/INFO).

## Environments

| Host | Toolchain | Where |
|---|---|---|
| FreeBSD 15.1-RELEASE amd64 | **swift6 6.4.0** from the quarterly packages (`swift-6.4-RELEASE`, target `x86_64-unknown-freebsd15.1`) | jail `otorongo-spike` on `abyss-build` |
| Fedora (Linux) x86_64 | Swift 6.3.1 (swiftly) | this workstation |
| FreeBSD 15.1 aarch64 | pending | QEMU VM ([D-ade-rebuild.md](D-ade-rebuild.md)) |

## Results

Every probe passes on both FreeBSD amd64 and Linux.

| Probe | FreeBSD 6.4 | Linux 6.3.1 | Notes |
|---|---|---|---|
| `NSObject`, subclass + override | PASS | PASS | Foundation exports `NSObject` natively, so ADR-0003's root class is Foundation's. |
| `CGFloat`/`CGRect` from Foundation | PASS | PASS | `CoreGraphics` must re-export these, not redefine them. |
| plist XML round trip | PASS | PASS | |
| plist **binary** round trip | PASS | PASS | `bplist00` header, 171 bytes. |
| `PropertyListEncoder` binary | PASS | PASS | |
| `Bundle(path:)` on a `.app` with `Info.plist` | PASS | PASS | Identifier, `resourceURL` and `.lproj` localisation all work. |
| `UserDefaults` suite set/get | PASS | PASS | **Stored at `~/.config/<domain>.plist`** (XDG config home), not `~/Library/Preferences`. |
| `UserDefaults` sees an external edit | yes | yes | After `synchronize()`, and in a fresh object. |
| `FileManager` attributes, `resourceValues`, directories | PASS | PASS | `creationDate` is present on both. |
| `FileManager.trashItem` | **absent** | **absent** | It's absent at compile time, so the Finder implements Trash itself, as planned. |
| `Process` (spawn, exit status, pipe) | PASS | PASS | |
| `NotificationCenter` | PASS | PASS | |
| `DistributedNotificationCenter` | absent | absent | Expected. Otorongo provides it over `notifyd`. |
| `Synchronization.Mutex` under contention (8 threads × 200k) | PASS, 1.71 s | PASS, 0.13 s | Correct. It is 13× slower on this FreeBSD box (different machine, inside a jail). Worth a benchmark later, but not a blocker. The aarch64 deadlock check is pending. |
| `RunLoop.main` timers | PASS | PASS | |
| `RunLoop.main` drains `DispatchQueue.main` | PASS | PASS | |
| `DispatchSource` read source on an fd, on `.main` | PASS | PASS | **This is how AppKit gets Wayland and IPC fds into the main run loop.** |
| `FileHandle.readabilityHandler` | PASS | PASS | It runs on a background queue, so AppKit should not use it. |
| `import CoreFoundation` | importable | importable | `CFRunLoopAddSource`, `CFRunLoopSourceCreate` and `CFSocketCreateWithNative` are public. `CFFileDescriptor` is not. The CF headers are swift-corelibs' Apache-2.0 copies. |

## Toolchain facts that correct earlier docs

These were written from ADE's October 2026 notes, and are now out of date.

- **Swift 6.4 is packaged for FreeBSD** (`swift6-6.4.0`, quarterly, 3.04 GiB
  installed).
- **The install layout moved** to `/usr/local/swift6/usr/local/bin` (6.3.x
  used `/usr/local/swift6/bin`).
- **Swift Build works on FreeBSD 6.4.** `swift build` uses it by default,
  and products land in `.build/out/Products/<Config>-freebsd-x86_64/`.
  `--build-system native` is no longer required. The product path change is
  the one ADE warned breaks resource lookup relative to `.build/debug`:
  resources must be located through `Bundle`, never by path arithmetic.

## Foundation ownership: recommendation

The run loop needs no ownership change. Dispatch sources on `.main` serve
fds, and CF's run-loop sources exist if a CF-level source is ever needed.
Bundles and plists are complete.

Preferences are the only real gap. Stock `UserDefaults` stores in the XDG
config home. The options:

1. **Keep the XDG location** (`~/.config/<domain>.plist`) and present it in
   the Finder as `~/Library/Preferences`. That needs no Foundation change,
   leaves foreign apps' `~/.config` alone, and `defaults(1)` reads the same
   files.
2. Set `XDG_CONFIG_HOME=~/Library/Preferences` for Otorongo apps. This is
   rejected: it moves every foreign app's config too.
3. Patch Foundation or shadow `UserDefaults`. This is rejected: it costs
   too much for a path.

**Recommended: option 1**, which amends ADR-0006. The rule becomes "a domain
is a plist named after its identifier in the user's preferences folder",
where the folder is the XDG config home on FreeBSD. It is a presentation
question, not a storage one.

## Verdict

**The stock Foundation is sufficient for Otorongo's core services.** It is
used as-is, and no patched or shadow Foundation is needed. The gaps
(Trash, distributed notifications) were already Otorongo's to build. The
recommendation is that FRAMEWORKS §2.2's open decision is settled as
"stock", with the preferences location as above.
