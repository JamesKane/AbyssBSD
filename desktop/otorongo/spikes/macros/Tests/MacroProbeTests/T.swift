// SPDX-License-Identifier: BSD-2-Clause
import XCTest
#if canImport(Testing)
import Testing
@Test func swiftTestingWorks() { #expect(1 + 1 == 2) }
#endif
final class XCT: XCTestCase { func testXCTest() { XCTAssertEqual(2, 1 + 1) } }
