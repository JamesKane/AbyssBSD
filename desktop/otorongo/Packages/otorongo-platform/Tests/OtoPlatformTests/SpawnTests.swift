// SPDX-License-Identifier: BSD-2-Clause
//
// Spawn tests, imported from ADE (e329b0c2^, Tests/SpawnTests): a detached
// program really runs, in its own session, and leaves nothing to reap; run()
// collects output without deadlocking.
//
// What these cannot show is the point of the design: that a child allocates
// nothing between fork and execve. That is a race, not a result, so it is
// argued in COtoPlatform/oto_spawn.c rather than tested here.

import XCTest
import Foundation
@testable @_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

final class SpawnTests: XCTestCase {

    private var dir = ""

    override func setUp() {
        var template = Array("\(scratchBase)/oto-spawn-XXXXXX".utf8CString)
        dir = template.withUnsafeMutableBufferPointer { String(cString: mkdtemp($0.baseAddress!)) }
    }

    override func tearDown() {
        for f in ["out", "notexec"] { unlink(dir + "/" + f) }
        rmdir(dir + "/adir")
        rmdir(dir)
    }

    private func read(_ path: String, within seconds: Double) -> String? {
        let deadline = Date().addingTimeInterval(seconds)
        while Date() <= deadline {
            if let f = fopen(path, "r") {
                var buf = [CChar](repeating: 0, count: 256)
                let got = fgets(&buf, 256, f) != nil
                fclose(f)
                if got {
                    let s = String(cString: buf).trimmingCharacters(in: .newlines)
                    if !s.isEmpty { return s }
                }
            }
            usleep(5_000)
        }
        return nil
    }

    // MARK: - Resolving, in the parent

    func testABareNameIsFoundOnThePath() {
        XCTAssertEqual(Spawn.resolveExecutable("sh", path: "/nonexistent:/bin"), "/bin/sh")
        XCTAssertEqual(Spawn.resolveExecutable("sh", path: "/bin/"), "/bin/sh", "a trailing slash")
    }

    func testAPathIsTakenAsGivenOrRefused() {
        XCTAssertEqual(Spawn.resolveExecutable("/bin/sh"), "/bin/sh")
        XCTAssertNil(Spawn.resolveExecutable("/bin/no-such-program-here"))
        XCTAssertNil(Spawn.resolveExecutable(""))
        XCTAssertNil(Spawn.resolveExecutable("sh", path: "/nonexistent"))
    }

    /// The C spawners take only absolute paths, so a relative command or a
    /// relative `$PATH` entry is made absolute here.
    func testARelativeResultIsMadeAbsolute() {
        let viaRelativeDir = Spawn.resolveExecutable("sh", path: String(repeating: "../", count: 40) + "bin")
        XCTAssertEqual(viaRelativeDir?.hasPrefix("/"), true, viaRelativeDir ?? "nil")
        XCTAssertNoThrow(try Spawn.supervised(["sh", "-c", "exit 0"]).reap())
        let rel = String(repeating: "../", count: 40) + "bin/sh"
        XCTAssertEqual(Spawn.resolveExecutable(rel)?.hasPrefix("/"), true)
        XCTAssertNoThrow(try Spawn.supervised([rel, "-c", "exit 0"]).reap(), "a relative path reached the C spawner")
    }

    func testOnlyAnExecutableRegularFileCounts() {
        let plain = dir + "/notexec"
        let f = fopen(plain, "w")!; fputs("#!/bin/sh\n", f); fclose(f)
        chmod(plain, 0o644)
        XCTAssertNil(Spawn.resolveExecutable(plain), "not executable")
        mkdir(dir + "/adir", 0o755)
        XCTAssertNil(Spawn.resolveExecutable(dir + "/adir"), "a directory is executable, and not a program")
    }

    // MARK: - Running, detached

