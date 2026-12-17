// SPDX-License-Identifier: BSD-2-Clause
//
// Services (PHASE5 T6): the Services menu, the requestor side and the
// provider side.
//
// **Registry.** What applications provide is what their `Info.plist` says
// under `NSServices`; `lsd` reads it (`LaunchWire.services`). The menu asks
// `lsd` when it opens, at most every `refreshSeconds`, and for no longer than
// `lookupSeconds` (the menu must never wait on the launcher).
//
// **The Services menu** is `NSApp.servicesMenu`, which this fills as it
// opens: an item for each service whose types some responder in the chain
// accepts (`validRequestor(forSendType:returnType:)`), `Mail/Send To` giving
// a submenu `Mail` with an item `Send To`.
//
// **Choosing one.** The requestor writes its selection to a private
// pasteboard (`writeSelection(to:types:)`); the request carries what is on it
// to the provider's application over the `menus.<id>.<pid>` service every
// application has (`ServiceWire`), starting the application first if it is
// not running; what the provider leaves on the pasteboard comes back and the
// requestor reads it (`readSelection(from:)`). Pasteboards by name are
// private to a process here, so the items travel in the request.
//
// **Providing.** `NSApp.servicesProvider` is an object that conforms to
// `NSServicesProviding`: Cocoa finds a method by the service's `NSMessage`
// through the Objective-C runtime, which Swift on FreeBSD and Linux has not,
// so the object is asked for the message instead (ADR-0003).

@_spi(Otorongo) internal import OtoIPC
@_spi(Otorongo) internal import OtoPlatform
import Foundation

#if canImport(Glibc)
import Glibc
#endif

/// What an object does to give its selection to a service, and take the
/// result back.
@MainActor
public protocol NSServicesMenuRequestor: NSObjectProtocol {
    /// Put the selection on `pboard`, in some of `types`.
    func writeSelection(to pboard: NSPasteboard, types: [NSPasteboard.PasteboardType]) -> Bool
    /// Replace the selection with what is on `pboard`.
    func readSelection(from pboard: NSPasteboard) -> Bool
}

extension NSServicesMenuRequestor {
    public func writeSelection(to pboard: NSPasteboard, types: [NSPasteboard.PasteboardType]) -> Bool { false }
    public func readSelection(from pboard: NSPasteboard) -> Bool { false }
}

/// What an application's `servicesProvider` conforms to: it is told which
/// `NSMessage` was asked for, with the pasteboard that holds the data and the
/// service's `NSUserData`. Leave the result on `pasteboard` when the service
/// returns something; throw to say why it can't be done.
@MainActor
public protocol NSServicesProviding: AnyObject {
    func performService(_ message: String, pasteboard: NSPasteboard, userData: String) throws
}

/// Why a service didn't run.
public struct NSServiceError: Error, CustomStringConvertible, Equatable {
    public var description: String
    public init(_ description: String) { self.description = description }
}

extension NSApplication {
    /// How long the list of services is kept, and how long `lsd` is waited for.
    static let servicesRefreshSeconds = 10.0
    static let servicesLookupSeconds = 0.5

    /// The menu the services are listed in, filled as it opens.
    open var servicesMenu: NSMenu? {
        get { _services.menu }
        set {
            _services.menu?.delegate = nil
            _services.menu = newValue
            newValue?.autoenablesItems = false
            newValue?.delegate = _services
        }
    }

    /// The object asked to do the services this application provides.
    open var servicesProvider: AnyObject? {
        get { _services.provider }
        set { _services.provider = newValue }
    }

    /// Say which types this application may send and take back, so that
    /// services that need others are left out. (Responders say what they can
    /// do themselves; this narrows the menu and is optional.)
    open func registerServicesMenuSendTypes(_ sendTypes: [NSPasteboard.PasteboardType],
                                            returnTypes: [NSPasteboard.PasteboardType]) {
        _services.send.formUnion(sendTypes.map(\.rawValue))
        _services.back.formUnion(returnTypes.map(\.rawValue))
    }

    /// Where the services come from; a test gives its own.
    var _servicesSource: (() -> [LaunchWire.Service])? {
        get { _services.source }
        set { _services.source = newValue; _services.fetched = nil }
    }

    /// Where a provider's request goes; a test gives its own.
    var _servicesCarrier: ((LaunchWire.Service, ServiceWire.Request) throws(NSServiceError) -> ServiceWire.Result)? {
        get { _services.carrier }
        set { _services.carrier = newValue }
    }

