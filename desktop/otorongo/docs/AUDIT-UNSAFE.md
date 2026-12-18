<!-- SPDX-License-Identifier: BSD-2-Clause -->
# Audit: `@safe` / `@unsafe` on types with unsafe storage (2026-12-17)

HANDOFF listed "58 types with unsafe storage want an audit". Building every package
with strict memory safety gave **62** warnings of "has storage involving unsafe types"
(the 58 had grown with Phase 6). **After: 0** in every package.

| Package | Before | After |
|---|---|---|
| otorongo-platform, -ipc, -appearance | 0 | 0 |
| otorongo-services | 1 | 0 |
| otorongo-coregraphics | 4 | 0 |
| otorongo-text | 1 | 0 |
| otorongo-appkit (WaylandClient) | 20 | 0 |
| otorongo-windowserver | 35 (+1 `StageNode`, which another agent added mid-audit) | 0 |
| otorongo-shell, -apps | 0 own | 0 |

## What `@safe` claims here

`@safe` on a type says that *using the type* cannot cause memory unsafety. It does
not hide its unsafe members: a property of pointer type stays unsafe-typed, so each
read or dereference of it still needs an `unsafe` marker (strict memory safety is an
error in these targets). A type is `@safe` when it either owns what it holds (frees it
in `deinit`/`destroy`, indices checked) or only stores pointers that cannot be used
without an `unsafe` expression. `@unsafe` is for a type whose *safe-looking* use could
break memory: here `OutputJob` only (private, one use site).

Where I first tried `@unsafe` on pure pointer-carrying values (`PixelBuffer`,
`IncomingDrag`, `PopupParent`, `CGPathElement`, `SceneContent`, `PointerTarget`,
`ShadowPieces`, `Pointer`) it forced 28 to ~50 `unsafe` markers on *safe* fields
(`buffer.width`, `j.enter`) across shared files for no gain, because the pointer
members are flagged anyway; they are `@safe` with that reason.

## Types

