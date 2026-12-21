// SPDX-License-Identifier: BSD-2-Clause
//
// The plan, the inventory, the safety check and the step list
// (docs/INSTALLER.md §5). Fixtures/freebsd-z690a.xml is `kern.geom.confxml`
// from the build server under stock FreeBSD 15.2 (2026-12-20): nda0 holds
// Windows, nda1 the running ZFS pool, ada0 an earlier AbyssBSD install (its
// `abyssefi` and `abyssroot` labels), cd0 an empty drive.

import Foundation
import Testing
@testable import InstallKit

private func fixture(_ name: String) throws -> [UInt8] {
    let url = try #require(Bundle.module.url(forResource: "Fixtures/\(name)", withExtension: nil))
    return Array(try Data(contentsOf: url))
}

private let hash = "$6$abyssinstallsalt$rvoMbdixgmHLacETGf6ZEJpgqLNCpqqVBt7elT4xxuXS2Z3ucM0ZOMxTNEciifDvExwNaES3hQK9Kat92hLmj/"

private let payload = Payload(espImage: "/usr/local/share/abyss-install/esp.img", espBytes: 512 << 20,
                              rootImage: "/usr/local/share/abyss-install/root.img", rootBytes: 3 << 30,
                              repositories: "/usr/local/share/abyss-install/repos",
                              desktops: [.otorongo: ["otorongo"]])

private func machine(_ inventory: Inventory, medium: Set<String> = []) -> Machine {
    Machine(inventory: inventory, mediumDisks: medium, keymaps: ["us", "fr.acc", "uk"],
            timezones: ["America/Chicago", "Etc/GMT+5", "UTC"], payload: payload)
}

private func plan(for disk: Disk, desktop: Desktop = .otorongo) -> Plan {
    Plan(disk: DiskChoice(device: disk.name, serial: disk.serial, bytes: disk.bytes),
         erase: disk.allPartitions.map(ErasedPartition.init), swapMiB: 4096, hostname: "abyss", keymap: "us",
         timezone: "America/Chicago", account: Account(login: "kim", fullName: "Kim Doe", passwordHash: hash),
         desktop: desktop)
}

/// The build server's disks, read from its mesh.
private func z690a() throws -> Inventory { try Inventory(confxml: try fixture("freebsd-z690a.xml")) }

/// A blank disk, as an empty QEMU disk shows.
private let blank = Disk(name: "vtbd1", kind: .disk, serial: "BHYVE-1234", model: "VirtIO disk", bytes: 16 << 30,
                         sectorBytes: 512, busy: false, table: nil, nested: [])

@Suite struct InventoryTests {
    @Test func theMeshNamesEachDiskWithItsSerialAndSize() throws {
        let inv = try z690a()
        #expect(inv.disks.map(\.name) == ["ada0", "nda0", "nda1"], "the empty CD drive is no disk")
        let ada0 = try #require(inv.disk("ada0"))
        #expect(ada0.serial == "BTDA3330088F2403GN" && ada0.model == "INTEL SSDSC2BW240A4")
        #expect(ada0.bytes == 240_057_409_536 && ada0.sectorBytes == 512 && !ada0.busy)
        #expect(ada0.table?.scheme == "GPT")
        #expect(ada0.allPartitions.map(\.name) == ["ada0p1", "ada0p2"])
        #expect(ada0.allPartitions.map(\.label) == ["abyssefi", "abyssroot"])
        #expect(ada0.allPartitions.map(\.type) == ["efi", "freebsd-ufs"])
    }

    @Test func aDiskSomethingHoldsIsBusyAndAPoolsDiskIsKnown() throws {
        let inv = try z690a()
        let nda1 = try #require(inv.disk("nda1"))
        #expect(nda1.busy && nda1.allPartitions.contains(where: \.busy))
        #expect(inv.poolDisks == ["nda1"])
        #expect(try #require(inv.disk("nda0")).busy == false)
    }

    @Test func aDeviceIsFoundOnItsDiskByPartitionOrLabel() throws {
        let inv = try z690a()
        #expect(inv.disk(holding: "/dev/ada0p2")?.name == "ada0")
        #expect(inv.disk(holding: "/dev/gpt/abyssroot")?.name == "ada0")
        #expect(inv.disk(holding: "nda1")?.name == "nda1")
        #expect(inv.disk(holding: "/dev/md9") == nil)
    }