    /// Run `service` with `requestor`'s selection. Returns why not.
    @discardableResult
    func _perform(_ service: LaunchWire.Service, requestor: Any?) -> NSServiceError? {
        _services.perform(service, requestor: requestor as AnyObject?, app: self)
    }

    /// The Services menu opens: it is filled, as the menu bar would. For a
    /// development tool that has no bar.
    @_spi(Otorongo)
    public func _servicesMenuWillOpen() {
        if let menu = servicesMenu { _services.menuNeedsUpdate(menu) }
    }

    /// Why the service last chosen in the Services menu failed (a tool tells
    /// the person; there is no alert for it yet).
    @_spi(Otorongo)
    public var _lastServiceError: String? { _services.lastError?.description }

    /// The items the menu would hold now, as (path, service, enabled).
    func _servicesNow() -> [(service: LaunchWire.Service, enabled: Bool)] {
        _services.entries(app: self)
    }

    /// A provider's request, run here: used by `MenuExport`.
    func _provideService(_ request: ServiceWire.Request) -> ServiceWire.Result {
        guard let provider = _services.provider as? any NSServicesProviding else {
            return .refused("this application provides no services")
        }
        let board = NSPasteboard(name: .init("org.otorongo.services.provide"))
        _ = board.clearContents()
        for item in request.items { _ = board.setData(Data(item.data), forType: .init(item.type)) }
        do { try provider.performService(request.message, pasteboard: board, userData: request.userData) } catch {
            return .refused("\(error)")
        }
        var out: [ServiceWire.Item] = []
        for type in board.types ?? [] {
            if let d = board.data(forType: type) { out.append(.init(type: type.rawValue, data: [UInt8](d))) }
        }
        return .done(out)
    }
}

// MARK: - The machinery

/// An item's target: the action of every service in the menu.
@Responder
@MainActor
final class ServiceItemTarget: NSResponder {
    unowned let state: ServicesState
    init(_ state: ServicesState) { self.state = state; super.init() }
    required init?(coder: NSCoder) { fatalError("not coded") }

    @IBAction func performService(_ sender: Any?) {
        guard let item = sender as? NSMenuItem, let entry = item.representedObject as? ServiceBox else { return }
        state.lastError = state.perform(entry.service,
                                        requestor: state.requestor(for: entry.service, app: NSApplication.shared) as AnyObject?,
                                        app: NSApplication.shared)
    }
}

final class ServiceBox: NSObject {
    let service: LaunchWire.Service
    init(_ s: LaunchWire.Service) { service = s }
}

@MainActor
final class ServicesState: NSObject, NSMenuDelegate {
    weak var menu: NSMenu?
    weak var provider: AnyObject?
    var send: Set<String> = [], back: Set<String> = []
    var source: (() -> [LaunchWire.Service])?
    var carrier: ((LaunchWire.Service, ServiceWire.Request) throws(NSServiceError) -> ServiceWire.Result)?
    var fetched: (at: Double, services: [LaunchWire.Service])?
    /// Why the last service chosen in the menu didn't run, if it didn't.
    var lastError: NSServiceError?
    private(set) lazy var target = ServiceItemTarget(self)

    /// Cocoa's old names, still in `Info.plist`s.
    static func type(_ name: String) -> String {
        switch name {
        case "NSStringPboardType": PasteboardWire.string
        default: name
        }
    }

    func services() -> [LaunchWire.Service] {
        let now = monotonic()
        if let fetched, now - fetched.at < NSApplication.servicesRefreshSeconds { return fetched.services }
        let list: [LaunchWire.Service]
        if let source { list = source() } else {
            list = (try? LaunchWire.services(timeout: NSApplication.servicesLookupSeconds)) ?? fetched?.services ?? []
        }
        fetched = (now, list)
        return list
    }

    /// The first responder chain's answer for one pair of types of `service`.
    func requestor(for service: LaunchWire.Service, app: NSApplication) -> Any? {
        let sends: [NSPasteboard.PasteboardType?] = service.sendTypes.isEmpty ? [nil]
            : service.sendTypes.map { .init(Self.type($0)) }
        let returns: [NSPasteboard.PasteboardType?] = service.returnTypes.isEmpty ? [nil]
            : service.returnTypes.map { .init(Self.type($0)) }
        guard !(sends == [nil] && returns == [nil]) else { return nil }
        let start: NSResponder = (app.keyWindow ?? app.mainWindow)?.firstResponder ?? app
        for s in sends {
            for r in returns {
                if let found = start.validRequestor(forSendType: s, returnType: r) { return found }
            }
        }
        return nil
    }

