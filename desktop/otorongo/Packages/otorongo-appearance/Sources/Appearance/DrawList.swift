// SPDX-License-Identifier: BSD-2-Clause
//
// Imported from ADE (AbyssBSD e329b0c2^, de/aquadraw/DrawList.swift),
// relicensed BSD-2-Clause by the owner. The model and the parser are ADE's;
// tokens are now named (checked against the theme when it is loaded, not
// against a compiled schema), and the runner is new: Painter.swift draws
// through CoreGraphics instead of cairo.
//
// DrawList: a widget's drawing as data (PHASE11.md P11.3, P11.4).
//
// PRODUCT §8.3: a theme is data, not code. Layer 2 — *how* a control is painted
// — is a **draw list**: a short sequence of declarative ops over a widget's
// rectangle, parameterised by the theme's tokens, its bounded parameters and
// the widget's state. The interpreter here is the only thing that turns one
// into pixels, and it cannot execute anything: no variables, no loops, no
// calls, no conditions beyond picking a state.
//
// A file holds any number of lists:
//
//   list button
//     rect 0 0 w h h/2                     the current shape: x y w h [radius [top|bottom]]
//     glow menuHighlight 8                  a blurred halo of the shape (cached)
//     fill vertical stops 0 buttonWhiteTop 1 buttonWhiteBottom
//     when pressed fill #000000/0.1         an op for some states only
//     bevel 1 #ffffff/0.4 #000000/0.6       top-left light, bottom-right shade
//     stroke controlBorder 1
//     text $label w/2 h/2 center color=buttonTextOnWhite
//   end
//
// The file is read as UTF-8 bytes; lines end in LF or CR LF.
//
// Coordinates are the widget's own: 0 0 is its top-left, `w` and `h` its size.
// A cursor's list names its hotspot in its header — `list cursor.text hotspot
// w/2 h/2` — the one thing a list says that is not drawing (BACKLOG U.7).
//
// **Operands** are arithmetic in the manner of CSS `calc()`: numbers, `w`, `h`,
// `@metric` (a theme metric), `$param` (a theme parameter, or one the widget
// passes — a slider's thumb position), `textw(size)` (the label's width at a
// size), `min(a, b)`, `max(a, b)`, `floor(x)`, + - * / and parentheses —
// `w-h/2-3`, `(w - h)/2`, `min(w,h)*0.26`. Spaces are allowed inside
// parentheses. Numbers are plain decimals (`-1.5`, `.25`): no exponents.
// That is the whole of it: there are no names a list can define, so a list
// is a formula, never a program (PHASE11 §6.5).
//
// **Colours** are a token name, `#rrggbb[/a]`, `rgb(r, g, b)` / `rgba(r, g, b, a)`
// in fractions, `$param` (a colour the widget passes — a traffic light's
// base), `mix(a, b, t)` (OKLCH, as theme.ini's), `shift(c, d)` (d added to
// each of r g b, clamped — Aqua's "a touch darker when pressed"), or
// `fade(c, $p)` (alpha times a parameter — a sheet's dimming as it slides
// out). The functions nest, and any colour may end in `/a` (alpha replaced):
// `mix(rgb(1, 0, 0), white, 0.5)/0.4`.
//
// **Shapes:** `rect x y w h [radius [top|bottom|all]]`, `ellipse x y w h`,
// `circle cx cy r`, `arc cx cy r from to` (radians, clockwise from 3 o'clock),
// `path x y  x y | curve x1 y1 x2 y2 x y  … [close]`; `and SHAPE` adds a subpath to
// the current shape, so one fill or stroke covers both.
//
// **Paints:** a colour; `vertical stops …` (top to bottom of the current
// shape); `linear x0 y0 x1 y1 stops …`; `radial cx cy r stops …` or `radial
// x0 y0 r0 x1 y1 r1 stops …`; `conic cx cy r stops …` (cairo mesh patches,
// PHASE11 §4.1); `stripes angle w1 c1 w2 c2`; `noise seed alpha`. `stops` is
// followed by offset/colour pairs. `dots SPACING RADIUS COLOUR` is a dot grid.
//
// **Ops:** `fill PAINT`; `stroke PAINT WIDTH [round] [dash=on,off…]`; `bevel W LIGHT SHADE`;
// `innershadow COLOUR SIZE [EXTENT]`; `glow COLOUR RADIUS [STRENGTH]`;
// `shadow COLOUR DX DY BLUR` (the shape's cast shadow — an icon's, P11.8);
// `rules across FROM EVERY PAINT WIDTH` (hairlines across the shape, FROM
// its top, EVERY apart — a pinstripe); `rules slant FROM EVERY UNTIL PAINT
// WIDTH` (45° lines rising left to right — a progress bar's candy stripe);
// `text "…"|$label X Y [left|center|right] [baseline] [bold] [upper]
// [tracking=N] [size=S] [color=C] [placeholder=C] [ghost="…"] [ghostalpha=A]
// [role=interface|chrome|readout|mono] [halo=C] [halor=R]` (halo: a glow under
// the run, R its radius — a title's, an LCD's bloom);
// `push`, `pop`, `clip`; `move dx dy`, `rotate radians`, `scale sx sy` (for
// what follows, until the `pop` of an enclosing `push`). `pi` is an operand.
// `push`/`pop` and `layer`/`endlayer` (below) nest, and every list closes
// what it opens.
//
// **States:** `when a,b op…` runs the op when the widget has any of those
// states; `unless a op…` when it has none. `normal` is the state of having
// none of the others, and may be listed with them. The states are in
// `DrawState.names`. `push`, `pop`, `layer` and `endlayer` cannot be
// conditional: their nesting must not depend on the state.

