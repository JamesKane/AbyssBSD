// SPDX-License-Identifier: BSD-2-Clause
//
// Network (PHASE6 S2), composed (`refcheck/sysprefs-network-composed.md`): the
// interfaces the system has, read-only, with the Configure pop-up Jaguar has
// shown dimmed. **Changing a configuration is not built**, and nothing here
// writes to the system.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
#if canImport(Glibc)
import Glibc
#endif

public struct NetworkInterface: Equatable, Sendable {
    public var name: String
    public var index: UInt32
    public init(name: String, index: UInt32) { self.name = name; self.index = index }

    /// What the list calls it: loopback is named as such, the rest by their names.
    public var kind: String {
        if name.hasPrefix("lo") { return "Loopback" }
        if name.hasPrefix("wl") || name.hasPrefix("wlan") || name.hasPrefix("iwl") || name.hasPrefix("ath") { return "Wireless" }
        return "Network"
    }
}

/// Where the interface list comes from; a test supplies its own.
public protocol NetworkInterfaceLister {
    func interfaces() -> [NetworkInterface]
}

/// The system's list, by `if_nameindex`.
public struct SystemInterfaceLister: NetworkInterfaceLister {
    public init() {}

    public func interfaces() -> [NetworkInterface] {
        guard let list = unsafe if_nameindex() else { return [] }
        defer { unsafe if_freenameindex(list) }
        var out: [NetworkInterface] = []
        var i = 0
        while unsafe list[i].if_index != 0, let n = unsafe list[i].if_name {
            let bytes = unsafe Array(UnsafeBufferPointer(start: UnsafeRawPointer(n).assumingMemoryBound(to: UInt8.self), count: strlen(n)))
            out.append(NetworkInterface(name: String(decoding: bytes, as: UTF8.self), index: UInt32(unsafe list[i].if_index)))
            i += 1
        }
        return out
    }
}

public struct NetworkModel: Equatable {
    public static let configurations = ["Using DHCP", "Manually"]
    public static let notBuilt = "Changing the network configuration is not built. This list is read from the system."
    public var interfaces: [NetworkInterface]
    public init(interfaces: [NetworkInterface]) { self.interfaces = interfaces.sorted { $0.index < $1.index } }
}

@MainActor
@Responder
public final class NetworkPane: NSPreferencePane, NSTableViewDataSource, NSTableViewDelegate {
    public static let height: CGFloat = 300
    public private(set) var model: NetworkModel
    private(set) var table: NSTableView?
    private(set) var configure: NSPopUpButton?

    public init(lister: NetworkInterfaceLister = SystemInterfaceLister()) {
        model = NetworkModel(interfaces: lister.interfaces())
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        c.label("Network interfaces:", [26, 24, 300, 16])
        table = PanePieces.table(c, columns: [("name", "Interface", 200), ("kind", "Kind", 180), ("index", "Index", 100)],
                                 [26, 48, 543, 140], dataSource: self, delegate: self)
        c.label("Configure:", [26, 212, 100, 16], alignment: .right)
        let p = c.popUp(NetworkModel.configurations, selected: 0, [134, 209, 180, 23])
        p.isEnabled = false
        configure = p
        PanePieces.note(c, [NetworkModel.notBuilt], x: 26, y: 250, width: 543)
        return c
    }

    public func numberOfRows(in tableView: NSTableView) -> Int { model.interfaces.count }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        guard model.interfaces.indices.contains(row) else { return nil }
        let i = model.interfaces[row]
        switch tableColumn?.identifier.rawValue {
        case "kind": return i.kind
        case "index": return String(i.index)
        default: return i.name
        }
    }

    public var rowCount: Int { table?.numberOfRows ?? 0 }
}