    func entries(app: NSApplication) -> [(service: LaunchWire.Service, enabled: Bool)] {
        services().filter { s in
            (send.isEmpty || s.sendTypes.isEmpty || s.sendTypes.contains { send.contains(Self.type($0)) })
                && (back.isEmpty || s.returnTypes.isEmpty || s.returnTypes.contains { back.contains(Self.type($0)) })
        }.map { ($0, requestor(for: $0, app: app) != nil) }
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        guard menu === self.menu else { return }
        menu.removeAllItems()
        menu.autoenablesItems = false
        let all = entries(app: NSApplication.shared)
        if all.isEmpty {
            let none = menu.addItem(withTitle: "No Services Apply", action: nil, keyEquivalent: "")
            none.isEnabled = false
            return
        }
        for (service, enabled) in all.sorted(by: { $0.service.title < $1.service.title }) {
            var parts = service.title.split(separator: "/").map(String.init)
            guard let leaf = parts.popLast() else { continue }
            var into = menu
            var holders: [NSMenuItem] = []
            for part in parts {
                if let holder = into.items.first(where: { $0.title == part && $0.submenu != nil }), let sub = holder.submenu {
                    holders.append(holder)
                    into = sub
                    continue
                }
                let holder = into.addItem(withTitle: part, action: nil, keyEquivalent: "")
                holder.isEnabled = false
                let sub = NSMenu(title: part)
                sub.autoenablesItems = false
                holder.submenu = sub
                holders.append(holder)
                into = sub
            }
            let item = into.addItem(withTitle: leaf, action: Selector("performService:"), keyEquivalent: "")
            item.target = target
            item.representedObject = ServiceBox(service)
            item.isEnabled = enabled
            // A submenu is as usable as what is in it.
            if enabled { for holder in holders { holder.isEnabled = true } }
        }
    }

    /// Ask for the selection, send it, take the result back.
    func perform(_ service: LaunchWire.Service, requestor: AnyObject?, app: NSApplication) -> NSServiceError? {
        guard let requestor = requestor as? any NSServicesMenuRequestor else {
            return NSServiceError("nothing here can use that service")
        }
        let board = NSPasteboard(name: .init("org.otorongo.services.send"))
        _ = board.clearContents()
        let types = service.sendTypes.map { NSPasteboard.PasteboardType(Self.type($0)) }
        if !types.isEmpty {
            guard requestor.writeSelection(to: board, types: types) else {
                return NSServiceError("the selection couldn\u{2019}t be given to the service")
            }
        }
        var items: [ServiceWire.Item] = []
        for type in board.types ?? [] {
            if let d = board.data(forType: type) { items.append(.init(type: type.rawValue, data: [UInt8](d))) }
        }
        let request = ServiceWire.Request(message: service.message, userData: service.userData, items: items)
        let result: ServiceWire.Result
        do throws(NSServiceError) {
            result = try (carrier ?? Self.carry)(service, request)
        } catch { return error }
        switch result {
        case .refused(let why): return NSServiceError(why)
        case .done(let back):
            guard !service.returnTypes.isEmpty else { return nil }
            _ = board.clearContents()
            for item in back { _ = board.setData(Data(item.data), forType: .init(item.type)) }
            guard requestor.readSelection(from: board) else { return NSServiceError("the result couldn\u{2019}t be taken") }
            return nil
        }
    }

    /// To the provider's application, started when it isn't running.
    static func carry(_ service: LaunchWire.Service, _ request: ServiceWire.Request) throws(NSServiceError) -> ServiceWire.Result {
        let prefix = MenuWire.servicePrefix(app: service.application)
        func running() -> String? { Bootstrap.list(prefix: prefix).first { Bootstrap.owningPid($0) != nil } }
        var name = running()
        if name == nil {
            let pids: [Int32]
            do { pids = try LaunchWire.launch(.identifier(service.application)) } catch {
                throw NSServiceError("\(error)")
            }
            // Its menu service is checked in once it has made its application.
            let end = monotonic() + 5.0
            while name == nil, monotonic() < end {
                name = running() ?? pids.map { "\(prefix)\($0)" }.first { Bootstrap.list(prefix: $0).contains($0) }
                if name == nil { usleep(20_000) }
            }
        }
        guard let name else { throw NSServiceError("the application that provides it did not start") }
        let timeout = service.timeout > 0 ? Double(service.timeout) / 1000 : 5.0
        do { return try MenuClient.perform(name, request, timeout: timeout) } catch {
            throw NSServiceError("\(error)")
        }
    }
}

private func monotonic() -> Double {
    var time = timespec()
    unsafe clock_gettime(CLOCK_MONOTONIC, &time)
    return Double(time.tv_sec) + Double(time.tv_nsec) / 1e9
}
