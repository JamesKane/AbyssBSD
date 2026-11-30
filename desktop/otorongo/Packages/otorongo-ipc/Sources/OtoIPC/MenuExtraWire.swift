// SPDX-License-Identifier: BSD-2-Clause
//
// Menu extras (PHASE4 P4.0d, S2.6): a helper sends the menu bar what its
// item shows and its menu, and the bar draws them. The helper holds a
// connection to the bar's service for as long as the item should stay; when
// it ends, the item goes.
//
//   helper → bar   "item": order, title, image and highlighted image, menu
//                  (MenuWire's menu, with each command's enablement and mark).
//                  Sent again whole whenever any of it changes. It may ask
//                  for a width ("length", in points).
//   bar → helper   "choose": the verb of the command the person chose.
//                  "click": an item with no menu was pressed.
//                  "opening": its menu is about to show; a helper that fills
//                  it then sends the item again.
//
// One record each way (IPC.maxRecord bounds it). Private to Otorongo: public
// status items are AppKit's to add when an application needs them.

#if canImport(Glibc)
import Glibc
#endif

/// An item's picture: premultiplied BGRA (32-bit little-endian ARGB), rows
/// from the top with no padding, `scale` pixels to a point.
@_spi(Otorongo)
public struct MenuExtraImage: Equatable, Sendable {
    public var width: Int
    public var height: Int
    public var scale: Int
    public var pixels: [UInt8]

    public init(width: Int, height: Int, scale: Int, pixels: [UInt8]) {
        self.width = width; self.height = height; self.scale = scale; self.pixels = pixels
    }
}

@_spi(Otorongo)
public struct MenuExtraItem: Equatable, Sendable {
    /// Where it sits: the greater, the further right.
    public var order: Int
    /// Shown when there is no image.
    public var title: String
    public var image: MenuExtraImage?
    /// The image on the highlight, while the menu is open.
    public var highlightedImage: MenuExtraImage?
    public var menu: Menu
    public var enablement: [String: Enablement]
    /// The item's width in points; nil fits it to what it shows.
    public var length: Int?

    public init(order: Int, title: String = "", image: MenuExtraImage? = nil,
                highlightedImage: MenuExtraImage? = nil, menu: Menu, enablement: [String: Enablement] = [:],
                length: Int? = nil) {
        self.length = length
        self.order = order; self.title = title; self.image = image
        self.highlightedImage = highlightedImage; self.menu = menu; self.enablement = enablement
    }
}

@_spi(Otorongo)
public enum MenuExtraWire {
    /// What a helper may send: a bar's height of picture, a short title.
    public static let maxTitleBytes = 64
    public static let maxPoints = (width: 128, height: 22)
    public static let maxScale = 3
    public static let maxLength = 256

    /// What the bar says besides a choice.
    public enum Notice: String, Sendable {
        /// An item with no menu was pressed.
        case click
        /// The item's menu is about to show.
        case opening
    }

    public static func notice(_ notice: Notice) -> Msg {
        var m = Msg()
        m.set("method", notice.rawValue)
        return m
    }

    public static func decodeNotice(_ m: Msg) -> Notice? {
        m.string("method").flatMap(Notice.init(rawValue:))
    }

    public static func item(_ item: MenuExtraItem) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("method", "item")
        m.set("order", UInt64(max(0, item.order)))
        m.set("title", item.title)
        if let length = item.length { m.set("length", UInt64(max(0, length))) }
        if let i = item.image { m.set("image", bytes: try pack(i)) }
        if let i = item.highlightedImage { m.set("highlighted", bytes: try pack(i)) }
        let menu = try MenuWire.encode(item.menu) { item.enablement[$0.verb] }
        m.set("menu", bytes: try menu.pack())
        return m
    }

    public static func decodeItem(_ m: Msg) throws(IPCError) -> MenuExtraItem {
        guard m.string("method") == "item", let order = m.uint64("order"), order <= 1_000_000,
              let title = m.string("title"), title.utf8.count <= maxTitleBytes,
              let packed = m.bytes("menu") else {
            throw .malformed("not a menu extra's item")
        }
        let length = m.uint64("length")
        if let length, !(1...UInt64(maxLength)).contains(length) { throw .malformed("a menu extra too wide") }
        var enablement: [String: Enablement] = [:]
        let menu = try MenuWire.decodeMenu(Msg.unpack(packed), into: &enablement)
        return MenuExtraItem(order: Int(order), title: title,
                             image: try m.bytes("image").map { b throws(IPCError) in try unpackImage(b) },
                             highlightedImage: try m.bytes("highlighted").map { b throws(IPCError) in
                                 try unpackImage(b)
                             },
                             menu: menu, enablement: enablement, length: length.map { Int($0) })
    }

    static func pack(_ i: MenuExtraImage) throws(IPCError) -> [UInt8] {
        var m = Msg()
        m.set("width", UInt64(max(0, i.width)))
        m.set("height", UInt64(max(0, i.height)))
        m.set("scale", UInt64(max(0, i.scale)))
        m.set("pixels", bytes: i.pixels)
        return try m.pack()
    }

    static func unpackImage(_ bytes: [UInt8]) throws(IPCError) -> MenuExtraImage {
        let m = try Msg.unpack(bytes)
        guard let w = m.uint64("width"), let h = m.uint64("height"), let s = m.uint64("scale"),
              let pixels = m.bytes("pixels"), (1...UInt64(maxScale)).contains(s),
              w >= 1, w <= UInt64(maxPoints.width) * s, h >= 1, h <= UInt64(maxPoints.height) * s,
              UInt64(pixels.count) == w * h * 4 else {
            throw .malformed("a menu extra's image of the wrong shape")
        }
        return MenuExtraImage(width: Int(w), height: Int(h), scale: Int(s), pixels: pixels)
    }

    public static func choose(_ verb: String) -> Msg {
        var m = Msg()
        m.set("method", "choose")
        m.set("verb", verb)
        return m
    }

    public static func decodeChoose(_ m: Msg) -> String? {
        m.string("method") == "choose" ? m.string("verb") : nil
    }
}
