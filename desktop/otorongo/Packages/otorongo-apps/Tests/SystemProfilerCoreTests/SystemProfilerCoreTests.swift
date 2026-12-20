// SPDX-License-Identifier: BSD-2-Clause
//
// System Profiler without the system: the parsers against outputs captured on
// the Orange Pi 6 Plus (AbyssBSD, aarch64) and the build server (FreeBSD
// 15.2, amd64), the report's shape, facts left out when the system doesn't
// give them, the formats, and the window's tabs and Copy.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) @testable import SystemProfilerCore

private let fixtures = Bundle.module.resourceURL!.appendingPathComponent("Fixtures").path

private func fixture(_ name: String) -> [UInt8] {
    FileManager.default.contents(atPath: "\(fixtures)/\(name)").map { [UInt8]($0) } ?? []
}

private func board() -> RecordedFacts {
    RecordedFacts.orangePi(fixtures: fixtures) { FileManager.default.contents(atPath: $0).map { [UInt8]($0) } }
}

private func find(_ title: String, in facts: [Fact]) -> Fact? {
    for f in facts {
        if f.title == title { return f }
        if let hit = find(title, in: f.children) { return hit }
    }
    return nil
}

@Suite struct ParserTests {
    @Test func devinfoNestsByIndentation() throws {
        let tree = parseDevinfo(fixture("opi6p-devinfo.txt"))
        #expect(tree.map(\.title) == ["nexus0"])
        let acpi = try #require(tree[0].children.first { $0.title == "acpi0" })
        #expect(acpi.children.contains { $0.title == "uart2" })
        let usbus = try #require(find("usbus0", in: tree))
        #expect(usbus.children.map(\.title) == ["uhub0"], "a USB device sits under its controller")
    }

    @Test func devinfoOfTheBuildServer() {
        let tree = parseDevinfo(fixture("z690a-devinfo.txt"))
        #expect(tree.count == 1 && find("ahci0", in: tree) != nil)
    }

    @Test func pciconfGivesNamesDriversAndAddresses() throws {
        let devices = parsePciconf(fixture("opi6p-pciconf.txt"))
        let nvme = try #require(devices.first { $0.title == "nvme0" })
        #expect(nvme.value == "Micron Technology Inc 2550 NVMe SSD (DRAM-less)")
        #expect(!nvme.children.contains { $0.title == "Driver" })
        #expect(nvme.children.contains(Fact("Address", "pci0:193:0:0")))
        #expect(nvme.children.contains(Fact("Class", "mass storage, NVM")))
        #expect(nvme.children.contains(Fact("Vendor and Device ID", "0x1344 0x5416")))
    }

    @Test func aDeviceWithNoDriverSaysSo() throws {
        let devices = parsePciconf(fixture("z690a-pciconf.txt"))
        let sram = try #require(devices.first { $0.value.hasSuffix("Shared SRAM") })
        #expect(sram.title.hasPrefix("none") && sram.children.contains(Fact("Driver", "None")))
        #expect(devices.count == fixture("z690a-pciconf.txt").split(separator: UInt8(ascii: "\n"))
            .filter { $0.first != UInt8(ascii: " ") }.count)
    }

    @Test func conftxtGivesDisksPartitionsAndLabels() throws {
        let disks = parseConftxt(fixture("z690a-conftxt.txt"))
        #expect(!disks.contains { $0.title == "cd0" }, "an empty drive is left out")
        let ada0 = try #require(disks.first { $0.title == "ada0" })
        #expect(ada0.value == "240 GB")
        #expect(ada0.children.map(\.title).prefix(2) == ["ada0p1", "ada0p2"], "in order")
        let efi = ada0.children[0]
        #expect(efi.children.contains(Fact("Type", "efi")))
        #expect(efi.children.contains(Fact("Label", "gpt/abyssefi")))
        #expect(!efi.children.contains { $0.value.hasPrefix("gptid/") || $0.value.hasPrefix("ufsid/") })
    }

    @Test func theKernelIsTheVersionsFirstLine() {
        #expect(kernelName("AbyssBSD 0.0.0 (arm64, 15.2-RELEASE ABI)\n") == "AbyssBSD 0.0.0 (arm64, 15.2-RELEASE ABI)")
        #expect(kernelName("FreeBSD 15.2-RELEASE releng/15.2-n286809-188a89823921 GENERIC\n  root@host:/usr/obj\n")
            == "FreeBSD 15.2-RELEASE releng/15.2-n286809-188a89823921 GENERIC")
    }

    @Test func emptyOrBrokenInputGivesNothing() {
        #expect(parseDevinfo([]).isEmpty && parsePciconf([]).isEmpty && parseConftxt([]).isEmpty)
        #expect(parseConftxt(Array("0 DISK x notanumber 512\n".utf8)).isEmpty)
        #expect(parsePciconf(Array("    vendor = 'orphan'\n".utf8)).isEmpty)
    }
}

