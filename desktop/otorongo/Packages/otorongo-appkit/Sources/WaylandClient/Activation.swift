// SPDX-License-Identifier: BSD-2-Clause
//
// xdg-activation: how a client raises one of its own windows. From ADE's
// `surface/Activation.swift` (381a0bc4), relicensed BSD-2-Clause by the
// owner.
//
// A client can't focus itself by fiat: it asks for a token tied to a real
// input serial, then hands it back with the surface to raise. The request
// object is retained across the round trip and released in `done`.

import Foundation
import CWaylandProtocols

@safe // owns its activation token, destroyed exactly once in finish()
final class ActivationRequest {
    unowned let display: Display
    let token: OpaquePointer
    let target: OpaquePointer

    init(display: Display, token: OpaquePointer, target: OpaquePointer) {
        self.display = display; unsafe self.token = unsafe token; unsafe self.target = unsafe target
    }

    func finish(_ string: UnsafePointer<CChar>?) {
        if let string = unsafe string, let activation = unsafe display.activation {
            unsafe xdg_activation_v1_activate(activation, string, target)
        }
        unsafe xdg_activation_token_v1_destroy(token)
        display.flush()
    }
}

extension Display {
    /// Ask the compositor to raise `surface`. False without xdg-activation.
    func activate(surface: OpaquePointer) -> Bool {
        guard let activation = unsafe activation, let token = unsafe xdg_activation_v1_get_activation_token(activation) else { return false }
        // Only a real one: a token naming a serial no input ever had is
        // refused.
        if let seat = unsafe seat, lastInputSerial != 0 { unsafe xdg_activation_token_v1_set_serial(token, lastInputSerial, seat) }
        if let from = unsafe keyWindow?.surface { unsafe xdg_activation_token_v1_set_surface(token, from) }
        let request = unsafe ActivationRequest(display: self, token: token, target: surface)
        let l = unsafe listeners.shared("xdg_activation_token_v1") { () -> xdg_activation_token_v1_listener in
            var tl = xdg_activation_token_v1_listener()
            unsafe tl.done = { data, _, string in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<ActivationRequest>.fromOpaque(data).takeRetainedValue().finish(string)
            }
            return tl
        }
        unsafe wcAttach(token, l, Unmanaged.passRetained(request).toOpaque())
        unsafe xdg_activation_token_v1_commit(token)
        flush()
        return true
    }
}
