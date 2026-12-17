// SPDX-License-Identifier: BSD-2-Clause
//
// The Terminal Inspector (Show Info, ⌘I): a panel with a pop-up choosing a
// pane and the pane's lines below (PHASE5 carry-over, PHASE6 S5). It is
// composed from verified controls (`refcheck/terminal-inspector-composed.md`);
// the gallery has no picture of it. It follows the window in front, and
// changes only what the engine can change: the history's length, the clearing
// of it and the window's size in columns and rows. Everything else is shown;
// what is not built is shown dimmed.

@_spi(Otorongo) import AppKit
import Foundation
import TerminalEngine

@MainActor
private final class FlippedPane: NSView {
    override var isFlipped: Bool { true }
}

@MainActor
@Responder
public final class TerminalInspector: NSWindowController {
    public static let size = NSSize(width: 360, height: 300)

    public private(set) var inspected: TerminalWindowController?
    public private(set) var pane = InspectorPane.shell
    public private(set) var popUp: NSPopUpButton!
    public private(set) var content: NSView!
    /// The pane's labels and values, in order, and its editable fields by name.
    public private(set) var labels: [NSTextField] = []
    public private(set) var fields: [String: NSTextField] = [:]
    public private(set) var buttons: [String: NSButton] = [:]
    private var observers: [any NSObjectProtocol] = []

    public init() {
        let panel = NSPanel(contentRect: NSRect(origin: .zero, size: Self.size),
                            styleMask: [.titled, .closable, .utilityWindow], backing: .buffered, defer: false)
        panel.title = "Terminal Inspector"
        panel.isFloatingPanel = true
        panel.hidesOnDeactivate = false
        super.init(window: panel)
        let root = FlippedPane(frame: NSRect(origin: .zero, size: Self.size))
        panel.contentView = root
        let pop = NSPopUpButton(frame: NSRect(x: 100, y: 14, width: 160, height: 22), pullsDown: false)
        pop.addItems(withTitles: InspectorPane.allCases.map(\.title))
        pop.target = self
        pop.action = Selector("paneChanged:")
        root.addSubview(pop)
        popUp = pop
        let area = FlippedPane(frame: NSRect(x: 0, y: 48, width: Self.size.width, height: Self.size.height - 48))
        root.addSubview(area)
        content = area
        let center = NotificationCenter.default
        for name in [NSWindow.didBecomeMainNotification, NSWindow.didResizeNotification] {
            observers.append(center.addObserver(forName: name, object: nil, queue: nil) { [weak self] n in
                let window = n.object as? NSWindow
                MainActor.assumeIsolated { self?.windowEvent(window) }
            })
        }
        rebuild()
    }
    public required init?(coder: NSCoder) { fatalError("not coded") }

    private func windowEvent(_ window: NSWindow?) {
        guard let window else { return }
        if let c = window.delegate as? TerminalWindowController {
            if c !== inspected { inspected = c }
            rebuild()
        }
    }

    /// Show the inspector for `controller` (nil: no window to inspect).
    public func inspect(_ controller: TerminalWindowController?) {
        inspected = controller
        rebuild()
    }

    public func select(_ p: InspectorPane) {
        pane = p
        popUp.selectItem(at: p.rawValue)
        rebuild()
    }

    @IBAction public func paneChanged(_ sender: Any?) {
        guard let p = InspectorPane(rawValue: popUp.indexOfSelectedItem) else { return }
        pane = p
        rebuild()
    }

    /// The Buffer pane's field: how many lines of history to keep.
    @IBAction public func applyBuffer(_ sender: Any?) {
        guard let c = inspected, let field = fields["scrollback"] else { return }
        let n = TerminalPreferences.clamp(Int(field.stringValue.trimmingCharacters(in: .whitespaces)),
                                          TerminalPreferences.scrollbackRange, c.session.scrollbackLimit)
        c.session.scrollbackLimit = n
        rebuild()
    }