    /// It runs; it is a session leader of its own (`setsid`), not in ours;
    /// and nothing is left for us to reap — the middle child was waited for,
    /// and the grandchild belongs to init.
    func testADetachedProgramRunsInItsOwnSessionAndLeavesNothingToReap() {
        let out = dir + "/out"
        // $$ is the shell's pid; `ps -o sid=` its session. Both base tools on
        // FreeBSD and Linux alike.
        XCTAssertNoThrow(try Spawn.detached(["sh", "-c", "echo $$ $(ps -o sid= -p $$) > '\(out)'"]))
        guard let line = read(out, within: 0.5) else { return XCTFail("the program never ran") }
        let fields = line.split(separator: " ").compactMap { Int32($0) }
        XCTAssertEqual(fields.count, 2, "unexpected output: \(line)")
        guard fields.count == 2 else { return }
        XCTAssertEqual(fields[0], fields[1], "not a session leader: setsid did not happen")
        XCTAssertNotEqual(fields[1], getsid(0), "it is still in our session")

        var status: Int32 = 0
        errno = 0
        XCTAssertEqual(waitpid(-1, &status, WNOHANG), -1, "a child was left for us to reap")
        XCTAssertEqual(errno, ECHILD)
    }

    func testTheEnvironmentReachesADetachedProgram() {
        let out = dir + "/out"
        XCTAssertNoThrow(try Spawn.detached(["sh", "-c", "echo \"$OTO_SPAWN_T\" > '\(out)'"],
                                            environment: ["OTO_SPAWN_T": "given"]))
        XCTAssertEqual(read(out, within: 0.5), "given")
    }

    func testADetachedProgramsPidDirectoryAndWithheldVariables() throws {
        let out = dir + "/out"
        setenv("OTO_SPAWN_SECRET", "grant", 1)
        defer { unsetenv("OTO_SPAWN_SECRET") }
        let pid = try Spawn.detached(["sh", "-c", "echo $$ ${OTO_SPAWN_SECRET:-unset} $(pwd) > out"],
                                     removing: ["OTO_SPAWN_SECRET"], directory: dir)
        XCTAssertEqual(read(out, within: 0.5), "\(pid) unset \(dir)")
    }

    func testAnotherProcessesExecutableIsRead() throws {
        let pid = try Spawn.detached(["sleep", "1"])
        defer { kill(pid, SIGKILL) }
        XCTAssertTrue(Platform.executable(of: pid)?.hasSuffix("sleep") ?? false,
                      "\(Platform.executable(of: pid) ?? "nil")")
        XCTAssertNil(Platform.executable(of: 0x7FFF_FFF0))
        XCTAssertNil(Platform.executable(of: -1))
    }

    func testAFailedExecOrChangeOfDirectoryIsReported() throws {
        // Executable by its mode, and nothing the kernel can run.
        let bad = dir + "/bad"
        try Data([0x7F, 0x00, 0x01, 0x02]).write(to: URL(fileURLWithPath: bad))
        chmod(bad, 0o755)
        XCTAssertThrowsError(try Spawn.detached([bad])) {
            XCTAssertEqual(($0 as? SystemError)?.errno, ENOEXEC)
        }
        XCTAssertThrowsError(try Spawn.detached(["sh", "-c", ":"], directory: dir + "/nowhere")) {
            XCTAssertEqual(($0 as? SystemError)?.errno, ENOENT)
        }
        var status: Int32 = 0
        errno = 0
        XCTAssertEqual(waitpid(-1, &status, WNOHANG), -1, "a child was left for us to reap")
        XCTAssertEqual(errno, ECHILD)
    }

    func testAProgramThatCannotBeFoundIsNotForked() {
        XCTAssertThrowsError(try Spawn.detached(["no-such-program-anywhere-\(getpid())"])) {
            XCTAssertEqual(($0 as? SystemError)?.errno, ENOENT)
        }
        XCTAssertThrowsError(try Spawn.detached([]))
        var status: Int32 = 0
        errno = 0
        XCTAssertEqual(waitpid(-1, &status, WNOHANG), -1)
        XCTAssertEqual(errno, ECHILD, "a fork happened for a command that was never going to run")
    }

    // MARK: - Running, for the output (S.3)

