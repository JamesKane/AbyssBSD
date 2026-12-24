// SPDX-License-Identifier: MIT
// Copyright (c) 2006 Luc Verhaegen (quirks list)
// Copyright (c) 2007-2008 Intel Corporation
//   Jesse Barnes <jesse.barnes@intel.com>
// Copyright 2010 Red Hat, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The timings a monitor names without spelling them out (`drm_edid.c`): the
//! established ones, a bit each, and the standard ones, a size and a rate
//! each, from the tables below.

use alloc::vec::Vec;

use abi::drm::{
    DRM_MODE_FLAG_NHSYNC, DRM_MODE_FLAG_NVSYNC, DRM_MODE_FLAG_PHSYNC, DRM_MODE_FLAG_PVSYNC,
    DRM_MODE_TYPE_DRIVER,
};
use kms_check::Mode;

use crate::{BLOCK, Edid, cta};

/// A clock in kHz; active, sync start, sync end and total, across and down;
/// whether the sync pulses are high.
struct Timing {
    khz: u32,
    h: [u16; 4],
    v: [u16; 4],
    high: (bool, bool),
}

const fn t(khz: u32, h: [u16; 4], v: [u16; 4], high: (bool, bool)) -> Timing {
    Timing { khz, h, v, high }
}

/// By bit, from byte 35. `None` is interlaced, which nothing here shows.
#[rustfmt::skip]
const ESTABLISHED: [Option<Timing>; 17] = [
    Some(t(40000, [800, 840, 968, 1056], [600, 601, 605, 628], (true, true))),
    Some(t(36000, [800, 824, 896, 1024], [600, 601, 603, 625], (true, true))),
    Some(t(31500, [640, 656, 720, 840], [480, 481, 484, 500], (false, false))),
    Some(t(31500, [640, 664, 704, 832], [480, 489, 492, 520], (false, false))),
    Some(t(30240, [640, 704, 768, 864], [480, 483, 486, 525], (false, false))),
    Some(t(25175, [640, 656, 752, 800], [480, 490, 492, 525], (false, false))),
    Some(t(35500, [720, 738, 846, 900], [400, 421, 423, 449], (false, false))),
    Some(t(28320, [720, 738, 846, 900], [400, 412, 414, 449], (false, true))),
    Some(t(135000, [1280, 1296, 1440, 1688], [1024, 1025, 1028, 1066], (true, true))),
    Some(t(78750, [1024, 1040, 1136, 1312], [768, 769, 772, 800], (true, true))),
    Some(t(75000, [1024, 1048, 1184, 1328], [768, 771, 777, 806], (false, false))),
    Some(t(65000, [1024, 1048, 1184, 1344], [768, 771, 777, 806], (false, false))),
    None,
    Some(t(57284, [832, 864, 928, 1152], [624, 625, 628, 667], (false, false))),
    Some(t(49500, [800, 816, 896, 1056], [600, 601, 604, 625], (true, true))),
    Some(t(50000, [800, 856, 976, 1040], [600, 637, 643, 666], (true, true))),
    Some(t(108000, [1152, 1216, 1344, 1600], [864, 865, 868, 900], (true, true))),
];