import Foundation
@_spi(Otorongo) import CoreGraphics

// MARK: - The model

public struct DrawListError: Error, Equatable, Sendable, CustomStringConvertible {
    public let line: Int
    public let message: String
    public var description: String { "line \(line): \(message)" }
}

/// A widget's state, as a set. ADE's seven states, plus the ones Jaguar's
/// controls need: `default` (the pulsing default button), `inactive` (in a
/// window that is not key), `on` and `mixed` (checkboxes, radios), and
/// `graphite` (the Graphite variant).
public struct DrawState: OptionSet, Hashable, Sendable {
    public let rawValue: UInt16
    public init(rawValue: UInt16) { self.rawValue = rawValue }
    public static let hover    = DrawState(rawValue: 1 << 0)
    public static let pressed  = DrawState(rawValue: 1 << 1)
    public static let disabled = DrawState(rawValue: 1 << 2)
    public static let focused  = DrawState(rawValue: 1 << 3)
    public static let selected = DrawState(rawValue: 1 << 4)
    public static let active   = DrawState(rawValue: 1 << 5)
    public static let `default` = DrawState(rawValue: 1 << 6)
    public static let inactive = DrawState(rawValue: 1 << 7)
    public static let on       = DrawState(rawValue: 1 << 8)
    public static let mixed    = DrawState(rawValue: 1 << 9)
    public static let graphite = DrawState(rawValue: 1 << 10)
    public static let normal: DrawState = []

    public static let names: [(name: String, state: DrawState)] = [
        ("normal", []), ("hover", .hover), ("pressed", .pressed), ("disabled", .disabled),
        ("focused", .focused), ("selected", .selected), ("active", .active), ("default", .default),
        ("inactive", .inactive), ("on", .on), ("mixed", .mixed), ("graphite", .graphite),
    ]

    public struct UnknownName: Error, Equatable, Sendable, CustomStringConvertible {
        public let name: String
        public var description: String {
            "\(name) is not a state (\(DrawState.names.map(\.name).joined(separator: " ")))"
        }
    }

    /// The states named; an unknown name is refused, so a typo never draws
    /// the normal state.
    public init<S: Sequence<String>>(names: S) throws(UnknownName) {
        var s = DrawState()
        for n in names {
            guard let v = Self.names.first(where: { $0.name == n })?.state else { throw UnknownName(name: n) }
            s.formUnion(v)
        }
        self = s
    }
}

/// The states a `when` or `unless` names: some flags, and whether `normal`
/// (no flags at all) is one of them.
struct StateMatch: Equatable, Sendable {
    var states: DrawState
    var normal: Bool

    func matches(_ s: DrawState) -> Bool { (normal && s.isEmpty) || !states.intersection(s).isEmpty }
}

enum BinaryOp: Equatable, Sendable { case add, subtract, multiply, divide }

/// An operand: arithmetic over numbers, the widget's size, metrics,
/// parameters and the label's width.
// Only the recursive cases are indirect: a plain number must not cost a heap
// allocation (icon paths hold tens of thousands of them).
enum Operand: Equatable, Sendable {
    case number(Double)
    case width, height
    case metric(String)              // a theme metric, by name
    case parameter(String)
    indirect case textWidth(Operand, TextRole)   // size, role
    indirect case negate(Operand)
    indirect case binary(Operand, BinaryOp, Operand)
    indirect case minimum(Operand, Operand)
    indirect case maximum(Operand, Operand)
    indirect case floor(Operand)      // floor(x): whole pixels (Jaguar's slider ticks)
}

/// A colour, resolved when the list runs so a theme reload reaches it.
indirect enum ColorRef: Equatable, Sendable {
    case literal(Color)
    case token(String)               // a theme colour, by name
    case parameter(String)
    case alpha(ColorRef, Double)
    case shift(ColorRef, Double)
    case fade(ColorRef, String)      // alpha times a parameter — a sheet's dimming as it slides
    case mix(ColorRef, ColorRef, Double)
}

enum Paint: Sendable {
    case solid(ColorRef)
    case vertical([(Double, ColorRef)])
    case linear(Operand, Operand, Operand, Operand, [(Double, ColorRef)])
    case radial(Operand, Operand, Operand, Operand, Operand, Operand, [(Double, ColorRef)])
    case conic(Operand, Operand, Operand, [(Double, ColorRef)])
    case stripes(Double, Operand, ColorRef, Operand, ColorRef)
    case noise(UInt32, Double)
    case dots(Operand, Operand, ColorRef)   // spacing, radius, colour — a dot grid
}

enum Shape: Equatable, Sendable {
    enum Corners: Equatable, Sendable { case all, top, bottom }
    case rect(Operand, Operand, Operand, Operand, Operand?, Corners)
    case ellipse(Operand, Operand, Operand, Operand)
    case circle(Operand, Operand, Operand)
    case arc(Operand, Operand, Operand, Operand, Operand)   // cx cy r from to (radians, clockwise)
    case path([PathSegment], closed: Bool)
}

enum PathSegment: Equatable, Sendable {
    case move(Operand, Operand)
    case line(Operand, Operand)
    case curve(Operand, Operand, Operand, Operand, Operand, Operand)
    case arc(Operand, Operand, Operand, Operand, Operand)   // cx cy r from to: a line to its start, then the arc
}

enum TextAlign: Equatable, Sendable { case left, center, right }
enum RuleKind: Equatable, Sendable { case across, slant }

/// What a `text` op draws: the widget's label, or a string of its own.
enum TextContent: Equatable, Sendable { case label, literal(String) }
/// A text op's ghost: a faint run under the text (an LCD's unlit segments).
enum Ghost: Equatable, Sendable {
    case eights                      // the text with every digit an 8
    case literal(String)
}

