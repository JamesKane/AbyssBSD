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
