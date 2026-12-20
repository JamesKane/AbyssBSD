// SPDX-License-Identifier: BSD-2-Clause
//! The output and reset maps against the specification, and the providers
//! over a fake CRU.

extern crate std;

use alloc::collections::BTreeMap;
use std::sync::Mutex;

use super::*;
use cru::{CLK_GATE, MCLK, SW_RST};

fn s() -> Sleepable {
    // SAFETY: host tests run on a thread that may block.
    unsafe { Sleepable::assume() }
}

/// A CRU: its words, and every write.
#[derive(Default)]
struct Fake {
    words: Mutex<BTreeMap<usize, u32>>,
    writes: Mutex<usize>,
}

impl Fake {
    fn word(&self, offset: usize) -> u32 {
        self.words
            .lock()
            .unwrap()
            .get(&offset)
            .copied()
            .unwrap_or(0)
    }
    fn set(&self, offset: usize, v: u32) {
        self.words.lock().unwrap().insert(offset, v);
    }
}

impl Cru for Arc<Fake> {
    fn read(&self, offset: usize) -> Option<u32> {
        Some(self.word(offset))
    }
    fn update(&self, offset: usize, mask: u32, value: u32) -> Option<()> {
        let mut w = self.words.lock().unwrap();
        let e = w.entry(offset).or_insert(0);
        *e = *e & !mask | value & mask;
        *self.writes.lock().unwrap() += 1;
        Some(())
    }
}

const NOMINAL: Parents = [
    294_912_000,
    344_064_000,
    270_950_400,
    316_108_800,
    800_000_000,
    48_000_000,
];

#[test]
fn gates_follow_the_specification() {
    let g = |id| match cru::gate_of(id).unwrap() {
        cru::Switch::Gated(g) => Some((g.offset, g.bit)),
        cru::Switch::Always => None,
    };
    // The HDA's two clocks share bit 14; the DMA's is 15; I2S n's two are n.
    assert_eq!(g(7), Some((CLK_GATE, 14)));
    assert_eq!(g(8), Some((CLK_GATE, 14)));
    assert_eq!(g(9), Some((CLK_GATE, 15)));
    assert_eq!(g(16 + 5), Some((CLK_GATE, 5)));
    assert_eq!(g(26 + 5), Some((CLK_GATE, 5)));
    assert_eq!(g(6), Some((CLK_GATE, 16)));
    assert_eq!(g(3), Some((cru::HIFI0, 0)));
    assert_eq!(g(36 + 4), Some((MCLK, 4)));
    for id in [0, 1, 2, 4, 5] {
        assert_eq!(g(id), None, "{id} always runs");
    }
    assert!(cru::gate_of(cru::OUTPUTS).is_none());
}

#[test]
fn nominal_rates() {
    let r = |id| cru::rate(id, &NOMINAL, Setting::default());
    // 01 §1.2.2: DSP 800 MHz; DSP bus, SRAM, HDA system, DMA 400 MHz;
    // peripheral bus, mailbox, timer APB, I2S APB 200 MHz; HDA link
    // 48 MHz; watchdog and timer 24 MHz.
    assert_eq!(r(3), Some(800_000_000));
    for id in [4, 6, 7, 9] {
        assert_eq!(r(id), Some(400_000_000), "{id}");
    }
    for id in [5, 12, 14, 15, 16, 25] {
        assert_eq!(r(id), Some(200_000_000), "{id}");
    }
    assert_eq!(r(8), Some(48_000_000));
    for id in [10, 11, 13] {
        assert_eq!(r(id), Some(24_000_000), "{id}");
    }
    // An I2S core clock from audio_clk0, and I2S3's from audio_clk3.
    assert_eq!(r(26), Some(294_912_000));
    let s = Setting {
        mux: 3 << 6,
        div: 1 << 8,
        mclk: 0,
    };
    assert_eq!(cru::rate(29, &NOMINAL, s), Some(316_108_800 / 2));
    // I2S0's mux has two inputs: 2 and 3 are not defined.
    let s = Setting {
        mux: 2,
        ..Setting::default()
    };
    assert_eq!(cru::rate(26, &NOMINAL, s), None);
    // MCLK1 from audio_clk2, code 2 (÷12): 22.5792 MHz, 44.1 kHz × 512.
    let s = Setting {
        mclk: 1 << 6 | 2 << 13,
        ..Setting::default()
    };
    assert_eq!(cru::rate(37, &NOMINAL, s), Some(22_579_200));
    assert_eq!(
        cru::rate(37, &NOMINAL, Setting { mclk: 1 << 13, ..s }),
        None
    );
    // The shared divider halves the HDA system clock, not its link clock.
    let s = Setting {
        div: 1,
        ..Setting::default()
    };
    assert_eq!(cru::rate(7, &NOMINAL, s), Some(200_000_000));
    assert_eq!(cru::rate(8, &NOMINAL, s), Some(48_000_000));
    assert_eq!(cru::rate(cru::OUTPUTS, &NOMINAL, s), None);
}