/// The display monitor timings standard's.
#[rustfmt::skip]
const STANDARD: &[Timing] = &[
    t(31500, [640, 672, 736, 832], [350, 382, 385, 445], (true, false)),
    t(31500, [640, 672, 736, 832], [400, 401, 404, 445], (false, true)),
    t(35500, [720, 756, 828, 936], [400, 401, 404, 446], (false, true)),
    t(25175, [640, 656, 752, 800], [480, 490, 492, 525], (false, false)),
    t(31500, [640, 664, 704, 832], [480, 489, 492, 520], (false, false)),
    t(31500, [640, 656, 720, 840], [480, 481, 484, 500], (false, false)),
    t(36000, [640, 696, 752, 832], [480, 481, 484, 509], (false, false)),
    t(36000, [800, 824, 896, 1024], [600, 601, 603, 625], (true, true)),
    t(40000, [800, 840, 968, 1056], [600, 601, 605, 628], (true, true)),
    t(50000, [800, 856, 976, 1040], [600, 637, 643, 666], (true, true)),
    t(49500, [800, 816, 896, 1056], [600, 601, 604, 625], (true, true)),
    t(56250, [800, 832, 896, 1048], [600, 601, 604, 631], (true, true)),
    t(73250, [800, 848, 880, 960], [600, 603, 607, 636], (true, false)),
    t(33750, [848, 864, 976, 1088], [480, 486, 494, 517], (true, true)),
    t(65000, [1024, 1048, 1184, 1344], [768, 771, 777, 806], (false, false)),
    t(75000, [1024, 1048, 1184, 1328], [768, 771, 777, 806], (false, false)),
    t(78750, [1024, 1040, 1136, 1312], [768, 769, 772, 800], (true, true)),
    t(94500, [1024, 1072, 1168, 1376], [768, 769, 772, 808], (true, true)),
    t(115500, [1024, 1072, 1104, 1184], [768, 771, 775, 813], (true, false)),
    t(108000, [1152, 1216, 1344, 1600], [864, 865, 868, 900], (true, true)),
    t(74250, [1280, 1390, 1430, 1650], [720, 725, 730, 750], (true, true)),
    t(68250, [1280, 1328, 1360, 1440], [768, 771, 778, 790], (true, false)),
    t(79500, [1280, 1344, 1472, 1664], [768, 771, 778, 798], (false, true)),
    t(102250, [1280, 1360, 1488, 1696], [768, 771, 778, 805], (false, true)),
    t(117500, [1280, 1360, 1496, 1712], [768, 771, 778, 809], (false, true)),
    t(140250, [1280, 1328, 1360, 1440], [768, 771, 778, 813], (true, false)),
    t(71000, [1280, 1328, 1360, 1440], [800, 803, 809, 823], (true, false)),
    t(83500, [1280, 1352, 1480, 1680], [800, 803, 809, 831], (false, true)),
    t(106500, [1280, 1360, 1488, 1696], [800, 803, 809, 838], (false, true)),
    t(122500, [1280, 1360, 1496, 1712], [800, 803, 809, 843], (false, true)),
    t(146250, [1280, 1328, 1360, 1440], [800, 803, 809, 847], (true, false)),
    t(108000, [1280, 1376, 1488, 1800], [960, 961, 964, 1000], (true, true)),
    t(148500, [1280, 1344, 1504, 1728], [960, 961, 964, 1011], (true, true)),
    t(175500, [1280, 1328, 1360, 1440], [960, 963, 967, 1017], (true, false)),
    t(108000, [1280, 1328, 1440, 1688], [1024, 1025, 1028, 1066], (true, true)),
    t(135000, [1280, 1296, 1440, 1688], [1024, 1025, 1028, 1066], (true, true)),
    t(157500, [1280, 1344, 1504, 1728], [1024, 1025, 1028, 1072], (true, true)),
    t(187250, [1280, 1328, 1360, 1440], [1024, 1027, 1034, 1084], (true, false)),
    t(85500, [1360, 1424, 1536, 1792], [768, 771, 777, 795], (true, true)),
    t(148250, [1360, 1408, 1440, 1520], [768, 771, 776, 813], (true, false)),
    t(85500, [1366, 1436, 1579, 1792], [768, 771, 774, 798], (true, true)),
    t(72000, [1366, 1380, 1436, 1500], [768, 769, 772, 800], (true, true)),
    t(101000, [1400, 1448, 1480, 1560], [1050, 1053, 1057, 1080], (true, false)),
    t(121750, [1400, 1488, 1632, 1864], [1050, 1053, 1057, 1089], (false, true)),
    t(156000, [1400, 1504, 1648, 1896], [1050, 1053, 1057, 1099], (false, true)),
    t(179500, [1400, 1504, 1656, 1912], [1050, 1053, 1057, 1105], (false, true)),
    t(208000, [1400, 1448, 1480, 1560], [1050, 1053, 1057, 1112], (true, false)),
    t(88750, [1440, 1488, 1520, 1600], [900, 903, 909, 926], (true, false)),
    t(106500, [1440, 1520, 1672, 1904], [900, 903, 909, 934], (false, true)),
    t(136750, [1440, 1536, 1688, 1936], [900, 903, 909, 942], (false, true)),
    t(157000, [1440, 1544, 1696, 1952], [900, 903, 909, 948], (false, true)),
    t(182750, [1440, 1488, 1520, 1600], [900, 903, 909, 953], (true, false)),
    t(108000, [1600, 1624, 1704, 1800], [900, 901, 904, 1000], (true, true)),
    t(162000, [1600, 1664, 1856, 2160], [1200, 1201, 1204, 1250], (true, true)),
    t(175500, [1600, 1664, 1856, 2160], [1200, 1201, 1204, 1250], (true, true)),
    t(189000, [1600, 1664, 1856, 2160], [1200, 1201, 1204, 1250], (true, true)),
    t(202500, [1600, 1664, 1856, 2160], [1200, 1201, 1204, 1250], (true, true)),
    t(229500, [1600, 1664, 1856, 2160], [1200, 1201, 1204, 1250], (true, true)),
    t(268250, [1600, 1648, 1680, 1760], [1200, 1203, 1207, 1271], (true, false)),
    t(119000, [1680, 1728, 1760, 1840], [1050, 1053, 1059, 1080], (true, false)),
    t(146250, [1680, 1784, 1960, 2240], [1050, 1053, 1059, 1089], (false, true)),
    t(187000, [1680, 1800, 1976, 2272], [1050, 1053, 1059, 1099], (false, true)),
    t(214750, [1680, 1808, 1984, 2288], [1050, 1053, 1059, 1105], (false, true)),
    t(245500, [1680, 1728, 1760, 1840], [1050, 1053, 1059, 1112], (true, false)),
    t(204750, [1792, 1920, 2120, 2448], [1344, 1345, 1348, 1394], (false, true)),
    t(261000, [1792, 1888, 2104, 2456], [1344, 1345, 1348, 1417], (false, true)),
    t(333250, [1792, 1840, 1872, 1952], [1344, 1347, 1351, 1423], (true, false)),
    t(218250, [1856, 1952, 2176, 2528], [1392, 1393, 1396, 1439], (false, true)),
    t(288000, [1856, 1984, 2208, 2560], [1392, 1393, 1396, 1500], (false, true)),
    t(356500, [1856, 1904, 1936, 2016], [1392, 1395, 1399, 1474], (true, false)),
    t(148500, [1920, 2008, 2052, 2200], [1080, 1084, 1089, 1125], (false, false)),
    t(154000, [1920, 1968, 2000, 2080], [1200, 1203, 1209, 1235], (true, false)),
    t(193250, [1920, 2056, 2256, 2592], [1200, 1203, 1209, 1245], (false, true)),
    t(245250, [1920, 2056, 2264, 2608], [1200, 1203, 1209, 1255], (false, true)),
    t(281250, [1920, 2064, 2272, 2624], [1200, 1203, 1209, 1262], (false, true)),
    t(317000, [1920, 1968, 2000, 2080], [1200, 1203, 1209, 1271], (true, false)),
    t(234000, [1920, 2048, 2256, 2600], [1440, 1441, 1444, 1500], (false, true)),
    t(297000, [1920, 2064, 2288, 2640], [1440, 1441, 1444, 1500], (false, true)),
    t(380500, [1920, 1968, 2000, 2080], [1440, 1443, 1447, 1525], (true, false)),
    t(162000, [2048, 2074, 2154, 2250], [1152, 1153, 1156, 1200], (true, true)),
    t(268500, [2560, 2608, 2640, 2720], [1600, 1603, 1609, 1646], (true, false)),
    t(348500, [2560, 2752, 3032, 3504], [1600, 1603, 1609, 1658], (false, true)),
    t(443250, [2560, 2768, 3048, 3536], [1600, 1603, 1609, 1672], (false, true)),
    t(505250, [2560, 2768, 3048, 3536], [1600, 1603, 1609, 1682], (false, true)),
    t(552750, [2560, 2608, 2640, 2720], [1600, 1603, 1609, 1694], (true, false)),
    t(556744, [4096, 4104, 4136, 4176], [2160, 2208, 2216, 2222], (true, false)),
    t(556188, [4096, 4104, 4136, 4176], [2160, 2208, 2216, 2222], (true, false)),
];

