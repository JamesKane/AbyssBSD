// SPDX-License-Identifier: BSD-2-Clause
// Native stand-in for what the ObjC runtime gives Apple triples: a root
// NSObject with selector-based respondsToSelector/perform. Declared in the
// framework's own module, so it shadows Foundation's NSObject.
import Foundation

public struct Selector: ExpressibleByStringLiteral, Hashable, CustomStringConvertible {
  public let name: String
  public init(_ name: String) { self.name = name }
  public init(stringLiteral name: String) { self.name = name }
  public var description: String { name }
}

public typealias ActionTable = [Selector: @MainActor (NSObject, Any?) -> Void]

open class NSObject: Hashable {
  public init() {}
  open class func _registerActions(_ t: inout ActionTable) {}
  // One table per dynamic class, built on first use.
  @MainActor private static var tables: [ObjectIdentifier: ActionTable] = [:]
  @MainActor private static func table(for cls: NSObject.Type) -> ActionTable {
    if let t = tables[ObjectIdentifier(cls)] { return t }
    var t = ActionTable(); cls._registerActions(&t); tables[ObjectIdentifier(cls)] = t; return t
  }
  @MainActor public func responds(to s: Selector) -> Bool { Self.table(for: type(of: self))[s] != nil }
  @discardableResult @MainActor
  public func perform(_ s: Selector, with object: Any?) -> Any? {
    guard let f = Self.table(for: type(of: self))[s] else {
      // -performSelector: raises doesNotRecognizeSelector: in Cocoa too.
      // Callers that may send an unknown action ask responds(to:) first,
      // as sendAction:to:from: does (NSButton.performClick).
      fatalError("unrecognized selector \(s) sent to \(type(of: self))")
    }
    f(self, object); return nil
  }
  public static func == (a: NSObject, b: NSObject) -> Bool { a === b }
  public func hash(into h: inout Hasher) { h.combine(ObjectIdentifier(self)) }
}
