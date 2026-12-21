// SPDX-License-Identifier: BSD-2-Clause
//
// The login window as a program's window: it owns the model, asks the
// authenticator off the main thread (PAM refuses slowly on purpose), shakes
// the panel on a refusal and reports what the person chose through `finish`.

@_spi(Otorongo) import AppKit
import Foundation

@_spi(Otorongo) import OtoPlatform

/// PAM, as the login window's authenticator.
public struct PAMAuthenticator: Authenticator {
    public var service: String
    public init(service: String? = nil) { self.service = service ?? PAM.defaultService() }
    public func authenticate(user: String, password: String) -> AuthResult {
        switch PAM.authenticate(service: service, user: user, password: password) {
        case .accepted: .accepted
        case .rejected: .rejected
        case .unavailable(let why): .unavailable(why)
        }
    }
}

/// For development sessions only (`oto-greeter --fake-auth NAME:PASSWORD`): one account, one password.
public struct FakeAuthenticator: Authenticator {
    public var name: String, password: String
    public init(name: String, password: String) { self.name = name; self.password = password }
    public func authenticate(user: String, password given: String) -> AuthResult {
        user == name && given == password ? .accepted : .rejected
    }
}

/// The login panel's window: no title bar, yet key, as a login window is, so that it takes the pointer as well as the
/// keyboard. A borderless window cannot become key, and a click in a window that is not key only activates it.
@MainActor
final class GreeterWindow: NSWindow {
    override var canBecomeKey: Bool { true }
}

@MainActor
public final class GreeterController {
    public let window: NSWindow
    public let panel: GreeterPanelView
    public private(set) var model: GreeterModel
    public let authenticator: any Authenticator
    /// Called once, with what was chosen: a person to start a session for, Restart or Shut Down.
    public var finish: (GreeterAction) -> Void = { _ in }

    public init(model: GreeterModel, authenticator: any Authenticator) {
        self.model = model
        self.authenticator = authenticator
        panel = GreeterPanelView(model: model)
        window = GreeterWindow(contentRect: panel.frame, styleMask: [], backing: .buffered, defer: false)
        window.title = "Login"
        window.contentView = panel
        window.isReleasedWhenClosed = false
        panel.onAction = { [weak self] a in self?.finish(a) }
        panel.onChange = { [weak self] m in self?.model = m }
        panel.onLogIn = { [weak self] pw in self?.logIn(pw) }
    }

    public func show() { window.makeKeyAndOrderFront(nil); window.makeFirstResponder(panel) }

    /// For a still (the reference checks): show this model as it is.
    public func set(model m: GreeterModel) { model = m; refresh() }

    private func refresh() {
        panel.set(model: model)
        window.setContentSize(panel.frame.size)
    }

    public func logIn(_ password: String) {
        guard case .password(let user) = model.screen, !password.isEmpty else { return }
        var m = model
        // The panel shows "Logging In..." while PAM thinks; the answer comes back on the main thread.
        m.beginLogin()
        model = m
        refresh()
        let auth = authenticator
        let name = user.name
        DispatchQueue.global().async { [weak self] in
            let result = auth.authenticate(user: name, password: password)
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.answer(result, for: user) }
            }
        }
    }

    func answer(_ result: AuthResult, for user: GreeterUser) {
        var m = model
        let action = m.finishLogin(result, user: user)
        model = m
        refresh()
        if action != .none { finish(action) }
    }
}
