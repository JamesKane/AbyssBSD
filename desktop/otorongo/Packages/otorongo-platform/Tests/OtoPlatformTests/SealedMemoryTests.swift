// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable @_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@Suite struct SealedMemoryTests {
    let bytes = (0..<70_000).map { UInt8(truncatingIfNeeded: $0) }

    @Test func sealedBytesAreReadBackAndCannotChange() throws {
        let object = try SealedMemory.make(bytes, name: "test")
        #expect(try SealedMemory.read(object.raw, length: bytes.count) == bytes)
        var one: UInt8 = 9
        #expect(pwrite(object.raw, &one, 1, 0) == -1)
        #expect(ftruncate(object.raw, 1) == -1)
        #expect(ftruncate(object.raw, off_t(bytes.count + 1)) == -1)
    }

    @Test func anythingNotSealedIsRefused() throws {
        let open = try SealedMemory.unsealed(bytes, name: "test")
        #expect(throws: SystemError.self) { try SealedMemory.read(open.raw, length: bytes.count) }
        // An ordinary file: Linux answers F_GET_SEALS for one on tmpfs,
        // FreeBSD fails it. Refused either way.
        var path = Array("\(scratchBase)/oto-seal-XXXXXX".utf8CString)
        let file = OwnedFD(path.withUnsafeMutableBufferPointer { mkstemp($0.baseAddress!) })
        _ = path.withUnsafeBufferPointer { unlink($0.baseAddress!) }
        #expect(file.raw >= 0 && ftruncate(file.raw, 8) == 0)
        #expect(throws: SystemError.self) { try SealedMemory.read(file.raw, length: 8) }
        var ends: [Int32] = [-1, -1]
        #expect(pipe(&ends) == 0)
        defer { close(ends[0]); close(ends[1]) }
        #expect(throws: SystemError.self) { try SealedMemory.read(ends[0], length: 8) }
    }

    @Test func theLengthMustBeTheObjects() throws {
        let object = try SealedMemory.make([1, 2, 3], name: "test")
        #expect(throws: SystemError.self) { try SealedMemory.read(object.raw, length: 4) }
        #expect(throws: SystemError.self) { try SealedMemory.read(object.raw, length: 2) }
    }
}
