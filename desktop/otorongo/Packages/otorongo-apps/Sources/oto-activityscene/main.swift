// SPDX-License-Identifier: BSD-2-Clause
//
// oto-activityscene: the Process Listing window showing what the `tasks-1`
// to `-3` references show, for otorongo-refcheck's live scenes (PHASE5 T7).
// The processes are the reference's, not this machine's. A development tool,
// not part of the product.
//
//   oto-activityscene --scene tasks-1|tasks-2|tasks-3

@_spi(Otorongo) import ActivityMonitorCore
import AppKit
import Foundation
@_spi(Otorongo) import OtoPlatform

/// The reference's list: the first thirteen rows are what its window shows.
struct Row { var name: String, user: String, status: String, cpu: Double, memory: Double
    init(name: String, user: String, status: String, cpu: Double, memory: Double) { self.name = name; self.user = user; self.status = status; self.cpu = cpu; self.memory = memory }
    init(_ t: (String, String, String, Double, Double)) { self.init(name: t.0, user: t.1, status: t.2, cpu: t.3, memory: t.4) } }
let referenceProcesses: [Row] = [
    Row(name: "inetd", user: "root", status: "Running", cpu: 0, memory: 0), Row(name: "mach_init", user: "root", status: "Running", cpu: 0, memory: 0.1),
    Row(name: "cupsd", user: "root", status: "Running", cpu: 0, memory: 0.2), Row(name: "Finder", user: "midnite", status: "Running", cpu: 0, memory: 4.1),
    Row(name: "init", user: "root", status: "Running", cpu: 0, memory: 0.1), Row(name: "cron", user: "root", status: "Running", cpu: 0, memory: 0.1),
    Row(name: "ATSServer", user: "midnite", status: "Running", cpu: 14.2, memory: 1.0), Row(name: "DirectoryService", user: "root", status: "Running", cpu: 0, memory: 1.0),
    Row(name: "autodiskmount", user: "root", status: "Running", cpu: 0, memory: 0.1), Row(name: "pbs", user: "midnite", status: "Running", cpu: 0, memory: 0.7),
    Row(name: "Dock", user: "root", status: "Zombie", cpu: 0, memory: 0), Row(name: "SystemUIServer", user: "midnite", status: "Running", cpu: 0, memory: 1.8),
    Row(name: "Window Manager", user: "midnite", status: "Running", cpu: 4.3, memory: 10.3), Row(name: "Dock", user: "root", status: "Zombie", cpu: 0, memory: 0),
]

@MainActor final class Scene: NSObject, NSApplicationDelegate {
    let name: String
    private var controller: ActivityMonitorWindowController?
    init(_ name: String) { self.name = name }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard ["tasks-1", "tasks-2", "tasks-3"].contains(name) else {
            FileHandle.standardError.write(Data("oto-activityscene: no scene \(name)\n".utf8))
            exit(2)
        }
        // 46 in all, as the reference counts; the rest are out of its sight.
        let more: [Row] = (0..<(name == "tasks-1" ? 32 : 31)).map { Row(name: "process\($0)", user: "root", status: "Running", cpu: 0, memory: 0) }
        let all = referenceProcesses + more
        let physical: UInt64 = 131_717 * 1024   // so that 11,196 kbytes is the reference's 8.5 %
        let users: [String: UInt32] = ["root": 0, "midnite": 501]
        // What the three captures differ in: the figures of two rows.
        let atsCPU: Double = name == "tasks-1" ? 14.2 : 0.1
        let wmCPU: Double = (["tasks-1": 4.3, "tasks-2": 5.0, "tasks-3": 12.4] as [String: Double])[name] ?? 0
        let wmMemory: Double = name == "tasks-1" ? 10.3 : 8.5
        let records = all.enumerated().map { (i: Int, p: Row) -> ProcessRecord in
            let cpu: Double = i == 6 ? atsCPU : (i == 12 ? wmCPU : p.cpu)
            let memory: Double = i == 12 ? wmMemory : p.memory
            return ProcessRecord(pid: Int32(i == 12 ? 171 : (p.name == "init" ? 1 : i + 2)), parent: i == 12 ? 1 : 0, group: i == 12 ? 171 : 0,
                          user: users[p.user]!, savedUser: i == 12 ? 0 : users[p.user]!,
                          state: p.status == "Zombie" ? .zombie : .running, name: p.name,
                          cpuMilliseconds: i == 12 ? 1_234_000 : 0, virtualBytes: i == 12 ? 54_740 * 1024 : 0,
                          residentBytes: i == 12 && name != "tasks-1" ? 11_196 * 1024 : UInt64(memory / 100 * Double(physical)), cpuFraction: cpu / 100)
        }
        let sampler = ProcessSampler(source: { records }, clock: { 0 },
                                     userName: { $0 == 0 ? "root" : "midnite" }, physicalBytes: physical)
        let c = ActivityMonitorWindowController(sampler: sampler, startsTimer: false)
        controller = c
        c.me = 501
        c.ordersByProcessID = false
        // The size is settled before the window is shown: a resize of a
        // window that has not been configured yet is refused.
        if name != "tasks-1" { c.setMoreInfo(true) }
        c.window?.setFrameOrigin(NSPoint(x: 14, y: 0))
        c.showWindow(nil)
        if name == "tasks-1" { c.window?.makeFirstResponder(c.findField) } else { c.window?.makeFirstResponder(c.table) }
        if name != "tasks-1" {
            if let i = c.rows.firstIndex(where: { $0.name == "Window Manager" }) {
                c.selectProcess(at: i)
            }
            if name == "tasks-3" { c.showStatisticsTab() }
        }
    }
}

let arguments = CommandLine.arguments
guard arguments.count == 3, arguments[1] == "--scene" else {
    FileHandle.standardError.write(Data("usage: oto-activityscene --scene NAME\n".utf8))
    exit(2)
}
MainActor.assumeIsolated {
    let scene = Scene(arguments[2])
    NSApplication.shared.delegate = scene
    withExtendedLifetime(scene) { NSApplication.shared.run() }
}