#[test]
fn enables_count_per_gate_bit() {
    let fake = Arc::new(Fake::default());
    let o = Outputs::new(Arc::clone(&fake), NOMINAL);
    let s = s();
    // The HDA's system clock ungates bit 14; its link clock shares it.
    o.enable(&s, 7).unwrap();
    assert_eq!(fake.word(CLK_GATE), 1 << 14);
    o.enable(&s, 8).unwrap();
    assert_eq!(o.enables(7), 2);
    // One disable leaves the bit set: the other output still runs.
    o.disable(&s, 7).unwrap();
    assert_eq!(fake.word(CLK_GATE), 1 << 14);
    o.disable(&s, 8).unwrap();
    assert_eq!(fake.word(CLK_GATE), 0);
    // A disable with nothing standing changes nothing.
    let before = *fake.writes.lock().unwrap();
    o.disable(&s, 8).unwrap();
    assert_eq!(*fake.writes.lock().unwrap(), before);
    // Other bits are left alone; always-running outputs touch nothing.
    fake.set(CLK_GATE, 1 << 3);
    o.enable(&s, 9).unwrap();
    o.enable(&s, 0).unwrap();
    assert_eq!(fake.word(CLK_GATE), 1 << 3 | 1 << 15);
    assert_eq!(o.enable(&s, 41), Err(ProviderError::NoSuchLine));
    assert_eq!(o.rate(&s, 7), Ok(Hz(400_000_000)));
    assert_eq!(o.set_rate(&s, 8, Hz(48_000_000)), Ok(()));
    assert_eq!(
        o.set_rate(&s, 8, Hz(24_000_000)),
        Err(ProviderError::Unsupported)
    );
}

#[test]
fn resets_are_active_low() {
    let fake = Arc::new(Fake::default());
    fake.set(SW_RST, 0xffff);
    let r = Resets::new(Arc::clone(&fake));
    let s = s();
    r.assert(&s, 14).unwrap();
    assert_eq!(fake.word(SW_RST), 0xffff & !(1 << 14), "HDA held");
    r.deassert(&s, 14).unwrap();
    assert_eq!(fake.word(SW_RST), 0xffff);
    assert_eq!(r.assert(&s, 16), Err(ProviderError::NoSuchLine));
}

#[test]
fn the_rcsu_values() {
    assert_eq!(RCSU_REMAP_VALUE, 0x2000_0000);
    assert_eq!(RCSU_TIMEOUT_VALUE, 0x8000_0078);
    // The platform gives the clock controller a window that holds both.
    let (_, _, len, _) = cix_sky1::EXTRA_MEMORY
        .iter()
        .find(|e| e.0 == CLOCK_HID)
        .copied()
        .unwrap();
    assert!(len >= (RCSU_TIMEOUT + 4) as u64);
}
