// SPDX-License-Identifier: BSD-2-Clause
//
// What `pbs` knows and decides (PHASE4 S4.2, D8): who holds each pasteboard,
// what is on it, and where a read goes. No Wayland, no sockets: events go in,
// and what to do comes out as `Action`s.
//
// `pbs` hands descriptors on. A reader makes a pipe and gives the end to write
// to; it goes to whoever has the data (the application that owns the
// pasteboard, or another program's selection offer), or `pbs` writes what it
// keeps. The only bytes it holds are its own copy.
//
// **What outlives its owner.** Another program's selection is read as soon as
// it is made, and put back when that selection goes empty, which is what its
// quitting looks like (and what its clearing looks like too: the protocol
// doesn't tell them apart). An application of ours keeps its promises while it
// runs, and gives them over before it quits; what it hadn't given when it goes
// is lost.

@_spi(Otorongo) import OtoIPC

public typealias ClientID = Int
public typealias OfferID = Int

/// How much `pbs` keeps (**Proposed**).
public struct PasteboardLimits: Sendable {
    public var typeBytes = 16 << 20
    public var totalBytes = 64 << 20
    public var types = 64
    public var pasteboards = 32
    public var nameBytes = 128
    public init() {}
}

/// Something for `pbs` to do. A descriptor in an action is the action's: it
/// is closed once the action is done with it.
public enum Action: Equatable {
    /// Tell a client what is on a pasteboard now.
    case changed(ClientID, name: String, count: Int, types: [String])
    /// Ask the owner to write `type` to the descriptor.
    case askOwner(ClientID, name: String, type: String, fd: Int32)
    /// Ask another program's offer for `mime`.
    case receive(OfferID, mime: String, fd: Int32)
    /// Write these bytes, which are ours.
    case serve([UInt8], fd: Int32)
    /// Ask another program's offer for `mime`, and read what comes as
    /// `collected(key, …)`.
    case fetch(OfferID, mime: String, key: Int)
    /// Read the descriptor to its end, as `collected(key, …)`.
    case collect(Int32, key: Int)
    case close(Int32)
}

public struct PasteboardCore {
    public static let general = "Apple CFPasteboard general"
    /// Offered by password managers on what shouldn't be kept (**Proposed**
    /// to honour it: such a selection is passed on, never copied).
    public static let secretMime = "x-kde-passwordManagerHint"

    enum Owner: Equatable {
        case nobody
        case client(ClientID)
        /// Another program, through its offer.
        case foreign(OfferID, mimes: [String])
        /// Ours: what is left of an owner that has gone.
        case kept
    }

    struct Entry {
        var type: String
        var data: [UInt8]?
        /// Data is on its way under this key.
        var key: Int?
        /// Readers of what is on its way.
        var waiting: [Int32] = []
    }
    /// The most readers kept waiting for one type.
    private static let mostWaiting = 16

    struct Board {
        var count = 0
        var owner = Owner.nobody
        var entries: [Entry] = []
        var types: [String] { entries.map(\.type) }
    }

    private(set) var boards: [String: Board] = [:]
    /// Which pasteboards each client watches.
    private var watching: [ClientID: Set<String>] = [:]
    /// Where each collection goes.
    /// And how much must come, where the giver said.
    private var keys: [Int: (name: String, type: String, size: Int?)] = [:]
    private var lastKey = 0
    /// The Wayland selection no longer says what the general pasteboard does.
    private var selectionStale = false
    private let limits: PasteboardLimits

    public init(limits: PasteboardLimits = .init()) {
        self.limits = limits
        // Always there, whoever takes the other names.
        boards[Self.general] = Board()
    }

    // MARK: - Clients

    /// A client uses a pasteboard from now on: what is on it. Nil when the
    /// name is refused.
    public mutating func open(_ client: ClientID, _ name: String) -> (count: Int, types: [String])? {
        if boards[name] == nil {
            guard !name.isEmpty, name.utf8.count <= limits.nameBytes, boards.count <= limits.pasteboards
            else { return nil }
            boards[name] = Board()
        }
        watching[client, default: []].insert(name)
        return (boards[name]!.count, boards[name]!.types)
    }

