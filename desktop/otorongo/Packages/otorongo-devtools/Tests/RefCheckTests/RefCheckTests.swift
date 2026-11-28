// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import RefCheckCore

@Test func packageNameIsSet() {
    #expect(RefCheckInfo.package == "otorongo-devtools")
}
