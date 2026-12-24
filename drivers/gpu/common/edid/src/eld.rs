// SPDX-License-Identifier: BSD-2-Clause
//! What an audio codec tells the sound driver of the monitor behind a pin:
//! its "EDID-like data" (High Definition Audio specification 1.0a, §7.3.3.34),
//! which the display driver makes from the monitor's identification.
//! FreeBSD reads it in `hdaa_eld_handler` and prints it in `hdaa_eld_dump`.

use alloc::vec::Vec;

use crate::{BLOCK, cta, parse};

/// Most descriptors there is a count for.
const DESCRIPTORS: usize = 15;
/// The bytes before the length counts, and all before the name.
const HEADER: usize = 4;
const NAME: usize = 20;

/// The data for the monitor that identifies itself with `id`, whole words;
/// `None` if it takes no sound.
#[must_use]
pub fn eld(id: &[u8], display_port: bool) -> Option<Vec<u8>> {
    const VERSION: u8 = 2 << 3;
    const DISPLAY_PORT: u8 = 1 << 2;
    const TAKES_ISRC: u8 = 1 << 1;
    let e = parse(id).ok()?;
    let mut sound = cta::Sound::default();
    for block in id.get(BLOCK..)?.as_chunks::<BLOCK>().0 {
        cta::sound(block, &mut sound);
    }
    sound.descriptors.truncate(DESCRIPTORS);
    if !sound.basic && sound.descriptors.is_empty() {
        return None;
    }
    let name = e.name.unwrap_or_default();
    let mut out = alloc::vec![0; NAME];
    out.extend(name.bytes().take(13));
    let named = u8::try_from(out.len() - NAME).unwrap_or(0);
    out.extend(sound.descriptors.iter().flatten());
    out.resize(out.len().next_multiple_of(4), 0);

    out[0] = VERSION;
    out[2] = u8::try_from((out.len() - HEADER) / 4).unwrap_or(0);
    out[4] = sound.revision.min(7) << 5 | named;
    out[5] = u8::try_from(sound.descriptors.len()).unwrap_or(0) << 4;
    if display_port {
        out[5] |= DISPLAY_PORT;
    }
    if sound.isrc {
        out[5] |= TAKES_ISRC;
    }
    out[7] = sound.speakers;
    out[16..18].copy_from_slice(&e.manufacturer.to_le_bytes());
    out[18..20].copy_from_slice(&e.product.to_le_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Dell ST2421L on HDMI.
    const ST2421L: &str = "00ffffffffffff0010ac70a0554646312f15010380351e78ea9265a655559f28\
        0d5054a54b00714f8180d1c001010101010101010101023a801871382d40582c\
        4500132b2100001e000000ff005450445450314245314646550a000000fc0044\
        454c4c205354323432314c0a000000fd00384c1e5311000a2020202020200140\
        02031ff14c9005040302071601141f12132309070765030c0010008301000002\
        3a801871382d40582c4500132b2100001e011d8018711c1620582c2500132b21\
        00009e011d007251d01e206e285500132b2100001e8c0ad08a20e02d10103e96\
        00132b210000180000000000000000000000000000000000000000000000001b";

    fn st2421l() -> Vec<u8> {
        let nibble = |c: u8| u8::try_from(char::from(c).to_digit(16).unwrap()).unwrap();
        let pairs = ST2421L.as_bytes().as_chunks::<2>().0;
        pairs
            .iter()
            .map(|[a, b]| nibble(*a) << 4 | nibble(*b))
            .collect()
    }

    #[test]
    fn a_monitor_with_stereo() {
        let d = eld(&st2421l(), false).unwrap();
        assert_eq!(d.len(), 36);
        // Eight words; CTA-861 revision 3 and a name of 12; one descriptor.
        assert_eq!(d[..8], [0x10, 0, 8, 0, 3 << 5 | 12, 1 << 4, 0, 1]);
        assert_eq!(d[8..20], [0, 0, 0, 0, 0, 0, 0, 0, 0x10, 0xac, 0x70, 0xa0]);
        assert_eq!(&d[20..32], b"DELL ST2421L");
        // Linear, two channels; 32, 44.1 and 48 kHz; 16, 20 and 24 bits.
        assert_eq!(d[32..], [9, 7, 7, 0]);
        assert_eq!(eld(&st2421l(), true).unwrap()[5], 1 << 4 | 4);
    }

    #[test]
    fn one_without_sound_and_no_monitor() {
        let id = st2421l();
        assert_eq!(eld(&id[..BLOCK], false), None);
        assert_eq!(eld(&[], false), None);
        // An extension that does not add up says nothing.
        let mut bad = id.clone();
        bad[BLOCK + 20] ^= 1;
        assert_eq!(eld(&bad, false), None);
    }
}
