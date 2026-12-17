// SPDX-License-Identifier: BSD-2-Clause
//
// The document family (PHASE5 T3): NSDocument, NSWindowController and
// NSDocumentController. A document reads and writes one file, keeps its own
// undo manager and its change count (the window's close button shows the dot
// while it is edited), and asks through sheets: where to save, and whether to
// save before closing.
//
// Not built: autosave and versions, the document types in an Info.plist
// (`NSDocumentController.registerDocumentClass` names them in code instead),
// printing, file wrappers, the `NSUserActivity` and iCloud entries.

public import Foundation
public import OtoUndo

/// How a change was made, for the change count.
public enum NSDocumentChangeType: Int, Sendable {
    case changeDone, changeUndone, changeCleared, changeRedone
}

public enum NSDocumentSaveOperation: Int, Sendable {
    case saveOperation, saveAsOperation, saveToOperation
}

@Responder
@MainActor
open class NSDocument: NSObject, NSWindowDelegate {
    public override init() { super.init() }

    public convenience init(contentsOf url: URL, ofType typeName: String) throws {
        self.init()
        try read(from: url, ofType: typeName)
        fileURL = url
        fileType = typeName
    }

    // MARK: The file

    open var fileURL: URL? {
        didSet { for c in windowControllers { c.synchronizeWindowTitleWithDocumentName() } }
    }
    open var fileType: String?
    open var fileModificationDate: Date?

    /// The types the document can save as (the first is the default); a subclass names them.
    open class var writableTypes: [String] { ["public.data"] }
    /// The file name extension a type is saved with.
    open func fileNameExtension(forType type: String, saveOperation: NSDocumentSaveOperation) -> String? { nil }

    /// Fill the document from the file's bytes; a subclass does this.
    open func read(from data: Data, ofType typeName: String) throws {
        throw CocoaError(.featureUnsupported)
    }
    open func read(from url: URL, ofType typeName: String) throws {
        try read(from: Data(contentsOf: url), ofType: typeName)
        fileModificationDate = (try? FileManager.default.attributesOfItem(atPath: url.path)[.modificationDate]) as? Date
    }
    /// The bytes to save; a subclass does this.
    open func data(ofType typeName: String) throws -> Data {
        throw CocoaError(.featureUnsupported)
    }
    open func write(to url: URL, ofType typeName: String) throws {
        try data(ofType: typeName).write(to: url, options: .atomic)
    }

    // MARK: Title

    open var displayName: String {
        fileURL?.deletingPathExtension().lastPathComponent ?? controller._untitledName(for: self)
    }
    open var isDraft = false

    // MARK: Changes and undo

    public private(set) var changeCount = 0
    open var isDocumentEdited: Bool { changeCount != 0 }

    open func updateChangeCount(_ change: NSDocumentChangeType) {
        switch change {
        case .changeDone, .changeRedone: changeCount += 1
        case .changeUndone: changeCount -= 1
        case .changeCleared: changeCount = 0
        }
        for c in windowControllers { c.window?.isDocumentEdited = isDocumentEdited }
    }

    private var ownUndoManager: UndoManager?
    private var hasUndoManager = true
    /// The document's own, made on first use; nil if `hasUndoManager` is false. Undoing back to
    /// where the file was is tracked by count: each closed group is a change, an undo takes one back
    /// and a redo puts it again, so undoing to the saved state clears the dot and undoing past it sets it.
    open var undoManager: UndoManager? {
        get {
            if ownUndoManager == nil, hasUndoManager {
                let m = UndoManager()
                ownUndoManager = m
                let n = NotificationCenter.default
                n.addObserver(forName: .NSUndoManagerDidUndoChange, object: m, queue: nil) { [weak self] _ in
                    MainActor.assumeIsolated { self?.updateChangeCount(.changeUndone) }
                }
                n.addObserver(forName: .NSUndoManagerDidRedoChange, object: m, queue: nil) { [weak self] _ in
                    MainActor.assumeIsolated { self?.updateChangeCount(.changeRedone) }
                }
                n.addObserver(forName: .NSUndoManagerDidCloseUndoGroup, object: m, queue: nil) { [weak self] _ in
                    MainActor.assumeIsolated {
                        guard let self, let m = self.ownUndoManager, !m.isUndoing, !m.isRedoing else { return }
                        self.updateChangeCount(.changeDone)
                    }
                }
            }
            return ownUndoManager
        }
        set { ownUndoManager = newValue; hasUndoManager = newValue != nil }
    }

