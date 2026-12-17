// SPDX-License-Identifier: BSD-2-Clause
//
// How a service provider is called differs between the SDKs
// (samples/TWO-SDK.md, "Gaps"). Apple finds a method by the service's
// `NSMessage` through the Objective-C runtime, with the signature
//     - (void)message:(NSPasteboard *)pboard userData:(NSString *)userData error:(NSString **)error
// Swift on FreeBSD and Linux has no such runtime, so Otorongo asks the
// provider object once for every message (`NSServicesProviding`). Both end in
// AppDelegate.handle(message:text:).

import AppKit

#if os(macOS)
// The messages are named in Support/TextTools/Info.plist; each is an @objc method of this name.
extension AppDelegate {
    func installServicesProvider() {
        NSApp.servicesProvider = self
        NSUpdateDynamicServices()
    }

    private func answer(_ message: String, _ pboard: NSPasteboard, _ error: AutoreleasingUnsafeMutablePointer<NSString>) {
        do {
            if let out = try handle(message: message, text: pboard.string(forType: .string)) {
                _ = pboard.clearContents()
                _ = pboard.setString(out, forType: .string)
            }
        } catch let failure {
            // The runtime shows the person what is left in `error`.
            unsafe error.pointee = failure.description as NSString
        }
    }

    @objc func makeUppercase(_ pboard: NSPasteboard, userData: String, error: AutoreleasingUnsafeMutablePointer<NSString>) {
        unsafe answer("makeUppercase", pboard, error)
    }
    @objc func makeLowercase(_ pboard: NSPasteboard, userData: String, error: AutoreleasingUnsafeMutablePointer<NSString>) {
        unsafe answer("makeLowercase", pboard, error)
    }
    @objc func sortLines(_ pboard: NSPasteboard, userData: String, error: AutoreleasingUnsafeMutablePointer<NSString>) {
        unsafe answer("sortLines", pboard, error)
    }
    @objc func countWords(_ pboard: NSPasteboard, userData: String, error: AutoreleasingUnsafeMutablePointer<NSString>) {
        unsafe answer("countWords", pboard, error)
    }
}
#else
extension AppDelegate: NSServicesProviding {
    func installServicesProvider() { NSApp.servicesProvider = self }

    func performService(_ message: String, pasteboard: NSPasteboard, userData: String) throws {
        do {
            if let out = try handle(message: message, text: pasteboard.string(forType: .string)) {
                _ = pasteboard.clearContents()
                _ = pasteboard.setString(out, forType: .string)
            }
        } catch {
            throw NSServiceError(error.description)
        }
    }
}
#endif
