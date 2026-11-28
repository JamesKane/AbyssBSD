// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import OtoText

@Test func packageNameIsSet() {
    #expect(OtoTextInfo.package == "otorongo-text")
}