    @Test func entitiesAndSelfClosingElementsAreRead() throws {
        let doc = try parseXML(Array(#"<?xml version="1.0"?><a x="1 &amp; 2"><b/><c>&lt;&#65;&#x42;&gt;</c></a>"#.utf8))
        #expect(doc.attributes["x"] == "1 & 2" && doc.child("b") != nil && doc.value("c") == "<AB>")
        #expect(throws: XMLError.self) { try parseXML(Array("<a><b></a>".utf8)) }
        #expect(throws: XMLError.self) { try parseXML(Array("<a>&bogus;</a>".utf8)) }
    }
}

@Suite struct SafetyTests {
    private func refusal(_ plan: Plan, on m: Machine) -> Refusal? {
        if case .failure(let r) = compile(plan, on: m) { return r }
        return nil
    }

    @Test func anotherDiskWithTheSystemsLabelsIsRefused() throws {
        let inv = try z690a()
        let windows = try #require(inv.disk("nda0"))
        #expect(refusal(plan(for: windows), on: machine(inv)) == .labelTaken("abyssefi", on: "ada0"))
    }

    @Test func aPoolsDiskIsRefusedEvenWhenNotHeld() throws {
        var inv = try z690a()
        #expect(refusal(plan(for: try #require(inv.disk("nda1"))), on: machine(inv)) == .diskHoldsPool("nda1"))
        // Exported: no vdev holds it, but its partition says what it is.
        inv.poolDisks = []
        let i = try #require(inv.disks.firstIndex { $0.name == "nda1" })
        inv.disks[i].busy = false
        #expect(refusal(plan(for: inv.disks[i]), on: machine(inv)) == .diskHoldsPool("nda1"))
    }

    @Test func aDiskInUseOrTheMediumIsRefused() throws {
        var busy = blank
        busy.busy = true
        #expect(refusal(plan(for: busy), on: machine(Inventory(disks: [busy]))) == .diskInUse("vtbd1"))
        #expect(refusal(plan(for: blank), on: machine(Inventory(disks: [blank]), medium: ["vtbd1"]))
                    == .diskHoldsMedium("vtbd1"))
        var md = blank
        md.kind = .memory
        #expect(refusal(plan(for: md), on: machine(Inventory(disks: [md]))) == .notADisk("vtbd1"))
    }

    @Test func aDiskThatIsNotTheOneChosenIsRefused() throws {
        let m = machine(Inventory(disks: [blank]))
        var p = plan(for: blank)
        p.disk.serial = "OTHER"
        #expect(refusal(p, on: m) == .otherDisk("vtbd1", expected: "serial OTHER, 17179869184 bytes",
                                                found: "serial BHYVE-1234, 17179869184 bytes"))
        p = plan(for: blank)
        p.disk.bytes += 512
        if case .otherDisk = refusal(p, on: m) {} else { Issue.record("a size that differs is another disk") }
        p.disk.device = "vtbd7"
        #expect(refusal(p, on: m) == .noSuchDisk("vtbd7", available: ["vtbd1"]))
        p.disk.device = "ada0p2"
        #expect(refusal(p, on: machine(try z690a())) == .notADisk("ada0p2"))
    }

    /// What was shown is what is lost: a disk changed since is chosen again.
    @Test func contentsOtherThanTheOnesShownAreRefused() throws {
        let inv = try z690a()
        let ada0 = try #require(inv.disk("ada0"))
        var p = plan(for: ada0)
        p.erase.removeLast()
        #expect(refusal(p, on: machine(inv)) == .contentsChanged("ada0", shown: p.erase,
                                                                  now: ada0.allPartitions.map(ErasedPartition.init)))
        #expect(refusal(p, on: machine(inv))?.description.contains("p1 efi \"abyssefi\"") == true)
    }

    @Test func aDiskTooSmallIsRefused() throws {
        var small = blank
        small.bytes = 8 << 30
        let r = refusal(plan(for: small), on: machine(Inventory(disks: [small])))
        let needs: UInt64 = (512 + 4096 + 4) << 20 + (8 << 30)
        #expect(r == .diskTooSmall("vtbd1", has: 8 << 30, needs: needs))
    }

    @Test func settingsThatWouldEscapeTheirFilesAreRefused() throws {
        let m = machine(Inventory(disks: [blank]))
        func refused(_ change: (inout Plan) -> Void) -> String? {
            var p = plan(for: blank)
            change(&p)
            if case .badSetting(let what, _, _) = refusal(p, on: m) { return what }
            return nil
        }
        #expect(refused { $0.hostname = "abyss\"\nsshd_enable=YES" } == "computer name")
        #expect(refused { $0.hostname = "-abyss" } == "computer name")
        #expect(refused { $0.hostname = "a..b" } == "computer name")
        #expect(refused { $0.keymap = "../../etc/passwd" } == "keyboard layout")
        #expect(refused { $0.keymap = "xx" } == "keyboard layout")
        #expect(refused { $0.timezone = "../../etc/master.passwd" } == "time zone")
        #expect(refused { $0.timezone = "/etc/localtime" } == "time zone")
        #expect(refused { $0.timezone = "Mars/Olympus" } == "time zone")
        #expect(refused { $0.account.login = "root" } == "account name")
        #expect(refused { $0.account.login = "k`id`" } == "account name")
        #expect(refused { $0.account.login = "-kim" } == "account name")
        #expect(refused { $0.account.fullName = "Kim:0:0" } == "full name")
        #expect(refused { $0.account.fullName = "Kim\nroot::0:0" } == "full name")
        #expect(refused { $0.account.passwordHash = "hunter2" } == "password")
        #expect(refused { $0.timezone = "Etc/GMT+5" } == nil)
        #expect(refused { $0.account.login = "kim.doe" } == nil)
    }

    @Test func aPasswordTypedForAHashIsNeverShown() throws {
        var p = plan(for: blank)
        p.account.passwordHash = "hunter2"
        let r = refusal(p, on: machine(Inventory(disks: [blank])))
        #expect(r?.description.contains("hunter2") == false)
    }

    @Test func aDesktopTheMediumDoesNotCarryIsRefused() throws {
        #expect(refusal(plan(for: blank, desktop: .sway), on: machine(Inventory(disks: [blank])))
                    == .notOnMedium("the sway desktop"))
        #expect(refusal(plan(for: blank, desktop: .none), on: machine(Inventory(disks: [blank]))) == nil)
    }
}

