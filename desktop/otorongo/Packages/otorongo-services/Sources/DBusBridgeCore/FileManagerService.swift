// SPDX-License-Identifier: BSD-2-Clause
//
// `org.freedesktop.FileManager1` (PHASE4 S7): "show this in the file
// manager", which an application asks for as "Show in Folder". The file
// manager here is the Finder.
//
// The Finder takes one kind of request, to open paths (FinderApp
// `application(_:open:)`): a folder is shown in a window, a plain file is
// shown in its folder's window, selected. That is all ShowFolders and
// ShowItems can do, so:
//
//   ShowFolders          the folders, each in a window.
//   ShowItems            a file is shown selected in its folder. A *folder*
//                        can't be selected from an open request (it would be
//                        opened, not shown in its parent), so its parent is
//                        shown and nothing is selected.
//   ShowItemProperties   the same as ShowItems: there is no Get Info window.
//
// A call answers at once, once its URIs are checked; the Finder is not
// waited for (a failure is logged). Only `file:` URIs of paths that exist
// are shown.

import DBusWire

@_spi(Otorongo)
public final class FileManagerService: BusService {
    public static let name = "org.freedesktop.FileManager1"
    static let objectPath = "/org/freedesktop/FileManager1"
    static let interface = "org.freedesktop.FileManager1"

    public let names = [Array(FileManagerService.name.utf8)]
    public var paths: [[UInt8]] { [Array(Self.objectPath.utf8)] }
    private let backend: PortalBackend
    private let limits: PortalLimits
    private let machineID: [UInt8]
    private let fileKind: (String) -> PortalFileKind?
    public var say: (String) -> Void = { _ in }

    init(backend: PortalBackend, machineID: [UInt8], limits: PortalLimits = PortalLimits(),
         fileKind: @escaping (String) -> PortalFileKind? = portalFileKind) {
        self.backend = backend
        self.machineID = machineID
        self.limits = limits
        self.fileKind = fileKind
    }

    public func handle(_ call: Message, from id: ConnectionID, respond: @escaping (ServiceReply) -> Void) {
        guard call.type == .methodCall else { return }
        let c = PortalCall(call)
        guard c.path == Self.objectPath else { return respond(.error(PortalError.unknownObject, "no such object")) }
        if let r = PortalStandard.answer(call, c: c, machineID: machineID, introspection: Self.introspection,
                                         properties: { _ in nil }) {
            return respond(r)
        }
        guard c.interface == Self.interface else { return respond(.error(PortalError.unknownInterface, "no such interface")) }
        guard ["ShowFolders", "ShowItems", "ShowItemProperties"].contains(c.member) else {
            return respond(.error(PortalError.unknownMethod, "no such method"))
        }
        guard c.body.count == 2, let uris = PortalArgs.strings(c.body[0], count: limits.maxItems, bytes: limits.maxURIBytes),
              PortalArgs.string(c.body[1], max: limits.maxShortBytes) != nil else {
            return respond(.error(PortalError.invalidArgs,
                                  "\(c.member) takes up to \(limits.maxItems) URIs and a startup id"))
        }
        var paths: [String] = []
        for uri in uris {
            guard let path = PortalURI.localPath(Array(uri.utf8)) else {
                return respond(.error(PortalError.invalidArgs, "only file: URIs of this machine can be shown"))
            }
            guard let kind = fileKind(path) else { continue }
            var shown = path
            if c.member != "ShowFolders", kind == .directory { shown = Self.parent(of: path) }
            if kind == .other { shown = Self.parent(of: path) }
            if !paths.contains(shown) { paths.append(shown) }
        }
        guard !paths.isEmpty || uris.isEmpty else {
            return respond(.error(PortalError.fileNotFound, "none of them exists"))
        }
        guard !paths.isEmpty else { return respond(.reply([])) }
        respond(.reply([]))
        backend.reveal(paths, owner: id) { [weak self] ok, why in
            if !ok { self?.say("FileManager1.\(c.member): \(why)") }
        }
    }

    public func closed(_ id: ConnectionID) { backend.cancel(owner: id) }

    static func parent(of path: String) -> String {
        guard let slash = path.lastIndex(of: "/"), slash != path.startIndex else { return "/" }
        return String(path[..<slash])
    }

    static let introspection = """
    <!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
    <node>
    \(PortalService.peerXML)
      <interface name="org.freedesktop.DBus.Properties">
        <method name="Get"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
        <method name="GetAll"><arg type="s" direction="in"/><arg type="a{sv}" direction="out"/></method>
        <method name="Set"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/></method>
      </interface>
      <interface name="org.freedesktop.FileManager1">
        <method name="ShowFolders"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
        <method name="ShowItems"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
        <method name="ShowItemProperties"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
      </interface>
    </node>
    """
}
