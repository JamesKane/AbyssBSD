// SPDX-License-Identifier: BSD-2-Clause
//
// The Installer's window (docs/system/installer.md §4.6), as Jaguar's Installer lays
// it out (references `welcome`, `licence-1…3`, `copying-1…6`, `complete`;
// installer/refcheck/): the steps down the left, the step's title, a framed
// box with the step in it, Go Back and Continue. Apple's X watermark is not
// drawn. What the person chooses is kept in an `InstallerModel`; the root
// service is asked through an `InstallerService` off the main thread.

@_spi(Otorongo) import AppKit
import Dispatch
import Foundation
import InstallKit

/// The step list: a bullet and a label for each step. The current step's
/// bullet is blue; a passed step's is gray and its label black; a step ahead
/// is dimmed.
@MainActor
final class StepListView: NSView {
    var current: Pane = .introduction { didSet { needsDisplay = true; relabel() } }
    private var labels: [NSTextField] = []
    static let top: CGFloat = 44, spacing: CGFloat = 22

    override init(frame: NSRect) {
        super.init(frame: frame)
        for p in Pane.allCases {
            let l = NSTextField(labelWithString: p.label)
            l.font = NSFont.systemFont(ofSize: 13)
            l.frame = NSRect(x: 24, y: frame.height - Self.top - Self.spacing * CGFloat(p.rawValue) - 9,
                             width: frame.width - 24, height: 18)
            addSubview(l)
            labels.append(l)
        }
        relabel()
    }
    required init?(coder: NSCoder) { fatalError("not coded") }

    private func relabel() {
        for (p, l) in zip(Pane.allCases, labels) {
            l.textColor = p.rawValue > current.rawValue ? .disabledControlTextColor : .controlTextColor
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        for p in Pane.allCases {
            let cy = bounds.height - Self.top - Self.spacing * CGFloat(p.rawValue)
            let r = NSRect(x: 13, y: cy - 4.5, width: 9, height: 9)
            let fill: NSColor = p == current ? NSColor(calibratedRed: 0.23, green: 0.45, blue: 0.85, alpha: 1)
                : p.rawValue < current.rawValue ? NSColor(calibratedWhite: 0.45, alpha: 1)
                : NSColor(calibratedWhite: 0.78, alpha: 1)
            fill.setFill()
            NSBezierPath(ovalIn: r).fill()
            NSColor(calibratedWhite: 0, alpha: 0.35).setStroke()
            NSBezierPath(ovalIn: r.insetBy(dx: 0.5, dy: 0.5)).stroke()
            // The gem's highlight.
            NSColor(calibratedWhite: 1, alpha: 0.55).setFill()
            NSBezierPath(ovalIn: NSRect(x: r.minX + 2, y: r.midY, width: 5, height: 3)).fill()
        }
    }
}

/// The step's box: white, with a thin gray line round it.
@MainActor
final class BoxFrame: NSView {
    override func draw(_ dirtyRect: NSRect) {
        NSColor.white.setFill()
        NSBezierPath(rect: bounds).fill()
        NSColor(calibratedWhite: 0.6, alpha: 1).setStroke()
        NSBezierPath(rect: bounds.insetBy(dx: 0.5, dy: 0.5)).stroke()
    }
}

/// Over a disk that cannot be chosen: the white of the box, half through.
@MainActor
final class Veil: NSView {
    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedWhite: 1, alpha: 0.55).setFill()
        NSBezierPath(rect: bounds).fill()
    }
}

/// A disk on Select Destination: its icon, name and size; dimmed when it
/// cannot be chosen, and outlined when chosen.
@MainActor
final class DiskCell: NSView {
    let index: Int
    var chosen = false { didSet { needsDisplay = true } }
    var onChoose: ((Int) -> Void)?
    private let available: Bool

