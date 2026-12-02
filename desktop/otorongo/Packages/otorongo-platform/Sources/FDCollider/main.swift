// SPDX-License-Identifier: BSD-2-Clause
//
// A test helper for Spawn.supervised's descriptor passing (PHASE4 S1.1).
// The case that matters is a source sitting where another is about to be
// placed, and only a process that owns its descriptor numbers can set that
// up: in a test runner, other tests hold them. This one is single threaded
// and puts six pipes on 3...8 itself, then passes them highest first, so the
// child's 3 comes from our 8 and placing them one by one would overwrite
// sources not yet copied. Pipe `n` holds the line "fdN"; the child prints
// what it finds on 3...8.

@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

func fail(_ why: String) -> Never {
    _ = unsafe why.withCString { unsafe write(2, $0, strlen($0)) }
    exit(1)
}

let count: Int32 = 6                      // 3...8: sh reads single digits only
var readEnds: [Int32] = []
for n in 3..<(3 + count) {
    var ends: [Int32] = [-1, -1]
    guard unsafe pipe(&ends) == 0 else { fail("pipe") }
    let line = "fd\(n)\n"
    _ = unsafe line.withCString { unsafe write(ends[1], $0, strlen($0)) }
    close(ends[1])
    // Out of the way first, so no later dup2 lands on a pipe still needed.
    let high = fcntl(ends[0], F_DUPFD, 100)
    guard high >= 100 else { fail("dup high") }
    close(ends[0])
    readEnds.append(high)
}
for (i, high) in readEnds.enumerated() {
    guard dup2(high, 3 + Int32(i)) == 3 + Int32(i) else { fail("dup2") }
    close(high)
}
let passing = Array((3..<(3 + count)).reversed())
let script = (3..<(3 + count)).map { "read x <&\($0); echo $x" }.joined(separator: "; ")
do {
    let child = try Spawn.supervised(["sh", "-c", script], passing: passing)
    try child.reap()
} catch {
    fail("\(error)")
}
