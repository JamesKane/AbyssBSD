// SPDX-License-Identifier: BSD-2-Clause
//
// Terminal (PHASE5 T5): a shell in a window. Everything it does is in
// TerminalCore, which its tests run.

import AppKit
import TerminalCore

let delegate = TerminalAppDelegate()
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