    // MARK: Windows

    public private(set) var windowControllers: [NSWindowController] = []

    /// Make the controllers (and so the windows); a subclass does this.
    open func makeWindowControllers() {}
    open func addWindowController(_ controller: NSWindowController) {
        guard !windowControllers.contains(where: { $0 === controller }) else { return }
        windowControllers.append(controller)
        if controller.document !== self { controller.document = self }
    }
    open func removeWindowController(_ controller: NSWindowController) {
        windowControllers.removeAll { $0 === controller }
        if controller.document === self { controller.document = nil }
    }
    open func showWindows() {
        for c in windowControllers { c.showWindow(nil) }
    }
    /// The window a sheet of the document hangs from.
    open var windowForSheet: NSWindow? {
        windowControllers.first?.window ?? NSApplication.shared.mainWindow
    }

    // MARK: Saving

    /// Save to the file, or ask where to if there is none yet.
    @IBAction open func save(_ sender: Any?) {
        save(then: nil)
    }
    @IBAction open func saveAs(_ sender: Any?) {
        runSavePanel(operation: .saveAsOperation, then: nil)
    }
    @IBAction open func revertToSaved(_ sender: Any?) {
        guard let url = fileURL, let type = fileType else { return }
        do {
            try read(from: url, ofType: type)
            updateChangeCount(.changeCleared)
            undoManager?.removeAllActions()
        } catch { present(error) }
    }

    /// Save; `then` hears whether it was done (false: cancelled or failed).
    open func save(then done: ((Bool) -> Void)?) {
        guard let url = fileURL, let type = fileType else {
            runSavePanel(operation: .saveOperation, then: done)
            return
        }
        let ok = write(to: url, type: type, operation: .saveOperation)
        done?(ok)
    }

    @discardableResult
    func write(to url: URL, type: String, operation: NSDocumentSaveOperation) -> Bool {
        do {
            try write(to: url, ofType: type)
        } catch {
            present(error)
            return false
        }
        if operation != .saveToOperation {
            fileURL = url
            fileType = type
            fileModificationDate = Date()
            updateChangeCount(.changeCleared)
            for c in windowControllers { c.window?.representedURL = url }
        }
        return true
    }

    /// Ask where to save, in a sheet of the document's window (or modally with none).
    open func runSavePanel(operation: NSDocumentSaveOperation, then done: ((Bool) -> Void)?) {
        let type = fileType ?? Self.writableTypes.first ?? "public.data"
        let panel = NSSavePanel()
        panel.nameFieldStringValue = displayName
        if let ext = fileNameExtension(forType: type, saveOperation: operation) { panel.allowedFileTypes = [ext] }
        if let dir = fileURL?.deletingLastPathComponent() ?? NSDocumentController.shared.currentDirectory {
            panel.directoryURL = dir
        }
        let finish: (NSApplication.ModalResponse) -> Void = { [self] response in
            guard response == .OK, let url = panel.url else { done?(false); return }
            let ok = write(to: url, type: type, operation: operation)
            done?(ok)
        }
        if let window = windowForSheet {
            panel.beginSheetModal(for: window, completionHandler: finish)
        } else {
            finish(panel.runModal())
        }
    }

    // MARK: Closing

    /// Close, after asking about unsaved changes: "Do you want to save the changes…".
    open func canClose(then done: @escaping (Bool) -> Void) {
        guard isDocumentEdited else { done(true); return }
        let alert = NSAlert()
        alert.messageText = "Do you want to save the changes you made in the document \u{201C}\(displayName)\u{201D}?"
        alert.informativeText = "Your changes will be lost if you don\u{2019}t save them."
        _ = alert.addButton(withTitle: "Save")
        _ = alert.addButton(withTitle: "Cancel")
        _ = alert.addButton(withTitle: "Don\u{2019}t Save")
        let answer: (NSApplication.ModalResponse) -> Void = { [self, alert] r in
            _ = alert   // the sheet's buttons answer through it, so it lives till they do
            switch r {
            case .alertFirstButtonReturn: save(then: done)
            case .alertThirdButtonReturn: done(true)
            default: done(false)
            }
        }
        if let window = windowForSheet, window.isVisible {
            alert.beginSheetModal(for: window, completionHandler: answer)
        } else {
            answer(alert.runModal())
        }
    }

