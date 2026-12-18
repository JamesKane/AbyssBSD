// SPDX-License-Identifier: BSD-2-Clause
//
// Posts one change of Dock preferences through notifyd, as the Dock pane does after it saves
// (`DockSettings.changedNotification`, the whole choice as the object): for the smoke runs, which have no
// one to click in System Preferences.
//
//   oto-dockpost 'tilesize=48;orientation=left;mineffect=scale'

import Foundation
@_spi(Otorongo) import AppKit
import DockCore

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write(Data("usage: oto-dockpost 'key=value;key=value'\n".utf8))
    exit(2)
}
_ = NSApplication.shared
DistributedNotificationCenter.default().post(name: DockSettings.changedNotification, object: CommandLine.arguments[1])