struct TextOp: Sendable {
    var content: TextContent
    var x: Operand, y: Operand
    var align = TextAlign.left
    var baseline = false
    var bold = false, upper = false
    var tracking = 0.0
    var size: Operand?
    var color = ColorRef.token("bodyText")
    var placeholder: ColorRef?
    var ghost: Ghost?
    var ghostAlpha = 0.13
    var role = TextRole.interface
    var halo: ColorRef?              // a blurred glow under the run (P11.9)
    var haloRadius: Operand = .number(6)
}

enum Op: Sendable {
    case shape(Shape)
    case andShape(Shape)             // one more subpath in the current shape
    case fill(Paint)
    case stroke(Paint, Operand, round: Bool, dash: [Double])
    case bevel(Operand, ColorRef, ColorRef)
    case innerShadow(ColorRef, Operand, Operand?)
    case glow(ColorRef, Operand, Operand)
    case shadow(ColorRef, Operand, Operand, Operand)   // colour dx dy blur
    case rules(RuleKind, Operand, Operand, Operand?, Paint, Operand)
    case text(TextOp)
    case push, pop, clip
    case move(Operand, Operand)      // translate what follows
    case rotate(Operand)             // radians, clockwise
    case scale(Operand, Operand)
}

struct Step: Sendable {
    let line: Int
    let when: StateMatch?     // any of these
    let unless: StateMatch?   // none of these
    let op: Op
    /// `fill … evenodd` / `clip evenodd`: the even-odd rule instead of nonzero.
    var evenOdd = false
    /// `layer`, `endlayer` and `blend` are carried here rather than as `Op`
    /// cases, so code that switches over every op is unaffected. When set,
    /// `op` is a placeholder (`.push`) and is not run.
    var group: Group? = nil

    func runs(in state: DrawState) -> Bool {
        if let w = when, !w.matches(state) { return false }
        if let u = unless, u.matches(state) { return false }
        return true
    }
}

/// Compositing groups:
///
///   layer [shadow COLOUR DX DY BLUR]   begin a transparency layer; what is
///                                      drawn until `endlayer` composites as
///                                      one, casting one shadow (offset in
///                                      widget space, y down)
///   endlayer
///   blend MODE                         normal sourceatop sourcein sourceout
///                                      destinationover multiply screen
///                                      overlay darken lighten plusLighter
///                                      copy clear; until the enclosing `pop`
enum Group: Sendable {
    case layer(shadow: (color: ColorRef, dx: Operand, dy: Operand, blur: Operand)?)
    case endLayer
    case blend(CGBlendMode)

    static let blendModes: [(name: String, mode: CGBlendMode)] = [
        ("normal", .normal), ("sourceatop", .sourceAtop), ("sourcein", .sourceIn), ("sourceout", .sourceOut),
        ("destinationover", .destinationOver), ("multiply", .multiply), ("screen", .screen),
        ("overlay", .overlay), ("darken", .darken), ("lighten", .lighten), ("plusLighter", .plusLighter),
        ("copy", .copy), ("clear", .clear),
    ]
}

public struct DrawList: Sendable {
    public let name: String
    let steps: [Step]
    /// A cursor's hotspot (BACKLOG U.7), from `list cursor.text hotspot w/2 h/2`:
    /// the point of the drawing that IS the pointer's position, in the list's
    /// own coordinates. With the drawing, so a theme that draws its arrow
    /// differently says where its tip is. The cursor code (Phase 2) reads it;
    /// its metrics are checked against the theme with the rest.
    var hotspot: (x: Operand, y: Operand)? = nil
}

/// A parsed draw-list file.
public struct DrawListFile: Sendable {
    public private(set) var lists: [String: DrawList]

    /// Parse a file's bytes (UTF-8; LF or CR LF line ends).
    public init(parsing bytes: [UInt8]) throws(DrawListError) {
        lists = try DrawListParser.parse(bytes)
    }
    public init(parsing text: String) throws(DrawListError) {
        try self.init(parsing: Array(text.utf8))
    }
    init(lists: [String: DrawList]) { self.lists = lists }

    public subscript(_ name: String) -> DrawList? { lists[name] }

    /// These lists, with `other`'s replacing any of the same name.
    public func merging(_ other: DrawListFile) -> DrawListFile {
        DrawListFile(lists: lists.merging(other.lists) { _, new in new })
    }
}

// MARK: - Parsing

enum DrawListParser {
    /// Split a line into words, keeping `"quoted strings"` and `(…)` groups
    /// whole, and dropping a trailing `# comment`.
    static func words(_ line: ArraySlice<UInt8>) -> [String] {
        // Over UTF-8 bytes: every character the syntax cares about is ASCII,
        // and walking grapheme clusters made a theme of large icons slow to
        // load (PHASE1 P1.19). Quoted text may hold any UTF-8; it is copied
        // through as bytes.
        var out: [String] = []
        var cur: [UInt8] = []
        var depth = 0
        var quote = false
        func flush() { if !cur.isEmpty { out.append(String(decoding: cur, as: UTF8.self)); cur.removeAll(keepingCapacity: true) } }
        for b in line {
            if quote {
                cur.append(b)
                if b == UInt8(ascii: "\"") { quote = false }
                continue
            }
            switch b {
            case UInt8(ascii: "\""): quote = true; cur.append(b)
            case UInt8(ascii: "("): depth += 1; cur.append(b)
            case UInt8(ascii: ")"): depth -= 1; cur.append(b)
            case UInt8(ascii: " "), UInt8(ascii: "\t"):
                if depth > 0 { cur.append(b) } else { flush() }
            default: cur.append(b)
            }
        }
        flush()
        // A comment is a word that begins with '#' and is not a colour.
        if let i = out.firstIndex(where: { $0.utf8.first == UInt8(ascii: "#") && !isHexColor($0) }) {
            out.removeSubrange(i...)
        }
        return out
    }

