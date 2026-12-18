// SPDX-License-Identifier: BSD-2-Clause
//
// System Preferences (PHASE6 S1). Everything it does is in SystemPreferencesCore.

import AppKit
import SystemPreferencesCore
import SystemPreferencesPanes

let delegate = SystemPreferencesAppDelegate(registry: StandardPanes.registry())
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
