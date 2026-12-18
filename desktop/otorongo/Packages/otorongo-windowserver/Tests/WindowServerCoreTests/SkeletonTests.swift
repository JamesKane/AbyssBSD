// SPDX-License-Identifier: BSD-2-Clause

import Testing
import CWlroots
@_spi(Otorongo) import WindowServerCore

@Suite struct SkeletonTests {
    @Test func builtAgainstWlroots020() {
        #expect(WindowServer.wlrootsVersion.hasPrefix("0.20."))
    }

    /// The link works end to end: a display and a headless backend come up
    /// and go away again.
    @Test func aHeadlessBackendComesUp() throws {
        tw_log_silence()
        let display = try #require(wl_display_create())
        defer { wl_display_destroy(display) }
        let backend = try #require(wlr_headless_backend_create(wl_display_get_event_loop(display)))
        wlr_backend_destroy(backend)
    }
}

@Suite struct CaptureTests {
    @Test func aCaptureEncodesAsPNG() throws {
        let rgb: [UInt8] = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]
        let data = try #require(Capture.png(width: 2, height: 2, rgb: rgb))
        #expect(Array(data.prefix(8)) == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
        #expect(Capture.png(width: 2, height: 2, rgb: [1, 2, 3]) == nil)
    }
}
