// SPDX-License-Identifier: BSD-2-Clause
//
// The pasteboard (PHASE4 S4.1), in Apple's shape from its public
// documentation. Synchronous and bound to no actor, as theirs: any thread may
// use it.
//
// A pasteboard holds items, each a list of types with their data or a promise
// of it. What this process wrote is answered here, promises included, so a
// program reading what it promised can't wait for itself. What another
// program put on the general pasteboard is read through the window system (a
// `PasteboardSystem`: the Wayland selection now, `pbs` in S4.2). Named
// pasteboards stay within the process until `pbs`.
//
// An `NSPasteboard` is a handle on a board: every one of a name shares its
// contents.
//
// **Locking.** Every board's state, and every item's, is under one lock, which
// is never held while anything outside this file is called: a data provider
// or owner (it writes back into the pasteboard), an object being read or
// written, the window system. So a call out may use any pasteboard. A call
// that changes a board does so in one locked step; what must be asked of an
// object is asked before it.
//
// Type names are uniform type identifiers. Apple's pages give no raw values
// for `PasteboardType`'s constants; these are the identifiers their uniform
// type pages give for the same things (**Proposed** until a Mac says).

import Foundation
@_spi(Otorongo) internal import OtoIPC

/// Where the general pasteboard's data goes and comes from beyond the
/// process. Called with no lock held, from any thread.
@_spi(Otorongo)
public protocol PasteboardSystem: AnyObject, Sendable {
    /// This process is about to replace the contents. The system's count of
    /// the new ones, where it keeps one.
    func claim() -> Int?
    /// This process's pasteboard now holds `types`; `data` gives what another
    /// program asks for. No types: it holds nothing.
    func publish(types: [String], data: @escaping @Sendable (String) -> Data?)
    /// What another program's selection gives for `type`, as it comes (a URL
    /// type as a `text/uri-list`): nil when it doesn't.
    func read(type: String) -> Data?
    /// The program is quitting: what the system is to keep, give it now.
    func handOver()
}

extension PasteboardSystem {
    public func claim() -> Int? { nil }
    public func handOver() {}
}

private let pasteboardLock = NSLock()
private func locked<T>(_ body: () throws -> T) rethrows -> T {
    pasteboardLock.lock()
    defer { pasteboardLock.unlock() }
    return try body()
}

/// What a name's handles share. Under `pasteboardLock`.
private final class Board: @unchecked Sendable {
    var items: [NSPasteboardItem] = []
    var changeCount = 0
    /// The types of another program's selection, when it holds the
    /// pasteboard; nil while this process does.
    var foreign: [String]?
    /// Who `declareTypes` named, to be told when the contents go.
    var owner: AnyObject?
    var system: (any PasteboardSystem)?

    nonisolated(unsafe) static var byName: [String: Board] = [:]

    static func named(_ name: String) -> Board {
        locked {
            if let board = unsafe byName[name] { return board }
            let board = Board()
            unsafe byName[name] = board
            return board
        }
    }
}

extension NSPasteboardReadingOptions {
    /// As data: the option that is none of the others.
    public static var asData: NSPasteboardReadingOptions { [] }
}

/// What a property list from elsewhere is told by.
enum PropertyList {
    static func isXML(_ bytes: [UInt8]) -> Bool { bytes.starts(with: "<?xml".utf8) }
}

// MARK: - Protocols

/// An object that can be put on a pasteboard.
public protocol NSPasteboardWriting: NSObjectProtocol {
    func writableTypes(for pasteboard: NSPasteboard) -> [NSPasteboard.PasteboardType]
    func pasteboardPropertyList(forType type: NSPasteboard.PasteboardType) -> Any?
}

