// SPDX-License-Identifier: BSD-2-Clause
//
// Drag and drop between AppKit and the real WindowServer (PHASE4 S5.5).

import Testing

extension Sessions {
@Suite(.serialized) struct DragTests {
    /// The content's top-left, and the drag box's and the drop box's middles.
    private let ox = Session.windowOrigin.x, oy = Session.windowOrigin.y + 23
    private var from: (x: Int, y: Int) { (ox + 35, oy + 165) }
    private var to: (x: Int, y: Int) { (ox + 200, oy + 165) }

    private func session(_ mode: String, text: String = "dragged", files: Bool = false) throws -> Session? {
        if let why = Binaries.missing {
            print("IntegrationTests skipped: \(why)")
            return nil
        }
        let s = try Session(Binaries.windowServer!, Binaries.app!,
                            appEnvironment: ["OTO_IT_DRAG": mode, "OTO_IT_DRAG_TEXT": text,
                                             "OTO_IT_DRAG_FILES": files ? "1" : "0"])
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        return s
    }

    private func drag(_ s: Session, from: (x: Int, y: Int), to: (x: Int, y: Int), pause: Double = 0.03) throws {
        try s.pointer(["m \(from.x) \(from.y)", "p", "m \(from.x + 12) \(from.y)", "m \(to.x) \(to.y)",
                       "m \(to.x + 1) \(to.y)", "r"], pause: pause)
    }

    @Test func anAppDropsOnItself() throws {
        guard let s = try session("1") else { return }
        try drag(s, from: from, to: to)
        #expect(s.said("drag ended 1"), "\(s.appLines)")
        #expect(s.appLines.contains("drop dragged own"), "\(s.appLines)")
        // And the keyboard still reaches the window: the connection lives.
        try s.keys([30])
        #expect(s.line("key a") != nil, "\(s.appLines)")
    }

    /// Released over the desktop nothing happens, and the drag after works.
    @Test func theDragAfterOneThatFoundNothingWorks() throws {
        guard let s = try session("1") else { return }
        try drag(s, from: from, to: (x: 700, y: 600))
        #expect(s.said("drag ended 0"), "\(s.appLines)")
        try drag(s, from: from, to: to)
        #expect(s.said("drag ended 1"), "\(s.appLines)")
    }

    /// The first item's picture goes with the pointer, its top left there.
    @Test func theDraggedPictureFollowsThePointer() throws {
        guard let s = try session("1") else { return }
        try s.pointer(["m \(from.x) \(from.y)", "p", "m \(from.x + 12) \(from.y)", "m 600 500", "m 601 500"])
        // The button is still down.
        let capture = try s.capture(holdingInput: true)
        let on = capture.pixel(601 + 30, 500 + 30), beside = capture.pixel(601 + 70, 500 + 30)
        #expect(abs(on.r - 128) <= 3 && abs(on.g - 128) <= 3 && abs(on.b - 128) <= 3, "the picture: \(on)")
        #expect(beside.b > beside.r + 40, "the desktop beside it: \(beside)")
    }

    /// The release is the drag's, so what follows with no button is a move
    /// (Fable's drag review, 4).
    @Test func afterADragThePointerIsMovedNotDragged() throws {
        guard let s = try session("1") else { return }
        try drag(s, from: from, to: to)
        #expect(s.said("drag ended 1"), "\(s.appLines)")
        try s.pointer(["m \(from.x + 100) \(from.y - 80)", "m \(from.x + 110) \(from.y - 80)"])
        #expect(s.said("moved"), "\(s.appLines)")
    }

    @Test func aRefusedDropDoesNothing() throws {
        guard let s = try session("refuse") else { return }
        try drag(s, from: from, to: to)
        #expect(s.said("drag ended 0"), "\(s.appLines)")
        #expect(!s.appLines.contains { $0.hasPrefix("drop ") })
        try s.keys([30])
        #expect(s.line("key a") != nil, "\(s.appLines)")
    }

    @Test func oneAppsDragIsDroppedOnAnother() throws {
        guard let s = try session("1", text: "across") else { return }
        // The first out of the way: by its title bar, 500 to the right.
        let title = (x: ox + 200, y: Session.windowOrigin.y + 11)
        try s.pointer(["m \(title.x) \(title.y)", "p", "m \(title.x + 500) \(title.y)",
                       "m \(title.x + 500) \(title.y)", "r"], pause: 0.015)
        let other = try s.launchHeard(Binaries.app!, with: ["OTO_IT_DRAG": "fill"])
        #expect(other("frame ", 0.8).contains { $0.hasPrefix("frame ") })
        // It opens where a window of that name was last, on top of the first:
        // back to the left with it.
        try s.pointer(["m \(title.x + 500) \(title.y)", "p", "m \(title.x) \(title.y)", "m \(title.x) \(title.y)", "r"],
                      pause: 0.015)
        try drag(s, from: (x: from.x + 500, y: from.y), to: (x: 200, y: 180), pause: 0.02)
        let heard = other("drop ", 0.6)
        #expect(heard.contains("drop across foreign"), "the other said \(heard)")
        #expect(s.said("drag ended 1"), "\(s.appLines)")
    }

    @Test func everyFileCrossesAndTheSourceHearsOneOperation() throws {
        guard let s = try session("1", files: true) else { return }
        // The first out of the way: by its title bar, 500 to the right.
        let title = (x: ox + 200, y: Session.windowOrigin.y + 11)
        try s.pointer(["m \(title.x) \(title.y)", "p", "m \(title.x + 500) \(title.y)",
                       "m \(title.x + 500) \(title.y)", "r"], pause: 0.015)
        let other = try s.launchHeard(Binaries.app!, with: ["OTO_IT_DRAG": "fill", "OTO_IT_DRAG_FILES": "0"])
        #expect(other("frame ", 0.8).contains { $0.hasPrefix("frame ") })
        // It opens where a window of that name was last, on top of the first:
        // back to the left with it.
        try s.pointer(["m \(title.x + 500) \(title.y)", "p", "m \(title.x) \(title.y)", "m \(title.x) \(title.y)", "r"],
                      pause: 0.015)
        try drag(s, from: (x: from.x + 500, y: from.y), to: (x: 200, y: 180), pause: 0.02)
        let heard = other("files ", 0.6)
        #expect(heard.contains("files /tmp/one|/tmp/two words"), "the other said \(heard)")
        #expect(s.said("drag ended 1"), "\(s.appLines)")
    }

    /// A drag asked for with no button held isn't carried (Fable's drag
    /// review, 1): its source hears so, and the next one works.
    @Test func aDragTooLateToBeCarriedEndsAndTheNextWorks() throws {
        guard let s = try session("late") else { return }
        // Pressed, moved and released: the drag is asked for at the release.
        try s.pointer(["m \(from.x) \(from.y)", "p", "m \(from.x + 12) \(from.y)", "r"])
        #expect(s.said("drag ended 0"), "\(s.appLines)")
        try drag(s, from: from, to: to)
        #expect(s.said("drag ended 1"), "\(s.appLines)")
    }
}
}
