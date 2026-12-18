// SPDX-License-Identifier: BSD-2-Clause
//
// WaylandClient: AppKit's connection to the compositor (PHASE3 P3.1), from
// ADE's `surface` (381a0bc4), relicensed BSD-2-Clause by the owner.
//
// - `Display`: the connection, globals, input routing, key repeat, and the
//   main run loop's Wayland source.
// - `Window`: an xdg toplevel with a client-side frame, double-buffered shm
//   buffers paced by frame callbacks, and fractional or integer scale.
// - `Popup`: a grabbing xdg_popup for menus.
// - `Clipboard`: the selection, as text.
// - `KeyboardState`, `RepeatSchedule`, `ConfigureState`, `SurfaceScale`:
//   the pure parts, tested without a compositor.
//
// AppKit is its only user, and it knows nothing about AppKit: NSWindow
// attaches as a `WindowDelegate`.
