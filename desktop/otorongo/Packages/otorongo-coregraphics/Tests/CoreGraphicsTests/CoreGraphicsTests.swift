// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import CoreGraphics

@Test func packageNameIsSet() {
    #expect(CoreGraphicsInfo.package == "otorongo-coregraphics")
}