@Suite struct StepTests {
    private func steps(_ plan: Plan, on m: Machine) throws -> [Step] { try compile(plan, on: m).get() }

    /// The whole list, as `--dry-run` prints it, for a blank disk and the
    /// Otorongo desktop.
    @Test func aBlankDisksStepsAreTheGuides() throws {
        let list = render(try steps(plan(for: blank), on: machine(Inventory(disks: [blank]))))
        let golden = String(decoding: try fixture("blank-otorongo.steps"), as: UTF8.self)
        #expect(list == golden, "\(list)")
    }

    /// The ZFS layout: bsdinstall's pool and datasets, the system copied in
    /// from the image, the pool exported at the end.
    @Test func theZFSLayoutsStepsAreBsdinstalls() throws {
        var p = plan(for: blank)
        p.layout = .zfs
        var m = machine(Inventory(disks: [blank]))
        m.payload.layouts = [.ufs, .zfs]
        let list = render(try steps(p, on: m))
        let golden = String(decoding: try fixture("blank-otorongo-zfs.steps"), as: UTF8.self)
        #expect(list == golden, "\(list)")
    }

    @Test func theEncryptedLayoutPutsThePoolOnGELI() throws {
        var p = plan(for: blank)
        p.layout = .encryptedZfs
        p.diskPassphrase = "correct horse"
        var m = machine(Inventory(disks: [blank]))
        m.payload.layouts = [.ufs, .zfs, .encryptedZfs]
        let s = try steps(p, on: m)
        let list = render(s)
        let golden = String(decoding: try fixture("blank-otorongo-encrypted-zfs.steps"), as: UTF8.self)
        #expect(list == golden, "\(list)")
        // The passphrase goes to `geli` on standard input, twice, and nowhere else.
        var carried = 0
        for step in s {
            switch step.action {
            case .run(let argv, let input):
                #expect(!argv.contains { $0.contains("correct horse") })
                if input?.bytes == Array("correct horse\n".utf8) {
                    carried += 1
                    #expect(argv.first == "geli")
                }
            case .write(_, let c), .append(_, let c):
                #expect(!c.contains("correct horse"))
            }
        }
        #expect(carried == 2 && !list.contains("correct horse"))
    }