    func testStdoutAndStderrAreKeptApartAndTheExitCodeIsReported() {
        let r = Spawn.run(["sh", "-c", "echo out; echo err >&2; exit 3"])
        XCTAssertEqual(r.stdoutText, "out\n")
        XCTAssertEqual(r.stderrText, "err\n", "stderr must never be parsed as data — so it is kept apart")
        XCTAssertEqual(r.exitCode, 3)
        XCTAssertEqual(r.code, 3)
        XCTAssertFalse(r.succeeded)
        XCTAssertNil(r.failure)
    }

    func testMergedOutputKeepsItsOrder() {
        let r = Spawn.run(["sh", "-c", "echo a; echo b >&2; echo c"], stderr: .merge)
        XCTAssertEqual(r.stdoutText, "a\nb\nc\n")
        XCTAssertTrue(r.stderr.isEmpty)
    }

    /// Without input a child reads /dev/null: `cat` must finish, not wait on
    /// whatever the caller's stdin is.
    func testWithoutInputStdinIsDevNull() {
        let r = Spawn.run(["cat"])
        XCTAssertTrue(r.succeeded)
        XCTAssertTrue(r.stdout.isEmpty)
    }

    /// **More than a pipe holds, both ways at once.** Writing all the input
    /// and then reading the output deadlocks here: cat blocks writing to a full
    /// stdout while we block writing to its full stdin. One poll loop does not.
    func testInputAndOutputLargerThanAPipeDoNotDeadlock() {
        let input = (0..<(1 << 20)).map { UInt8(truncatingIfNeeded: $0 &* 7) }
        let r = Spawn.run(["cat"], input: input, limit: 2 << 20)
        XCTAssertTrue(r.succeeded)
        XCTAssertEqual(r.stdout.count, input.count)
        XCTAssertEqual(r.stdout, input)
    }

    /// **A child that writes before it reads.** It fills stdout while we
    /// write its stdin. A blocking 16 KiB write after POLLOUT, which promises
    /// only PIPE_BUF bytes of room, waited for the rest while the child
    /// waited for us to read: both hung.
    func testAChildThatWritesBeforeItReadsDoesNotDeadlock() {
        // It reads one page, so stdin has a page of room (POLLOUT) but not
        // 16 KiB; then it writes more than its stdout pipe holds.
        let input = [UInt8](repeating: 7, count: 300_000)
        let r = Spawn.run(["sh", "-c", "head -c 4096 > /dev/null; head -c 300000 /dev/zero; cat > /dev/null"],
                          input: input)
        XCTAssertTrue(r.succeeded)
        XCTAssertEqual(r.stdout.count, 300_000)
    }

    /// The child's signals start at their defaults, unblocked, whatever the
    /// calling thread has blocked (P1.2's finding, for posix_spawn).
    func testABlockedSignalInTheCallerIsNotInherited() {
        var block = sigset_t(), old = sigset_t()
        sigemptyset(&block)
        sigaddset(&block, SIGTERM)
        pthread_sigmask(SIG_BLOCK, &block, &old)
        defer { pthread_sigmask(SIG_SETMASK, &old, nil) }
        let r = Spawn.run(["sh", "-c", "kill -TERM $$; echo survived"])
        XCTAssertEqual(r.signal, SIGTERM, "the child inherited a blocked SIGTERM: \(r.stdoutText)")
    }

    /// A failed waitpid is not a clean exit.
    func testALostStatusIsAFailureNotASuccess() {
        // Not our child: waitpid fails with ECHILD.
        guard case .failure(let e) = Spawn.waitForExit(getpid()) else { return XCTFail("waitpid succeeded") }
        XCTAssertEqual(e.errno, ECHILD)
        let r = Spawn.Result(rawStatus: nil, stdout: [], stderr: [], failure: .statusLost(e))
        XCTAssertFalse(r.succeeded)
        XCTAssertEqual(r.code, -1)
    }