    static func isHexColor(_ s: String) -> Bool {
        let b = Array(s.utf8)[...]
        guard b.first == UInt8(ascii: "#") else { return false }
        let body = b.dropFirst()
        return ColorMath.hex6(body[..<(body.firstIndex(of: UInt8(ascii: "/")) ?? body.endIndex)]) != nil
    }

    /// Whether `word`'s parentheses, outside its quotes, fail to balance.
    static func unbalanced(_ word: String) -> Bool {
        var depth = 0, quote = false
        for b in word.utf8 {
            if b == UInt8(ascii: "\"") { quote.toggle() }
            else if !quote {
                if b == UInt8(ascii: "(") { depth += 1 } else if b == UInt8(ascii: ")") { depth -= 1 }
            }
        }
        return depth != 0
    }

    /// The lines of `bytes`, numbered from 1, without their LF or CR LF.
    static func lines(_ bytes: [UInt8]) -> [ArraySlice<UInt8>] {
        bytes.split(separator: 0x0A, omittingEmptySubsequences: false).map { l in
            l.last == 0x0D ? l.dropLast() : l
        }
    }

    enum Frame { case push, layer }

    static func parse(_ bytes: [UInt8]) throws(DrawListError) -> [String: DrawList] {
        var lists: [String: DrawList] = [:]
        var current: (name: String, line: Int, steps: [Step], hotspot: (x: Operand, y: Operand)?)?
        var frames: [(Frame, line: Int)] = []
        for (i, raw) in lines(bytes).enumerated() {
            let n = i + 1
            var w = words(raw)
            if w.isEmpty { continue }
            // words() keeps a (…) group whole, so an unclosed one has swallowed
            // the rest of the line — say that, not whatever it looks like now.
            if let open = w.first(where: unbalanced) {
                throw DrawListError(line: n, message: "\(open): a ( is not closed")
            }
            if w[0] == "list" {
                if let c = current { throw DrawListError(line: n, message: "list inside list \(c.name) (missing end?)") }
                guard w.count == 2 || (w.count == 5 && w[2] == "hotspot") else {
                    throw DrawListError(line: n, message: "want: list <name> [hotspot <x> <y>]")
                }
                guard lists[w[1]] == nil else { throw DrawListError(line: n, message: "a second list called \(w[1])") }
                let hot = w.count == 5 ? (x: try operand(w[3], line: n), y: try operand(w[4], line: n)) : nil
                current = (w[1], n, [], hot)
                continue
            }
            if w[0] == "end" {
                guard let c = current else { throw DrawListError(line: n, message: "end with no list") }
                if let open = frames.last {
                    throw DrawListError(line: n, message: "list \(c.name) ends with the \(open.0 == .push ? "push" : "layer") of line \(open.line) still open")
                }
                lists[c.name] = DrawList(name: c.name, steps: c.steps, hotspot: c.hotspot)
                current = nil
                continue
            }
            guard current != nil else { throw DrawListError(line: n, message: "\(w[0]) outside a list") }
            var when: StateMatch?, unless: StateMatch?
            if w[0] == "when" || w[0] == "unless" {
                guard w.count >= 3 else { throw DrawListError(line: n, message: "\(w[0]) wants states and an op") }
                let st = try states(w[1], line: n)
                if w[0] == "when" { when = st } else { unless = st }
                let cond = w[0]
                w.removeFirst(2)
                if ["push", "pop", "layer", "endlayer"].contains(w[0]) {
                    throw DrawListError(line: n, message: "\(cond) \(w[0]): \(w[0]) cannot depend on the state")
                }
            }
            // push/pop and layer/endlayer nest.
            switch w[0] {
            case "push": frames.append((.push, n))
            case "layer": frames.append((.layer, n))
            case "pop", "endlayer":
                let want: Frame = w[0] == "pop" ? .push : .layer
                guard let top = frames.last else { throw DrawListError(line: n, message: "\(w[0]) with nothing open") }
                guard top.0 == want else {
                    throw DrawListError(line: n, message: "\(w[0]) inside the \(top.0 == .push ? "push" : "layer") of line \(top.line)")
                }
                frames.removeLast()
            default: break
            }
            // A trailing `evenodd` on fill or clip picks the even-odd rule.
            var evenOdd = false
            if (w[0] == "fill" || w[0] == "clip"), w.count >= 2, w.last == "evenodd" {
                evenOdd = true
                w.removeLast()
            }
            if let g = try group(w, line: n) {
                current!.steps.append(Step(line: n, when: when, unless: unless, op: .push, group: g))
                continue
            }
            let op = try parseOp(w, line: n)
            current!.steps.append(Step(line: n, when: when, unless: unless, op: op, evenOdd: evenOdd))
        }
        if let c = current { throw DrawListError(line: c.line, message: "list \(c.name) has no end") }
        return lists
    }

    /// `layer …`, `endlayer`, `blend MODE`; nil for any other op.
    static func group(_ w: [String], line: Int) throws(DrawListError) -> Group? {
        switch w[0] {
        case "endlayer":
            guard w.count == 1 else { throw DrawListError(line: line, message: "endlayer takes nothing") }
            return .endLayer
        case "layer":
            if w.count == 1 { return .layer(shadow: nil) }
            guard w.count == 6, w[1] == "shadow" else {
                throw DrawListError(line: line, message: "want: layer [shadow COLOUR DX DY BLUR]")
            }
            return .layer(shadow: (try color(w[2], line: line), try operand(w[3], line: line),
                                   try operand(w[4], line: line), try operand(w[5], line: line)))
        case "blend":
            guard w.count == 2, let m = Group.blendModes.first(where: { $0.name == w[1] })?.mode else {
                throw DrawListError(line: line, message: "want: blend \(Group.blendModes.map(\.name).joined(separator: "|"))")
            }
            return .blend(m)
        default: return nil
        }
    }

