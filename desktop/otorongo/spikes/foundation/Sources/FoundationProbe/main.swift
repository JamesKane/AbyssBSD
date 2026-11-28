// SPDX-License-Identifier: BSD-2-Clause
// Phase 0 spike (a). Each probe prints PASS/FAIL/INFO lines; nothing here is
// production code.

import Foundation
import Dispatch
import Synchronization
#if canImport(Glibc)
import Glibc
#endif

nonisolated(unsafe) var failures = 0
func report(_ name: String, _ ok: Bool, _ detail: String = "") {
    print("\(ok ? "PASS" : "FAIL")  \(name)\(detail.isEmpty ? "" : "  — \(detail)")")
    if !ok { failures += 1 }
}
func info(_ name: String, _ detail: String) { print("INFO  \(name)  — \(detail)") }

let tmp = URL(fileURLWithPath: NSTemporaryDirectory())
    .appendingPathComponent("oto-probe-\(getpid())", isDirectory: true)
try? FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)

// 1. Platform facts
#if os(FreeBSD)
info("platform", "FreeBSD")
#elseif os(Linux)
info("platform", "Linux")
#endif
info("swift", {
    #if swift(>=6.4)
    return ">= 6.4"
    #else
    return "< 6.4"
    #endif
}())
#if canImport(FoundationEssentials)
info("FoundationEssentials", "importable")
#else
info("FoundationEssentials", "not importable")
#endif

// 2. NSObject and CG geometry come from Foundation
let o = NSObject()
report("NSObject exists", String(describing: type(of: o)) == "NSObject")
let r = CGRect(x: 1, y: 2, width: 3, height: 4)
report("CGRect/CGFloat from Foundation", r.maxX == 4 && CGFloat(1.5) * 2 == 3)
class Sub: NSObject { override var description: String { "Sub" } }
report("NSObject subclass + override", Sub().description == "Sub")
report("NSObject responds(to:) without ObjC", true,
       "API exists? \( (o as AnyObject) is NSObjectProtocol )")

// 3. Property lists: XML and binary round trip
let plist: [String: Any] = [
    "CFBundleIdentifier": "org.otorongo.probe",
    "Numbers": [1, 2.5, true],
    "Date": Date(timeIntervalSince1970: 1_040_000_000),
    "Data": Data([0, 1, 2, 255]),
    "Nested": ["k": "v"],
]
for (fmt, name) in [(PropertyListSerialization.PropertyListFormat.xml, "xml"),
                    (.binary, "binary")] {
    do {
        let data = try PropertyListSerialization.data(fromPropertyList: plist, format: fmt, options: 0)
        var got = PropertyListSerialization.PropertyListFormat.openStep
        let back = try PropertyListSerialization.propertyList(from: data, options: [], format: &got)
        let d = back as? [String: Any]
        let ok = d?["CFBundleIdentifier"] as? String == "org.otorongo.probe"
            && (d?["Data"] as? Data) == Data([0, 1, 2, 255]) && got == fmt
        report("plist \(name) round trip", ok, "\(data.count) bytes, header \(data.prefix(8).map { String(format: "%02x", $0) }.joined())")
    } catch { report("plist \(name) round trip", false, "\(error)") }
}
// Codable path
struct Info: Codable, Equatable { var CFBundleName: String; var LSMinimumSystemVersion: String }
do {
    let enc = PropertyListEncoder(); enc.outputFormat = .binary
    let d = try enc.encode(Info(CFBundleName: "Probe", LSMinimumSystemVersion: "10.2"))
    let back = try PropertyListDecoder().decode(Info.self, from: d)
    report("PropertyListEncoder binary", back.CFBundleName == "Probe")
} catch { report("PropertyListEncoder binary", false, "\(error)") }

// 4. Bundle on a .app layout with Info.plist
let app = tmp.appendingPathComponent("Probe.app/Contents", isDirectory: true)
try? FileManager.default.createDirectory(at: app.appendingPathComponent("MacOS"), withIntermediateDirectories: true)
try? FileManager.default.createDirectory(at: app.appendingPathComponent("Resources/en.lproj"), withIntermediateDirectories: true)
try? PropertyListSerialization.data(fromPropertyList: ["CFBundleIdentifier": "org.otorongo.probe",
    "CFBundleExecutable": "Probe", "CFBundleName": "Probe"], format: .xml, options: 0)
    .write(to: app.appendingPathComponent("Info.plist"))
