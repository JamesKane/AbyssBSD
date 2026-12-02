// SPDX-License-Identifier: BSD-2-Clause
//
// The notification banners' layout and state (PHASE4 S7.N), pure: what a
// notification looks like as a card of words and buttons, how the cards
// stack, and what a point on them means. Text is measured by a closure, so
// the tests and the picture agree on nothing but the rules.
//
// Composed, not copied: Jaguar had no notifications (refcheck/
// notification-banner-composed.md). Coordinates here run down from the
// surface's top-left; the view flips to match.

import Foundation
@_spi(Otorongo) import OtoIPC

package enum BannerMetrics {
    /// The card's width.
    package static let cardWidth: CGFloat = 320
    /// Clear room round the stack, for the card's shadow; the surface takes
    /// no pointer there.
    package static let margin: CGFloat = 10
    package static let gap: CGFloat = 8
    package static let corner: CGFloat = 8
    package static let padding: CGFloat = 12
    package static let iconSide: CGFloat = 40
    package static let textX: CGFloat = padding + iconSide + 10
    package static let textWidth: CGFloat = cardWidth - textX - padding
    package static let summarySize: CGFloat = 13
    package static let bodySize: CGFloat = 11
    package static let summaryLine: CGFloat = 16
    package static let bodyLine: CGFloat = 14
    package static let maxBodyLines = 3
    package static let buttonHeight: CGFloat = 23
    package static let buttonGap: CGFloat = 8
    package static let buttonPadding: CGFloat = 12
    package static let buttonMinWidth: CGFloat = 60
    /// Most buttons on a card; "default" is the card's own click, no button.
    package static let maxButtons = 3
    /// Most cards shown at once: the rest wait their turn.
    package static let maxVisible = 5
}

/// How wide `text` is at `size` points.
package typealias BannerMeasure = @Sendable (_ text: String, _ size: CGFloat, _ bold: Bool) -> CGFloat

/// One notification as a card.
package struct BannerCard: Equatable {
    package struct Button: Equatable {
        package let key: String
        package let label: String
        /// In the card's own coordinates.
        package let frame: CGRect
    }

    package let post: NotificationWire.Post
    package let summary: String
    package let body: [String]
    package let buttons: [Button]
    package let size: CGSize

    package init(_ post: NotificationWire.Post, measure: BannerMeasure) {
        typealias M = BannerMetrics
        self.post = post
        summary = Self.fit(post.summary, width: M.textWidth, size: M.summarySize, bold: true, measure)
        body = Self.wrap(post.body, measure)
        let textBottom = M.padding + M.summaryLine + CGFloat(body.count) * M.bodyLine
        var height = max(M.padding * 2 + M.iconSide, textBottom + M.padding)
        var buttons: [Button] = []
        let offered = post.actions.filter { $0.key != "default" && !$0.label.isEmpty }.prefix(M.maxButtons)
        if !offered.isEmpty {
            // Right-aligned under the words, the last action at the right.
            let widths = offered.map {
                max(M.buttonMinWidth,
                    (measure($0.label, M.summarySize, false) + 2 * M.buttonPadding).rounded(.up))
            }
            var x = M.cardWidth - M.padding
            let y = height - M.padding + 4
            for (action, width) in zip(offered, widths).reversed() {
                x -= width
                buttons.append(Button(key: action.key,
                                      label: Self.fit(action.label, width: width - 2 * M.buttonPadding,
                                                      size: M.summarySize, bold: false, measure),
                                      frame: CGRect(x: x, y: y, width: width, height: M.buttonHeight)))
                x -= M.buttonGap
            }
            buttons.reverse()
            height = y + M.buttonHeight + M.padding - 2
        }
        self.buttons = buttons
        size = CGSize(width: M.cardWidth, height: height)
    }

    /// `text` cut with an ellipsis to the room.
    package static func fit(_ text: String, width: CGFloat, size: CGFloat, bold: Bool, _ measure: BannerMeasure) -> String {
        if measure(text, size, bold) <= width { return text }
        var chars = Array(text)
        while !chars.isEmpty {
            chars.removeLast()
            let cut = String(chars).trimmingCharacters(in: .whitespaces) + "…"
            if measure(cut, size, bold) <= width { return cut }
        }
        return "…"
    }

    /// The body broken at its spaces and newlines, at most three lines,
    /// the last cut with an ellipsis if there is more.
    package static func wrap(_ text: String, _ measure: BannerMeasure) -> [String] {
        typealias M = BannerMetrics
        var all: [String] = []
        for paragraph in text.split(separator: "\n") {
            var line = ""
            for word in paragraph.split(separator: " ") {
                let longer = line.isEmpty ? String(word) : line + " " + word
                if line.isEmpty || measure(longer, M.bodySize, false) <= M.textWidth {
                    line = longer
                } else {
                    all.append(line)
                    line = String(word)
                }
            }
            if !line.isEmpty { all.append(line) }
        }
        var lines = Array(all.prefix(M.maxBodyLines))
        if all.count > M.maxBodyLines, !lines.isEmpty { lines[lines.count - 1] += " …" }
        // A line too long for the room (no spaces to break at) is cut.
        return lines.map { fit($0, width: M.textWidth, size: M.bodySize, bold: false, measure) }
    }
}