    static func states(_ s: String, line: Int) throws(DrawListError) -> StateMatch {
        var out = StateMatch(states: [], normal: false)
        for name in s.split(separator: ",") {
            if name == "normal" { out.normal = true; continue }
            do throws(DrawState.UnknownName) { out.states.formUnion(try DrawState(names: [String(name)])) }
            catch { throw DrawListError(line: line, message: error.description) }
        }
        return out
    }

    // MARK: operands

    static func isPlainNumberByte(_ b: UInt8) -> Bool {
        Syntax.isDigit(b) || b == UInt8(ascii: ".") || b == UInt8(ascii: "-")
    }

    /// `calc()`-style arithmetic, recursive descent: + - bind looser than * /,
    /// both left to right — the order Swift evaluates the same expression in,
    /// which is what lets a list reproduce a Swift recipe to the bit.
    static func operand(_ s: String, line: Int) throws(DrawListError) -> Operand {
        // Most operands are plain numbers (icon paths are thousands of them):
        // read those directly instead of through the expression grammar.
        if let d = PlainNumber.parse(s.utf8) { return .number(d) }
        // svg2dl writes coordinates as fractions of the rect, `w*0.25` and
        // `h*0.5`: read those directly too.
        let u = Array(s.utf8)
        if u.count > 2, (u[0] == UInt8(ascii: "w") || u[0] == UInt8(ascii: "h")), u[1] == UInt8(ascii: "*"),
           let d = PlainNumber.parse(u[2...]) {
            return .binary(u[0] == UInt8(ascii: "w") ? .width : .height, .multiply, .number(d))
        }
        var p = ExprParser(bytes: u, line: line, source: s)
        let e = try p.expression()
        guard p.peek() == nil else { throw p.fail("unexpected \(Syntax.string(u[p.i...]))") }
        return e
    }

    /// Over the operand's bytes, with ASCII character classes; spaces and
    /// tabs between tokens are skipped.
    struct ExprParser {
        let b: [UInt8]
        var i = 0
        let line: Int
        let source: String
        init(bytes: [UInt8], line: Int, source: String) { self.b = bytes; self.line = line; self.source = source }

        func fail(_ why: String) -> DrawListError {
            DrawListError(line: line, message: "\(source): \(why)")
        }
        /// The next byte that is not a space, or nil at the end.
        mutating func peek() -> UInt8? {
            while i < b.count, Syntax.isSpace(b[i]) { i += 1 }
            return i < b.count ? b[i] : nil
        }
        mutating func eat(_ c: Character) -> Bool {
            guard peek() == c.asciiValue else { return false }
            i += 1
            return true
        }

        mutating func expression() throws(DrawListError) -> Operand {
            var l = try term()
            while true {
                if eat("+") { l = .binary(l, .add, try term()) }
                else if eat("-") { l = .binary(l, .subtract, try term()) }
                else { return l }
            }
        }
        mutating func term() throws(DrawListError) -> Operand {
            var l = try factor()
            while true {
                if eat("*") { l = .binary(l, .multiply, try factor()) }
                else if eat("/") { l = .binary(l, .divide, try factor()) }
                else { return l }
            }
        }
        mutating func factor() throws(DrawListError) -> Operand {
            guard let c = peek() else { throw fail("an operand is missing") }
            if eat("-") { return .negate(try factor()) }
            if eat("(") {
                let e = try expression()
                guard eat(")") else { throw fail("a ( is not closed") }
                return e
            }
            if Syntax.isDigit(c) || c == UInt8(ascii: ".") {
                let start = i
                while i < b.count, Syntax.isDigit(b[i]) || b[i] == UInt8(ascii: ".") { i += 1 }
                guard let v = PlainNumber.parse(b[start..<i]) else { throw fail("\(Syntax.string(b[start..<i])) is not a number") }
                return .number(v)
            }
            if c == UInt8(ascii: "@") || c == UInt8(ascii: "$") {
                i += 1
                let name = identifier(dotted: c == UInt8(ascii: "@"))   // @finder.rowHeight
                guard !name.isEmpty else { throw fail("\(Character(Unicode.Scalar(c))) wants a name") }
                if c == UInt8(ascii: "$") { return .parameter(name) }
                // Checked against the theme when the theme is loaded.
                return .metric(name)
            }
            let name = identifier()
            switch name {
            case "w": return .width
            case "h": return .height
            case "pi": return .number(Double.pi)
            case "min", "max", "textw", "floor":
                guard eat("(") else { throw fail("\(name) wants (…)") }
                let a = try expression()
                if name == "floor" {
                    guard eat(")") else { throw fail("want floor(x)") }
                    return .floor(a)
                }
                if name == "textw" {
                    // textw(size) or textw(size, role): the label's width at
                    // that size in the role's regular face (no tracking, case
                    // as given).
                    var role = TextRole.interface
                    if eat(",") {
                        _ = peek()
                        let rn = identifier()
                        guard let r = TextRole(rawValue: rn) else {
                            throw fail("\(rn) is not a role (interface chrome readout mono)")
                        }
                        role = r
                    }
                    guard eat(")") else { throw fail("want textw(size) or textw(size, role)") }
                    return .textWidth(a, role)
                }
                guard eat(",") else { throw fail("\(name) wants two operands") }
                let b = try expression()
                guard eat(")") else { throw fail("\(name) wants two operands") }
                return name == "min" ? .minimum(a, b) : .maximum(a, b)
            case "": throw fail("\(Character(Unicode.Scalar(c))) is not an operand (a number, w, h, @metric, $parameter, textw, min, max or floor)")
            default: throw fail("\(name) is not an operand (a number, w, h, @metric, $parameter, textw, min, max or floor)")
            }
        }
        mutating func identifier(dotted: Bool = false) -> String {
            let start = i
            while i < b.count, Syntax.isLetter(b[i]) || Syntax.isDigit(b[i]) || b[i] == UInt8(ascii: "_")
                || (dotted && b[i] == UInt8(ascii: ".")) { i += 1 }
            return Syntax.string(b[start..<i])
        }
    }

