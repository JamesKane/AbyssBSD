// SPDX-License-Identifier: BSD-2-Clause
import Foundation

open class NSAttributedString {
    public struct Key: Hashable, Sendable { public let rawValue: String; public init(_ r: String) { rawValue = r } }
    public init(string: String) {}
    open var origin: String { "ours" }
}
open class NSMutableAttributedString: NSAttributedString {
    open override var origin: String { "ours (mutable)" }
}
public final class UndoManager { public init() {}; public var origin: String { "ours" } }
