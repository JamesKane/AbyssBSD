// SPDX-License-Identifier: BSD-2-Clause
//
// Scribble's model: colour text, strokes and what a drop means; and the
// canvas's undo, with no window and no run loop.

import Testing
import AppKit
@testable import Scribble

@MainActor @Suite struct ScribbleTests {
    @Test func colourTextIsParsedAsBytes() {
        #expect(RGB(text: "#ff8000") == RGB(red: 1, green: 128.0 / 255, blue: 0))
        #expect(RGB(text: "  00FF00\n")?.hex == "#00ff00")
        #expect(RGB(text: "#fa0")?.hex == "#ffaa00")
        for bad in ["", "#", "#12345", "#1234567", "red", "#gg0000", "#ff\u{0}000", "\u{FF21}\u{FF21}\u{FF21}"] {
            #expect(RGB(text: bad) == nil, "\(bad.debugDescription)")
        }
    }

    @Test func hexRoundTrips() {
        for text in ["#000000", "#ffffff", "#123456", "#abcdef"] { #expect(RGB(text: text)?.hex == text) }
    }

    @Test func aPencilKeepsEveryPointAndAShapeTwo() {
        var pencil = Stroke(kind: .freehand, color: .black, width: 3, points: [CGPoint(x: 1, y: 1)])
        pencil.extend(to: CGPoint(x: 2, y: 2)); pencil.extend(to: CGPoint(x: 2, y: 2)); pencil.extend(to: CGPoint(x: 5, y: 3))
        #expect(pencil.points.count == 3)

        var rect = Stroke(kind: .rectangle, color: .black, width: 1, points: [CGPoint(x: 10, y: 20)])
        #expect(!rect.isVisible)
        rect.extend(to: CGPoint(x: 4, y: 30)); rect.extend(to: CGPoint(x: 0, y: 5))
        #expect(rect.points.count == 2)
        #expect(rect.box == CGRect(x: 0, y: 5, width: 10, height: 15))
        #expect(rect.isVisible)
        #expect(Stroke(kind: .freehand, color: .black, width: 1, points: [CGPoint(x: 1, y: 1)]).isVisible, "a click is a dot")
    }

    @Test func aDropIsAPictureOrAColour() {
        let png = URL(fileURLWithPath: "/tmp/a.PNG"), txt = URL(fileURLWithPath: "/tmp/a.txt")
        #expect(DropAction.interpret(fileURLs: [txt, png], strings: ["#fff"]) == .setBackground(png))
        #expect(DropAction.interpret(fileURLs: [txt], strings: ["hello", "#102030"]) == .setColor(RGB(text: "#102030")!))
        #expect(DropAction.interpret(fileURLs: [txt], strings: ["hello"]) == nil)
    }

    @Test func theCanvasUndoesAndRedoesItsShapes() throws {
        let canvas = CanvasView(frame: NSRect(x: 0, y: 0, width: 100, height: 100))
        // A view with no window has no undo manager of its own; the app's window gives it one.
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 100, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView?.addSubview(canvas)
        let manager = try #require(canvas.undoManager)
        // Without a run loop nothing closes the implicit per-event group Apple's manager opens.
        manager.groupsByEvent = false
        func draw(_ stroke: Stroke) { manager.beginUndoGrouping(); canvas.add(stroke); manager.endUndoGrouping() }
        let a = Stroke(kind: .line, color: .black, width: 2, points: [.zero, CGPoint(x: 9, y: 9)])
        let b = Stroke(kind: .oval, color: RGB(red: 1, green: 0, blue: 0), width: 4, points: [.zero, CGPoint(x: 5, y: 7)])
        draw(a); draw(b)
        #expect(manager.undoActionName == "Draw Oval")
        manager.undo()
        #expect(canvas.drawing.strokes == [a])
        manager.redo()
        #expect(canvas.drawing.strokes == [a, b])
        manager.beginUndoGrouping(); canvas.clear(); manager.endUndoGrouping()
        #expect(canvas.drawing.strokes.isEmpty)
        manager.undo()
        #expect(canvas.drawing.strokes == [a, b])
    }

    /// The canvas's drop methods on a private pasteboard (the drag session itself needs a compositor).
    @Test func theCanvasTakesColourTextAndRefusesTheRest() {
        let canvas = CanvasView(frame: NSRect(x: 0, y: 0, width: 100, height: 100))
        var told: RGB?
        canvas.onDropColor = { told = $0 }
        let board = NSPasteboard(name: NSPasteboard.Name("org.otorongo.samples.scribble.test"))
        _ = board.clearContents()
        _ = board.setString("#336699", forType: .string)
        #expect(canvas.dragOperation(for: board) == .copy)
        #expect(canvas.performDrop(from: board))
        #expect(canvas.color.hex == "#336699" && told?.hex == "#336699")

        _ = board.clearContents()
        _ = board.setString("not a colour", forType: .string)
        #expect(canvas.dragOperation(for: board) == [])
        #expect(!canvas.performDrop(from: board))
        #expect(canvas.color.hex == "#336699", "a refused drop changes nothing")

        _ = board.clearContents()
        _ = board.writeObjects([NSURL(fileURLWithPath: "/nonexistent/notes.txt")])
        #expect(canvas.dragOperation(for: board) == [], "a text file is not a picture")
    }

    @Test func theMenuAndTheControlsAreWired() {
        let menu = AppDelegate.makeMainMenu()
        #expect(menu.items.map(\.title) == ["Scribble", "Edit", "Window"])
        #expect(ShapeKind.allCases.map(\.title) == ["Pencil", "Line", "Rectangle", "Oval"])
    }
}
