// SPDX-License-Identifier: BSD-2-Clause
//
// The volume menu extra: SystemUIServer starts it (PHASE4 S2.6). Without a
// mixer to read (and on Linux) there is no item: it ends at once.

import MenuExtras
@_spi(Otorongo) import OtoPlatform

struct Mixer: VolumeFeed {
    func volume() -> Int? { Platform.mixerVolume() }
    func setVolume(_ volume: Int) {
        do { try Platform.setMixerVolume(volume) } catch { print("oto-menuextra-volume: \(error)") }
    }
}

if Platform.mixerVolume() != nil {
    var extra = VolumeExtra(feed: Mixer())
    runHelper("oto-menuextra-volume", &extra)
}