@Suite struct FormatTests {
    @Test func sizes() {
        #expect(decimalSize(512) == "512 bytes")
        #expect(decimalSize(1_000_204_886_016) == "1.0 TB")
        #expect(decimalSize(240_057_409_536) == "240 GB")
        #expect(memorySize(33_824_735_232) == "31.5 GB")
    }

    @Test func uptimes() {
        #expect(uptime(seconds: 7 * 60) == "0:07")
        #expect(uptime(seconds: 86_400 + 12 * 60) == "1 day 0:12")
        #expect(uptime(seconds: 3 * 86_400 + 4 * 3600 + 5 * 60) == "3 days 4:05")
        #expect(uptime(seconds: -5) == "0:00")
    }
}

@Suite struct ReportTests {
    @Test func theBoardsProfile() throws {
        let report = SystemReport.make(from: board())
        #expect(report.map(\.title) == ["System Profile", "Devices and Volumes"])
        #expect(report[0].facts.map(\.title) == ["Hardware Overview", "Software Overview", "Network Overview"])
        let hardware = report[0].facts[0].children
        #expect(hardware.contains(Fact("Machine Model", "CIX Phecda Board")))
        #expect(hardware.contains(Fact("Number Of Processors", "12")))
        #expect(hardware.contains(Fact("Processor Speed", "1899 MHz")))
        #expect(hardware.contains(Fact("Memory", "31.5 GB")))
        let software = report[0].facts[1].children
        #expect(software.contains(Fact("System Version", "FreeBSD 15.2-RELEASE")))
        #expect(software.contains(Fact("Kernel", "AbyssBSD 0.0.0 (arm64, 15.2-RELEASE ABI)")))
        #expect(software.contains(Fact("Time Since Boot", "2 days 3:04")))
        let rge0 = try #require(find("rge0", in: report[0].facts))
        #expect(rge0.value == "Up" && rge0.children.contains(Fact("Hardware Address", "c0:74:2b:f9:42:34")))
        #expect(report[1].facts.map(\.title) == ["Device Tree", "PCI", "Disks", "Volumes"])
    }

    @Test func volumesLeaveOutPseudoFileSystems() throws {
        let volumes = try #require(SystemReport.volumes(board()))
        #expect(volumes.children.map(\.title) == ["/"])
        #expect(volumes.children[0].children.contains(Fact("Available", "61.0 GB")))
    }

    @Test func whatTheSystemDoesntGiveIsLeftOut() {
        var f = RecordedFacts()
        f.strings = ["kern.ostype": "FreeBSD"]
        let report = SystemReport.make(from: f)
        #expect(report[0].facts.map(\.title) == ["Software Overview"])
        #expect(report[0].facts[0].children == [Fact("System Version", "FreeBSD")])
        #expect(report[1].facts.isEmpty, "no programs, no disks, no volumes")
    }

    @Test func zeroIsNotAFact() {
        var f = RecordedFacts()
        f.numbers = ["hw.ncpu": 0, "hw.physmem": 0, "dev.cpu.0.freq": 0]
        #expect(SystemReport.hardware(f) == nil)
    }

    @Test func copyTextIndentsByLevel() {
        let text = SystemReport.text(of: [Fact("Hardware Overview", "", [Fact("Memory", "31.5 GB")]), Fact("PCI", "2 devices")])
        #expect(text == "Hardware Overview\n\tMemory: 31.5 GB\nPCI: 2 devices")
    }
}

@MainActor @Suite struct WindowTests {
    @Test func twoTabsWithTheTopLevelOpen() throws {
        let c = SystemProfilerWindowController(source: board(), inBackground: false)
        #expect(c.window?.title == "System Profiler")
        #expect(c.tabs.numberOfTabViewItems == 2 && c.tabs.tabViewItem(at: 0).label == "System Profile")
        let outline = c.outlines[0].outline
        // Three overviews, each open: their rows follow them.
        #expect(outline.numberOfRows > 3)
        let first = try #require(outline.item(atRow: 0) as? FactNode)
        #expect(first.fact.title == "Hardware Overview" && outline.isItemExpanded(first))
    }

    @Test func copyTakesTheSelectionOrTheWholeTab() {
        let c = SystemProfilerWindowController(source: board(), inBackground: false)
        #expect(c.copiedText.hasPrefix("Hardware Overview\n\tMachine Maker: Cix Technology Group Co., Ltd."))
        c.outlines[0].outline.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        #expect(c.copiedText.hasPrefix("Hardware Overview\n") && !c.copiedText.contains("Software Overview"))
        c.selectTab(1)
        #expect(c.copiedText.hasPrefix("Device Tree\n\tnexus0"))
    }

    @Test func untilTheFactsComeEachTabSaysSo() {
        let c = SystemProfilerWindowController(source: board(), inBackground: true)
        // Nothing has run on the main queue yet: the report hasn't been shown.
        #expect(c.report.isEmpty)
        let row = c.outlines[1].outline.item(atRow: 0) as? FactNode
        #expect(row?.fact.title == "Gathering information\u{2026}")
    }
}