/// An object that can be made from what is on a pasteboard. (`NSString` and
/// `NSURL` are read by the pasteboard itself: a class Foundation declares
/// can't be given a required initializer here.)
public protocol NSPasteboardReading: NSObjectProtocol {
    init?(pasteboardPropertyList propertyList: Any, ofType type: NSPasteboard.PasteboardType)
    static func readableTypes(for pasteboard: NSPasteboard) -> [NSPasteboard.PasteboardType]
    static func readingOptions(forType type: NSPasteboard.PasteboardType,
                               pasteboard: NSPasteboard) -> NSPasteboard.ReadingOptions
}

extension NSPasteboardReading {
    /// As data.
    public static func readingOptions(forType type: NSPasteboard.PasteboardType,
                                      pasteboard: NSPasteboard) -> NSPasteboard.ReadingOptions { [] }
}

/// Gives an item's promised data when it is first asked for, on the thread
/// that asks.
public protocol NSPasteboardItemDataProvider: NSObjectProtocol {
    func pasteboard(_ pasteboard: NSPasteboard?, item: NSPasteboardItem,
                    provideDataForType type: NSPasteboard.PasteboardType)
    func pasteboardFinishedWithDataProvider(_ pasteboard: NSPasteboard)
}

extension NSPasteboardItemDataProvider {
    public func pasteboardFinishedWithDataProvider(_ pasteboard: NSPasteboard) {}
}

/// The owner `declareTypes(_:owner:)` names, asked for what it declared.
public protocol NSPasteboardTypeOwner: NSObjectProtocol {
    func pasteboard(_ sender: NSPasteboard, provideDataForType type: NSPasteboard.PasteboardType)
    func pasteboardChangedOwner(_ sender: NSPasteboard)
}

extension NSPasteboardTypeOwner {
    public func pasteboardChangedOwner(_ sender: NSPasteboard) {}
}

// MARK: - NSPasteboard

