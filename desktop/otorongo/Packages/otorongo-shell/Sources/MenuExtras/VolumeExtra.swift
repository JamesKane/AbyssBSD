// SPDX-License-Identifier: BSD-2-Clause
//
// The volume: the speaker of `empty` with a wave for each third of the
// range. Jaguar's menu is a slider, which an item's menu can't hold yet
// (P4.0d sends a menu): this one offers steps, a recorded deviation.

@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoIPC

/// Where the volume is read and set: the mixer, or a test's stand-in.
package protocol VolumeFeed {
    /// 0 to 100; nil when it can't be read.
    func volume() -> Int?
    func setVolume(_ volume: Int)
}

package struct VolumeExtra<Feed: VolumeFeed>: ExtraSource {
    /// Left of the clock.
    package static var order: Int { 900 }
    static var steps: [(verb: String, title: String, volume: Int)] {
        [("volume.100", "Maximum", 100), ("volume.75", "High", 75), ("volume.50", "Medium", 50),
         ("volume.25", "Low", 25), ("volume.0", "Mute", 0)]
    }

    private let feed: Feed
    private var last = 0

    package init(feed: Feed) { self.feed = feed }

    /// The speaker's waves for a volume: none when silent, else one a third.
    package static func waves(for volume: Int) -> Int {
        volume <= 0 ? 0 : min(3, (volume * 3 + 99) / 100)
    }

    package mutating func item() -> MenuExtraItem {
        if let v = feed.volume() { last = v }
        let nearest = Self.steps.min { abs($0.volume - last) < abs($1.volume - last) }?.verb
        let commands = Self.steps.map { step in
            OtoIPC.MenuItem.command(Command(step.verb, step.title, summary: "Set the volume",
                                            state: step.verb == nearest ? .on : .off))
        }
        let part = "status.volume.\(Self.waves(for: last))"
        return MenuExtraItem(order: Self.order, image: Self.picture(part, selected: false),
                             highlightedImage: Self.picture(part, selected: true),
                             menu: Menu("Volume", commands))
    }

    /// `part` drawn in its 22 × 18 box.
    static func picture(_ part: String, selected: Bool) -> MenuExtraImage? {
        let width = 22, height = 18
        guard let c = unsafe CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue),
              let data = unsafe c.data else { return nil }
        c.clear(CGRect(x: 0, y: 0, width: width, height: height))
        do {
            try Appearance.drawPart(part, state: PartState(selected ? .selected : []),
                                    in: CGRect(x: 0, y: 0, width: width, height: height), context: c)
        } catch {
            return nil
        }
        let pixels = unsafe [UInt8](unsafeUninitializedCapacity: width * height * 4) { buffer, count in
            unsafe UnsafeMutableRawBufferPointer(buffer).copyMemory(
                from: UnsafeRawBufferPointer(start: data, count: width * height * 4))
            count = width * height * 4
        }
        return MenuExtraImage(width: width, height: height, scale: 1, pixels: pixels)
    }

    package mutating func choose(_ verb: String) {
        guard let step = Self.steps.first(where: { $0.verb == verb }) else { return }
        feed.setVolume(step.volume)
        last = step.volume
    }

    /// The volume may be set elsewhere.
    package func secondsUntilChange() -> Double { 2 }
}
