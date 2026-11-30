// SPDX-License-Identifier: BSD-2-Clause
//
// ⌘-Tab until the Dock draws the switcher (S3). A bar that has bound the
// shell protocol is sent the key, and the WindowServer no longer cycles
// applications itself, so the bar does, as the WindowServer did (PHASE4
// S2.5, proposed).

import WaylandClient

package enum ApplicationSwitch {
    /// Which application ⌘-Tab (`forward`) or ⌘-⇧-Tab brings forward, from
    /// `list` (front to back): the one behind the front application, or the
    /// rearmost. The shell's own windows (`own`, its process) and hidden
    /// applications are passed over. With no listed application in front,
    /// the frontmost listed one comes up. Nil when there is no other.
    package static func next(in list: [ShellApplication], front: UInt32, forward: Bool, own: Int32) -> UInt32? {
        let apps = list.filter { !$0.isHidden && $0.processID != own }
        guard let first = apps.first else { return nil }
        guard first.app == front else {
            return forward || apps.count == 1 ? first.app : apps.last(where: { $0.app != front })?.app
        }
        guard apps.count > 1 else { return nil }
        return forward ? apps[1].app : apps[apps.count - 1].app
    }
}