#if OTO_OBJC
@objc(NSPasteboard) @objcMembers
#endif
/// `@unchecked Sendable`: `final`, and the contents it hands out are kept in
/// the `Board`, which guards them with a lock; what else it holds is set once
/// at its making.
public final class NSPasteboard: NSObject, @unchecked Sendable {
    public struct Name: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(_ rawValue: String) { self.rawValue = rawValue }
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let general = Name("Apple CFPasteboard general")
        public static let font = Name("Apple CFPasteboard font")
        public static let ruler = Name("Apple CFPasteboard ruler")
        public static let find = Name("Apple CFPasteboard find")
        public static let drag = Name("Apple CFPasteboard drag")
    }

    public struct PasteboardType: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(_ rawValue: String) { self.rawValue = rawValue }
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let string = PasteboardType(PasteboardWire.string)
        public static let fileURL = PasteboardType(PasteboardWire.fileURL)
        public static let URL = PasteboardType(PasteboardWire.url)
        public static let png = PasteboardType("public.png")
        public static let tiff = PasteboardType("public.tiff")
        public static let pdf = PasteboardType("com.adobe.pdf")
        public static let rtf = PasteboardType("public.rtf")
        public static let html = PasteboardType("public.html")

        fileprivate var isURL: Bool { self == .fileURL || self == .URL }
    }

    public struct ReadingOptionKey: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let urlReadingFileURLsOnly = ReadingOptionKey(rawValue: "NSPasteboardURLReadingFileURLsOnlyKey")
    }

    public typealias WritingOptions = NSPasteboardWritingOptions
    public typealias ReadingOptions = NSPasteboardReadingOptions

    public let name: Name
    private let board: Board

    public init(name: Name) {
        self.name = name
        board = Board.named(name.rawValue)
        super.init()
    }

    private static let shared = NSPasteboard(name: .general)
    /// The pasteboard Copy and Paste use.
    public class var general: NSPasteboard { shared }

    /// One more for each time the contents are replaced, here or elsewhere.
    public var changeCount: Int { locked { board.changeCount } }

    // MARK: Writing

    /// Empty it, and take it from whoever held it.
    @discardableResult
    public func clearContents() -> Int {
        let count = replace(owner: nil, items: [], count: claim())
        publish()
        return count
    }

    /// The new contents' types, whose data `newOwner` gives when asked (or
    /// `setData` gives at once).
    @discardableResult
    public func declareTypes(_ newTypes: [PasteboardType], owner newOwner: Any?) -> Int {
        let item = NSPasteboardItem()
        let owner = newOwner as AnyObject?
        for type in newTypes { item.promise(type, from: owner) }
        let count = replace(owner: owner, items: [item], count: claim())
        publish()
        return count
    }

    /// More types on the first item: 0 when another program holds the
    /// pasteboard.
    @discardableResult
    public func addTypes(_ newTypes: [PasteboardType], owner newOwner: Any?) -> Int {
        let owner = newOwner as AnyObject?
        let (count, replaced): (Int, [NSPasteboardItem.Entry?]) = locked {
            guard board.foreign == nil else { return (0, []) }
            let item = firstItem()
            return (board.changeCount, newTypes.map { item.set($0, .promised(owner)) })
        }
        withExtendedLifetime(replaced) {}
        if count != 0 { publish() }
        return count
    }

    /// False when another program holds the pasteboard (`clearContents`
    /// takes it).
    @discardableResult
    public func setData(_ data: Data?, forType type: PasteboardType) -> Bool {
        guard let data else { return false }
        let (taken, old): (Bool, NSPasteboardItem.Entry?) = locked {
            guard board.foreign == nil else { return (false, nil) }
            return (true, firstItem().set(type, .data(data)))
        }
        if taken, old == nil { publish() }
        return taken
    }

    @discardableResult
    public func setString(_ string: String, forType type: PasteboardType) -> Bool {
        setData(Data(string.utf8), forType: type)
    }

    @discardableResult
    public func setPropertyList(_ propertyList: Any, forType type: PasteboardType) -> Bool {
        setData(Self.data(ofPropertyList: propertyList), forType: type)
    }

    /// Add these as items. False if any can't be put on it, with none added.
    @discardableResult
    public func writeObjects(_ objects: [any NSPasteboardWriting]) -> Bool {
        var items: [NSPasteboardItem] = []
        for object in objects {
            if let item = object as? NSPasteboardItem {
                // An item is on one pasteboard, once.
                guard !items.contains(where: { $0 === item }), item.isFree else { return false }
                items.append(item)
                continue
            }
            let item = NSPasteboardItem()
            for type in object.writableTypes(for: self) {
                guard let value = object.pasteboardPropertyList(forType: type),
                      let data = Self.data(ofPropertyList: value) else { continue }
                item.setData(data, forType: type)
            }
            guard !item.types.isEmpty else { return false }
            items.append(item)
        }
        let added: Bool = locked {
            guard board.foreign == nil, items.allSatisfy({ $0.boardName == nil }) else { return false }
            for item in items { item.boardName = name }
            board.items += items
            return true
        }
        if added { publish() }
        return added
    }

    /// Release it: nothing is kept for a pasteboard no one holds.
    public func releaseGlobally() { clearContents() }

    /// Under the lock.
    private func firstItem() -> NSPasteboardItem {
        if let item = board.items.first { return item }
        let item = NSPasteboardItem()
        item.boardName = name
        board.items = [item]
        return item
    }

    private func claim() -> Int? { locked({ board.system })?.claim() }

    /// New contents, and those who gave the old ones told (by `told`, which
    /// is where their code runs). The system's count is theirs, where it has
    /// one.
    private func replace(owner: AnyObject?, items: [NSPasteboardItem], foreign: [String]? = nil,
                         count newCount: Int? = nil, told run: (@escaping () -> Void) -> Void = { $0() }) -> Int {
        for item in items { locked { item.boardName = name } }
        let (old, oldOwner, count): ([NSPasteboardItem], AnyObject?, Int) = locked {
            let old = (board.items, board.owner)
            board.items = items
            board.owner = owner
            board.foreign = foreign
            board.changeCount = newCount ?? board.changeCount + 1
            return (old.0, old.1, board.changeCount)
        }
        let same = oldOwner === owner
        run { [self] in
            if !same, let oldOwner = oldOwner as? any NSPasteboardTypeOwner { oldOwner.pasteboardChangedOwner(self) }
            var told: [AnyObject] = []
            for provider in old.flatMap(\.providers) where !told.contains(where: { $0 === provider }) {
                told.append(provider)
                (provider as? any NSPasteboardItemDataProvider)?.pasteboardFinishedWithDataProvider(self)
            }
        }
        return count
    }

    // MARK: Reading

    /// The types there are, without reading any.
    public var types: [PasteboardType]? {
        let (foreign, items) = locked { (board.foreign, board.items) }
        if let foreign { return foreign.map { PasteboardType($0) } }
        var seen = Set<PasteboardType>()
        return items.flatMap(\.types).filter { seen.insert($0).inserted }
    }

    /// The first of `types` that there is, without reading it.
    public func availableType(from types: [PasteboardType]) -> PasteboardType? {
        let have = Set(self.types ?? [])
        return types.first(where: have.contains)
    }

    /// The first item's data for `type`. From another program this waits for
    /// it, up to a second while nothing comes.
    public func data(forType type: PasteboardType) -> Data? { lookUp(type).data }

    /// The data, and whether it is this program's own, as of one moment.
    private func lookUp(_ type: PasteboardType) -> (data: Data?, ours: Bool) {
        let (foreign, items, system) = locked { (board.foreign, board.items, board.system) }
        guard let foreign else { return (items.first { $0.types.contains(type) }?.data(forType: type), true) }
        guard foreign.contains(type.rawValue), let system else { return (nil, false) }
        guard type.isURL else { return (system.read(type: type.rawValue), false) }
        return (Self.uris(system.read(type: type.rawValue), as: type).first.map { Data($0.utf8) }, false)
    }

    public func string(forType type: PasteboardType) -> String? {
        data(forType: type).map { String(decoding: $0, as: UTF8.self) }
    }

    public func propertyList(forType type: PasteboardType) -> Any? {
        let found = lookUp(type)
        return found.data.map { Self.propertyList(of: $0, binary: found.ours) }
    }

    /// The items. Another program's selection is one, or one for each URL it
    /// lists (which reads the list).
    public var pasteboardItems: [NSPasteboardItem]? {
        let (foreign, items, count) = locked { (board.foreign, board.items, board.changeCount) }
        guard let foreign else { return items }
        guard !foreign.isEmpty else { return [] }
        let types = foreign.map { PasteboardType($0) }
        let urlTypes = types.filter(\.isURL)
        var uris: [String] = []
        if let type = urlTypes.first, let system = locked({ board.system }) {
            uris = Self.uris(system.read(type: type.rawValue), as: .URL)
        }
        let reader = ForeignData(self, changeCount: count)
        let first = NSPasteboardItem()
        for type in types where !type.isURL { first.promise(type, from: reader) }
        var made = [first]
        for (i, uri) in uris.enumerated() {
            if i > 0 { made.append(NSPasteboardItem()) }
            for type in urlTypes where type == .URL || uri.hasPrefix("file:") {
                made[i].setString(uri, forType: type)
            }
        }
        return made.filter { !$0.types.isEmpty }
    }

    public func canReadObject(forClasses classArray: [AnyClass],
                              options: [ReadingOptionKey: Any]? = nil) -> Bool {
        let have = Set(types ?? [])
        return classArray.contains { wanted in
            if wanted is NSString.Type { return have.contains(.string) }
            if wanted is NSURL.Type {
                return have.contains(.fileURL) || (!Self.filesOnly(options) && have.contains(.URL))
            }
            if wanted == NSPasteboardItem.self { return !have.isEmpty }
            guard let reading = wanted as? any NSPasteboardReading.Type else { return false }
            return reading.readableTypes(for: self).contains(where: have.contains)
        }
    }

    /// An object for each item that one of the classes can be made from, the
    /// first such class's.
    public func readObjects(forClasses classArray: [AnyClass],
                            options: [ReadingOptionKey: Any]? = nil) -> [Any]? {
        (pasteboardItems ?? []).compactMap { item in
            for wanted in classArray {
                if let object = object(wanted, from: item, options: options) { return object }
            }
            return nil
        }
    }

    private func object(_ wanted: AnyClass, from item: NSPasteboardItem,
                        options: [ReadingOptionKey: Any]?) -> Any? {
        if wanted is NSString.Type {
            return item.string(forType: .string).map {
                wanted is NSMutableString.Type ? NSMutableString(string: $0) : NSString(string: $0)
            }
        }
        if wanted is NSURL.Type {
            let uri = item.string(forType: .fileURL) ?? item.string(forType: .URL)
            guard let uri, let url = NSURL(string: uri), url.isFileURL || !Self.filesOnly(options) else { return nil }
            return url
        }
        if wanted == NSPasteboardItem.self { return item }
        guard let reading = wanted as? any NSPasteboardReading.Type,
              let type = reading.readableTypes(for: self).first(where: item.types.contains),
              let data = item.data(forType: type) else { return nil }
        let how = reading.readingOptions(forType: type, pasteboard: self)
        let value: Any = if how.contains(.asString) {
            String(decoding: data, as: UTF8.self)
        } else if how.contains(.asPropertyList) {
            Self.propertyList(of: data, binary: false)
        } else {
            data
        }
        return reading.init(pasteboardPropertyList: value, ofType: type)
    }

    private static func filesOnly(_ options: [ReadingOptionKey: Any]?) -> Bool {
        options?[.urlReadingFileURLsOnly] as? Bool == true
    }

    private static func uris(_ list: Data?, as type: PasteboardType) -> [String] {
        let uris = PasteboardWire.uris(inList: Array(list ?? Data()))
        return type == .fileURL ? uris.filter { $0.hasPrefix("file:") } : uris
    }

    // MARK: Property lists

    /// A string or data goes as its bytes; anything else as an XML property
    /// list.
    fileprivate static func data(ofPropertyList value: Any) -> Data? {
        if let data = value as? Data { return data }
        if let string = value as? String { return Data(string.utf8) }
        return try? PropertyListSerialization.data(fromPropertyList: value, format: .xml, options: 0)
    }

    /// The property list `data` is, if it begins as one; else its string.
    /// A binary one only of this program's own (`binary`): another's may take
    /// seconds and hundreds of megabytes to read from a hundred bytes.
    fileprivate static func propertyList(of data: Data, binary: Bool) -> Any {
        if PropertyList.isXML(Array(data.prefix(5))) || (binary && data.starts(with: "bplist".utf8)),
           let list = unsafe try? PropertyListSerialization.propertyList(from: data, options: [], format: nil) {
            return list
        }
        return String(decoding: data, as: UTF8.self)
    }

    // MARK: The system

    /// Give this pasteboard a way beyond the process (nil takes it away).
    @_spi(Otorongo)
    public func _attach(_ system: (any PasteboardSystem)?) {
        let old: (any PasteboardSystem)? = locked {
            defer { board.system = system }
            return board.system
        }
        withExtendedLifetime(old) {}
    }

    /// Hold `types` of another program's, which `source` reads, with no
    /// system of this pasteboard's own: a drag's. Nil: let them go.
    func _holdForeign(_ types: [String], from source: (any PasteboardSystem)?) {
        _attach(nil)
        _ = replace(owner: nil, items: [], foreign: source == nil ? nil : types)
        if let source { _attach(source) }
    }

    /// Another program's selection now offers `types`. None is nobody's: if
    /// another program held the pasteboard it is empty now, and otherwise
    /// nothing here changes (the server says so of our own clearing, too).
    @_spi(Otorongo)
    public func _systemChanged(types: [String]) {
        if types.isEmpty, locked({ board.foreign == nil }) { return }
        _ = replace(owner: nil, items: [], foreign: types.isEmpty ? nil : types)
    }

    /// The system, which counts the changes, says another has the
    /// pasteboard. The same count again is the same contents with fewer
    /// types, their owner having gone. `told` runs what is to run of the
    /// program's own.
    @_spi(Otorongo)
    public func _systemReplaced(types: [String], count: Int, told: (@escaping () -> Void) -> Void) {
        let stale: Bool = locked { count < board.changeCount || (count == board.changeCount && board.foreign == nil) }
        if stale { return }
        _ = replace(owner: nil, items: [], foreign: types, count: count, told: told)
    }

    /// The program is quitting: have the system take what it is to keep.
    @_spi(Otorongo)
    public func _handOver() {
        locked({ board.system })?.handOver()
    }

    private func publish() {
        let (system, foreign, items) = locked { (board.system, board.foreign, board.items) }
        guard let system, foreign == nil else { return }
        var seen = Set<PasteboardType>()
        let types = items.flatMap(\.types).filter { seen.insert($0).inserted }
        system.publish(types: types.map(\.rawValue)) { [self] in dataForOthers(PasteboardType($0)) }
    }

    /// What another program gets for `type`: for a URL type, a list of every
    /// item's.
    func dataForOthers(_ type: PasteboardType) -> Data? {
        let items = locked { board.foreign == nil ? board.items : [] }
        guard type.isURL else { return items.first { $0.types.contains(type) }?.data(forType: type) }
        let uris = items.compactMap { $0.string(forType: type) }
        return uris.isEmpty ? nil : Data(PasteboardWire.uriList(uris))
    }
}

