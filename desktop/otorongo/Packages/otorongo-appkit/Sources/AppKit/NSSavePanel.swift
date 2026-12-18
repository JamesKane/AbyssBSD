// SPDX-License-Identifier: BSD-2-Clause
//
// NSSavePanel and NSOpenPanel (PHASE5 T3), from Apple's public pages. The
// open panel is Jaguar's first (`openfile`, verified): a "From:" pop-up
// naming the folder, a column browser whose first column is that folder's
// parent, a "Go to:" field that takes a path, Add to Favorites, Cancel and
// Open. The save panel is composed (no reference: REFERENCE-SCREENS §5): a
// name field and a "Where:" pop-up, with the browser behind a disclosure
// triangle, Cancel and Save. Both run modally (`runModal()`) or as a sheet
// (`beginSheetModal`).
//
// **Not here:** an accessory view, the file-type pop-up, hidden files, package
// browsing options, tags, `NSOpenSavePanelDelegate`, resolving aliases
// (`resolvesAliases`), and Add to Favorites (the button is drawn and does
// nothing: there is no Favorites list until the Finder's sidebar has one).

import Foundation
@_spi(Otorongo) internal import Appearance

/// What the panels' browser lists: folders and files by their URLs.
@MainActor
final class _PanelNode {
    let url: URL
    let isDirectory: Bool
    var children: [_PanelNode]?
    init(url: URL, isDirectory: Bool) { self.url = url; self.isDirectory = isDirectory }
    var name: String { url.lastPathComponent }
}

#if OTO_OBJC
@objc(NSSavePanel) @objcMembers
#endif
@Responder
@MainActor
open class NSSavePanel: NSPanel, NSBrowserDelegate {
    open var directoryURL: URL? {
        get { _directory }
        set { if let u = newValue { _directory = u.standardizedFileURL; if isLaidOut { reloadBrowser() } } }
    }
    /// Where a panel starts: the home folder, `$HOME` when it is set (NSHomeDirectory on Linux ignores it).
    var _directory = URL(fileURLWithPath: ProcessInfo.processInfo.environment["HOME"].flatMap { $0.isEmpty ? nil : $0 } ?? NSHomeDirectory(), isDirectory: true)

    open var allowedFileTypes: [String]? { didSet { if isLaidOut { reloadBrowser() } } }
    open var allowsOtherFileTypes = false
    open var canCreateDirectories = true
    open var message = "" { didSet { _messageLabel?.stringValue = message } }
    open var prompt = "" { didSet { _okButton?.title = prompt.isEmpty ? defaultPrompt : prompt } }
    open var nameFieldLabel = "Save As:" { didSet { _nameLabel?.stringValue = nameFieldLabel } }
    open var showsHiddenFiles = false
    open var isExpanded = false

    /// The file chosen: in the folder, under the name typed.
    open internal(set) var url: URL?

    var defaultPrompt: String { "Save" }
    var isOpen: Bool { false }

    // MARK: Views
    var isLaidOut = false
    var _okButton: NSButton?
    var _cancelButton: NSButton?
    var _messageLabel: NSTextField?
    var _nameLabel: NSTextField?
    var _field = NSTextField(frame: .zero)
    var _fromPopUp = NSPopUpButton(frame: .zero, pullsDown: false)
    var _browser = NSBrowser(frame: .zero)
    var _root: _PanelNode?

