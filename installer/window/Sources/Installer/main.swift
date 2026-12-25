// SPDX-License-Identifier: BSD-2-Clause
//
// Installer (docs/system/installer.md §4.6): Jaguar's Installer for AbyssBSD, in the
// live session. Everything it does is in InstallerCore, which its tests run;
// what it installs, abyss-install does.

import AppKit
import InstallerCore

let delegate = InstallerAppDelegate()
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
