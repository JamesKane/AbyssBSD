// SPDX-License-Identifier: BSD-2-Clause
// Otorongo ObjC-interop spike: a three-class AppKit slice in the ADR-0003
// API shape. ONE source file, built two ways:
//   native (FreeBSD/Linux, no ObjC interop)       : swiftc ... (+ native/NativeRuntime.swift)
//   Apple triple with -enable-objc-interop -DOTO_OBJC
// The only conditional compilation is marked "#if OTO_OBJC".

#if OTO_OBJC
import ObjectiveC
import CoreGraphics
public typealias NSRect = CGRect
#else
import Foundation          // native: CGRect/CGFloat come from swift-corelibs Foundation
public typealias NSRect = CGRect
#endif

// Engine: below the API line, no class-model assumptions (ADR-0003 §4).
final class WindowEngine {
  var title: [UInt8] = []
  var frame = NSRect(origin: .init(x: 0, y: 0), size: .init(width: 0, height: 0))
  var closed = false
}

// NSWindowStyleMask comes from AppKitTypes (C, NS_OPTIONS-shaped).
@_exported import AppKitTypes

#if OTO_OBJC
@objc(NSWindowDelegate)
#endif
@MainActor
public protocol NSWindowDelegate: AnyObject {
  func windowShouldClose(_ sender: NSWindow) -> Bool
}

#if OTO_OBJC
@objc(NSResponder) @objcMembers
#endif
@MainActor
open class NSResponder: NSObject {
  open var nextResponder: NSResponder?
  public override init() { super.init() }
}

#if OTO_OBJC
@objc(NSView) @objcMembers
#endif
open class NSView: NSResponder {
  open var frame: NSRect
  open private(set) var subviews: [NSView] = []
  public init(frame frameRect: NSRect) {
    frame = frameRect
    super.init()
  }
  open func addSubview(_ view: NSView) {
    subviews.append(view)
    view.nextResponder = self
  }
  open var tag: Int { 0 }
  open var isHidden: Bool = false
}

#if OTO_OBJC
@objc(NSButton) @objcMembers
#endif
open class NSButton: NSView {
  open weak var target: AnyObject?
  open var action: Selector?
  open var titleLength: Int = 0
  /// Sends `action` to `target`, Cocoa-style: a target that does not
  /// respond is skipped, as sendAction:to:from: returns NO, rather than sent
  /// a selector it would not recognise.
  @IBAction open func performClick(_ sender: Any?) {
    guard let action = action, let target = target as? NSObject, target.responds(to: action) else { return }
    _ = target.perform(action, with: self)
  }
#if !OTO_OBJC
  // Native only: the selector table the ObjC runtime provides on Apple
  // triples. Spike (b) decides whether a macro generates this.
  open override class func _registerActions(_ t: inout ActionTable) {
    super._registerActions(&t)
    t["performClick:"] = { ($0 as! NSButton).performClick($1) }
  }
#endif
}

#if OTO_OBJC
@objc(NSWindow) @objcMembers
#endif
open class NSWindow: NSResponder {
  let engine = WindowEngine()
  open weak var delegate: NSWindowDelegate?
  open var contentView: NSView?

  public init(contentRect: NSRect, styleMask style: NSWindowStyleMask, backing bufferingType: UInt, defer flag: Bool) {
    engine.frame = contentRect
    super.init()
    // As Cocoa does: a new window has a content view filling it.
    contentView = NSView(frame: NSRect(origin: .init(x: 0, y: 0), size: contentRect.size))
  }

  open var frame: NSRect { engine.frame }
  open var isVisible: Bool { !engine.closed }

  // Probe: String without an ObjC Foundation bridge.
  open var title: String = ""

  @IBAction open func performClose(_ sender: Any?) {
    if delegate?.windowShouldClose(self) ?? true { engine.closed = true }
  }
  @IBAction open func makeKeyAndOrderFront(_ sender: Any?) {}
#if !OTO_OBJC
  open override class func _registerActions(_ t: inout ActionTable) {
    super._registerActions(&t)
    t["performClose:"] = { ($0 as! NSWindow).performClose($1) }
    t["makeKeyAndOrderFront:"] = { ($0 as! NSWindow).makeKeyAndOrderFront($1) }
  }
#endif
}

