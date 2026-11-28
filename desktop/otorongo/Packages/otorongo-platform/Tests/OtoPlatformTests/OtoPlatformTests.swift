// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import OtoPlatform

@Test func packageNameIsSet() {
    #expect(OtoPlatformInfo.package == "otorongo-platform")
}