    init(_ disk: DiskFacts, index: Int, frame: NSRect) {
        self.index = index
        available = disk.unavailable == nil
        super.init(frame: frame)
        let icon = NSImageView(image: NSImage(themeIcon: "icon.disk", size: NSSize(width: 48, height: 48))
            ?? NSImage(size: NSSize(width: 48, height: 48)))
        icon.frame = NSRect(x: (frame.width - 48) / 2, y: frame.height - 56, width: 48, height: 48)
        addSubview(icon)
        for (i, text) in [disk.device, InstallerModel.size(disk.bytes)].enumerated() {
            let l = NSTextField(labelWithString: text)
            l.font = NSFont.systemFont(ofSize: i == 0 ? 12 : 11)
            l.alignment = .center
            l.textColor = available ? .controlTextColor : .disabledControlTextColor
            l.frame = NSRect(x: 0, y: frame.height - 74 - CGFloat(i) * 15, width: frame.width, height: 16)
            addSubview(l)
        }
        if !available { addSubview(Veil(frame: bounds)) }
    }
    required init?(coder: NSCoder) { fatalError("not coded") }

    override func draw(_ dirtyRect: NSRect) {
        guard chosen else { return }
        NSColor(calibratedWhite: 0, alpha: 0.12).setFill()
        NSBezierPath(roundedRect: bounds.insetBy(dx: 2, dy: 2), xRadius: 6, yRadius: 6).fill()
    }

    override func mouseDown(with event: NSEvent) {
        if available { onChoose?(index) }
    }
}

@MainActor
@Responder
public final class InstallerWindowController: NSWindowController {
    public static let width: CGFloat = 620, height: CGFloat = 418
    /// The step's box, in the content view.
    static let box = NSRect(x: 182, y: 51, width: 416, height: 329)

    public private(set) var model = InstallerModel()
    let service: any InstallerService
    let inBackground: Bool
    let readMe: String, license: String
    /// Quits the application (License's Disagree); tests record it.
    var quit: () -> Void = { NSApp.terminate(nil) }

    let steps = StepListView(frame: NSRect(x: 0, y: 40, width: 180, height: 378))
    let heading = NSTextField(labelWithString: "")
    let box = NSView(frame: InstallerWindowController.box)
    let back = NSButton(title: "Go Back", target: nil, action: nil)
    let next = NSButton(title: "Continue", target: nil, action: nil)
    /// The current step's controls.
    private var fields: [String: NSControl] = [:]
    private var diskCells: [DiskCell] = []
    private var notice: NSTextView?
    private let bar = NSProgressIndicator(frame: .zero)
    private var status: NSTextField?