    /// A NUL cannot be in a C string: refused, not cut short.
    func testANulInAnArgumentIsRefused() {
        let refused = CStringArray(["a\u{0}b"]) == nil
        XCTAssertTrue(refused)
        let r = Spawn.run(["echo", "a\u{0}b"])
        guard case .notStarted(let e)? = r.failure else { return XCTFail("ran: \(r)") }
        XCTAssertEqual(e.errno, EINVAL)
    }

    /// The environment is bytes: a variable that is not UTF-8 is passed on
    /// as it was.
    func testANonUTF8VariableIsPassedOnUnchanged() {
        let name = "OTO_RAW_\(getpid())"
        var value: [CChar] = [CChar(bitPattern: 0xFF), CChar(bitPattern: 0xFE), 0]
        setenv(name, &value, 1)
        defer { unsetenv(name) }
        let block = Spawn.environmentBlock()
        XCTAssertTrue(block.contains(Array("\(name)=".utf8) + [0xFF, 0xFE]))
        XCTAssertEqual(Spawn.environmentBlock(adding: [name: "x"]).filter { $0.starts(with: Array("\(name)=".utf8)) },
                       [Array("\(name)=x".utf8)])
    }

    /// **The fathom bug.** A child that fills stderr before writing stdout,
    /// read by a caller that drains stdout first, waits for ever on both sides.
    func testAFullStderrBeforeStdoutDoesNotDeadlock() {
        let r = Spawn.run(["sh", "-c", "head -c 1048576 /dev/zero >&2; echo done"],
                          limit: 2 << 20)
        XCTAssertTrue(r.succeeded)
        XCTAssertEqual(r.stderr.count, 1 << 20)
        XCTAssertEqual(r.stdoutText, "done\n")
    }

    /// **The installer's bug.** Past the limit the rest is read and dropped,
    /// so the program runs to its real end — not killed by SIGPIPE and
    /// reported as failing.
    func testPastTheLimitTheRestIsDrainedAndTheProgramFinishes() {
        // `head` itself, not under `sh -c`: a shell that carries on after its
        // child dies of SIGPIPE exits 0 and hides exactly what this is for —
        // the first version of this test did, and passed with the bug put back.
        let r = Spawn.run(["head", "-c", "3000000", "/dev/zero"], limit: 1000)
        XCTAssertEqual(r.stdout.count, 1000)
        XCTAssertEqual(r.exitCode, 0, "the program did not finish normally (signal \(r.signal ?? 0))")
    }

    /// A child that exits without reading its input: our write gets EPIPE,
    /// and the SIGPIPE it raises must not kill us. If it did, this test
    /// process would die here rather than fail.
    func testAChildThatIgnoresItsInputCannotKillTheCaller() {
        let r = Spawn.run(["true"], input: [UInt8](repeating: 65, count: 4 << 20))
        XCTAssertEqual(r.exitCode, 0)
    }

    func testASignalledProgramIsReportedAsSignalled() {
        let r = Spawn.run(["sh", "-c", "kill -TERM $$"])
        XCTAssertNil(r.exitCode)
        XCTAssertEqual(r.signal, SIGTERM)
        XCTAssertEqual(r.code, 128 + SIGTERM)
    }

    func testAProgramThatIsNotFoundSaysSo() {
        let r = Spawn.run(["no-such-program-anywhere-\(getpid())"])
        XCTAssertNil(r.rawStatus)
        XCTAssertEqual(r.code, 127, "the shell's number for not found")
        XCTAssertEqual(r.failure, .notFound("no-such-program-anywhere-\(getpid())"))
        var status: Int32 = 0
        errno = 0
        XCTAssertEqual(waitpid(-1, &status, WNOHANG), -1)
        XCTAssertEqual(errno, ECHILD, "a process was started for a command that does not exist")
    }

    func testTheEnvironmentIsAddedToOursNotInsteadOfIt() {
        let r = Spawn.run(["sh", "-c", "echo \"$OTO_SPAWN_T:${PATH:+path}\""],
                          environment: ["OTO_SPAWN_T": "given"])
        XCTAssertEqual(r.stdoutText, "given:path\n")
    }
}
