// SPDX-License-Identifier: BSD-2-Clause
//
// TextEdit (PHASE5 T4): Jaguar's text editor, for rich text (RTF) and plain
// text. Everything it does is in TextEditCore, which its tests run.

import AppKit
import TextEditCore

let delegate = TextEditAppDelegate()
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
