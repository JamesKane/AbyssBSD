// SPDX-License-Identifier: BSD-2-Clause
//
// Terminal's session and window, on real ptys but with no window server:
// a program's output reaches the screen, keys reach the program, the
// terminal answers the program's questions, and a resize reaches `stty`.
// Every wait is bounded by the program's own output (`pump` returns as soon
// as bytes arrive), so a run takes milliseconds.

@_spi(Otorongo) import AppKit
import Foundation
import Testing
@testable import TerminalCore
import TerminalEngine

@MainActor
@Suite struct SessionTests {
    /// Pump until `done`, for at most about a second (a failing test's cost).
    private func run(_ s: TerminalSession, until done: () -> Bool) {
        for _ in 0..<40 where !done() && s.isRunning { s.pump(timeout: 25) }
        if !done() { s.pump(timeout: 25) }
    }

    private func start(_ s: TerminalSession, _ script: String) throws {
        try s.start(command: ["/bin/sh", "-c", script])
    }

    @Test func aProgramsOutputReachesTheScreenAndItsEndIsReported() throws {
        let s = TerminalSession(rows: 5, columns: 20)
        var status: Int32?
        s.onExit = { status = $0 }
        try start(s, "printf 'hello\\nworld'; exit 3")
        run(s) { status != nil }
        #expect(s.screen.lines[0] == "hello")
        #expect(s.screen.lines[1] == "world", "the tty turned the newline into CR LF")
        let raw = try #require(status)
        #expect((raw >> 8) & 0xFF == 3, "its exit status")
        #expect(!s.isRunning)
    }

    @Test func theProgramIsToldWhatItTalksTo() throws {
        let s = TerminalSession(rows: 3, columns: 40)
        try start(s, "echo $TERM $COLORTERM; tty")
        run(s) { s.screen.lines[1].hasPrefix("/dev/") }
        #expect(s.screen.lines[0] == "xterm-256color truecolor")
        #expect(s.ttyName.hasPrefix("/dev/"))
    }

    @Test func keysAndPastesReachTheProgram() throws {
        let s = TerminalSession(rows: 8, columns: 20)
        try s.start(command: ["/bin/cat"])
        s.send(Array("ab\r".utf8))
        run(s) { s.screen.lines[1] == "ab" }
        #expect(s.screen.lines[0] == "ab", "the tty's echo")
        #expect(s.screen.lines[1] == "ab", "and cat's answer")
        s.send(Paste.bytes("x\n", bracketed: false))
        run(s) { s.screen.lines[3] == "x" }
        #expect(s.screen.lines[2...3].joined(separator: "|") == "x|x", "a pasted newline is a Return: echo, then cat's answer")
        s.send([0x04, 0x04])                                         // end of file, twice: cat ends
        run(s) { !s.isRunning }
        #expect(!s.isRunning)
    }

    /// A program that asks where the cursor is (as readline's width probes
    /// and `vi` do) gets an answer without the user doing anything.
    @Test func theTerminalAnswersAProgramsQuestions() throws {
        let s = TerminalSession(rows: 3, columns: 30)
        try start(s, "stty raw -echo; printf '\\033[6n'; dd bs=1 count=6 2>/dev/null | tr '\\033' E; echo")
        run(s) { s.screen.lines.contains { $0.contains("[1;1R") } }
        #expect(s.screen.lines.contains("E[1;1R"))
    }

    @Test func aNewSizeReachesTheProgram() throws {
        let s = TerminalSession(rows: 5, columns: 20)
        try start(s, "read x; stty size")
        s.resize(rows: 10, columns: 40)
        s.send(Array("\r".utf8))
        run(s) { s.screen.lines.contains("10 40") }
        #expect(s.screen.lines.contains("10 40"))
        #expect(s.screen.rows == 10 && s.screen.cols == 40)
    }

    @Test func aCommandThatIsNotThereIsAnError() {
        let s = TerminalSession()
        #expect(throws: (any Error).self) { try s.start(command: ["/no/such/program"]) }
        #expect(!s.isRunning)
    }

    @Test func closingAKillsAProgramThatIsStillRunning() throws {
        let s = TerminalSession()
        try s.start(command: ["/bin/cat"])
        #expect(s.isRunning)
        s.close()
        #expect(!s.isRunning)
        s.send(Array("x".utf8))                                      // nothing to send to: not an error
    }
}
