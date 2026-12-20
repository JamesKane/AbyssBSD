// SPDX-License-Identifier: BSD-2-Clause
//! The codec settings of boards with a CIX Sky1, by the model name firmware
//! gives the HDA controller (`_DSD` `cix,model`): sent to codec 0 before it
//! is probed, as the vendor's driver does (clean-room `sky1-audio`
//! specification 02 §2.5). From the owner's FreeBSD driver
//! (`hdac_sky1.c`, BSD-2-Clause), with which the Orange Pi 6 Plus plays.

/// Orange Pi 6 Plus (Realtek ALC269VC): the codec's subsystem ID, its pins
/// (internal speaker 0x14, headphone 0x15, microphone 0x18, internal
/// microphone 0x19), and the vendor's processing coefficients (widget 0x20).
const ORANGE_PI_6_PLUS: &[u32] = &[
    // Subsystem ID 0x10ec129e.
    0x0017_209e,
    0x0017_2112,
    0x0017_22ec,
    0x0017_2310,
    0x0017_ff00,
    0x0017_ff00,
    0x0017_ff00,
    0x0017_ff00,
    // Pin configuration defaults, nodes 0x12 … 0x1e.
    0x0127_1c00,
    0x0127_1d00,
    0x0127_1e00,
    0x0127_1f40,
    0x0147_1c10,
    0x0147_1d01,
    0x0147_1e17,
    0x0147_1f90,
    0x0157_1c1f,
    0x0157_1d10,
    0x0157_1e21,
    0x0157_1f04,
    0x0177_1cf0,
    0x0177_1d11,
    0x0177_1e11,
    0x0177_1f41,
    0x0187_1c20,
    0x0187_1d10,
    0x0187_1ea1,
    0x0187_1f04,
    0x0197_1c2f,
    0x0197_1d01,
    0x0197_1ea7,
    0x0197_1f90,
    0x01a7_1cf0,
    0x01a7_1d11,
    0x01a7_1e11,
    0x01a7_1f41,
    0x01b7_1cf0,
    0x01b7_1d11,
    0x01b7_1e11,
    0x01b7_1f41,
    0x01d7_1c05,
    0x01d7_1d82,
    0x01d7_1e53,
    0x01d7_1f40,
    0x01e7_1cf0,
    0x01e7_1d11,
    0x01e7_1e11,
    0x01e7_1f41,
    // Widget 0x20's coefficients.
    0x0205_0018,
    0x0204_0184,
    0x0205_001c,
    0x0204_0800,
    0x0205_0024,
    0x0204_0000,
    0x0205_0004,
    0x0204_0080,
    0x0205_0008,
    0x0204_0300,
    0x0205_000c,
    0x0204_3f00,
    0x0205_0015,
    0x0204_8002,
    0x0205_0015,
    0x0204_8002,
    // Widgets 0x0c and 0x0d.
    0x00c3_7080,
    0x0027_0610,
    0x00d3_7080,
    0x0037_0610,
];

/// The boards, by model name.
const BOARDS: &[(&str, &[u32])] = &[("CIX SKY1 ORAPI 6P HDA", ORANGE_PI_6_PLUS)];

/// The codec settings of the board firmware calls `model`.
#[must_use]
pub(crate) fn verbs(model: &str) -> Option<&'static [u32]> {
    BOARDS.iter().find(|(m, _)| *m == model).map(|(_, v)| *v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_orange_pi_6_plus() {
        let v = verbs("CIX SKY1 ORAPI 6P HDA").unwrap();
        assert_eq!(v.len(), 68);
        // Every verb is for codec 0, whose drivers probe it afterwards.
        assert!(v.iter().all(|&w| w >> 28 == 0));
        // The internal speaker's pin (node 0x14) becomes 0x90170110.
        let pin = |nid: u32| {
            (0..4).fold(0u32, |acc, k| {
                let byte = v
                    .iter()
                    .find(|&&w| w >> 20 == nid && (w >> 8) & 0xfff == 0x71c + k)
                    .unwrap();
                acc | (byte & 0xff) << (8 * k)
            })
        };
        assert_eq!(pin(0x14), 0x9017_0110);
        assert_eq!(pin(0x15), 0x0421_101f, "headphone");
        assert!(verbs("CIX SKY1 ORION O6 HDA").is_none());
    }
}
