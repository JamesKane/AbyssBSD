# Clean-room mini-SDK (spike only)

Everything here is written for the Otorongo ObjC-interop spike from public ABI
knowledge (SPDX: BSD-2-Clause). Nothing here is copied from Apple's SDK, objc4
(APSL) or any GPL source.

- `usr/include/objc/`: `objc.h` (the `id`/`SEL`/`Class`/`BOOL` types and a few
  runtime calls), `NSObject.h` (the root class), and the `ObjectiveC` clang
  module.
- `usr/include/CoreGraphics/`: `CGFloat` and `CGPoint`/`CGSize`/`CGRect`.
- `usr/lib/libobjc.tbd`, `usr/lib/libSystem.tbd`: link stubs that list exactly
  the symbols the slice and the caller import. A real personality `libobjc`
  must export them. TAPI files must start with `--- !tapi-tbd`, so their
  licence lives here.
- `SDKSettings.json`: the minimum that the Swift driver reads.