    @Test func onlyTheEncryptedLayoutHasADiskPassword() {
        var m = machine(Inventory(disks: [blank]))
        m.payload.layouts = [.ufs, .zfs, .encryptedZfs]
        func refusal(_ layout: Layout, _ pass: String?) -> Refusal? {
            var p = plan(for: blank)
            p.layout = layout
            p.diskPassphrase = pass
            if case .failure(let r) = compile(p, on: m) { return r }
            return nil
        }
        #expect(refusal(.encryptedZfs, "pw") == nil)
        #expect(refusal(.encryptedZfs, nil) == .badSetting("disk password", value: "…", why: "an encrypted disk needs one"))
        #expect(refusal(.encryptedZfs, "") != nil)
        #expect(refusal(.encryptedZfs, "two\nlines") != nil)
        #expect(refusal(.encryptedZfs, String(repeating: "x", count: 256)) != nil)
        #expect(refusal(.zfs, "pw") == .badSetting("disk password", value: "…", why: "only an encrypted disk has one"))
        #expect(refusal(.ufs, nil) == nil)
    }

    @Test func aPlanWithoutAPassphraseReadsAsBefore() throws {
        var p = plan(for: blank)
        p.layout = .encryptedZfs
        p.diskPassphrase = "s3cret"
        #expect(try Plan(propertyList: p.propertyList()) == p)
        p.layout = .ufs
        p.diskPassphrase = nil
        let list = String(decoding: try p.propertyList(), as: UTF8.self)
        #expect(!list.contains("diskPassphrase"))
        #expect(try Plan(propertyList: Array(list.utf8)) == p)
    }

