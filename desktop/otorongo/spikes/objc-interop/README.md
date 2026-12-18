# Spike (c): ObjC interop

There is one Swift source, `Sources/AppKitSlice.swift`. It is built natively
(no ObjC interop) and for `x86_64`/`arm64-apple-macosx` as real Objective-C
classes. The findings are in [docs/spikes/C-objc-interop.md](../../docs/spikes/C-objc-interop.md).

```sh
./build.sh      # downloads swift.org's 6.3.1 macOS toolchain (1.5 GB, SHA-256 pinned)
                # into ~/.cache/otorongo/spike-objc, then builds and prints evidence
```

You need:
- a `swiftc` of exactly 6.3.1 on PATH (or `SWIFTC=`);
- an `ld64.lld` with Mach-O/macOS support (`LD64=`; Fedora's `lld` works);
- `7z`, `cpio` and `curl`.

| Path | What |
|---|---|
| `Sources/AppKitSlice.swift` | the slice: `NSResponder`, `NSView`, `NSButton`, `NSWindow`, `NSWindowDelegate` |
| `Sources/AppKitTypes/` | C enums and option sets (`NS_OPTIONS`), shared by both builds |
| `native/` | native stand-in `NSObject` + `Selector` table, and a smoke test |
| `overlay/` | clean-room Swift overlay for the `ObjectiveC` module |
| `sdk/` | clean-room mini-SDK: headers and `.tbd` link stubs |
| `caller/caller.m` | a Cocoa-style Mach-O ObjC client |
| `optionb/` | option B: a C-ABI facade over the same kind of engine |
| `evidence.sh` | prints the static evidence from a build directory |