    /// The client's connection ended: what it owned is kept as far as it was
    /// given.
    public mutating func closed(_ client: ClientID) -> [Action] {
        watching[client] = nil
        var actions: [Action] = []
        for (name, board) in boards where board.owner == .client(client) {
            actions += keepWhatThereIs(name)
        }
        return actions
    }

    /// New, empty contents, the client's: their count.
    public mutating func clear(_ client: ClientID, _ name: String) -> (count: Int, actions: [Action])? {
        guard open(client, name) != nil else { return nil }
        let ended = replace(name, owner: .client(client), types: [])
        return (boards[name]!.count, ended + tell(name, except: client))
    }

    /// The client's contents now have these types too.
    public mutating func declare(_ client: ClientID, _ name: String, types: [String]) -> [Action] {
        guard let board = boards[name], board.owner == .client(client) else { return [] }
        var entries = board.entries
        for type in types where entries.count < limits.types && !entries.contains(where: { $0.type == type }) {
            entries.append(Entry(type: type))
        }
        guard entries.count != board.entries.count else { return [] }
        boards[name]!.entries = entries
        if name == Self.general { selectionStale = true }
        return tell(name, except: client)
    }

    /// The owner gives a type's data, `size` bytes to be read from `fd`:
    /// less, and it was cut off.
    public mutating func give(_ client: ClientID, _ name: String, type: String, size: Int, fd: Int32) -> [Action] {
        guard let board = boards[name], board.owner == .client(client),
              let i = board.entries.firstIndex(where: { $0.type == type }) else { return [.close(fd)] }
        let key = newKey(name, type, size: size)
        boards[name]!.entries[i].key = key
        return [.collect(fd, key: key)]
    }

    /// A client wants `type` written to `fd`.
    public mutating func read(_ client: ClientID, _ name: String, type: String, fd: Int32) -> [Action] {
        guard let board = boards[name], let entry = board.entries.first(where: { $0.type == type }) else {
            return [.close(fd)]
        }
        if let data = entry.data { return [.serve(data, fd: fd)] }
        // Given, or being read from another program that may be gone by now,
        // and not all here: it is served when it is.
        if entry.key != nil, !isForeign(board.owner), entry.waiting.count < Self.mostWaiting,
           let i = board.entries.firstIndex(where: { $0.type == type }) {
            boards[name]!.entries[i].waiting.append(fd)
            return []
        }
        switch board.owner {
        case .client(let owner):
            return [.askOwner(owner, name: name, type: type, fd: fd)]
        case .foreign(let offer, let mimes):
            guard let mime = PasteboardWire.mime(for: type, among: mimes) else { return [.close(fd)] }
            return [.receive(offer, mime: mime, fd: fd)]
        case .nobody, .kept:
            return [.close(fd)]
        }
    }

    /// What a `collect` or `fetch` brought: nil when it didn't all come, or
    /// was too big.
    public mutating func collected(_ key: Int, _ bytes: [UInt8]?) -> [Action] {
        guard let (name, type, size) = keys.removeValue(forKey: key), var board = boards[name],
              let i = board.entries.firstIndex(where: { $0.type == type && $0.key == key }) else { return [] }
        board.entries[i].key = nil
        if let bytes, size == nil || bytes.count == size, bytes.count <= limits.typeBytes, kept(without: name, type) + bytes.count <= limits.totalBytes {
            board.entries[i].data = bytes
        }
        let waiting = board.entries[i].waiting
        board.entries[i].waiting = []
        boards[name] = board
        let data = board.entries[i].data
        var actions: [Action] = waiting.map { fd in data.map { .serve($0, fd: fd) } ?? .close(fd) }
        // With nobody to ask, a type that didn't come is not there.
        guard board.owner == .kept, data == nil else { return actions }
        boards[name]!.entries.remove(at: i)
        if name == Self.general { selectionStale = true }
        actions += tell(name, except: nil)
        return actions
    }