    @IBAction public func clearBuffer(_ sender: Any?) {
        inspected?.session.clearScrollback()
        rebuild()
    }

    /// The Window pane's fields: the window's size in columns and rows.
    @IBAction public func applySize(_ sender: Any?) {
        guard let c = inspected else { return }
        let s = c.session.screen
        let cols = TerminalPreferences.clamp(Int(fields["columns"]?.stringValue.trimmingCharacters(in: .whitespaces) ?? ""),
                                             TerminalPreferences.columnRange, s.cols)
        let rows = TerminalPreferences.clamp(Int(fields["rows"]?.stringValue.trimmingCharacters(in: .whitespaces) ?? ""),
                                             TerminalPreferences.rowRange, s.rows)
        c.setSize(columns: cols, rows: rows)
        rebuild()
    }

    /// The facts the pane is made from, now.
    public var facts: InspectorFacts { inspected?.inspectorFacts() ?? InspectorFacts() }

    // MARK: Building a pane

    private func rebuild() {
        for v in content.subviews { v.removeFromSuperview() }
        labels = []; fields = [:]; buttons = [:]
        guard inspected != nil else {
            addLabel("No Terminal window to inspect.", x: 20, y: 20, width: 320, dim: true)
            return
        }
        var y: CGFloat = 12
        for row in facts.rows(for: pane) {
            let dim = row.kind == .unavailable
            let name = addLabel(row.label + ":", x: 10, y: y, width: 150, alignment: .right, dim: dim)
            _ = name
            addLabel(row.value, x: 168, y: y, width: 180, dim: dim)
            y += 22
        }
        y += 8
        switch pane {
        case .buffer:
            addLabel("Keep:", x: 10, y: y + 3, width: 150, alignment: .right)
            let f = addField("scrollback", "\(inspected?.session.scrollbackLimit ?? 0)", x: 168, y: y, width: 80, action: "applyBuffer:")
            _ = f
            addLabel("lines", x: 254, y: y + 3, width: 60)
            y += 34
            addButton("clear", "Clear Buffer", x: 168, y: y, width: 110, action: "clearBuffer:")
        case .window:
            let s = inspected?.session.screen
            addLabel("Columns:", x: 10, y: y + 3, width: 150, alignment: .right)
            addField("columns", "\(s?.cols ?? 80)", x: 168, y: y, width: 60, action: "applySize:")
            y += 30
            addLabel("Rows:", x: 10, y: y + 3, width: 150, alignment: .right)
            addField("rows", "\(s?.rows ?? 24)", x: 168, y: y, width: 60, action: "applySize:")
            y += 34
            addButton("setSize", "Set Size", x: 168, y: y, width: 90, action: "applySize:")
        default: break
        }
    }

    @discardableResult
    private func addLabel(_ s: String, x: CGFloat, y: CGFloat, width: CGFloat,
                          alignment: NSTextAlignment = .left, dim: Bool = false) -> NSTextField {
        let t = NSTextField(labelWithString: s)
        t.font = NSFont.systemFont(ofSize: 11)
        t.alignment = alignment
        if dim { t.textColor = .disabledControlTextColor }
        t.frame = NSRect(x: x, y: y, width: width, height: 16)
        content.addSubview(t)
        labels.append(t)
        return t
    }

    @discardableResult
    private func addField(_ key: String, _ value: String, x: CGFloat, y: CGFloat, width: CGFloat, action: String) -> NSTextField {
        let f = NSTextField(string: value)
        f.frame = NSRect(x: x, y: y, width: width, height: 22)
        f.target = self
        f.action = Selector(action)
        content.addSubview(f)
        fields[key] = f
        return f
    }

    @discardableResult
    private func addButton(_ key: String, _ title: String, x: CGFloat, y: CGFloat, width: CGFloat, action: String) -> NSButton {
        let b = NSButton(title: title, target: self, action: Selector(action))
        b.frame = NSRect(x: x, y: y, width: width, height: 24)
        content.addSubview(b)
        buttons[key] = b
        return b
    }
}