/// What the banners are, and where.
package final class BannerModel {
    package struct Placed: Equatable {
        package let card: BannerCard
        /// In the surface's coordinates.
        package let frame: CGRect
        package var id: UInt32 { card.post.id }
    }

    package enum Hit: Equatable {
        case card(UInt32)
        case button(UInt32, String)
    }

    private var cards: [BannerCard] = []
    private let measure: BannerMeasure
    package private(set) var placed: [Placed] = []
    /// How many are waiting for room.
    package private(set) var waiting = 0

    package init(measure: @escaping BannerMeasure) { self.measure = measure }

    package var count: Int { cards.count }
    package var ids: [UInt32] { cards.map { $0.post.id } }

    /// A card, new, or in place of the one with its id.
    package func post(_ post: NotificationWire.Post) {
        let card = BannerCard(post, measure: measure)
        if let i = cards.firstIndex(where: { $0.post.id == post.id }) { cards[i] = card } else { cards.append(card) }
        layOut()
    }

    @discardableResult
    package func remove(_ id: UInt32) -> Bool {
        guard let i = cards.firstIndex(where: { $0.post.id == id }) else { return false }
        cards.remove(at: i)
        layOut()
        return true
    }

    /// The stack's room: nothing when there is none.
    package var surfaceSize: CGSize {
        guard let last = placed.last else { return .zero }
        return CGSize(width: BannerMetrics.cardWidth + 2 * BannerMetrics.margin,
                      height: last.frame.maxY + BannerMetrics.margin)
    }

    /// Where the surface takes the pointer: the cards, not their margins.
    package var inputRects: [CGRect] { placed.map(\.frame) }

    /// Newest first, from the top, as many as fit the limit; the rest wait
    /// (oldest of those waiting is shown first when room is made: the
    /// newest shown are the ones that came last, and one that leaves lets
    /// the next-newest of the waiting in).
    private func layOut() {
        let shown = Array(cards.reversed().prefix(BannerMetrics.maxVisible))
        waiting = cards.count - shown.count
        var y = BannerMetrics.margin
        placed = shown.map { card in
            defer { y += card.size.height + BannerMetrics.gap }
            return Placed(card: card, frame: CGRect(x: BannerMetrics.margin, y: y, width: card.size.width,
                                                     height: card.size.height))
        }
    }

    package func hit(_ point: CGPoint) -> Hit? {
        for p in placed where p.frame.contains(point) {
            let local = CGPoint(x: point.x - p.frame.minX, y: point.y - p.frame.minY)
            if let b = p.card.buttons.first(where: { $0.frame.contains(local) }) { return .button(p.id, b.key) }
            return .card(p.id)
        }
        return nil
    }
}
