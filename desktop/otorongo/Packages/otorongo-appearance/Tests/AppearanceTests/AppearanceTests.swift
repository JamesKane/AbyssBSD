// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import Appearance

@Test func packageNameIsSet() {
    #expect(AppearanceInfo.package == "otorongo-appearance")
}
