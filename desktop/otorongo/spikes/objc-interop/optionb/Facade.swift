// SPDX-License-Identifier: BSD-2-Clause
// Option B probe: the same engine exposed through a C ABI (@_cdecl), built
// for the Apple triple WITHOUT any ObjC declarations. A generated ObjC/C
// facade would call these.
public final class WindowEngineB {
  var frame: (Double, Double, Double, Double)
  var closed = false
  init(_ x: Double, _ y: Double, _ w: Double, _ h: Double) { frame = (x, y, w, h) }
}

@_cdecl("oto_window_create")
public func oto_window_create(_ x: Double, _ y: Double, _ w: Double, _ h: Double) -> UnsafeMutableRawPointer {
  Unmanaged.passRetained(WindowEngineB(x, y, w, h)).toOpaque()
}

@_cdecl("oto_window_close")
public func oto_window_close(_ p: UnsafeMutableRawPointer) {
  Unmanaged<WindowEngineB>.fromOpaque(p).takeUnretainedValue().closed = true
}

@_cdecl("oto_window_is_visible")
public func oto_window_is_visible(_ p: UnsafeMutableRawPointer) -> Bool {
  !Unmanaged<WindowEngineB>.fromOpaque(p).takeUnretainedValue().closed
}

@_cdecl("oto_window_release")
public func oto_window_release(_ p: UnsafeMutableRawPointer) {
  Unmanaged<WindowEngineB>.fromOpaque(p).release()
}