    public init() {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 450, height: 350), styleMask: [.titled, .closable],
                   backing: .buffered, defer: false)
        title = "Save"
        _hidesLights = true
    }

    public override init(contentRect: NSRect, styleMask style: StyleMask, backing backingStoreType: BackingStoreType,
                         defer flag: Bool) {
        super.init(contentRect: contentRect, styleMask: style, backing: backingStoreType, defer: flag)
    }

    /// The name typed in the name field.
    open var nameFieldStringValue: String {
        get { _field.stringValue }
        set { _field.stringValue = newValue }
    }

    // MARK: Layout (content coordinates from the top left, as the references' are)

    func place(_ v: NSView, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ h: CGFloat) {
        let height = contentView?.bounds.height ?? 350
        v.frame = NSRect(x: x, y: height - top - h, width: w, height: h)
        contentView?.addSubview(v)
    }

    func label(_ text: String, right edge: CGFloat, top: CGFloat) -> NSTextField {
        let l = NSTextField(labelWithString: text)
        l.alignment = .right
        place(l, edge - 90, top, 90, 17)
        return l
    }

    /// Build the panel's views now (what `runModal` does first).
    @_spi(Otorongo) public func _layout() { layoutPanel() }

    func layoutPanel() {
        guard !isLaidOut else { return }
        isLaidOut = true
        _fromPopUp.target = self
        _fromPopUp.action = Selector("chooseFolder:")
        _browser.delegate = self
        _browser.showsColumnChannels = false
        _browser.columnWidth = 183
        _browser.rowHeight = 19
        _browser.hasFrame = true
        _browser.target = self
        _browser.action = Selector("browserChose:")
        _browser.doubleAction = Selector("browserOpened:")
        let ok = NSButton(title: prompt.isEmpty ? defaultPrompt : prompt, target: self, action: Selector("ok:"))
        ok.keyEquivalent = "\r"
        let cancel = NSButton(title: "Cancel", target: self, action: Selector("cancel:"))
        cancel.keyEquivalent = "\u{1b}"
        _okButton = ok; _cancelButton = cancel
        layoutContents(ok: ok, cancel: cancel)
        reloadBrowser()
        validate()
    }

    /// The save panel's: a name, a place, Cancel and Save.
    func layoutContents(ok: NSButton, cancel: NSButton) {
        setContentSize(NSSize(width: 450, height: isExpanded ? 350 : 154))
        _nameLabel = label(nameFieldLabel, right: 106, top: 24)
        place(_field, 112, 21, 310, 22)
        _field.target = self
        _field.action = Selector("ok:")
        _ = label("Where:", right: 106, top: 59)
        place(_fromPopUp, 112, 54, 310, 23)
        let height = contentView!.bounds.height
        place(ok, 450 - 15 - 74, height - 40, 74, 23)
        place(cancel, 450 - 15 - 74 - 12 - 82, height - 40, 82, 23)
        if isExpanded {
            place(_browser, 27, 90, 396, 190)
        }
        // The name is what is typed first, and is selected so that typing replaces it.
        initialFirstResponder = _field
    }

    // MARK: Folder and browser

    /// The folder's ancestors, nearest first, ending at the root.
    func ancestors(of url: URL) -> [URL] {
        var out: [URL] = [], u = url.standardizedFileURL
        while true {
            out.append(u)
            let parent = u.deletingLastPathComponent().standardizedFileURL
            if parent.path == u.path { break }
            u = parent
        }
        return out
    }

    func reloadFromPopUp() {
        _fromPopUp.removeAllItems()
        for u in ancestors(of: _directory) {
            let name = u.path == "/" ? "Macintosh HD" : u.lastPathComponent
            _fromPopUp.addItem(withTitle: name)
            _fromPopUp.lastItem?.image = Self.icon(u.path == "/" ? "icon.disk" : "icon.folder")
            _fromPopUp.lastItem?.representedObject = u
        }
        _fromPopUp.selectItem(at: 0)
    }

    func reloadBrowser() {
        reloadFromPopUp()
        // The first column is the folder's parent, with the folder chosen in it.
        let parent = _directory.deletingLastPathComponent().standardizedFileURL
        let top = _directory.path == "/" ? _directory : parent
        _root = _PanelNode(url: top, isDirectory: true)
        _browser.loadColumnZero()
        if top.path != _directory.path, let row = rootChildren.firstIndex(where: { $0.url.path == _directory.path }) {
            _browser.selectRow(row, inColumn: 0)
        }
        validate()
    }

    var rootChildren: [_PanelNode] { children(of: _root) }

    func children(of node: _PanelNode?) -> [_PanelNode] {
        guard let node, node.isDirectory else { return [] }
        if let c = node.children { return c }
        let keys: [URLResourceKey] = [.isDirectoryKey, .isPackageKey]
        let urls = (try? FileManager.default.contentsOfDirectory(
            at: node.url, includingPropertiesForKeys: keys,
            options: showsHiddenFiles ? [] : [.skipsHiddenFiles])) ?? []
        let nodes = urls.map { u -> _PanelNode in
            let v = try? u.resourceValues(forKeys: Set(keys))
            // A package is a file to a panel.
            return _PanelNode(url: u, isDirectory: (v?.isDirectory ?? false) && !(v?.isPackage ?? false))
        }.sorted { $0.name.compare($1.name, options: [.caseInsensitive, .numeric]) == .orderedAscending }
        node.children = nodes
        return nodes
    }

    func matchesTypes(_ node: _PanelNode) -> Bool {
        guard let types = allowedFileTypes, !types.isEmpty else { return true }
        let ext = node.url.pathExtension.lowercased()
        return types.contains { $0.lowercased() == ext }
    }

    /// The theme's picture, 16 points square, made once (asking the file system for each file's
    /// own is what `NSWorkspace` does, and a panel lists many).
    private static var icons: [String: NSImage] = [:]
    static func icon(_ name: String) -> NSImage? {
        if let i = icons[name] { return i }
        guard let i = NSImage(themeIcon: name, size: NSSize(width: 16, height: 16)) else { return nil }
        icons[name] = i
        return i
    }

    // NSBrowserDelegate
    public func browser(_ browser: NSBrowser, numberOfChildrenOfItem item: Any?) -> Int {
        children(of: (item as? _PanelNode) ?? _root).count
    }
    public func browser(_ browser: NSBrowser, child index: Int, ofItem item: Any?) -> Any {
        children(of: (item as? _PanelNode) ?? _root)[index]
    }
    public func browser(_ browser: NSBrowser, isLeafItem item: Any?) -> Bool { !((item as? _PanelNode)?.isDirectory ?? false) }
    public func browser(_ browser: NSBrowser, objectValueForItem item: Any?) -> Any? { (item as? _PanelNode)?.name }
    public func browser(_ browser: NSBrowser, imageForItem item: Any?) -> NSImage? {
        guard let n = item as? _PanelNode else { return nil }
        return Self.icon(n.isDirectory ? "icon.folder" : (n.url.pathExtension == "app" ? "icon.application" : "icon.document"))
    }
    public func browser(_ browser: NSBrowser, isEnabledItem item: Any?) -> Bool {
        guard let n = item as? _PanelNode else { return true }
        // A folder can always be gone into; a file must be of a type and, in the open panel, wanted.
        return n.isDirectory || (isOpen ? canChooseFilesInPanel : false) && matchesTypes(n)
    }
    var canChooseFilesInPanel: Bool { true }

    /// What the browser has chosen.
    var chosenNode: _PanelNode? { _browser.selectedItem as? _PanelNode }

    @IBAction func browserChose(_ sender: Any?) {
        if let n = chosenNode, !n.isDirectory, !isOpen { _field.stringValue = n.name }
        validate()
    }

    @IBAction func browserOpened(_ sender: Any?) { if let n = chosenNode, !n.isDirectory { ok(sender) } }

    @IBAction func chooseFolder(_ sender: Any?) {
        guard let u = _fromPopUp.selectedItem?.representedObject as? URL else { return }
        _directory = u
        reloadBrowser()
    }

    // MARK: Answering

    /// Whether the panel's OK may be pressed now.
    func canAccept() -> Bool { !_field.stringValue.isEmpty }

    func validate() { _okButton?.isEnabled = canAccept() }

    /// The URL the panel would answer.
    func proposedURL() -> URL? {
        let name = _field.stringValue
        guard !name.isEmpty else { return nil }
        let base = (name as NSString).isAbsolutePath ? URL(fileURLWithPath: name) : _directory.appendingPathComponent(name)
        // A name whose extension the types don't allow gets the first type's after it ("note.txt.rtf").
        if let types = allowedFileTypes, let t = types.first, !allowsOtherFileTypes,
           !types.contains(where: { $0.caseInsensitiveCompare(base.pathExtension) == .orderedSame }) {
            return base.appendingPathExtension(t)
        }
        return base
    }

    @IBAction func ok(_ sender: Any?) {
        guard canAccept(), let u = proposedURL() else { return }
        url = u
        finish(.OK)
    }

    @IBAction func cancel(_ sender: Any?) { url = nil; finish(.cancel) }

    var _completion: ((NSApplication.ModalResponse) -> Void)?
    var _sheetParent: NSWindow?

    /// End whichever of the modal loop or the sheet the panel is in.
    func finish(_ response: NSApplication.ModalResponse) {
        if let parent = _sheetParent {
            _sheetParent = nil
            parent.endSheet(self, returnCode: response)
        } else if NSApplication.shared.modalWindow === self {
            NSApplication.shared.stopModal(withCode: response)
        } else {
            orderOut(nil)
            let done = _completion; _completion = nil
            done?(response)
        }
    }

    open func runModal() -> NSApplication.ModalResponse {
        layoutPanel()
        center()
        let r = NSApplication.shared.runModal(for: self)
        orderOut(nil)
        return r
    }

    /// Show the panel as a sheet of `window`; `handler` hears how it ended.
    open func beginSheetModal(for window: NSWindow, completionHandler handler: ((NSApplication.ModalResponse) -> Void)? = nil) {
        layoutPanel()
        _sheetParent = window
        window.beginSheet(self, completionHandler: handler)
    }

    /// Show the panel without a loop of its own; `handler` hears the answer.
    open func begin(completionHandler handler: @escaping (NSApplication.ModalResponse) -> Void) {
        layoutPanel()
        _completion = handler
        center()
        makeKeyAndOrderFront(nil)
    }

    open override func cancelOperation(_ sender: Any?) { cancel(sender) }
}

