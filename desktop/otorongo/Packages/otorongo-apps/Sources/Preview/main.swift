// SPDX-License-Identifier: BSD-2-Clause
//
// Preview (PHASE5 T7): Jaguar's picture viewer, for PNG, JPEG, GIF and TIFF
// (PDF is left for later: P5.0c). Everything it does is in PreviewCore.

import AppKit
import PreviewCore

let delegate = PreviewAppDelegate()
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