/// Reads another program's data for the items made of its selection. Stale,
/// as Apple's items are, once the pasteboard changes.
private final class ForeignData: NSObject, NSPasteboardItemDataProvider {
    let board: NSPasteboard
    let changeCount: Int
    init(_ board: NSPasteboard, changeCount: Int) {
        self.board = board
        self.changeCount = changeCount
    }

    func pasteboard(_ pasteboard: NSPasteboard?, item: NSPasteboardItem,
                    provideDataForType type: NSPasteboard.PasteboardType) {
        guard board.changeCount == changeCount, let data = board.data(forType: type) else { return }
        item.setData(data, forType: type)
    }
}

// MARK: - NSPasteboardItem

#if OTO_OBJC
@objc(NSPasteboardItem) @objcMembers
#endif
public final class NSPasteboardItem: NSObject, NSPasteboardWriting, NSPasteboardReading, @unchecked Sendable {
    fileprivate enum Entry {
        case data(Data)
        /// Not given yet: who to ask, if anyone.
        case promised(AnyObject?)
    }

    // Under `pasteboardLock`.
    private var order: [NSPasteboard.PasteboardType] = []
    private var entries: [NSPasteboard.PasteboardType: Entry] = [:]
    /// The threads asking for a type now: one that asks again while being
    /// asked gets nothing rather than recursing.
    private var asking: [NSPasteboard.PasteboardType: [ObjectIdentifier]] = [:]
    /// The pasteboard it is on.
    fileprivate var boardName: NSPasteboard.Name?