    /// `inBackground` false asks the service on this thread (tests, scenes).
    public init(service: any InstallerService = SocketService(), inBackground: Bool = true,
                readMe: String = InstallerWindowController.text("readme.txt", or: defaultReadMe),
                license: String = InstallerWindowController.text("license.txt", or: defaultLicense)) {
        self.service = service; self.inBackground = inBackground; self.readMe = readMe; self.license = license
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: Self.width, height: Self.height),
                              styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Install AbyssBSD"
        super.init(window: window)
        build(in: window)
        show(.introduction)
        ask(.machine)
    }
    public required init?(coder: NSCoder) { fatalError("not coded") }

    /// A text the medium carries beside the system (`/usr/local/share/abyss-install`).
    public static func text(_ name: String, or fallback: String) -> String {
        let dir = ProcessInfo.processInfo.environment["ABYSS_INSTALL_PAYLOAD"] ?? "/usr/local/share/abyss-install"
        guard let data = FileManager.default.contents(atPath: "\(dir)/\(name)") else { return fallback }
        return String(decoding: data, as: UTF8.self)
    }

    public static let defaultReadMe = """
        This installs AbyssBSD on a whole disk of this computer, from this medium alone: nothing is \
        downloaded.

        The disk you choose is erased. Before it is, the Installer shows you what is on it.

        AbyssBSD runs FreeBSD's programs on its own kernel. After the install, the computer starts \
        from the disk you chose, and your account is its administrator: it acts as root with doas.
        """
    public static let defaultLicense = """
        AbyssBSD is free software, distributed under the two-clause BSD license.

        Redistribution and use in source and binary forms, with or without modification, are \
        permitted provided that the following conditions are met:

        1. Redistributions of source code must retain the above copyright notice, this list of \
        conditions and the following disclaimer.

        2. Redistributions in binary form must reproduce the above copyright notice, this list of \
        conditions and the following disclaimer in the documentation and/or other materials provided \
        with the distribution.

        THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED \
        WARRANTIES ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE FOR ANY \
        DAMAGES ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE.

        FreeBSD's programs, and the packages installed with the desktop, carry their own licenses, \
        installed with them under /usr/share and /usr/local/share/licenses.
        """

    // MARK: Building

    private func build(in window: NSWindow) {
        let content = NSView(frame: NSRect(x: 0, y: 0, width: Self.width, height: Self.height))
        window.contentView = content
        content.addSubview(steps)
        heading.font = NSFont.boldSystemFont(ofSize: 14)
        heading.frame = NSRect(x: 181, y: Self.height - 28, width: 420, height: 18)
        content.addSubview(heading)
        content.addSubview(BoxFrame(frame: Self.box.insetBy(dx: -1, dy: -1)))
        content.addSubview(box)
        back.frame = NSRect(x: 407, y: 14, width: 100, height: 24)
        next.frame = NSRect(x: 506, y: 14, width: 101, height: 24)
        back.target = self; back.action = Selector("goBack:")
        next.target = self; next.action = Selector("goOn:")
        next.keyEquivalent = "\r"
        content.addSubview(back)
        content.addSubview(next)
        bar.style = .bar
        bar.isIndeterminate = false
        bar.minValue = 0
        bar.maxValue = 1
    }

    // MARK: Asking the service

    private func ask(_ request: Request) {
        let service = self.service
        guard inBackground else {
            return service.ask(request) { e in MainActor.assumeIsolated { self.received(e) } }
        }
        DispatchQueue.global(qos: .userInitiated).async {
            service.ask(request) { e in
                DispatchQueue.main.async { MainActor.assumeIsolated { self.received(e) } }
            }
        }
    }

    func received(_ e: Event) {
        switch e {
        case .machine(let f):
            model.received(f)
            if model.pane == .destination || model.pane == .installationType || model.pane == .account {
                show(model.pane)
            }
        case .steps:
            // The plan would be carried out: install it.
            model.refusal = nil
            model.progress = .running(index: 0, count: 1, purpose: "Preparing")
            show(.installing)
            if let plan = pendingPlan { ask(.install(plan)) }
        case .step(let i, let n, let purpose):
            model.progress = .running(index: i, count: n, purpose: purpose)
            updateProgress()
        case .done(let device):
            model.progress = .done(device: device)
            pendingPlan = nil
            show(.finishUp)
        case .refused(let why), .invalid(let why):
            if model.pane == .account || model.pane == .introduction || model.pane == .destination {
                model.refusal = why
                if model.pane == .account { sheet("The software cannot be installed.", why) }
            } else {
                model.progress = .stopped(why)
                show(.finishUp)
            }
        case .failed(_, let purpose, let output):
            model.progress = .stopped("The Installer could not \(purpose).\n\n\(output)")
            show(.finishUp)
        case .notPermitted:
            model.progress = .stopped("This account may not install software on this computer.")
            show(.finishUp)
        case .busy:
            sheet("Another installation is running.", "Wait for it to finish, then try again.")
        case .restarting:
            break
        }
    }

    private var pendingPlan: Plan?

    // MARK: The steps

    /// Show step `p` with what the model holds.
    public func show(_ p: Pane) {
        model.pane = p
        steps.current = p
        heading.stringValue = p.heading
        for v in box.subviews { v.removeFromSuperview() }
        fields = [:]; diskCells = []; notice = nil; status = nil
        back.isHidden = p == .finishUp
        back.isEnabled = model.canGoBack
        next.title = p == .finishUp ? (isDone ? "Restart" : "Quit") : "Continue"
        next.isEnabled = true
        switch p {
        case .introduction:
            addText("Welcome to the AbyssBSD Installer. You will be guided through the steps necessary to "
                    + "install AbyssBSD.", scroll: false)
        // Jaguar set its Read Me and license in a small face.
        case .readMe: addText(readMe, scroll: true, size: 11)
        case .license: addText(license, scroll: true, size: 11)
        case .destination: buildDestination()
        case .installationType: buildInstallationType()
        case .account: buildAccount()
        case .installing:
            next.isEnabled = false
            buildProgress(title: "Installing AbyssBSD")
        case .finishUp:
            buildProgress(title: isDone ? "The software was successfully installed" : "The installation stopped")
        }
    }

    private var isDone: Bool { if case .done = model.progress { return true }; return false }

    /// A block of text filling the box; with a scroller when it may not fit.
    @discardableResult
    private func addText(_ text: String, scroll: Bool, frame: NSRect? = nil, size: CGFloat = 13) -> NSTextView {
        let r = frame ?? NSRect(x: 0, y: 0, width: Self.box.width, height: Self.box.height)
        let tv = NSTextView(frame: NSRect(x: 0, y: 0, width: r.width - (scroll ? 16 : 0), height: r.height))
        tv.isEditable = false
        tv.isSelectable = scroll
        tv.drawsBackground = false
        tv.font = NSFont.systemFont(ofSize: size)
        tv.textContainerInset = NSSize(width: 6, height: 7)
        tv.string = text
        if scroll {
            let s = NSScrollView(frame: r)
            s.hasVerticalScroller = true
            s.drawsBackground = false
            s.documentView = tv
            box.addSubview(s)
        } else {
            tv.frame = r
            box.addSubview(tv)
        }
        return tv
    }

    private func label(_ text: String, x: CGFloat, y: CGFloat, width: CGFloat, bold: Bool = false,
                       right: Bool = false, size: CGFloat = 13) -> NSTextField {
        let l = NSTextField(labelWithString: text)
        l.font = bold ? NSFont.boldSystemFont(ofSize: size) : NSFont.systemFont(ofSize: size)
        l.alignment = right ? .right : .left
        l.frame = NSRect(x: x, y: y, width: width, height: 18)
        box.addSubview(l)
        return l
    }

    private func buildDestination() {
        guard let facts = model.facts else {
            addText(model.refusal ?? "Looking at this computer's disks\u{2026}", scroll: false)
            next.isEnabled = false
            return
        }
        _ = label("Select the disk where you want to install AbyssBSD.", x: 10, y: Self.box.height - 28,
                  width: 400)
        let w: CGFloat = 96
        for (i, d) in facts.disks.prefix(4).enumerated() {
            let cell = DiskCell(d, index: i, frame: NSRect(x: 12 + CGFloat(i) * (w + 4), y: Self.box.height - 132,
                                                           width: w, height: 96))
            cell.chosen = model.disk == i
            cell.onChoose = { [weak self] i in self?.choose(disk: i) }
            box.addSubview(cell)
            diskCells.append(cell)
        }
        notice = addText(model.erasureNotice ?? "Click a disk to install on it.", scroll: false,
                         frame: NSRect(x: 0, y: 0, width: Self.box.width, height: Self.box.height - 150), size: 12)
        next.isEnabled = model.chosenDisk.map { $0.unavailable == nil } ?? false
    }

    func choose(disk i: Int) {
        model.disk = i
        for c in diskCells { c.chosen = c.index == i }
        notice?.string = model.erasureNotice ?? ""
        next.isEnabled = model.chosenDisk?.unavailable == nil
    }

    private static func desktopTitle(_ d: Desktop) -> String {
        switch d {
        case .otorongo: "Otorongo desktop"
        case .sway: "Sway, a tiling window manager"
        case .none: "No desktop: the console only"
        }
    }

    private func buildInstallationType() {
        let device = model.chosenDisk?.device ?? "the disk"
        _ = label("Easy Install on \u{201C}\(device)\u{201D}", x: 10, y: Self.box.height - 28, width: 400, bold: true)
        _ = label("Choose what the computer shows when it starts:", x: 10, y: Self.box.height - 56, width: 400)
        let offered = model.facts?.desktops ?? [.otorongo, .none]
        for (i, d) in offered.enumerated() {
            let r = NSButton(radioButtonWithTitle: Self.desktopTitle(d), target: self, action: Selector("pickDesktop:"))
            r.tag = Desktop.allCases.firstIndex(of: d) ?? 0
            r.state = model.desktop == d ? .on : .off
            r.frame = NSRect(x: 24, y: Self.box.height - 86 - CGFloat(i) * 24, width: 360, height: 20)
            box.addSubview(r)
            fields["desktop.\(d.rawValue)"] = r
        }
        _ = label("File system:", x: 10, y: 92, width: 100, right: true)
        let layouts = NSPopUpButton(frame: NSRect(x: 114, y: 88, width: 220, height: 26), pullsDown: false)
        let offeredLayouts = model.facts?.layouts ?? [.ufs]
        layouts.addItems(withTitles: offeredLayouts.map(Self.layoutTitle))
        layouts.selectItem(at: offeredLayouts.firstIndex(of: model.layout) ?? 0)
        layouts.target = self; layouts.action = Selector("pickLayout:")
        box.addSubview(layouts)
        fields["layout"] = layouts
        _ = label("Swap:", x: 10, y: 60, width: 100, right: true)
        let swap = NSPopUpButton(frame: NSRect(x: 114, y: 56, width: 120, height: 26), pullsDown: false)
        let sizes: [UInt64] = [512, 1024, 2048, 4096, 8192]
        swap.addItems(withTitles: sizes.map { $0 < 1024 ? "\($0) MB" : "\($0 / 1024) GB" })
        swap.selectItem(at: sizes.firstIndex(of: model.swapMiB) ?? 2)
        swap.target = self; swap.action = Selector("pickSwap:")
        box.addSubview(swap)
        fields["swap"] = swap
    }

    @IBAction func pickDesktop(_ sender: Any?) {
        guard let b = sender as? NSButton, b.tag < Desktop.allCases.count else { return }
        model.desktop = Desktop.allCases[b.tag]
        for (k, v) in fields where k.hasPrefix("desktop.") {
            (v as? NSButton)?.state = k == "desktop.\(model.desktop.rawValue)" ? .on : .off
        }
    }

    static func layoutTitle(_ l: Layout) -> String {
        switch l {
        case .ufs: "UFS, journaled"
        case .zfs: "ZFS, with boot environments"
        case .encryptedZfs: "ZFS, encrypted with your password"
        }
    }

    @IBAction func pickLayout(_ sender: Any?) {
        let offered = model.facts?.layouts ?? [.ufs]
        if let p = sender as? NSPopUpButton, p.indexOfSelectedItem >= 0, p.indexOfSelectedItem < offered.count {
            model.layout = offered[p.indexOfSelectedItem]
        }
    }

    @IBAction func pickSwap(_ sender: Any?) {
        let sizes: [UInt64] = [512, 1024, 2048, 4096, 8192]
        if let p = sender as? NSPopUpButton, p.indexOfSelectedItem >= 0, p.indexOfSelectedItem < sizes.count {
            model.swapMiB = sizes[p.indexOfSelectedItem]
        }
    }

    private func buildAccount() {
        let rows: [(String, String, String, Bool)] = [
            ("name", "Name:", model.fullName, false), ("short", "Short Name:", model.shortName, false),
            ("password", "Password:", model.password, true), ("verify", "Verify:", model.verify, true),
            ("host", "Computer Name:", model.hostname, false),
        ]
        var y = Self.box.height - 40
        for (key, title, value, secure) in rows {
            _ = label(title, x: 4, y: y + 2, width: 120, right: true)
            let f = secure ? NSSecureTextField(string: value) : NSTextField(string: value)
            f.frame = NSRect(x: 130, y: y, width: 260, height: 22)
            if key == "short" { f.placeholderString = InstallerModel.suggestedLogin(model.fullName) }
            box.addSubview(f)
            fields[key] = f
            y -= 32
        }
        for (key, title, items, value) in [("zone", "Time Zone:", model.facts?.timezones ?? [model.timezone], model.timezone),
                                           ("keys", "Keyboard:", model.facts?.keymaps ?? [model.keymap], model.keymap)] {
            _ = label(title, x: 4, y: y + 3, width: 120, right: true)
            let p = NSPopUpButton(frame: NSRect(x: 128, y: y, width: 264, height: 26), pullsDown: false)
            p.addItems(withTitles: items)
            if let i = items.firstIndex(of: value) { p.selectItem(at: i) }
            box.addSubview(p)
            fields[key] = p
            y -= 32
        }
        // tzsetup(8)'s question, below the time zone it applies to.
        let utc = NSButton(checkboxWithTitle: "The computer's clock is set to UTC", target: nil, action: nil)
        utc.frame = NSRect(x: 128, y: y + 4, width: 264, height: 18)
        utc.state = model.clockIsUTC ? .on : .off
        box.addSubview(utc)
        fields["utc"] = utc
    }

    /// The account step's controls, read into the model.
    private func collectAccount() {
        func text(_ k: String) -> String { (fields[k] as? NSTextField)?.stringValue ?? "" }
        guard fields["name"] != nil else { return }
        model.fullName = text("name"); model.shortName = text("short")
        model.password = text("password"); model.verify = text("verify"); model.hostname = text("host")
        if let p = fields["zone"] as? NSPopUpButton, let t = p.titleOfSelectedItem { model.timezone = t }
        if let p = fields["keys"] as? NSPopUpButton, let t = p.titleOfSelectedItem { model.keymap = t }
        if let b = fields["utc"] as? NSButton { model.clockIsUTC = b.state == .on }
    }

    private func buildProgress(title: String) {
        let failed: String? = { if case .stopped(let why) = model.progress { return why }; return nil }()
        _ = label(title, x: 5, y: Self.box.height / 2 + 26, width: 400, bold: true, size: 14)
        if failed == nil {
            bar.frame = NSRect(x: 5, y: Self.box.height / 2, width: 402, height: 20)
            box.addSubview(bar)
            status = label("", x: 6, y: Self.box.height / 2 - 19, width: 400)
            updateProgress()
            if isDone {
                _ = label("Click Restart to start the computer from \(model.chosenDisk?.device ?? "the new disk").",
                          x: 6, y: Self.box.height / 2 - 19, width: 400)
                status?.removeFromSuperview()
            }
        } else {
            addText(failed ?? "", scroll: true,
                    frame: NSRect(x: 0, y: 0, width: Self.box.width, height: Self.box.height / 2 + 24), size: 12)
        }
    }

    private func updateProgress() {
        bar.doubleValue = model.progress.fraction
        if case .running(_, _, let purpose) = model.progress {
            status?.stringValue = purpose.prefix(1).uppercased() + purpose.dropFirst()
        }
    }

    // MARK: Go Back and Continue

    @IBAction public func goBack(_ sender: Any?) {
        guard model.canGoBack, let p = Pane(rawValue: model.pane.rawValue - 1) else { return }
        if model.pane == .account { collectAccount() }
        show(p)
    }

    @IBAction public func goOn(_ sender: Any?) {
        switch model.pane {
        case .license where !model.agreed:
            askAgreement()
        case .account:
            collectAccount()
            if let why = model.needs(.account) { return sheet("Your account cannot be made yet.", why) }
            guard let plan = model.plan() else { return }
            // check first: a refusal stays on this step.
            pendingPlan = plan
            ask(.check(plan))
        case .finishUp:
            if isDone { ask(.restart) } else { quit() }
        default:
            if let why = model.needs(model.pane) { return sheet("You cannot continue yet.", why) }
            if let p = Pane(rawValue: model.pane.rawValue + 1) { show(p) }
        }
    }

    /// Jaguar's license sheet: Agree goes on, Disagree quits the Installer.
    private func askAgreement() {
        let a = NSAlert()
        a.messageText = "To continue installing the software you must agree to the terms of the software license agreement."
        a.informativeText = "Click Agree to continue or click Disagree to cancel the installation and quit the Installer."
        a.addButton(withTitle: "Agree")
        a.addButton(withTitle: "Disagree")
        guard let w = window else { return }
        a.beginSheetModal(for: w) { [weak self] r in
            guard let self else { return }
            if r == .alertFirstButtonReturn {
                self.model.agreed = true
                self.show(.destination)
            } else {
                self.quit()
            }
        }
    }

    private func sheet(_ message: String, _ info: String) {
        let a = NSAlert()
        a.messageText = message
        a.informativeText = info
        a.addButton(withTitle: "OK")
        if let w = window { a.beginSheetModal(for: w) }
    }

    // MARK: For tests and the scene tool

    /// Set what the person would have chosen, as typed.
    public func fill(_ change: (inout InstallerModel) -> Void) {
        change(&model)
        show(model.pane)
    }
}