    @Test func aLayoutTheMediumCannotInstallIsRefused() {
        var p = plan(for: blank)
        p.layout = .zfs
        let m = machine(Inventory(disks: [blank]))
        #expect(MachineFacts(m).layouts == [.ufs])
        if case .failure(let r) = compile(p, on: m) { #expect(r == .notOnMedium("the zfs layout")) }
        else { Issue.record("a ZFS plan on a medium without ZFS was compiled") }
    }

    @Test func aDiskWithATableHasItErasedFirst() throws {
        let inv = try z690a()
        let s = try steps(plan(for: try #require(inv.disk("ada0"))), on: machine(inv))
        #expect(s.first?.action == .run(["gpart", "destroy", "-F", "ada0"]))
        #expect(s.first?.changesDisk == true)
    }

    @Test func thePasswordHashTravelsOnlyOnStandardInput() throws {
        let s = try steps(plan(for: blank), on: machine(Inventory(disks: [blank])))
        var carried = 0
        for step in s {
            switch step.action {
            case .run(let argv, let input):
                #expect(!argv.contains { $0.contains(hash) })
                if input?.bytes == Array((hash + "\n").utf8) { carried += 1 }
            case .write(_, let c), .append(_, let c):
                #expect(!c.contains(hash))
            }
        }
        #expect(carried == 1, "the account's only: root is locked")
        #expect(!render(s).contains(hash))
    }

    @Test func eachDesktopEnablesItsServices() throws {
        func rc(_ d: Desktop) throws -> [String] {
            var m = machine(Inventory(disks: [blank]))
            m.payload.desktops[.sway] = ["sway"]
            for step in try steps(plan(for: blank, desktop: d), on: m) {
                if case .run(let argv, _) = step.action, argv.first == "sysrc" { return Array(argv.dropFirst(3)) }
            }
            return []
        }
        #expect(try rc(.otorongo).contains("otorongo_session_enable=YES"))
        #expect(try rc(.otorongo).contains("otorongo_session_user=kim"), "the session is the account's")
        #expect(try rc(.sway) == ["hostname=abyss", "keymap=us", "ifconfig_DEFAULT=DHCP", "dumpdev=AUTO",
                                   "seatd_enable=YES"])
        #expect(try rc(.none) == ["hostname=abyss", "keymap=us", "ifconfig_DEFAULT=DHCP", "dumpdev=AUTO"])
        let none = try steps(plan(for: blank, desktop: .none), on: machine(Inventory(disks: [blank])))
        let pkg = none.compactMap { if case .run(let a, _) = $0.action, a.first == "pkg-static" { a } else { nil } }
        #expect(pkg.map { Array($0.suffix(2)) } == [["-y", "doas"]], "doas whatever the desktop")
    }

    /// No root login: root is locked, and wheel uses doas.
    @Test func rootIsLockedAndAdministratorsUseDoas() throws {
        let s = try steps(plan(for: blank), on: machine(Inventory(disks: [blank])))
        #expect(s.contains { $0.action == .run(["pw", "-R", targetRoot, "usermod", "root", "-h", "-"]) })
        #expect(s.contains { $0.action == .write(path: "\(targetRoot)/usr/local/etc/doas.conf", contents: "permit :wheel\n") })
        var m = machine(Inventory(disks: [blank]))
        m.payload.system = []
        if case .failure(let r) = compile(plan(for: blank), on: m) { #expect(r == .notOnMedium("doas")) }
        else { Issue.record("a medium without doas is refused") }
    }

    @Test func aPlanSurvivesThePropertyList() throws {
        let p = plan(for: blank)
        let data = try PropertyListEncoder().encode(p)
        #expect(try PropertyListDecoder().decode(Plan.self, from: data) == p)
    }

    @Test func anArgumentWithASpaceIsQuotedInTheListing() {
        #expect(quoted("Kim Doe") == "'Kim Doe'" && quoted("it's") == "'it'\\''s'" && quoted("-G") == "-G")
    }
}

/// Partitions only: an install in place of some partitions, keeping the rest.
/// Fixtures/freebsd-x870e.xml is `kern.geom.confxml` from the X870E under stock
/// FreeBSD 15.1 (2026-12-20), running from nda1: nda1 holds an earlier AbyssBSD
/// (p1 `abyssefi`, p2 `abyssroot`), stock FreeBSD (p3 to p5, mounted) and an
/// exported test pool (p6 `abyszfs`).
@Suite struct PartitionsOnlyTests {
    private func x870e() throws -> Inventory { try Inventory(confxml: try fixture("freebsd-x870e.xml")) }

    private func partial(_ disk: Disk, replacing indexes: [Int]) -> Plan {
        var p = plan(for: disk)
        p.erase = disk.allPartitions.filter { indexes.contains($0.index) }.map(ErasedPartition.init)
        p.partitionsOnly = true
        return p
    }

    private func refusal(_ plan: Plan, on m: Machine) -> Refusal? {
        if case .failure(let r) = compile(plan, on: m) { return r }
        return nil
    }

    @Test func eachPartitionsPlaceIsRead() throws {
        let nda1 = try #require(try x870e().disk("nda1"))
        #expect(nda1.serial == "24413C804394" && nda1.busy)
        #expect(nda1.allPartitions.map(\.label) == ["abyssefi", "abyssroot", "fbsdefi", "fbsdroot", "fbsdswap", "abyszfs"])
        #expect(nda1.allPartitions.map(\.start) == [2048, 1_050_624, 248_514_560, 250_611_712, 460_326_912, 477_104_128])
        #expect(nda1.allPartitions[1].end == 248_514_559)
    }

    /// The earlier AbyssBSD's partitions, in use by nothing, beside a running
    /// FreeBSD: its ESP is kept in place (the firmware's entry names its GUID),
    /// its root is removed, and swap and the new root take that space.
    @Test func theEarlierSystemsPartitionsAreReplacedAndTheRestKept() throws {
        let inv = try x870e()
        let nda1 = try #require(inv.disk("nda1"))
        let list = render(try compile(partial(nda1, replacing: [1, 2]), on: machine(inv)).get())
        let golden = String(decoding: try fixture("x870e-replace-otorongo.steps"), as: UTF8.self)
        #expect(list == golden, "\(list)")
        for kept in ["nda1p3", "nda1p4", "nda1p5", "nda1p6", "destroy", "-i 3 ", "-i 4 ", "-i 5 ", "-i 6 "] {
            #expect(!list.contains(kept), "\(kept)")
        }
    }

    @Test func partitionsThatAreNotSideBySideAreRefused() throws {
        let inv = try x870e()
        let nda1 = try #require(inv.disk("nda1"))
        #expect(refusal(partial(nda1, replacing: [1, 3]), on: machine(inv))
                    == .notSideBySide("nda1", between: ErasedPartition(index: 2, type: "freebsd-ufs", label: "abyssroot")))
    }

    @Test func aPoolsOrABusyPartitionIsRefusedAndTheKeptOnesMayBeInUse() throws {
        let inv = try x870e()
        let nda1 = try #require(inv.disk("nda1"))
        #expect(refusal(partial(nda1, replacing: [6]), on: machine(inv)) == .diskHoldsPool("nda1"))
        #expect(refusal(partial(nda1, replacing: [4]), on: machine(inv)) == .diskInUse("nda1"))
        #expect(refusal(partial(nda1, replacing: [1, 2]), on: machine(inv, medium: ["nda1"])) == .diskHoldsMedium("nda1"))
    }

    @Test func whatWasShownIsWhatIsReplaced() throws {
        let inv = try x870e()
        let nda1 = try #require(inv.disk("nda1"))
        var p = partial(nda1, replacing: [1, 2])
        p.erase[1].label = "fbsdroot"
        if case .contentsChanged = refusal(p, on: machine(inv)) {} else { Issue.record("a label that differs") }
        p.erase = []
        #expect(refusal(p, on: machine(inv)) == .noTableToKeep("nda1"))
        #expect(refusal(partial(blank, replacing: []), on: machine(Inventory(disks: [blank]))) == .noTableToKeep("vtbd1"))
    }

    @Test func tooLittleSpaceOrAKeptSystemLabelIsRefused() throws {
        let inv = try x870e()
        let nda1 = try #require(inv.disk("nda1"))
        // A kept partition would still carry a label the new system is found by.
        #expect(refusal(partial(nda1, replacing: [1]), on: machine(inv)) == .labelTaken("abyssroot", on: "nda1"))
        #expect(refusal(partial(nda1, replacing: [2]), on: machine(inv)) == .labelTaken("abyssefi", on: "nda1"))
        // The ESP alone: room for it, not for the system.
        var inv2 = inv
        let i = try #require(inv2.disks.firstIndex { $0.name == "nda1" })
        inv2.disks[i].table?.partitions[1].label = "old"
        let needs: UInt64 = (512 + 4096 + 4) << 20 + (8 << 30)
        #expect(refusal(partial(inv2.disks[i], replacing: [1]), on: machine(inv2))
                    == .spaceTooSmall("nda1", has: 512 << 20, needs: needs))
    }

