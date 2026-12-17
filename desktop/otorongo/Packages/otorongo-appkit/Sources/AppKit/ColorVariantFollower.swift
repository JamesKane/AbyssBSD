// SPDX-License-Identifier: BSD-2-Clause
//
// A program follows the user's Appearance choice (General: Blue or Graphite; PHASE6 P6.0c). At launch
// it reads `AppleAquaColorVariant`; General then posts `AppleAquaColorVariantChanged` through `notifyd`
// with the new variant's name as the object, and every program that has launched takes it and redraws
// its windows. The name travels in the notification, so no program has to re-read the defaults file.

import Foundation
@_spi(Otorongo) internal import Appearance

extension NSApplication {
    private static var _followingVariant = false
    private static var _variantObserver: NSObjectProtocol?
    private static var _highlightObserver: NSObjectProtocol?

    /// Take the variant from the preference, and follow later changes. Once per program.
    func _followColorVariant() {
        guard !Self._followingVariant else { return }
        Self._followingVariant = true
        Appearance.followPreference()
        Appearance.followHighlightPreference()
        let token = DistributedNotificationCenter.default().addObserver(
            forName: ColorVariant.changedNotification, object: nil, queue: nil) { note in
            guard let name = note.object as? String, let v = ColorVariant(rawValue: name) else { return }
            MainActor.assumeIsolated { NSApplication.shared._useColorVariant(v) }
        }
        Self._variantObserver = token
        // The highlight colour: the notification's object is the new index.
        Self._highlightObserver = DistributedNotificationCenter.default().addObserver(
            forName: HighlightColor.changedNotification, object: nil, queue: nil) { note in
            guard let i = (note.object as? NSNumber)?.intValue ?? (note.object as? String).flatMap(Int.init) else { return }
            MainActor.assumeIsolated { NSApplication.shared._useHighlight(i) }
        }
    }

    /// Draw in `variant` from now on, and redraw every window.
    func _useColorVariant(_ variant: ColorVariant) {
        guard Appearance.variant != variant else { return }
        Appearance.variant = variant
        for w in windows { w._scheduleDisplay() }
    }

    /// Select with highlight colour `index` from now on, and redraw every window.
    func _useHighlight(_ index: Int) {
        guard Appearance.highlight != index else { return }
        Appearance.highlight = index
        for w in windows { w._scheduleDisplay() }
    }
}