    // MARK: colours

    static func color(_ s: String, line: Int) throws(DrawListError) -> ColorRef {
        try color(Array(s.utf8)[...], line: line)
    }

    static func color(_ v: ArraySlice<UInt8>, line: Int) throws(DrawListError) -> ColorRef {
        let s = Syntax.string(v)
        func fail(_ m: String) -> DrawListError { DrawListError(line: line, message: m) }
        // `#rrggbb/a` is one literal.
        if v.first == UInt8(ascii: "#") {
            guard let c = Color.parse(v, lookup: { _ in nil }) else { throw fail("\(s) is not a colour") }
            return .literal(c)
        }
        // Any other colour may end in /alpha.
        if let slash = Syntax.topLevelSlash(v) {
            guard let a = PlainNumber.parse(v[(slash + 1)...]), a >= 0, a <= 1 else {
                throw fail("\(s): the alpha after / wants 0…1")
            }
            return .alpha(try color(v[..<slash], line: line), a)
        }
        if let args = Syntax.call("mix", v) {
            guard args.count == 3, let t = PlainNumber.parse(args[2]), t >= 0, t <= 1 else {
                throw fail("\(s): want mix(colour, colour, 0…1)")
            }
            return .mix(try color(args[0], line: line), try color(args[1], line: line), t)
        }
        if let args = Syntax.call("shift", v) {
            guard args.count == 2, let d = PlainNumber.parse(args[1]), d >= -1, d <= 1 else {
                throw fail("\(s): want shift(colour, -1…1)")
            }
            return .shift(try color(args[0], line: line), d)
        }
        let rgba = Syntax.call("rgba", v)
        if let args = Syntax.call("rgb", v) ?? rgba {
            var f: [Double] = []
            for a in args { if let d = PlainNumber.parse(a), d >= 0, d <= 1 { f.append(d) } }
            guard f.count == args.count, f.count == (rgba != nil ? 4 : 3) else {
                throw fail("\(s): want rgb(r, g, b) or rgba(r, g, b, a), each 0…1")
            }
            return .literal(Color(f[0], f[1], f[2], f.count == 4 ? f[3] : 1))
        }
        if let args = Syntax.call("fade", v) {
            guard args.count == 2, args[1].first == UInt8(ascii: "$"), args[1].count > 1 else {
                throw fail("\(s): want fade(colour, $parameter)")
            }
            return .fade(try color(args[0], line: line), Syntax.string(args[1].dropFirst()))
        }
        if v.first == UInt8(ascii: "$"), v.count > 1 {
            return .parameter(Syntax.string(v.dropFirst()))
        }
        if let f = v.first, Syntax.isLetter(f),
           v.allSatisfy({ Syntax.isLetter($0) || Syntax.isDigit($0) || $0 == UInt8(ascii: ".") }) {
            // A token name; the theme loader refuses one the theme does not define.
            return .token(s)
        }
        throw fail("\(s) is not a colour token")
    }

    static func stops(_ w: ArraySlice<String>, line: Int) throws(DrawListError) -> [(Double, ColorRef)] {
        guard w.first == "stops" else { throw DrawListError(line: line, message: "want: stops <offset> <colour> …") }
        let pairs = Array(w.dropFirst())
        guard pairs.count >= 4, pairs.count % 2 == 0 else {
            throw DrawListError(line: line, message: "stops wants at least two offset/colour pairs")
        }
        var out: [(Double, ColorRef)] = []
        for i in stride(from: 0, to: pairs.count, by: 2) {
            guard let off = PlainNumber.parse(pairs[i]), off >= 0, off <= 1 else {
                throw DrawListError(line: line, message: "\(pairs[i]) is not a stop offset (0…1)")
            }
            out.append((off, try color(pairs[i + 1], line: line)))
        }
        return out
    }

    // MARK: paints

