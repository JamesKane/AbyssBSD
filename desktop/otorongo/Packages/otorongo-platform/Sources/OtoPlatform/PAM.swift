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
    ///
    /// For the service `otorongo` and no explicit `library`, the privileged authentication helper is asked when its
    /// socket is there (`OTO_AUTH_SOCKET`, else `/var/run/otorongo/auth.sock`): the session user cannot read the
    /// password database, root's helper can (docs/AUTH-HELPER.md). With no helper, PAM runs in this process.
    public static func authenticate(service: String = "login", user: String, password: String,
                                    library: String? = nil,
                                    environment: [String: String] = ProcessInfo.processInfo.environment) -> Result {
        if library == nil, service == AuthWire.service {
            let path = AuthHelperClient.socketPath(environment: environment)
            if AuthHelperClient.isPresent(at: path) {
                switch AuthHelperClient.authenticate(path: path, user: user, password: password) {
                case .answered(.accepted, _): return .accepted
                case .answered(.denied, _): return .rejected
                case .answered(.error, let why): return .unavailable(why.isEmpty ? "the helper failed" : why)
                case .failed(let why): return .unavailable(why)
                case .noHelper: break   // a stale socket file: PAM in this process
                }
            }
        }
        return authenticateHere(service: service, user: user, password: password, library: library)
    }

    /// PAM in this process (what root, and a system with no helper, uses; the helper itself calls it).
    public static func authenticateHere(service: String, user: String, password: String,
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
