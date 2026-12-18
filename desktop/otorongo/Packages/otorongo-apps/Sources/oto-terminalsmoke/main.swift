// SPDX-License-Identifier: BSD-2-Clause
//
// oto-terminalsmoke: Terminal's exit criterion without a window (PHASE5 T5):
// `vi` and `top` run on a pty through the real session and emulator, and what
// is on the screen is checked. Run by tools/smoke/terminal.sh on Linux and in
// the FreeBSD jail, where the programs differ (nvi, FreeBSD's top).
// A development tool, not part of the product.

@_spi(Otorongo) import AppKit
import Foundation
import TerminalCore
import TerminalEngine

@MainActor enum Tally { static var failures = 0 }

@MainActor func check(_ ok: Bool, _ what: String, _ session: TerminalSession? = nil) {
    print((ok ? "ok   " : "FAIL ") + what)
    if !ok {
        Tally.failures += 1
        if let session { for (i, l) in session.screen.lines.enumerated() { print(String(format: "  %2d| %@", i, l)) } }
    }
}

/// Pump until `done`, for up to `seconds`.
@MainActor func wait(_ s: TerminalSession, seconds: Double = 8, until done: () -> Bool) {
    let deadline = Date().addingTimeInterval(seconds)
    while !done() && s.isRunning && Date() < deadline { s.pump(timeout: 50) }
    s.pump(timeout: 0)
}

@MainActor func run() throws {
    let dir = NSTemporaryDirectory() + "oto-terminalsmoke-\(getpid())"
    try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(atPath: dir) }

    // vi: draws the file and its empty lines, takes keys, writes, and leaves.
    let path = dir + "/file.txt"
    try "alpha\nbeta\ngamma\n".write(toFile: path, atomically: true, encoding: .utf8)
    let vi = TerminalSession(rows: 24, columns: 80)
    try vi.start(command: ["vi", path])
    wait(vi) { vi.screen.lines.contains("gamma") && vi.screen.lines.contains { $0.hasPrefix("~") } }
    check(Array(vi.screen.lines.prefix(3)) == ["alpha", "beta", "gamma"], "vi shows the file's lines", vi)
    check(vi.screen.lines.filter { $0.hasPrefix("~") }.count >= 10, "vi draws its ~ column", vi)
    vi.send(Array("ihello \u{1B}".utf8))
    wait(vi) { vi.screen.lines.first?.hasPrefix("hello alpha") == true }
    check(vi.screen.lines.first?.hasPrefix("hello alpha") == true, "a typed insert and Escape reach vi", vi)
    vi.send(Array(":wq\r".utf8))
    wait(vi) { !vi.isRunning }
    check(!vi.isRunning, "vi ends after :wq", vi)
    let saved = (try? String(contentsOfFile: path, encoding: .utf8)) ?? ""
    check(saved.hasPrefix("hello alpha\nbeta\ngamma"), "and the file was written (\(saved.prefix(20).debugDescription))")

    // top: draws its header and its table, and quits on q.
    let top = TerminalSession(rows: 24, columns: 80)
    try top.start(command: ["top"])
    wait(top) { top.screen.lines.contains { $0.contains("load average") || $0.hasPrefix("Tasks:") || $0.hasPrefix("last pid") } }
    let header = top.screen.lines.contains { $0.contains("load average") || $0.hasPrefix("Tasks:") || $0.hasPrefix("last pid") }
    check(header, "top draws its header", top)
    check(top.screen.lines.filter { !$0.isEmpty }.count >= 8, "and its table", top)
    top.send(Array("q".utf8))
    wait(top) { !top.isRunning }
    check(!top.isRunning, "top ends on q", top)
}

MainActor.assumeIsolated {
    do { try run() } catch { print("FAIL \(error)"); Tally.failures += 1 }
    print(Tally.failures == 0 ? "terminal smoke: ok" : "terminal smoke: \(Tally.failures) failed")
    exit(Tally.failures == 0 ? 0 : 1)
}