    /// A paint at the head of `w`, and how many words it took. A gradient's
    /// stops run to the end of `w`, so a caller with words after a paint hands
    /// over only the paint's.
    static func paint(_ w: ArraySlice<String>, line: Int) throws(DrawListError) -> (Paint, Int) {
        guard let head = w.first else { throw DrawListError(line: line, message: "want a paint") }
        let a = Array(w)
        func need(_ k: Int) throws(DrawListError) { if a.count < k { throw DrawListError(line: line, message: "\(head) wants \(k - 1) arguments") } }
        func o(_ i: Int) throws(DrawListError) -> Operand { try operand(a[i], line: line) }
        let stopsAt = a.firstIndex(of: "stops")
        switch head {
        case "vertical":
            guard stopsAt == 1 else { throw DrawListError(line: line, message: "want: vertical stops …") }
            return (.vertical(try stops(w.dropFirst(1), line: line)), a.count)
        case "linear":
            guard stopsAt == 5 else { throw DrawListError(line: line, message: "want: linear x0 y0 x1 y1 stops …") }
            let st = try stops(w.dropFirst(5), line: line)
            return (.linear(try o(1), try o(2), try o(3), try o(4), st), a.count)
        case "radial":
            if stopsAt == 4 {
                let st = try stops(w.dropFirst(4), line: line)
                let cx = try o(1), cy = try o(2)
                return (.radial(cx, cy, .number(0), cx, cy, try o(3), st), a.count)
            }
            guard stopsAt == 7 else { throw DrawListError(line: line, message: "want: radial cx cy r stops … or radial x0 y0 r0 x1 y1 r1 stops …") }
            return (.radial(try o(1), try o(2), try o(3), try o(4), try o(5), try o(6),
                            try stops(w.dropFirst(7), line: line)), a.count)
        case "conic":
            guard stopsAt == 4 else { throw DrawListError(line: line, message: "want: conic cx cy r stops …") }
            let st = try stops(w.dropFirst(4), line: line)
            return (.conic(try o(1), try o(2), try o(3), st), a.count)
        case "stripes":
            try need(6)
            guard let ang = PlainNumber.parse(a[1]) else { throw DrawListError(line: line, message: "stripes wants an angle in degrees") }
            return (.stripes(ang, try o(2), try color(a[3], line: line), try o(4), try color(a[5], line: line)), 6)
        case "dots":
            try need(4)
            return (.dots(try o(1), try o(2), try color(a[3], line: line)), 4)
        case "noise":
            try need(3)
            guard let seed = UInt32(a[1]), let al = PlainNumber.parse(a[2]), al >= 0, al <= 1 else {
                throw DrawListError(line: line, message: "noise wants a seed and an alpha 0…1")
            }
            return (.noise(seed, al), 3)
        default:
            return (.solid(try color(head, line: line)), 1)
        }
    }

    // MARK: ops

    static func parseOp(_ w: [String], line: Int) throws(DrawListError) -> Op {
        if w[0] == "and" {
            guard w.count >= 2, case .shape(let sh) = try parseOp(Array(w.dropFirst()), line: line) else {
                throw DrawListError(line: line, message: "and wants a shape (rect ellipse circle path)")
            }
            return .andShape(sh)
        }
        let name = w[0]
        let args = Array(w.dropFirst())
        func o(_ i: Int) throws(DrawListError) -> Operand { try operand(args[i], line: line) }
        switch name {
        case "rect":
            guard args.count >= 4, args.count <= 6 else { throw DrawListError(line: line, message: "want: rect x y w h [radius [top|bottom]]") }
            var corners = Shape.Corners.all
            if args.count == 6 {
                switch args[5] {
                case "top": corners = .top
                case "bottom": corners = .bottom
                case "all": corners = .all
                default: throw DrawListError(line: line, message: "\(args[5]) is not top, bottom or all")
                }
            }
            return .shape(.rect(try o(0), try o(1), try o(2), try o(3), args.count >= 5 ? try o(4) : nil, corners))
        case "ellipse":
            guard args.count == 4 else { throw DrawListError(line: line, message: "want: ellipse x y w h") }
            return .shape(.ellipse(try o(0), try o(1), try o(2), try o(3)))
        case "circle":
            guard args.count == 3 else { throw DrawListError(line: line, message: "want: circle cx cy r") }
            return .shape(.circle(try o(0), try o(1), try o(2)))
        case "arc":
            guard args.count == 5 else { throw DrawListError(line: line, message: "want: arc cx cy r from to") }
            return .shape(.arc(try o(0), try o(1), try o(2), try o(3), try o(4)))
        case "path":
            let closed = args.last == "close"
            let a = closed ? Array(args.dropLast()) : args
            let usage = "want: path x y, then x y, curve x1 y1 x2 y2 x y or arc cx cy r from to …, [close]"
            func p(_ k: Int) throws(DrawListError) -> Operand { try operand(a[k], line: line) }
            var segs: [PathSegment] = [], i = 0
            while i < a.count {
                if a[i] == "arc" {
                    guard i + 6 <= a.count else { throw DrawListError(line: line, message: usage) }
                    segs.append(.arc(try p(i + 1), try p(i + 2), try p(i + 3), try p(i + 4), try p(i + 5))); i += 6
                } else if a[i] == "curve" {
                    guard !segs.isEmpty, i + 7 <= a.count else {
                        throw DrawListError(line: line, message: usage)
                    }
                    segs.append(.curve(try p(i + 1), try p(i + 2), try p(i + 3), try p(i + 4), try p(i + 5), try p(i + 6))); i += 7
                } else {
                    guard i + 1 < a.count else { throw DrawListError(line: line, message: usage) }
                    let x = try p(i), y = try p(i + 1)
                    segs.append(segs.isEmpty ? .move(x, y) : .line(x, y)); i += 2
                }
            }
            guard segs.count >= 2 || segs.contains(where: { if case .arc = $0 { return true }; return false })
            else { throw DrawListError(line: line, message: usage) }
            return .shape(.path(segs, closed: closed))
        case "fill":
            let (p, used) = try paint(args[...], line: line)
            guard used == args.count else { throw DrawListError(line: line, message: "fill: unexpected \(args[used...].joined(separator: " "))") }
            return .fill(p)
        case "stroke":
            var a = args, round = false, dash: [Double] = []
            while let last = a.last, last == "round" || last.hasPrefix("dash=") {
                if last == "round" { round = true } else {
                    let fields = last.dropFirst(5).split(separator: ",", omittingEmptySubsequences: false)
                    var d: [Double] = []
                    for f in fields { if let v = PlainNumber.parse(f), v >= 0 { d.append(v) } }
                    guard !d.isEmpty, d.count == fields.count, d.contains(where: { $0 > 0 }) else {
                        throw DrawListError(line: line, message: "\(last): want dash=on,off,… in pixels")
                    }
                    dash = d
                }
                a.removeLast()
            }
            guard a.count >= 2 else { throw DrawListError(line: line, message: "want: stroke <paint> <width> [round] [dash=on,off]") }
            let (p, used) = try paint(a.dropLast(), line: line)
            guard used == a.count - 1 else { throw DrawListError(line: line, message: "stroke: unexpected arguments") }
            return .stroke(p, try operand(a.last!, line: line), round: round, dash: dash)
        case "bevel":
            guard args.count == 3 else { throw DrawListError(line: line, message: "want: bevel <width> <light> <shade>") }
            return .bevel(try o(0), try color(args[1], line: line), try color(args[2], line: line))
        case "innershadow":
            guard args.count == 2 || args.count == 3 else { throw DrawListError(line: line, message: "want: innershadow <colour> <size> [extent]") }
            return .innerShadow(try color(args[0], line: line), try o(1), args.count == 3 ? try o(2) : nil)
        case "glow":
            guard args.count == 2 || args.count == 3 else { throw DrawListError(line: line, message: "want: glow <colour> <radius> [strength]") }
            let strength = args.count == 3 ? try o(2) : .number(1)
            // A literal strength is checked here; a computed one is clamped
            // to 0…4 when the list runs.
            if case .number(let s) = strength, s < 0 || s > 4 {
                throw DrawListError(line: line, message: "glow strength wants 0…4")
            }
            return .glow(try color(args[0], line: line), try o(1), strength)
        case "shadow":
            guard args.count == 4 else { throw DrawListError(line: line, message: "want: shadow <colour> <dx> <dy> <blur>") }
            return .shadow(try color(args[0], line: line), try o(1), try o(2), try o(3))
        case "rules":
            guard let kind = args.first, kind == "across" || kind == "slant" else {
                throw DrawListError(line: line, message: "want: rules across FROM EVERY PAINT WIDTH, or rules slant FROM EVERY UNTIL PAINT WIDTH")
            }
            let fixed = kind == "across" ? 3 : 4       // kind + operands before the paint
            guard args.count >= fixed + 2 else { throw DrawListError(line: line, message: "rules \(kind) wants a paint and a width") }
            let (p, used) = try paint(args[fixed..<(args.count - 1)], line: line)
            guard fixed + used == args.count - 1 else { throw DrawListError(line: line, message: "rules: unexpected arguments") }
            return .rules(kind == "across" ? .across : .slant, try o(1), try o(2),
                          kind == "slant" ? try o(3) : nil, p, try operand(args.last!, line: line))
        case "text":
            return .text(try text(args, line: line))
        case "move":
            guard args.count == 2 else { throw DrawListError(line: line, message: "want: move dx dy") }
            return .move(try o(0), try o(1))
        case "rotate":
            guard args.count == 1 else { throw DrawListError(line: line, message: "want: rotate radians") }
            return .rotate(try o(0))
        case "scale":
            guard args.count == 2 else { throw DrawListError(line: line, message: "want: scale sx sy") }
            return .scale(try o(0), try o(1))
        case "push": return .push
        case "pop": return .pop
        case "clip": return .clip
        default:
            throw DrawListError(line: line, message: "\(name) is not an op (rect ellipse circle arc path fill stroke bevel innershadow glow shadow rules text push pop clip move rotate scale layer endlayer blend)")
        }
    }