    /// No ESP among them: one is made at the start of the space, at the first free index.
    @Test func anESPIsMadeWhenNoneIsReplaced() throws {
        let part = { (i: Int, type: String, label: String, start: UInt64, end: UInt64) in
            Partition(name: "vtbd1p\(i)", index: i, type: type, label: label, bytes: (end - start + 1) * 512, busy: false,
                      start: start, end: end)
        }
        var disk = blank
        disk.bytes = 32 << 30
        disk.table = PartitionTable(scheme: "GPT", partitions: [
            part(1, "efi", "otherefi", 40, 1_048_615),
            part(2, "freebsd-ufs", "old", 1_048_616, 31_457_319),
            part(3, "freebsd-ufs", "keep", 31_457_320, 33_554_431),
        ])
        let list = render(try compile(partial(disk, replacing: [2]), on: machine(Inventory(disks: [disk]))).get())
        #expect(list.contains("gpart delete -i 2 vtbd1"))
        #expect(list.contains("gpart add -b 1050624 -t efi -s 512m -l abyssefi -i 2 vtbd1"))
        #expect(list.contains("gpart add -b 2099200 -t freebsd-swap -s 4096m -l abyssswap -i 4 vtbd1"))
        #expect(list.contains("gpart add -b 10487808 -t freebsd-ufs -l abyssroot -i 5 vtbd1"))
        #expect(list.contains("of=/dev/vtbd1p2 ") && list.contains("growfs -y /dev/vtbd1p5"))
    }
}