impl Timing {
    fn mode(&self) -> Mode {
        let (h, v) = (self.h, self.v);
        let across = if self.high.0 {
            DRM_MODE_FLAG_PHSYNC
        } else {
            DRM_MODE_FLAG_NHSYNC
        };
        let down = if self.high.1 {
            DRM_MODE_FLAG_PVSYNC
        } else {
            DRM_MODE_FLAG_NVSYNC
        };
        Mode {
            clock_khz: self.khz,
            hdisplay: h[0],
            hsync_start: h[1],
            hsync_end: h[2],
            htotal: h[3],
            vdisplay: v[0],
            vsync_start: v[1],
            vsync_end: v[2],
            vtotal: v[3],
            flags: across | down,
            kind: DRM_MODE_TYPE_DRIVER,
            ..Mode::default()
        }
    }

    /// Blanking as short as a flat panel can take (`mode_is_rb`).
    fn reduced(&self) -> bool {
        self.h[3] - self.h[0] == 160 && self.h[2] - self.h[1] == 32
    }
}

/// The table's timing for a size and a rate, one with full blanking first:
/// every monitor takes that.
fn standard(width: u16, height: u16, hz: u32) -> Option<Mode> {
    let fits = |t: &&Timing| (t.h[0], t.v[0]) == (width, height) && t.mode().refresh_hz() == hz;
    let found = || STANDARD.iter().filter(fits);
    found()
        .find(|t| !t.reduced())
        .or_else(|| found().next())
        .map(Timing::mode)
}