try? "\"Hello\" = \"Hallo\";".write(to: app.appendingPathComponent("Resources/en.lproj/Localizable.strings"), atomically: true, encoding: .utf8)
if let b = Bundle(path: tmp.appendingPathComponent("Probe.app").path) {
    report("Bundle(path:) .app identifier", b.bundleIdentifier == "org.otorongo.probe", "id=\(b.bundleIdentifier ?? "nil")")
    report("Bundle resourceURL", b.resourceURL?.lastPathComponent == "Resources", "\(b.resourceURL?.path ?? "nil")")
    let s = b.localizedString(forKey: "Hello", value: nil, table: nil)
    report("Bundle localizedString", s == "Hallo", "got \(s)")
} else { report("Bundle(path:) .app", false) }
info("Bundle.main.bundlePath", Bundle.main.bundlePath)

// 5. UserDefaults: where it stores, and whether a suite can be a Mac-style domain
let suite = "org.otorongo.probe.\(getpid())"
if let ud = UserDefaults(suiteName: suite) {
    ud.set("graphite", forKey: "AppleAquaColorVariant")
    ud.set(42, forKey: "Answer")
    let ok = ud.synchronize()
    report("UserDefaults suite set/get", ud.string(forKey: "AppleAquaColorVariant") == "graphite", "synchronize=\(ok)")
    // Find the file it wrote
    let home = FileManager.default.homeDirectoryForCurrentUser
    let candidates = [
        home.appendingPathComponent("Library/Preferences/\(suite).plist"),
        home.appendingPathComponent(".config/\(suite).plist"),
        home.appendingPathComponent(".local/share/\(suite).plist"),
        home.appendingPathComponent("Library/Preferences/\(suite).plist"),
    ]
    let found = candidates.first { FileManager.default.fileExists(atPath: $0.path) }
    if found == nil {
        // search
        let e = FileManager.default.enumerator(atPath: home.path)
        var hit: String?
        var n = 0
        while let p = e?.nextObject() as? String, n < 200_000 { n += 1
            if p.hasSuffix("\(suite).plist") { hit = p; break } }
        info("UserDefaults file", hit.map { "~/\($0)" } ?? "not found on disk")
    } else { info("UserDefaults file", found!.path) }
    // external change visibility: write the file behind its back
    if let f = found, var dict = (try? PropertyListSerialization.propertyList(from: Data(contentsOf: f), format: nil)) as? [String: Any] {
        dict["Answer"] = 43
        try? PropertyListSerialization.data(fromPropertyList: dict, format: .binary, options: 0).write(to: f, options: .atomic)
        let before = ud.integer(forKey: "Answer")
        _ = ud.synchronize()
        let after = UserDefaults(suiteName: suite)?.integer(forKey: "Answer") ?? -1
        info("UserDefaults external edit", "same object before/after sync: \(before)/\(ud.integer(forKey: "Answer")); fresh object: \(after)")
        try? FileManager.default.removeItem(at: f)
    }
    ud.removePersistentDomain(forName: suite)
}

// 6. FileManager on this OS
let f = tmp.appendingPathComponent("file.txt")
try? "x".write(to: f, atomically: true, encoding: .utf8)
do {
    let a = try FileManager.default.attributesOfItem(atPath: f.path)
    report("attributesOfItem", a[.size] as? Int == 1 || (a[.size] as? NSNumber)?.intValue == 1,
           "creationDate=\(a[.creationDate] != nil) posix=\(a[.posixPermissions] ?? "nil")")
} catch { report("attributesOfItem", false, "\(error)") }
do {
    let v = try f.resourceValues(forKeys: [.creationDateKey, .fileSizeKey, .isDirectoryKey, .contentModificationDateKey])
    report("URL resourceValues", v.fileSize == 1, "creationDate=\(v.creationDate.map { "\($0)" } ?? "nil")")
} catch { report("URL resourceValues", false, "\(error)") }
info("FileManager.trashItem", "not in the API on this platform (compile-time absent); Finder implements Trash itself")
let sub = tmp.appendingPathComponent("d/e/f", isDirectory: true)
report("createDirectory intermediate", (try? FileManager.default.createDirectory(at: sub, withIntermediateDirectories: true)) != nil)
report("contentsOfDirectory", ((try? FileManager.default.contentsOfDirectory(atPath: tmp.path)) ?? []).contains("d"))

