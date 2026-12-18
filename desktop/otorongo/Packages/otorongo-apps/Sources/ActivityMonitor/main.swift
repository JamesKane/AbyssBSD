// SPDX-License-Identifier: BSD-2-Clause
//
// Activity Monitor (PHASE5 T7): Jaguar's Process Listing. Everything it does
// is in ActivityMonitorCore, which its tests run.

import ActivityMonitorCore
import AppKit

let delegate = ActivityMonitorAppDelegate()
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