    // MARK: - The Wayland selection

    /// Another program's selection (our own are not to be passed in).
    public mutating func selectionOffered(_ offer: OfferID, mimes: [String]) -> [Action] {
        let types = Array(PasteboardWire.types(offering: mimes).prefix(limits.types))
        var actions = replace(Self.general, owner: .foreign(offer, mimes: mimes), types: types)
        selectionStale = false
        if !mimes.contains(Self.secretMime) {
            for i in boards[Self.general]!.entries.indices {
                let type = boards[Self.general]!.entries[i].type
                guard let mime = PasteboardWire.mime(for: type, among: mimes) else { continue }
                let key = newKey(Self.general, type)
                boards[Self.general]!.entries[i].key = key
                actions.append(.fetch(offer, mime: mime, key: key))
            }
        }
        return actions + tell(Self.general, except: nil)
    }

    /// The selection is empty. If it was another program's, ours takes its
    /// place.
    public mutating func selectionEmptied() -> [Action] {
        guard case .foreign? = boards[Self.general]?.owner else { return [] }
        return keepWhatThereIs(Self.general)
    }

    /// The names to offer the general pasteboard under (empty: to leave the
    /// selection empty), when they have changed. Asked once after all there
    /// was to read, so that changes made together are one selection.
    public mutating func selectionToSet() -> [String]? {
        guard selectionStale else { return nil }
        selectionStale = false
        var names: [String] = []
        for type in boards[Self.general]?.types ?? [] {
            for mime in PasteboardWire.mimeTypes(for: type) where !names.contains(mime) { names.append(mime) }
        }
        return names
    }

    /// A program reads our selection.
    public mutating func selectionWanted(mime: String, fd: Int32) -> [Action] {
        guard let type = boards[Self.general]?.types.first(where: { PasteboardWire.mimeTypes(for: $0).contains(mime) })
        else { return [.close(fd)] }
        return read(Self.nobody, Self.general, type: type, fd: fd)
    }

    // MARK: -

    /// Stands for a reader that is no client.
    private static let nobody = -1

    /// New contents. Whoever waited for the old gets nothing.
    private mutating func replace(_ name: String, owner: Owner, types: [String]) -> [Action] {
        let ended = boards[name]!.entries.flatMap(\.waiting).map { Action.close($0) }
        boards[name]!.count += 1
        boards[name]!.owner = owner
        boards[name]!.entries = types.map { Entry(type: $0) }
        keys = keys.filter { $0.value.name != name }
        if name == Self.general { selectionStale = true }
        return ended
    }

    private func isForeign(_ owner: Owner) -> Bool {
        if case .foreign = owner { return true }
        return false
    }

    /// The owner has gone: what has come, or is still coming, stays.
    private mutating func keepWhatThereIs(_ name: String) -> [Action] {
        boards[name]!.entries.removeAll { $0.data == nil && $0.key == nil }
        boards[name]!.owner = boards[name]!.entries.isEmpty ? .nobody : .kept
        if name == Self.general { selectionStale = true }
        return tell(name, except: nil)
    }

    private func tell(_ name: String, except: ClientID?) -> [Action] {
        guard let board = boards[name] else { return [] }
        return watching.filter { $0.key != except && $0.value.contains(name) }.keys.sorted().map {
            .changed($0, name: name, count: board.count, types: board.types)
        }
    }

    private mutating func newKey(_ name: String, _ type: String, size: Int? = nil) -> Int {
        lastKey += 1
        keys[lastKey] = (name, type, size)
        return lastKey
    }

    private func kept(without name: String, _ type: String) -> Int {
        var total = 0
        for (n, board) in boards {
            for entry in board.entries where n != name || entry.type != type { total += entry.data?.count ?? 0 }
        }
        return total
    }
}
