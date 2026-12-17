// SPDX-License-Identifier: BSD-2-Clause
//
// Checking a password through PAM (PHASE6 S3), for the login window. The C
// beneath opens libpam when asked (oto_pam.c), so a system without it answers
// `unavailable` and nothing else changes.

internal import COtoPlatform

@_spi(Otorongo)
public enum PAM {
    public enum Result: Equatable, Sendable {
        case accepted
        case rejected
        case unavailable(String)
    }

    /// Whether `service` (a file in `/etc/pam.d`) lets `user` in with `password`. Blocks, and a refusal may take a
    /// second or two (PAM delays on purpose): never call it from a thread the interface runs on.
    public static func authenticate(service: String = "login", user: String, password: String,
                                    library: String? = nil) -> Result {
        var why = [CChar](repeating: 0, count: 128)
        let rc = unsafe why.withUnsafeMutableBufferPointer { buf in
            unsafe oto_pam_authenticate(library, service, user, password, buf.baseAddress, buf.count)
        }
        switch rc {
        case 0: return .accepted
        case 1: return .rejected
        default: return .unavailable(unsafe why.withUnsafeBufferPointer { unsafe String(cString: $0.baseAddress!) })
        }
    }
}