    static func quoted(_ s: String) -> String? {
        let u = s.utf8
        guard u.count >= 2, u.first == UInt8(ascii: "\""), u.last == UInt8(ascii: "\"") else { return nil }
        return String(decoding: u.dropFirst().dropLast(), as: UTF8.self)
    }

    static func text(_ args: [String], line: Int) throws(DrawListError) -> TextOp {
        func fail(_ m: String) -> DrawListError { DrawListError(line: line, message: m) }
        guard args.count >= 3 else { throw fail("want: text <\"string\"|$label> x y [options]") }
        let content: TextContent
        if let q = quoted(args[0]) { content = .literal(q) }
        else if args[0] == "$label" { content = .label }
        else { throw fail("text wants a \"quoted string\" or $label") }
        var t = TextOp(content: content, x: try operand(args[1], line: line), y: try operand(args[2], line: line))
        for opt in args.dropFirst(3) {
            switch opt {
            case "left": t.align = .left
            case "center": t.align = .center
            case "right": t.align = .right
            case "baseline": t.baseline = true
            case "bold": t.bold = true
            case "upper": t.upper = true
            default:
                guard let eq = opt.firstIndex(of: "=") else { throw fail("\(opt) is not a text option") }
                let k = String(opt[..<eq]), v = String(opt[opt.index(after: eq)...])
                switch k {
                case "tracking":
                    guard let n = PlainNumber.parse(v) else { throw fail("tracking wants a number") }
                    t.tracking = n
                case "size": t.size = try operand(v, line: line)
                case "color": t.color = try color(v, line: line)
                case "placeholder": t.placeholder = try color(v, line: line)
                case "ghost":
                    if v == "eights" { t.ghost = .eights; break }
                    guard let q = quoted(v) else { throw fail("ghost wants a \"quoted string\" or eights") }
                    t.ghost = .literal(q)
                case "ghostalpha":
                    guard let a = PlainNumber.parse(v), a >= 0, a <= 1 else { throw fail("ghostalpha wants 0…1") }
                    t.ghostAlpha = a
                case "halo": t.halo = try color(v, line: line)
                case "halor": t.haloRadius = try operand(v, line: line)
                case "role":
                    guard let r = TextRole(rawValue: v) else { throw fail("\(v) is not a role (interface chrome readout mono)") }
                    t.role = r
                default: throw fail("\(k) is not a text option")
                }
            }
        }
        return t
    }
}
