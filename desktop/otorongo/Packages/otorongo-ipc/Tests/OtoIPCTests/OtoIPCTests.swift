// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import OtoIPC

@Test func packageNameIsSet() {
    #expect(OtoIPCInfo.package == "otorongo-ipc")
}
