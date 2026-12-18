// SPDX-License-Identifier: BSD-2-Clause
//
// Sealed anonymous memory: bytes handed to another process as a descriptor
// that nobody, the sender included, can change afterwards (oto_sealed.c).

internal import COtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum SealedMemory {
    /// `bytes` in a sealed memory object, close-on-exec.
    public static func make(_ bytes: [UInt8], name: String) throws(SystemError) -> OwnedFD {
        let object = try unsealed(bytes, name: name)
        guard oto_memory_seal(object.raw) == 0 else { throw SystemError.last("seal memory") }
        return object
    }

    /// The same before sealing: what `read` must refuse.
    package static func unsealed(_ bytes: [UInt8], name: String) throws(SystemError) -> OwnedFD {
        let raw = unsafe name.withCString { unsafe oto_memory_create($0) }
        guard raw >= 0 else { throw SystemError.last("memfd_create") }
        let object = OwnedFD(raw)
        var done = 0
        while done < bytes.count {
            let n = unsafe bytes.withUnsafeBytes { unsafe pwrite(raw, $0.baseAddress! + done, bytes.count - done, off_t(done)) }
            if n < 0 && errno == EINTR { continue }
            guard n > 0 else { throw SystemError.last("write memory") }
            done += n
        }
        return object
    }

    /// The `length` bytes of a peer's object. Anything not sealed is refused
    /// (a file, a pipe, memory that can still change), as is another size.
    /// With the seals checked, reading cannot wait on the peer.
    public static func read(_ fd: Int32, length: Int) throws(SystemError) -> [UInt8] {
        guard oto_memory_is_sealed(fd) == 1 else { throw SystemError("not sealed memory", errno: EPERM) }
        var st = stat()
        guard unsafe fstat(fd, &st) == 0 else { throw SystemError.last("fstat memory") }
        guard Int(st.st_size) == length else { throw SystemError("sealed memory is not of the stated length", errno: EINVAL) }
        var done = 0
        let bytes = unsafe [UInt8](unsafeUninitializedCapacity: length) { buffer, count in
            while done < length {
                let n = unsafe pread(fd, buffer.baseAddress! + done, length - done, off_t(done))
                if n < 0 && errno == EINTR { continue }
                if n <= 0 { break }
                done += n
            }
            count = done
        }
        guard bytes.count == length else { throw SystemError("short read of sealed memory", errno: EIO) }
        return bytes
    }
}