    /// Close the document and its windows with no question.
    open func close() {
        for c in windowControllers { c.close() }
        for c in windowControllers { removeWindowController(c) }
        controller.removeDocument(self)
    }

    /// The controller that has the document (the shared one until one adds it).
    weak var _controller: NSDocumentController?
    var controller: NSDocumentController { _controller ?? .shared }

    func present(_ error: Error) {
        let alert = NSAlert()
        alert.messageText = "The document \u{201C}\(displayName)\u{201D} could not be saved."
        alert.informativeText = error.localizedDescription
        _ = alert.addButton(withTitle: "OK")
        if let window = windowForSheet, window.isVisible {
            alert.beginSheetModal(for: window) { _ in _ = alert }
        } else { _ = alert.runModal() }
    }
}

// MARK: - NSWindowController

@MainActor
open class NSWindowController: NSResponder, NSWindowDelegate {
    open var window: NSWindow? {
        didSet {
            oldValue?.delegate = oldValue?.delegate === self ? nil : oldValue?.delegate
            window?.delegate = self
            synchronizeWindowTitleWithDocumentName()
        }
    }
    open weak var document: NSDocument? {
        didSet {
            if let old = oldValue, old !== document { old.removeWindowController(self) }
            if let document, !document.windowControllers.contains(where: { $0 === self }) { document.addWindowController(self) }
            synchronizeWindowTitleWithDocumentName()
        }
    }
    /// Whether the window's title follows the document's.
    open var shouldCascadeWindows = true

    public init(window: NSWindow?) {
        super.init()
        self.window = window
        window?.delegate = self
    }
    public override convenience init() { self.init(window: nil) }

    open func windowTitle(forDocumentDisplayName displayName: String) -> String { displayName }

    /// A document's windows share its undo manager (Cocoa's controller answers so too).
    open func windowWillReturnUndoManager(_ window: NSWindow) -> UndoManager? { document?.undoManager }

    open func synchronizeWindowTitleWithDocumentName() {
        guard let window, let document else { return }
        window.title = windowTitle(forDocumentDisplayName: document.displayName)
        window.representedURL = document.fileURL
        window.isDocumentEdited = document.isDocumentEdited
    }

    open func showWindow(_ sender: Any?) {
        window?.makeKeyAndOrderFront(sender)
    }
    open func close() {
        window?.close()
    }

    // Closing the window asks about unsaved changes first.
    private var closing = false
    open func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard let document, document.isDocumentEdited, !closing else { return true }
        closing = true
        document.canClose { [weak self, weak sender] ok in
            self?.closing = false
            guard ok, let self, let sender else { return }
            // The last controller closes the document; the others just close.
            if let d = self.document, d.windowControllers.count == 1 { d.close() } else { sender.close() }
        }
        return false
    }
    open func windowWillClose(_ notification: Notification) {
        guard let document, !closing else { return }
        if document.windowControllers.count <= 1 { document.controller.removeDocument(document) }
    }
}

// MARK: - NSDocumentController

@MainActor
@Responder
open class NSDocumentController: NSResponder {
    public static let shared = NSDocumentController()

    public private(set) var documents: [NSDocument] = []
    private var classes: [(type: String, extensions: [String], make: () -> NSDocument)] = []
    private var untitled = 0
    private var untitledNames: [ObjectIdentifier: Int] = [:]
    /// Where the Open panel starts, until a file has been opened.
    open var currentDirectory: URL?

    /// The documents of an app are named in code: a type, the file name extensions it has, and a
    /// maker. The first registered is the default for New.
    open func registerDocumentType(_ type: String, extensions: [String], make: @escaping () -> NSDocument) {
        classes.append((type, extensions, make))
    }
    open var documentTypes: [String] { classes.map(\.type) }
    open var openableExtensions: [String] { classes.flatMap(\.extensions) }