    public override init() { super.init() }

    public init?(pasteboardPropertyList propertyList: Any, ofType type: NSPasteboard.PasteboardType) {
        guard let data = NSPasteboard.data(ofPropertyList: propertyList) else { return nil }
        super.init()
        _ = set(type, .data(data))
    }

    public static func readableTypes(for pasteboard: NSPasteboard) -> [NSPasteboard.PasteboardType] { [] }

    public func writableTypes(for pasteboard: NSPasteboard) -> [NSPasteboard.PasteboardType] { types }
    public func pasteboardPropertyList(forType type: NSPasteboard.PasteboardType) -> Any? { data(forType: type) }

    public var types: [NSPasteboard.PasteboardType] { locked { order } }

    fileprivate var isFree: Bool { locked { boardName == nil } }

    fileprivate var providers: [AnyObject] {
        locked {
            order.compactMap { type in
                if case .promised(let from?) = entries[type] { return from }
                return nil
            }
        }
    }

    /// Under the lock. What was there for the type, which the caller lets go
    /// only once unlocked: it may hold the last reference to a provider, whose
    /// end may use a pasteboard.
    fileprivate func set(_ type: NSPasteboard.PasteboardType, _ entry: Entry) -> Entry? {
        let old = entries.updateValue(entry, forKey: type)
        if old == nil { order.append(type) }
        return old
    }

