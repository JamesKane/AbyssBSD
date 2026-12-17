// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock's preference for how a window goes to the Dock reaches the
// WindowServer over `otorongo_shell_v1.set_minimize_effect` (PHASE6 S2, Dock
// pane): the environment's setting holds until a shell says otherwise.

import Testing
import CWaylandTestClient
@testable import WindowServerCore

extension Wlroots {
@Suite struct MinimiseEffectChoiceTests {
    @Test func theShellsChoiceReplacesTheEnvironmentsAndAnUnknownOneIsIgnored() throws {
        let h = try Harness(privileged: true)
        let shell = try h.connectPrivileged()
        #expect(tc_shell_bind(shell, tc_global_name(shell, "otorongo_shell_v1")))
        h.compositor.effectSettings = EffectSettings(reduce: false, style: .scale)
        let c = h.compositor
        tc_shell_set_minimize_effect(shell, 1)
        #expect(h.spin { c.effectSettings.style == .genie })
        tc_shell_set_minimize_effect(shell, 7)
        h.spin(frames: 3)
        #expect(c.effectSettings.style == .genie)
        tc_shell_set_minimize_effect(shell, 0)
        #expect(h.spin { c.effectSettings.style == .scale })
        // Only the style: the reduce flag is the environment's.
        #expect(!c.effectSettings.reduce)
    }
}
}