    open func type(forContentsOf url: URL) -> String? {
        let ext = url.pathExtension.lowercased()
        return classes.first { $0.extensions.contains(ext) }?.type
    }

    open var currentDocument: NSDocument? {
        guard let w = NSApplication.shared.mainWindow else { return nil }
        return document(for: w)
    }
    open func document(for window: NSWindow) -> NSDocument? {
        documents.first { $0.windowControllers.contains { $0.window === window } }
    }
    open func document(for url: URL) -> NSDocument? {
        documents.first { $0.fileURL?.standardizedFileURL == url.standardizedFileURL }
    }
    open func addDocument(_ document: NSDocument) {
        document._controller = self
        if !documents.contains(where: { $0 === document }) { documents.append(document) }
    }
    open func removeDocument(_ document: NSDocument) {
        documents.removeAll { $0 === document }
    }
    func _untitledName(for document: NSDocument) -> String {
        let id = ObjectIdentifier(document)
        if untitledNames[id] == nil { untitled += 1; untitledNames[id] = untitled }
        let n = untitledNames[id]!
        return n == 1 ? "Untitled" : "Untitled \(n)"
    }

    open func makeDocument(withContentsOf url: URL, ofType type: String) throws -> NSDocument {
        guard let entry = classes.first(where: { $0.type == type }) else { throw CocoaError(.fileReadUnsupportedScheme) }
        let doc = entry.make()
        try doc.read(from: url, ofType: type)
        doc.fileURL = url
        doc.fileType = type
        return doc
    }

    /// Open a file (a window already showing it comes forward).
    @discardableResult
    open func openDocument(withContentsOf url: URL, display: Bool) throws -> NSDocument {
        if let open = document(for: url) {
            if display { open.showWindows() }
            return open
        }
        guard let type = type(forContentsOf: url) else { throw CocoaError(.fileReadUnsupportedScheme) }
        let doc = try makeDocument(withContentsOf: url, ofType: type)
        addDocument(doc)
        currentDirectory = url.deletingLastPathComponent()
        doc.makeWindowControllers()
        if display { doc.showWindows() }
        return doc
    }

    @discardableResult
    open func openUntitledDocumentAndDisplay(_ display: Bool) -> NSDocument? {
        guard let entry = classes.first else { return nil }
        let doc = entry.make()
        doc.fileType = entry.type
        addDocument(doc)
        doc.makeWindowControllers()
        if display { doc.showWindows() }
        return doc
    }

    @IBAction open func newDocument(_ sender: Any?) {
        openUntitledDocumentAndDisplay(true)
    }

    /// File ▸ Open…: the Open panel as a sheet of the front window, or on its own with none.
    @IBAction open func openDocument(_ sender: Any?) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.allowedFileTypes = openableExtensions
        if let dir = currentDirectory { panel.directoryURL = dir }
        let finish: (NSApplication.ModalResponse) -> Void = { [self] r in
            guard r == .OK else { return }
            for url in panel.urls {
                do { try openDocument(withContentsOf: url, display: true) } catch {
                    let alert = NSAlert()
                    alert.messageText = "The document \u{201C}\(url.lastPathComponent)\u{201D} could not be opened."
                    alert.informativeText = error.localizedDescription
                    _ = alert.addButton(withTitle: "OK")
                    _ = alert.runModal()
                }
            }
        }
        if let w = NSApplication.shared.mainWindow ?? NSApplication.shared.keyWindow, w.isVisible, !w.isSheet {
            panel.beginSheetModal(for: w, completionHandler: finish)
        } else {
            finish(panel.runModal())
        }
    }

    @IBAction open func saveAllDocuments(_ sender: Any?) {
        for d in documents where d.isDocumentEdited { d.save(then: nil) }
    }
    open var hasEditedDocuments: Bool { documents.contains { $0.isDocumentEdited } }

    /// Before the app quits: each edited document may be saved, or stop the quit.
    open func reviewUnsavedDocuments(then done: @escaping (Bool) -> Void) {
        var queue = documents.filter(\.isDocumentEdited)
        func next() {
            guard let d = queue.first else { done(true); return }
            queue.removeFirst()
            d.windowControllers.first?.showWindow(nil)
            d.canClose { ok in ok ? next() : done(false) }
        }
        next()
    }
}
