// SPDX-License-Identifier: BSD-2-Clause
//
// WindowServerCore: everything in the WindowServer that a test can reach.
// The executable (`WindowServer`) only parses its arguments and runs this.

import CWlroots

@_spi(Otorongo)
public enum WindowServer {
    /// The wlroots version the WindowServer was built against.
    public static var wlrootsVersion: String {
        "\(WLR_VERSION_MAJOR).\(WLR_VERSION_MINOR).\(WLR_VERSION_MICRO)"
    }
}