    fileprivate func promise(_ type: NSPasteboard.PasteboardType, from: AnyObject?) {
        _ = locked { set(type, .promised(from)) }
    }

    @discardableResult
    public func setData(_ data: Data, forType type: NSPasteboard.PasteboardType) -> Bool {
        _ = locked { set(type, .data(data)) }
        return true
    }

    @discardableResult
    public func setString(_ string: String, forType type: NSPasteboard.PasteboardType) -> Bool {
        setData(Data(string.utf8), forType: type)
    }

    @discardableResult
    public func setPropertyList(_ propertyList: Any, forType type: NSPasteboard.PasteboardType) -> Bool {
        guard let data = NSPasteboard.data(ofPropertyList: propertyList) else { return false }
        return setData(data, forType: type)
    }

    @discardableResult
    public func setDataProvider(_ dataProvider: any NSPasteboardItemDataProvider,
                                forTypes types: [NSPasteboard.PasteboardType]) -> Bool {
        for type in types { promise(type, from: dataProvider) }
        return true
    }

    public func availableType(from types: [NSPasteboard.PasteboardType]) -> NSPasteboard.PasteboardType? {
        let have = Set(self.types)
        return types.first(where: have.contains)
    }

    /// The data, asking its promiser for it the first time.
    public func data(forType type: NSPasteboard.PasteboardType) -> Data? {
        let me = ObjectIdentifier(Thread.current)
        let (entry, name): (Entry?, NSPasteboard.Name?) = locked {
            let entry = entries[type]
            if case .promised = entry {
                if asking[type]?.contains(me) == true { return (nil, nil) }
                asking[type, default: []].append(me)
            }
            return (entry, boardName)
        }
        switch entry {
        case .data(let data): return data
        case nil: return nil
        case .promised(let from):
            let pasteboard = name.map { NSPasteboard(name: $0) }
            if let provider = from as? any NSPasteboardItemDataProvider {
                provider.pasteboard(pasteboard, item: self, provideDataForType: type)
            } else if let owner = from as? any NSPasteboardTypeOwner, let pasteboard {
                owner.pasteboard(pasteboard, provideDataForType: type)
            }
            return locked {
                asking[type]?.removeAll { $0 == me }
                if case .data(let data) = entries[type] { return data }
                return nil
            }
        }
    }

