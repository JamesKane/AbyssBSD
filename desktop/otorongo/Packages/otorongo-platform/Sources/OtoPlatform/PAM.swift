// SPDX-License-Identifier: BSD-2-Clause
//
// Checking a password through PAM (PHASE6 S3), for the login window. The C
// beneath opens libpam when asked (oto_pam.c), so a system without it answers
// `unavailable` and nothing else changes.

internal import COtoPlatform
import Foundation

@_spi(Otorongo)
public enum PAM {
    public enum Result: Equatable, Sendable {
        case accepted
        case rejected
        case unavailable(String)
    }

    /// The PAM service the login window and the lock screen ask: `otorongo` (the file the ports install in
    /// `PREFIX/etc/pam.d`) when one of `directories` has it, else `login`, so a machine without the port's file
    /// still works. `OTO_PAM_SERVICE` names one outright.
    public static func defaultService(environment: [String: String] = ProcessInfo.processInfo.environment,
                                      directories: [String] = ["/etc/pam.d", "/usr/local/etc/pam.d"]) -> String {
        if let named = environment["OTO_PAM_SERVICE"], !named.isEmpty, !named.contains("/") { return named }
        for dir in directories where FileManager.default.fileExists(atPath: dir + "/otorongo") { return "otorongo" }
        return "login"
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
