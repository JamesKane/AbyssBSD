// SPDX-License-Identifier: BSD-2-Clause
//
// Damage-limited drawing (P2.13): a frame redrawn only inside the scene's
// damage, over the previous frame, is pixel for pixel the frame drawn whole.

import Testing
import CWlroots
@testable import WindowServerCore

extension Wlroots {
@Suite struct DamageTests {
    /// Frame 1 drawn whole into a buffer, then frame 2 drawn into the same
    /// buffer clipped to the damage, must equal frame 2 drawn whole into a
    /// fresh buffer. Covers a move, a fill colour change, a texture set back
    /// to the same pointer (only its generation says it changed), a node that
    /// disappears and one that appears.
    @Test func aDamagedRedrawEqualsAWholeOne() throws {
        let session = try WlrootsSession(headlessOutputs: 1, width: 96, height: 64, refreshMilliHz: 60_000)
        let o = session.outputs[0]
        let s = SurfaceScene(display: DisplayBox(name: "t", x: 0, y: 0, width: 96, height: 64),
                             capacity: 16, nodeCapacity: 16)
        let red = try texture(session, argb: 0xFFFF_0000), green = try texture(session, argb: 0xFF00_FF00)
        defer { wlr_texture_destroy(red); wlr_texture_destroy(green) }
        let a = try #require(s.add(.texture(red), band: .windows, x: 4, y: 4, width: 20, height: 20))
        let b = try #require(s.add(.fill(wlr_render_color(r: 0, g: 0, b: 1, a: 1)), band: .windows,
                                   x: 30, y: 10, width: 16, height: 16))
        let c = try #require(s.add(.texture(green), band: .top, x: 60, y: 30, width: 10, height: 10))

        var sc: UnsafeMutablePointer<wlr_swapchain>? = nil
        #expect(wlr_output_configure_primary_swapchain(o, nil, &sc))
        let swapchain = try #require(sc)
        defer { wlr_swapchain_destroy(swapchain) }
        let reused = try #require(wlr_swapchain_acquire(swapchain))
        defer { wlr_buffer_unlock(reused) }
        let fresh = try #require(wlr_swapchain_acquire(swapchain))
        defer { wlr_buffer_unlock(fresh) }

        let bg = wlr_render_color(r: 0.3, g: 0.4, b: 0.6, a: 1)
        _ = s.latchAndComposite(now: 0, target: 0)
        try draw(s, session, into: reused, background: bg, clip: nil)

        s.move(a, x: 8, y: 6)
        s.set(b, .fill(wlr_render_color(r: 1, g: 1, b: 0, a: 1)))
        s.set(c, .texture(green))               // same pointer, new content as far as anyone knows
        s.setVisible(c, false)
        _ = try #require(s.add(.fill(wlr_render_color(r: 1, g: 0, b: 1, a: 1)), band: .top,
                               x: 70, y: 40, width: 12, height: 12))
        let stats = s.latchAndComposite(now: 0, target: 0)
        #expect(!stats.unchanged && !s.damageWhole)
        #expect(pixman_region32_not_empty(UnsafeMutablePointer(mutating: s.damage)) != 0)
        try draw(s, session, into: reused, background: bg, clip: s.damage)
        try draw(s, session, into: fresh, background: bg, clip: nil)
        #expect(try pixels(reused) == pixels(fresh))

        // And the damage was not the whole screen.
        let extents = pixman_region32_extents(UnsafeMutablePointer(mutating: s.damage)).pointee
        #expect(Int(extents.x2 - extents.x1) * Int(extents.y2 - extents.y1) < 96 * 64)
    }

    @Test func nothingChangedMeansNoDamageAndAMoveDamagesBothPlaces() throws {
        let s = SurfaceScene(display: DisplayBox(name: "t", x: 0, y: 0, width: 100, height: 100),
                             capacity: 8, nodeCapacity: 8)
        let n = try #require(s.add(.fill(wlr_render_color(r: 1, g: 0, b: 0, a: 1)), band: .windows,
                                   x: 10, y: 10, width: 5, height: 5))
        _ = s.latchAndComposite(now: 0, target: 0)
        #expect(s.damageWhole, "the first frame is whole")
        s.move(n, x: 50, y: 50)
        _ = s.latchAndComposite(now: 0, target: 0)
        #expect(!s.damageWhole)
        #expect(pixman_region32_contains_point(UnsafeMutablePointer(mutating: s.damage), 12, 12, nil) != 0, "where it was")
        #expect(pixman_region32_contains_point(UnsafeMutablePointer(mutating: s.damage), 52, 52, nil) != 0, "where it is")
        #expect(pixman_region32_contains_point(UnsafeMutablePointer(mutating: s.damage), 30, 30, nil) == 0, "nothing between")
        s.invalidate()
        _ = s.latchAndComposite(now: 0, target: 0)
        #expect(s.damageWhole)
    }

    private func texture(_ session: WlrootsSession, argb: UInt32) throws -> UnsafeMutablePointer<wlr_texture> {
        try #require(session.solidTexture(width: 4, height: 4, argb: argb))
    }

    private func draw(_ s: SurfaceScene, _ session: WlrootsSession, into buffer: UnsafeMutablePointer<wlr_buffer>,
                      background: wlr_render_color, clip: UnsafePointer<pixman_region32_t>?) throws {
        let pass = try #require(wlr_renderer_begin_buffer_pass(session.renderer, buffer, nil))
        s.render(into: pass, background: background, clip: clip)
        #expect(wlr_render_pass_submit(pass))
    }

    private func pixels(_ buffer: UnsafeMutablePointer<wlr_buffer>) throws -> [UInt8] {
        var data: UnsafeMutableRawPointer?
        var fmt: UInt32 = 0
        var stride = 0
        #expect(wlr_buffer_begin_data_ptr_access(buffer, UInt32(WLR_BUFFER_DATA_PTR_ACCESS_READ.rawValue),
                                                 &data, &fmt, &stride))
        defer { wlr_buffer_end_data_ptr_access(buffer) }
        let base = try #require(data)
        let h = Int(buffer.pointee.height), w = Int(buffer.pointee.width)
        var out: [UInt8] = []
        out.reserveCapacity(w * h * 4)
        for row in 0..<h {
            out += UnsafeRawBufferPointer(start: base + row * stride, count: w * 4)
        }
        return out
    }
}
}
