// SPDX-License-Identifier: BSD-2-Clause
//
// "Terminal Preferences" (⌘,): what a new window starts and how it ends
// (PHASE5 carry-over, PHASE6 S5). Composed from verified controls
// (`refcheck/terminal-preferences-composed.md`). Every change is written to
// the defaults at once, as the System Preferences panes do.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
private final class FlippedPrefs: NSView {
    override var isFlipped: Bool { true }
}

@MainActor
@Responder
public final class TerminalPreferencesController: NSWindowController {
    public static let size = NSSize(width: 440, height: 300)

    public private(set) var preferences: TerminalPreferences
    public let defaults: UserDefaults
    /// Called after every change, once it is written.
    public var onChange: ((TerminalPreferences) -> Void)?

    public private(set) var shellRadio: NSButton!
    public private(set) var commandRadio: NSButton!
    public private(set) var commandField: NSTextField!
    public private(set) var exitPopUp: NSPopUpButton!
    public private(set) var columnsField: NSTextField!
    public private(set) var rowsField: NSTextField!
    public private(set) var scrollbackField: NSTextField!

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        preferences = TerminalPreferences(defaults)
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: Self.size),
                              styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        window.title = "Terminal Preferences"
        window.isReleasedWhenClosed = false
        super.init(window: window)
        build(FlippedPrefs(frame: NSRect(origin: .zero, size: Self.size)))
    }
    public required init?(coder: NSCoder) { fatalError("not coded") }

    private func build(_ root: NSView) {
        window?.contentView = root
        func label(_ s: String, _ x: CGFloat, _ y: CGFloat, _ w: CGFloat, right: Bool = false) {
            let t = NSTextField(labelWithString: s)
            t.font = NSFont.systemFont(ofSize: 13)
            t.alignment = right ? .right : .left
            t.frame = NSRect(x: x, y: y, width: w, height: 16)
            root.addSubview(t)
        }
        func field(_ value: String, _ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ action: String) -> NSTextField {
            let f = NSTextField(string: value)
            f.frame = NSRect(x: x, y: y, width: w, height: 22)
            f.target = self
            f.action = Selector(action)
            root.addSubview(f)
            return f
        }
        label("On startup:", 20, 24, 100, right: true)
        shellRadio = NSButton(radioButtonWithTitle: "Open a shell window", target: self, action: Selector("startupChanged:"))
        shellRadio.frame = NSRect(x: 130, y: 22, width: 280, height: 18)
        root.addSubview(shellRadio)
        commandRadio = NSButton(radioButtonWithTitle: "Execute this command:", target: self, action: Selector("startupChanged:"))
        commandRadio.frame = NSRect(x: 130, y: 46, width: 280, height: 18)
        root.addSubview(commandRadio)
        commandField = field(preferences.startupCommand, 150, 68, 270, "commandChanged:")
        let rule = NSBox(frame: NSRect(x: 20, y: 108, width: 400, height: 1))
        rule.boxType = .separator
        root.addSubview(rule)
        label("When the shell exits:", 10, 126, 120, right: true)
        exitPopUp = NSPopUpButton(frame: NSRect(x: 140, y: 122, width: 280, height: 22), pullsDown: false)
        exitPopUp.addItems(withTitles: ExitBehavior.allCases.map(\.title))
        exitPopUp.target = self
        exitPopUp.action = Selector("exitChanged:")
        root.addSubview(exitPopUp)
        label("New windows:", 10, 168, 120, right: true)
        label("Columns", 140, 168, 60)
        columnsField = field("\(preferences.columns)", 204, 164, 56, "sizeChanged:")
        label("Rows", 276, 168, 40)
        rowsField = field("\(preferences.rows)", 320, 164, 56, "sizeChanged:")
        label("Scrollback lines:", 10, 206, 120, right: true)
        scrollbackField = field("\(preferences.scrollbackLines)", 140, 202, 90, "scrollbackChanged:")
        let note = NSTextField(labelWithString: "Applies to windows opened after the change.")
        note.font = NSFont.systemFont(ofSize: 11)
        note.textColor = .disabledControlTextColor
        note.frame = NSRect(x: 140, y: 240, width: 280, height: 14)
        root.addSubview(note)
        show()
    }

    /// Put the controls in step with `preferences`.
    private func show() {
        shellRadio.state = preferences.runsCommandOnStartup ? .off : .on
        commandRadio.state = preferences.runsCommandOnStartup ? .on : .off
        commandField.stringValue = preferences.startupCommand
        commandField.isEnabled = preferences.runsCommandOnStartup
        exitPopUp.selectItem(at: ExitBehavior.allCases.firstIndex(of: preferences.exitBehavior) ?? 0)
        columnsField.stringValue = "\(preferences.columns)"
        rowsField.stringValue = "\(preferences.rows)"
        scrollbackField.stringValue = "\(preferences.scrollbackLines)"
    }

    private func commit() {
        preferences.write(to: defaults)
        show()
        onChange?(preferences)
    }

    @IBAction public func startupChanged(_ sender: Any?) {
        preferences.runsCommandOnStartup = (sender as AnyObject?) === commandRadio
        commit()
    }

    @IBAction public func commandChanged(_ sender: Any?) {
        preferences.startupCommand = commandField.stringValue
        commit()
    }

    @IBAction public func exitChanged(_ sender: Any?) {
        let all = ExitBehavior.allCases
        let i = exitPopUp.indexOfSelectedItem
        if all.indices.contains(i) { preferences.exitBehavior = all[i] }
        commit()
    }

    @IBAction public func sizeChanged(_ sender: Any?) {
        preferences.columns = TerminalPreferences.clamp(Int(columnsField.stringValue.trimmingCharacters(in: .whitespaces)),
                                                        TerminalPreferences.columnRange, preferences.columns)
        preferences.rows = TerminalPreferences.clamp(Int(rowsField.stringValue.trimmingCharacters(in: .whitespaces)),
                                                     TerminalPreferences.rowRange, preferences.rows)
        commit()
    }

    @IBAction public func scrollbackChanged(_ sender: Any?) {
        preferences.scrollbackLines = TerminalPreferences.clamp(Int(scrollbackField.stringValue.trimmingCharacters(in: .whitespaces)),
                                                                TerminalPreferences.scrollbackRange, preferences.scrollbackLines)
        commit()
    }
}