/// The established and standard timings in the base block of `data`, but for
/// those `known` has. A standard one that is in no table is left out.
#[must_use]
pub fn listed(data: &[u8], known: &Edid) -> Vec<Mode> {
    let mut out: Vec<Mode> = Vec::new();
    let Some(b) = data.get(..BLOCK) else {
        return out;
    };
    let mut add = |m: Mode| {
        let key = |m: &Mode| (m.hdisplay, m.vdisplay, cta::refresh_hz(m));
        let same = |o: &Mode| key(o) == key(&m);
        if !known.modes.iter().any(same) && !out.iter().any(same) {
            out.push(m);
        }
    };
    let bits = u32::from(b[35]) | u32::from(b[36]) << 8 | u32::from(b[37] >> 7) << 16;
    for (n, t) in ESTABLISHED.iter().enumerate() {
        if let (Some(t), true) = (t, bits & 1 << n != 0) {
            add(t.mode());
        }
    }
    for s in b[38..54].as_chunks::<2>().0 {
        // Unused: ones, or what some monitors write for it.
        if matches!(s, [0, 0] | [1, 1] | [0x20, 0x20]) {
            continue;
        }
        let width = u16::from(s[0]) * 8 + 248;
        let height = match s[1] >> 6 {
            0 if b[19] < 3 => width,
            0 => width * 10 / 16,
            1 => width * 3 / 4,
            2 => width * 4 / 5,
            _ => width * 9 / 16,
        };
        let hz = u32::from(s[1] & 0x3f) + 60;
        // 1366 is no multiple of eight.
        let size = match (width, height) {
            (1360, 765) | (1368, 769) => (1366, 768),
            other => other,
        };
        if let Some(m) = standard(size.0, size.1, hz) {
            add(m);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_timing_is_one() {
        let established = ESTABLISHED.iter().flatten();
        for t in established.chain(STANDARD) {
            let m = t.mode();
            assert_eq!(m.validate(), Ok(()), "{m:?}");
            assert!((24..=121).contains(&m.refresh_hz()), "{m:?}");
        }
    }

    #[test]
    fn full_blanking_first() {
        let m = standard(1920, 1200, 60).unwrap();
        assert_eq!((m.clock_khz, m.htotal), (193_250, 2592));
        assert_eq!(standard(1366, 768, 60).unwrap().hdisplay, 1366);
        assert_eq!(standard(1366, 768, 75), None);
    }
}
