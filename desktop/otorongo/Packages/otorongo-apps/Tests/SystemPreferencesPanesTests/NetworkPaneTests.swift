// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

struct FixedLister: NetworkInterfaceLister {
    var list: [NetworkInterface]
    func interfaces() -> [NetworkInterface] { list }
}

@MainActor
@Suite struct NetworkPaneTests {
    let sample = [NetworkInterface(name: "em0", index: 2), NetworkInterface(name: "lo0", index: 1),
                  NetworkInterface(name: "wlan0", index: 3)]

    @Test func theModelSortsByIndexAndNamesKinds() {
        let m = NetworkModel(interfaces: sample)
        #expect(m.interfaces.map(\.name) == ["lo0", "em0", "wlan0"])
        #expect(m.interfaces.map(\.kind) == ["Loopback", "Network", "Wireless"])
    }

    @Test func theSystemListHasALoopback() {
        let l = SystemInterfaceLister().interfaces()
        #expect(l.contains { $0.kind == "Loopback" })
        #expect(l.allSatisfy { $0.index > 0 && !$0.name.isEmpty })
    }

    @Test func thePaneListsWhatItIsGivenAndCannotConfigure() {
        _ = NSApplication.shared
        let pane = NetworkPane(lister: FixedLister(list: sample))
        pane.ensureMainView()
        #expect(pane.rowCount == 3)
        #expect(pane.tableView(pane.table!, objectValueFor: pane.table?.tableColumns[0], row: 1) as? String == "em0")
        #expect(pane.tableView(pane.table!, objectValueFor: pane.table?.tableColumns[2], row: 0) as? String == "1")
        #expect(pane.configure?.isEnabled == false)
        #expect(pane.tableView(pane.table!, objectValueFor: nil, row: 9) == nil)
    }

    @Test func anEmptyListIsShownEmpty() {
        _ = NSApplication.shared
        let pane = NetworkPane(lister: FixedLister(list: []))
        pane.ensureMainView()
        #expect(pane.rowCount == 0)
    }
}
