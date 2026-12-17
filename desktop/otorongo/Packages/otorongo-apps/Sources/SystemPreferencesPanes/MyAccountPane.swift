// SPDX-License-Identifier: BSD-2-Clause
//
// My Account (PHASE6 S2), composed: the gallery has no picture of it
// (`refcheck/sysprefs-myaccount-composed.md`). It shows who is logged in (the
// name, the short name, the picture) and has the entry for changing the
// password. **Changing the password is not built**: the button says so, no
// password is read, kept or sent anywhere, and nothing is changed.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
#if canImport(Glibc)
import Glibc
#endif

/// A user as the account database knows it.
public struct AccountInfo: Equatable, Sendable {
    public var shortName: String
    public var fullName: String
    public var uid: UInt32
    public var home: String
    public var shell: String
    public var isAdministrator: Bool

    public init(shortName: String, fullName: String, uid: UInt32, home: String, shell: String, isAdministrator: Bool) {
        self.shortName = shortName; self.fullName = fullName; self.uid = uid
        self.home = home; self.shell = shell; self.isAdministrator = isAdministrator
    }

    /// The name the GECOS field starts with (the field is `name,office,phone,...`), else the short name.
    public static func fullName(gecos: [UInt8], shortName: String) -> String {
        let first = gecos.split(separator: UInt8(ascii: ","), maxSplits: 1, omittingEmptySubsequences: false).first ?? []
        let name = String(decoding: first, as: UTF8.self).trimmingCharacters(in: .whitespaces)
        return name.isEmpty ? shortName : name
    }
}

/// Where the accounts come from; a test supplies its own.
public protocol UserDirectory {
    func currentUser() -> AccountInfo?
}

/// The system's account database: the calling user, by the user ID.
public struct SystemUserDirectory: UserDirectory {
    public init() {}

    public func currentUser() -> AccountInfo? {
        guard let pw = unsafe getpwuid(getuid()) else { return nil }
        func bytes(_ p: UnsafeMutablePointer<CChar>?) -> [UInt8] {
            guard let p = unsafe p else { return [] }
            return unsafe Array(UnsafeBufferPointer(start: UnsafeRawPointer(p).assumingMemoryBound(to: UInt8.self), count: strlen(p)))
        }
        let short = String(decoding: unsafe bytes(pw.pointee.pw_name), as: UTF8.self)
        let full = AccountInfo.fullName(gecos: unsafe bytes(pw.pointee.pw_gecos), shortName: short)
        var admin = unsafe pw.pointee.pw_gid == 0
        if let g = unsafe getgrnam("wheel") {
            if unsafe pw.pointee.pw_gid == g.pointee.gr_gid { admin = true }
            var i = 0
            while let m = unsafe g.pointee.gr_mem?[i] {
                if unsafe bytes(m) == Array(short.utf8) { admin = true }
                i += 1
            }
        }
        return unsafe AccountInfo(shortName: short, fullName: full, uid: UInt32(pw.pointee.pw_uid),
                           home: String(decoding: unsafe bytes(pw.pointee.pw_dir), as: UTF8.self),
                           shell: String(decoding: unsafe bytes(pw.pointee.pw_shell), as: UTF8.self),
                           isAdministrator: admin)
    }
}

public struct MyAccountModel: Equatable {
    public static let passwordNotBuilt = "Changing the password is not built yet. Nothing was changed."
    public var user: AccountInfo?
    /// What the pane says about the password button, once it was pressed.
    public var passwordMessage = ""

    public init(user: AccountInfo?) { self.user = user }

    /// The button was pressed: say it is not built. Never takes a password.
    public mutating func changePasswordPressed() { passwordMessage = Self.passwordNotBuilt }

    public var displayName: String { user?.fullName ?? "Unknown user" }
    public var shortNameText: String { user?.shortName ?? "" }
}

@MainActor
@Responder
public final class MyAccountPane: NSPreferencePane {
    public static let height: CGFloat = 300
    public private(set) var model: MyAccountModel
    private var message: NSTextField?
    private(set) var passwordButton: NSButton?
    private(set) var nameField: NSTextField?

    public init(directory: UserDirectory = SystemUserDirectory()) {
        model = MyAccountModel(user: directory.currentUser())
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        let picture = NSImageView(frame: .zero)
        picture.image = NSImage(themeIcon: "icon.myAccount", size: NSSize(width: 48, height: 48))
        c.place(picture, [48, 40, 48, 48])
        c.label("Name:", [110, 45, 100, 16], alignment: .right)
        nameField = PanePieces.field(c, model.displayName, [218, 42, 260, 22], editable: false)
        c.label("Short Name:", [110, 77, 100, 16], alignment: .right)
        PanePieces.field(c, model.shortNameText, [218, 74, 260, 22], editable: false)
        c.separator([26, 120, 543, 1])
        c.label("Password:", [110, 143, 100, 16], alignment: .right)
        passwordButton = PanePieces.button(c, "Change Password\u{2026}", [216, 139, 160, 23], target: self, action: "changePassword:")
        message = c.label("", [216, 172, 340, 14], size: 11)
        PanePieces.note(c, ["The picture and the name are shown from the account database.",
                            "Changing them is not built."], x: 26, y: 250, width: 543)
        return c
    }

    @IBAction public func changePassword(_ sender: Any?) {
        model.changePasswordPressed()
        message?.stringValue = model.passwordMessage
    }

    /// For tests: the line under the button.
    public var passwordMessageText: String { message?.stringValue ?? "" }
}