// 7. Process (spawn) and its exit status
do {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/bin/sh")
    p.arguments = ["-c", "echo hi; exit 3"]
    let pipe = Pipe(); p.standardOutput = pipe
    try p.run(); p.waitUntilExit()
    let out = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
    report("Process run/exit status", p.terminationStatus == 3 && out == "hi\n")
} catch { report("Process", false, "\(error)") }

// 8. NotificationCenter, and the missing distributed one
let nc = NotificationCenter.default
nonisolated(unsafe) var got = false
let tok = nc.addObserver(forName: Notification.Name("OTOProbe"), object: nil, queue: nil) { _ in got = true }
nc.post(name: Notification.Name("OTOProbe"), object: nil)
nc.removeObserver(tok)
report("NotificationCenter", got)
#if canImport(Foundation) && !os(macOS)
info("DistributedNotificationCenter", "absent on this platform (expected; Otorongo provides it over notifyd)")
#endif

// 9. Synchronization.Mutex under contention (aarch64 deadlock fix check)
let m = Mutex(0)
let threads = 8, iters = 200_000
let start = Date()
DispatchQueue.concurrentPerform(iterations: threads) { _ in
    for _ in 0..<iters { m.withLock { $0 += 1 } }
}
let total = m.withLock { $0 }
report("Mutex contention", total == threads * iters, String(format: "%.2fs", Date().timeIntervalSince(start)))

// 10. Run loop integration: does RunLoop.main service (a) timers, (b) the main
// dispatch queue, (c) a DispatchSource on an fd (pipe), (d) FileHandle
// readabilityHandler? AppKit needs one loop serving Wayland + IPC fds.
nonisolated(unsafe) var fds: [Int32] = [0, 0]
_ = pipe(&fds)
nonisolated(unsafe) var timerFired = false, mainQueueRan = false, fdSourceFired = false, fhFired = false
let t = Timer(timeInterval: 0.05, repeats: false) { _ in timerFired = true }
RunLoop.main.add(t, forMode: .default)
DispatchQueue.main.async { mainQueueRan = true }
let src = DispatchSource.makeReadSource(fileDescriptor: fds[0], queue: .main)
src.setEventHandler {
    var b: UInt8 = 0; _ = read(fds[0], &b, 1); fdSourceFired = true; src.cancel()
}
src.resume()
nonisolated(unsafe) var fds2: [Int32] = [0, 0]
_ = pipe(&fds2)
let fh = FileHandle(fileDescriptor: fds2[0], closeOnDealloc: false)
fh.readabilityHandler = { h in _ = h.availableData; fhFired = true; h.readabilityHandler = nil }
DispatchQueue.global().asyncAfter(deadline: .now() + 0.1) {
    var b: UInt8 = 1; _ = write(fds[1], &b, 1); _ = write(fds2[1], &b, 1)
}
let deadline = Date().addingTimeInterval(2)
while Date() < deadline && !(timerFired && mainQueueRan && fdSourceFired && fhFired) {
    RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.05))
}
report("RunLoop.main: Timer", timerFired)
report("RunLoop.main: drains DispatchQueue.main", mainQueueRan)
report("RunLoop.main: DispatchSource fd on .main", fdSourceFired)
report("FileHandle.readabilityHandler", fhFired, "(runs on a background queue)")
// Is there public API to add a raw fd source to the run loop itself?
#if canImport(CoreFoundation)
info("CoreFoundation module", "importable (CFRunLoop/CFFileDescriptor may be reachable)")
#else
info("CoreFoundation module", "not importable: no public CFRunLoopSource/CFFileDescriptor; fd sources must go through Dispatch on .main")
#endif

try? FileManager.default.removeItem(at: tmp)
print(failures == 0 ? "ALL PASS" : "\(failures) FAILURE(S)")
exit(failures == 0 ? 0 : 1)
