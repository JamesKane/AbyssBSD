// SPDX-License-Identifier: BSD-2-Clause
//
// oto-lock (PHASE6 S3): lock the screen. It needs the WindowServer's
// privileged connection (`ext-session-lock`), so loginwindow starts it as a
// shell service, or a test points WAYLAND_DISPLAY at the privileged socket.
// It locks, covers every output, asks for the password of the person whose
// session it is (PAM), and unlocks when it is right. Killed while locked, the
// session stays locked: that is the protocol's point.
//
//   oto-lock [--fake-auth PASSWORD]      (development: replaces PAM)
//
// With OTO_LOCK_TRACE=1 it writes `locked`, `refused`, `unlocked` to standard output.

@_spi(Otorongo) import AppKit
import WaylandClient
import Foundation
import LockCore
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

func fail(_ why: String) -> Never {
    FileHandle.standardError.write(Data("oto-lock: \(why)\n".utf8))
    exit(1)
}

let tracing = ProcessInfo.processInfo.environment["OTO_LOCK_TRACE"] == "1"
func trace(_ s: String) { if tracing { FileHandle.standardOutput.write(Data((s + "\n").utf8)) } }

var chosenFake: String?
var args = CommandLine.arguments.dropFirst()[...]
while let a = args.popFirst() {
    if a == "--fake-auth", let v = args.popFirst() { chosenFake = v } else { fail("unknown argument \(a)") }
}

/// Everything here runs on the main thread (the Wayland connection is read by AppKit's loop; the password
/// check's answer is hopped back with `DispatchQueue.main`); the compiler cannot see that.
final class Locker: SessionLockDelegate, LockWindowDelegate, @unchecked Sendable {
    var model = LockModel()
    let fakePassword: String?
    init(fakePassword: String?) { self.fakePassword = fakePassword }
    let userName = Platform.userName(UInt32(getuid()))
    var lock: SessionLock?
    var windows: [LockWindow] = []

    func lockEngaged(_ lock: SessionLock) {
        trace("locked")
        windows = lock.coverOutputs(delegate: self)
    }
    func lockFinished(_ lock: SessionLock) { fail("the compositor refused the lock (is the session already locked?)") }

    func lockWindowConfigured(_ window: LockWindow) {}
    func render(_ window: LockWindow, into buffer: PixelBuffer) {
        guard let c = unsafe CGContext(data: buffer.data, width: Int(buffer.width), height: Int(buffer.height),
                                bitsPerComponent: 8, bytesPerRow: Int(buffer.stride),
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue) else { return }
        let s = buffer.scale
        c.scaleBy(x: s, y: s)
        LockPainter.draw(model, userName: userName, in: c, size: CGSize(width: Double(window.size.width), height: Double(window.size.height)))
    }

    func keyEvent(_ window: LockWindow, _ event: KeyEvent) {
        guard event.pressed else { return }
        switch event.keysym {
        case 0xff0d, 0xff8d:                                   // Return, keypad Enter
            if let password = model.submit() { check(password) }
        case 0xff08: model.backspace()
        case 0xff1b: model.clear()
        default:
            if event.modifiers.isDisjoint(with: [.control]) { model.type(event.text) }
        }
        redraw()
    }

    func redraw() { for w in windows { w.setNeedsDisplay() } }

    func check(_ password: String) {
        let name = userName, fake = fakePassword
        DispatchQueue.global().async {
            let answer: LockModel.Answer
            if let fake { answer = password == fake ? .accepted : .rejected } else {
                switch PAM.authenticate(service: PAM.defaultService(), user: name, password: password) {
                case .accepted: answer = .accepted
                case .rejected: answer = .rejected
                case .unavailable(let why): answer = .unavailable(why)
                }
            }
            DispatchQueue.main.async { self.answered(answer) }
        }
    }

    func answered(_ a: LockModel.Answer) {
        model.answered(a)
        switch model.state {
        case .unlocked:
            lock?.unlock()
            trace("unlocked")
            exit(0)
        case .refused: trace("refused")
        default: break
        }
        redraw()
    }
}

@MainActor func run() -> Never {
    let app = NSApplication.shared
    guard let provider = app._backend as? WaylandBackendProvider else { fail("no Wayland compositor answered") }
    provider.display.onDisconnect = { exit(0) }
    guard provider.display.hasSessionLock else { fail("no ext_session_lock_manager_v1: not the privileged connection") }
    let locker = Locker(fakePassword: chosenFake)
    guard let lock = SessionLock(display: provider.display, delegate: locker) else { fail("could not ask for the lock") }
    locker.lock = lock
    withExtendedLifetime((locker, lock)) { app.run() }
    exit(0)
}

MainActor.assumeIsolated { run() }