| Type | File | Verdict | Invariant |
|---|---|---|---|
| `ActivationRequest` | `WaylandClient/Activation.swift` | @safe | owns its activation token, destroyed exactly once in finish() |
| `Clipboard` | `WaylandClient/Clipboard.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `Display` | `WaylandClient/Display.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`; closed in disconnect/deinit |
| `Listeners` | `WaylandClient/Display.swift` | @safe | owns the listener tables it frees in deinit; pointer members are unsafe-typed |
| `OutputInfo` | `WaylandClient/Display.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `IncomingDrag` | `WaylandClient/Drag.swift` | @safe | a value of plain fields plus the offer pointer, which is unsafe-typed: every use of it is marked `unsafe`; the type is internal and dropped when the offer is destroyed |
| `OutgoingDrag` | `WaylandClient/Drag.swift` | @safe | owns its data source, destroyed once by destroy() |
| `KeyboardState` | `WaylandClient/Keyboard.swift` | @safe | owns its xkb context, keymap and states, released in deinit; they are private |
| `LayerWindow` | `WaylandClient/LayerWindow.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `Popup` | `WaylandClient/Popup.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `PopupParent` | `WaylandClient/Popup.swift` | @safe | an enum of unsafe-typed xdg/layer surface pointers owned by the parent window; every use of a payload is marked `unsafe` |
| `LockWindow` | `WaylandClient/SessionLock.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `SessionLock` | `WaylandClient/SessionLock.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `ShellClient` | `WaylandClient/Shell.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `TextInput` | `WaylandClient/TextInput.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `Window` | `WaylandClient/Toplevel.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `PixelBuffer` | `WaylandClient/Window.swift` | @safe | plain dimensions plus a raw pixel pointer valid only inside the render call; `data` is unsafe-typed, so every touch of the pixels is still marked `unsafe` |
| `ShmBuffer` | `WaylandClient/Window.swift` | @safe | owns its mapping and wl_buffer, released in deinit; `data` is unsafe-typed |
| `Surface` | `WaylandClient/Window.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `WorkspaceListing` | `WaylandClient/Workspace.swift` | @safe | wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe` |
| `CairoPattern` | `CoreGraphics/CairoHandles.swift` | @safe | owns its cairo pattern (noncopyable, destroyed in deinit); `raw` is unsafe-typed |
| `CairoSurface` | `CoreGraphics/CairoHandles.swift` | @safe | owns its cairo surface (noncopyable, destroyed in deinit); `raw`/`data` are unsafe-typed |
| `CGContext` | `CoreGraphics/Context.swift` | @safe | owns its cairo context and any pixel storage it allocated; the caller's memory is covered by the caller's `unsafe` at the initialiser |
| `CGPathElement` | `CoreGraphics/Path.swift` | @safe | a type tag plus `points`, which is unsafe-typed (valid only during the apply callback): every read of it is marked `unsafe` |
| `PasteboardServer` | `PasteboardCore/Server.swift` | @safe | owns its Wayland-side server state and frees it in deinit; pointers are private |
| `Font` | `OtoText/OtoText.swift` | @safe | owns its font handle, closed in deinit; `handle` is internal and every read is an `unsafe` call |
| `ArtTextures` | `WindowServerCore/ArtTextures.swift` | @safe | owns every texture it uploads and destroys them in deinit; renderer is private |
| `Pointer` | `WindowServerCore/ArtTextures.swift` | @safe | the texture is borrowed from ArtTextures, which destroys it in deinit; `texture` is unsafe-typed, so each use is marked |
| `ShadowPieces` | `WindowServerCore/ArtTextures.swift` | @safe | textures are borrowed from ArtTextures, which destroys them in deinit; the array is unsafe-typed, so each use is marked |
| `WlrootsOutput` | `WindowServerCore/Backend.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `WlrootsSession` | `WindowServerCore/Backend.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `Compositor` | `WindowServerCore/Compositor.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `KdeDecoration` | `WindowServerCore/Compositor.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `OutputJob` | `WindowServerCore/Compositor.swift` | @unsafe | a value carrying a pointer it does not own and cannot keep alive, so any user can outlive the referent |
| `XdgDecoration` | `WindowServerCore/Compositor.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `FlightRecorder` | `WindowServerCore/FlightRecorder.swift` | @safe | owns its two buffers, sized at init and freed in deinit; every index is masked or checked before use |
| `ReplyWatch` | `WindowServerCore/InputLatency.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `LayerSurface` | `WindowServerCore/LayerShell.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `PopupSurface` | `WindowServerCore/Popups.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `SceneContent` | `WindowServerCore/Scene.swift` | @safe | payload pointers belong to the surface/texture owner; a payload is unsafe-typed, so every use of the pointer is marked `unsafe` |
| `SurfaceScene` | `WindowServerCore/Scene.swift` | @safe | owns its node arrays (sized at init, freed in deinit); indices are checked against the capacity |
| `PointerTarget` | `WindowServerCore/Seat.swift` | @safe | payload pointers belong to the surface/texture owner; a payload is unsafe-typed, so every use of the pointer is marked `unsafe` |
| `Seat` | `WindowServerCore/Seat.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `Server` | `WindowServerCore/Server.swift` | @safe | owns its stop flag and signal sources, freed in deinit; pointers are private |
| `LockSurfaceEntry` | `WindowServerCore/SessionLock.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `SessionLock` | `WindowServerCore/SessionLock.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `Stage` | `WindowServerCore/Stage.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `StageNode` | `WindowServerCore/Stage.swift` | @safe | its `content` is an @unsafe-typed borrowed pointer, flagged at every use; the node owns nothing it can free twice |
| `ConstraintEntry` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `ExplicitSync` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `ForeignHandle` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `ForeignToplevels` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `Idle` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `InhibitorEntry` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `OutputManagement` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `PointerConstraints` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `SyncSurface` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `TextInputEntry` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `TextInputRelay` | `WindowServerCore/StandardProtocols.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |
| `SurfaceRecord` | `WindowServerCore/SurfaceRecord.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`; releases its texture and buffer lock |
| `SyntheticScene` | `WindowServerCore/Synthetic.swift` | @safe | owns its arrays (sized at init, freed in deinit); indices are checked against the capacity |
| `Toplevel` | `WindowServerCore/Toplevel.swift` | @safe | holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe` |

## Not done / notes

- The verdicts rest on reading each type's storage, init and deinit, not on a proof of
  every method; listener-owning classes (`LIS` rows) rely on the destroy-listener
  discipline the WindowServer already follows. A bug there is a lifetime bug in the
  class, not a mistake in its marking.
- `otorongo-integration`, `-samples` and `-devtools` were not part of the brief and
  were not built here.
- Tests: coregraphics, text, services, appkit and windowserver pass (no test failed;
  suites run in well under a second each, the whole appkit/windowserver runs take
  2 to 4 s in total).