@MainActor extension NSImage {
    /// This picture at `side` points square.
    func resized(_ side: CGFloat) -> NSImage {
        let out = NSImage(size: NSSize(width: side, height: side))
        out.lockFocus()
        draw(in: NSRect(x: 0, y: 0, width: side, height: side), from: .zero, operation: .sourceOver, fraction: 1)
        out.unlockFocus()
        return out
    }
}

#if OTO_OBJC
@objc(NSOpenPanel) @objcMembers
#endif
@Responder
@MainActor
open class NSOpenPanel: NSSavePanel {
    open var canChooseFiles = true
    open var canChooseDirectories = false
    open var allowsMultipleSelection = false
    open var resolvesAliases = true
    open private(set) var urls: [URL] = []

    override var defaultPrompt: String { "Open" }
    override var isOpen: Bool { true }
    override var canChooseFilesInPanel: Bool { canChooseFiles }

    public override init() {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 450, height: 350), styleMask: [.titled, .resizable],
                   backing: .buffered, defer: false)
        title = "Open"
        _hidesLights = true
        nameFieldLabel = "Go to:"
    }

    /// Jaguar's open panel: From, the columns, Go to, Add to Favorites, Cancel, Open.
    override func layoutContents(ok: NSButton, cancel: NSButton) {
        setContentSize(NSSize(width: 450, height: 350))
        _ = label("From:", right: 131, top: 21)
        place(_fromPopUp, 136, 19, 228, 23)
        place(_browser, 26, 54, 398, 202)
        _nameLabel = label("Go to:", right: 81, top: 280)
        place(_field, 88, 275, 326, 22)
        _field.target = self
        _field.action = Selector("ok:")
        let favorites = NSButton(title: "Add to Favorites", target: nil, action: nil)
        place(favorites, 25, 310, 147, 23)
        place(cancel, 258, 310, 82, 23)
        place(ok, 352, 310, 74, 23)
        // Same as the save panel's `ok`.
        _ = initialFirstResponder
        initialFirstResponder = _field
    }

    override func canAccept() -> Bool {
        if !_field.stringValue.isEmpty { return true }
        guard let n = chosenNode else { return false }
        return n.isDirectory ? canChooseDirectories : (canChooseFiles && matchesTypes(n))
    }

    override func proposedURL() -> URL? {
        let typed = _field.stringValue
        if !typed.isEmpty {
            let expanded = (typed as NSString).expandingTildeInPath
            return expanded.hasPrefix("/") ? URL(fileURLWithPath: expanded) : _directory.appendingPathComponent(expanded)
        }
        return chosenNode?.url
    }

    @IBAction override func ok(_ sender: Any?) {
        guard canAccept(), let u = proposedURL() else { return }
        var isDir: ObjCBool = false
        let exists = unsafe FileManager.default.fileExists(atPath: u.path, isDirectory: &isDir)
        // A path typed that leads to a folder goes there, unless folders are wanted.
        if !_field.stringValue.isEmpty, exists, isDir.boolValue, !canChooseDirectories {
            _directory = u.standardizedFileURL
            _field.stringValue = ""
            reloadBrowser()
            return
        }
        guard exists else { NSApplication.shared._beep(); return }
        urls = [u]
        url = u
        finish(.OK)
    }

    @IBAction override func cancel(_ sender: Any?) { urls = []; super.cancel(sender) }
}