    public func string(forType type: NSPasteboard.PasteboardType) -> String? {
        data(forType: type).map { String(decoding: $0, as: UTF8.self) }
    }

    public func propertyList(forType type: NSPasteboard.PasteboardType) -> Any? {
        // An item doesn't say whose it is.
        data(forType: type).map { NSPasteboard.propertyList(of: $0, binary: false) }
    }
}

// MARK: - What Foundation's classes put on one

extension NSString: NSPasteboardWriting {
    public func writableTypes(for pasteboard: NSPasteboard) -> [NSPasteboard.PasteboardType] { [.string] }
    public func pasteboardPropertyList(forType type: NSPasteboard.PasteboardType) -> Any? {
        type == .string ? String(describing: self) : nil
    }
}

/// A file's URL goes with its path as text; any other URL with itself.
extension NSURL: NSPasteboardWriting {
    public func writableTypes(for pasteboard: NSPasteboard) -> [NSPasteboard.PasteboardType] {
        [isFileURL ? .fileURL : .URL, .string]
    }

    public func pasteboardPropertyList(forType type: NSPasteboard.PasteboardType) -> Any? {
        switch type {
        case .fileURL where isFileURL, .URL: absoluteString
        case .string: isFileURL ? path : absoluteString
        default: nil
        }
    }
}
