// SPDX-License-Identifier: BSD-2-Clause
// Clean-room minimal Swift overlay for the clang ObjectiveC module (spike).
// The compiler requires ObjectiveC.Selector (a single SEL-sized pointer) to
// lower #selector, and ObjCBool for BOOL bridging.
@_exported import ObjectiveC

@frozen
public struct Selector: ExpressibleByStringLiteral, Hashable {
  public var ptr: OpaquePointer
  public init(_ name: String) { self = sel_registerName(name) }
  public init(stringLiteral name: String) { self.init(name) }
  public static func == (a: Selector, b: Selector) -> Bool { a.ptr == b.ptr }
  public func hash(into h: inout Hasher) { h.combine(ptr) }
}

@frozen
public struct ObjCBool: ExpressibleByBooleanLiteral {
#if arch(x86_64)
  public var _value: Int8
  public init(_ v: Bool) { _value = v ? 1 : 0 }
  public var boolValue: Bool { _value != 0 }
#else
  public var _value: Bool
  public init(_ v: Bool) { _value = v }
  public var boolValue: Bool { _value }
#endif
  public init(booleanLiteral v: Bool) { self.init(v) }
}

// Bridging hooks the compiler looks up by name.
public func _convertBoolToObjCBool(_ x: Bool) -> ObjCBool { ObjCBool(x) }
public func _convertObjCBoolToBool(_ x: ObjCBool) -> Bool { x.boolValue }
