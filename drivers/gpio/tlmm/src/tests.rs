// SPDX-License-Identifier: BSD-2-Clause
//! The pins over a model of their registers, and the Radxa Dragon Q8B's as
//! its firmware describes them.

extern crate std;

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::vec::Vec;
use std::sync::Mutex;

use bus::gpio::{GpioSource, Restriction};

use super::*;

/// What firmware leaves in `INTR_CFG`: off, for nobody.
const INTR_OFF: u32 = 0xe2;

/// The registers, by pin and offset. Touching the secure world's pins, or any
/// past the last, fails the test, as it would fault.
struct Model {
    r: Mutex<BTreeMap<(u32, usize), u32>>,
    log: Mutex<Vec<(u32, usize, u32)>>,
}

impl Model {
    fn get(&self, pin: u32, at: usize) -> u32 {
        let r = self.r.lock().unwrap();
        let unset = if at == reg::INTR_CFG { INTR_OFF } else { 0 };
        r.get(&(pin, at)).copied().unwrap_or(unset)
    }
    fn put(&self, pin: u32, at: usize, v: u32) {
        self.r.lock().unwrap().insert((pin, at), v);
    }
    fn writes(&self) -> Vec<(u32, usize, u32)> {
        core::mem::take(&mut *self.log.lock().unwrap())
    }
    fn split(at: usize) -> (u32, usize) {
        let pin = u32::try_from(at / reg::STRIDE).unwrap();
        assert!(
            pin < 228 && !matches!(pin, 74..=79 | 83..=86 | 125 | 126 | 128 | 129),
            "pin {pin} touched"
        );
        (pin, at % reg::STRIDE)
    }
}

impl Mmio32 for Model {
    fn read32(&self, at: usize) -> u32 {
        let (pin, at) = Self::split(at);
        self.get(pin, at)
    }
    fn write32(&self, at: usize, v: u32) {
        let (pin, at) = Self::split(at);
        self.log.lock().unwrap().push((pin, at, v));
        self.put(pin, at, v);
    }
}

/// Pin 2 is a peripheral's (function 1, pulled up); 5 an output at 1.
fn setup() -> (Arc<Model>, Arc<Controller<Arc<Model>>>) {
    let m = Arc::new(Model {
        r: Mutex::default(),
        log: Mutex::default(),
    });
    m.put(2, reg::CFG, 1 << 2 | reg::CFG_PULL_UP);
    m.put(5, reg::CFG, reg::CFG_OUTPUT | 0x1c0);
    m.put(5, reg::IO, reg::IO_OUT | reg::IO_IN);
    let c = Controller::new(Arc::clone(&m), soc(449).unwrap());
    (m, Arc::new(c))
}

fn s() -> Sleepable {
    // SAFETY: host tests run on a thread that may block.
    unsafe { Sleepable::assume() }
}

#[test]
fn attaching_changes_no_pin() {
    let (m, _) = setup();
    assert!(m.writes().is_empty());
    // An interrupt on for this processor is turned off, another's is not.
    m.put(9, reg::INTR_CFG, reg::INTR_TARGET_APPS | reg::INTR_ENABLE);
    m.put(10, reg::INTR_CFG, reg::INTR_ENABLE);
    let _ = Controller::new(Arc::clone(&m), soc(449).unwrap());
    assert_eq!(m.writes(), [(9, reg::INTR_CFG, reg::INTR_TARGET_APPS)]);
    assert_eq!(soc(1), None);
}

#[test]
fn a_consumers_pin_goes_back_to_firmwares() {
    let (m, c) = setup();
    let src = GpioSource::new(Arc::new(Pins::new(Arc::clone(&c), None)));
    let s = s();
    let p = src.claim(&s, &[5], Restriction::None, false).unwrap();
    p.configure(&s, 0, PinMode::Input, Pull::Up).unwrap();
    assert_eq!(c.state(5), Ok((PinState::Input, Pull::Up)));
    // The level before the direction; the drive strength stays.
    p.configure(&s, 0, PinMode::Output { high: false }, Pull::Default)
        .unwrap();
    assert_eq!(
        m.writes(),
        [
            (5, reg::CFG, 0x1c3),
            (5, reg::IO, reg::IO_IN),
            (5, reg::CFG, 0x1c3 | reg::CFG_OUTPUT),
        ]
    );
    p.set(&s, 0, true).unwrap();
    assert_eq!(m.get(5, reg::IO), reg::IO_OUT | reg::IO_IN);
    p.set(&s, 0, false).unwrap();
    drop(p);
    assert_eq!(m.get(5, reg::CFG), 0x1c0 | reg::CFG_OUTPUT);
    assert_eq!(m.get(5, reg::IO), reg::IO_OUT | reg::IO_IN);
}

#[test]
fn other_owners_pins_are_not_changed() {
    let (m, c) = setup();
    let p = Pins::new(Arc::clone(&c), None);
    let s = s();
    // A peripheral's can be read, and is not changed.
    assert_eq!(p.get(&s, 2), Ok(false));
    assert_eq!(p.state(&s, 2), Ok(PinState::Peripheral));
    assert_eq!(p.pull(&s, 2), Ok(Pull::Up));
    let out = PinMode::Output { high: true };
    for mode in [PinMode::Input, out] {
        assert_eq!(
            p.configure(&s, 2, mode, Pull::None),
            Err(ProviderError::Claimed)
        );
    }
    assert_eq!(p.set(&s, 2, true), Err(ProviderError::Claimed));
    assert_eq!(p.toggle(&s, 2), Err(ProviderError::Claimed));
    assert_eq!(
        Cascade::configure(&*c, 2, Trigger::Edge, Polarity::High),
        Err(IrqError::Busy)
    );
    p.release(&s, 2);
    // The secure world's are listed, and not even read (the model checks);
    // those past the last are not there.
    for pin in [74, 79, 83, 86, 125, 126, 128, 129] {
        assert_eq!(p.state(&s, pin), Ok(PinState::Peripheral));
        assert!(!p.caps(pin).input && !p.caps(pin).output);
    }
    for pin in [74, 129, 228, 704, u32::MAX] {
        assert_eq!(p.get(&s, pin), Err(ProviderError::NoSuchLine));
        assert_eq!(
            p.configure(&s, pin, out, Pull::Up),
            Err(ProviderError::NoSuchLine)
        );
        assert_eq!(p.toggle(&s, pin), Err(ProviderError::NoSuchLine));
        assert_eq!(
            Cascade::configure(&*c, pin, Trigger::Edge, Polarity::High),
            Err(IrqError::NoSuchInput)
        );
        p.release(&s, pin);
        Cascade::release(&*c, pin);
        Cascade::unmask(&*c, pin);
        Cascade::mask(&*c, pin);
    }
    assert_eq!(p.state(&s, 228), Err(ProviderError::NoSuchLine));
    assert!(m.writes().is_empty());
    assert!(p.caps(131).pull_up);
    assert_eq!(p.name(131), "gpio131");
}

#[test]
fn triggers() {
    let (m, c) = setup();
    for (t, p, want) in [
        (Trigger::Level, Polarity::Low, 0x70),
        (Trigger::Level, Polarity::High, 0x72),
        (Trigger::Edge, Polarity::High, 0x76),
        (Trigger::Edge, Polarity::Low, 0x7a),
        (Trigger::Edge, Polarity::Both, 0x7e),
    ] {
        m.put(131, reg::INTR_STATUS, 1);
        Cascade::configure(&*c, 131, t, p).unwrap();
        assert_eq!(m.get(131, reg::INTR_CFG), want, "{t:?} {p:?}");
        assert_eq!(m.get(131, reg::INTR_STATUS), 0, "an old edge is dropped");
        c.unmask(131);
        assert_eq!(m.get(131, reg::INTR_CFG), want | 1);
        c.mask(131);
        assert_eq!(m.get(131, reg::INTR_CFG), want);
    }
    assert_eq!(
        Cascade::configure(&*c, 131, Trigger::Level, Polarity::Both),
        Err(IrqError::Unsupported)
    );
    c.unmask(131);
    Cascade::release(&*c, 131);
    // Off, and for nobody again.
    assert_eq!(m.get(131, reg::INTR_CFG) & 0xe1, 0xe0);
}

#[test]
fn edges_are_acknowledged_before_their_handler_and_levels_after() {
    let (m, c) = setup();
    for (pin, t, p) in [
        (3, Trigger::Edge, Polarity::Both),
        (70, Trigger::Level, Polarity::Low),
        (131, Trigger::Edge, Polarity::Low),
        (227, Trigger::Level, Polarity::High),
    ] {
        Cascade::configure(&*c, pin, t, p).unwrap();
        // 227 stays masked.
        if pin != 227 {
            c.unmask(pin);
        }
    }
    assert!(!c.service(|_| panic!("nothing is pending")));
    for pin in [3, 70, 131, 227] {
        m.put(pin, reg::INTR_STATUS, 1);
    }
    let mut seen = Vec::new();
    assert!(c.service(|pin| {
        seen.push((pin, m.get(pin, reg::INTR_STATUS)));
        // 131 has no handler.
        pin != 131
    }));
    assert_eq!(seen, [(3, 0), (70, 1), (131, 0)]);
    assert_eq!(m.get(70, reg::INTR_STATUS), 0);
    assert_eq!(m.get(227, reg::INTR_STATUS), 1);
    assert_eq!(m.get(131, reg::INTR_CFG) & 1, 0, "turned off");
    m.put(131, reg::INTR_STATUS, 1);
    assert!(!c.service(|_| panic!("131 is off")));
    // A level is masked while its thread runs: what it latched meanwhile is
    // dropped as it is unmasked. An edge's is kept.
    c.mask(70);
    m.put(70, reg::INTR_STATUS, 1);
    c.unmask(70);
    assert_eq!(m.get(70, reg::INTR_STATUS), 0);
    c.mask(3);
    m.put(3, reg::INTR_STATUS, 1);
    c.unmask(3);
    assert!(c.service(|pin| pin == 3));
}

/// The Dragon's firmware: the SoC, the window and the interrupt are what the
/// driver takes, and its two events, which are the reference design's, get no
/// pin.
#[test]
fn the_dragons_firmware() {
    let (mut i, mut h) = acpi_corpus::load("radxa-q8b");
    assert_eq!(identify(&mut i, &mut h), soc(449));
    let gio = i
        .lookup(&aml::AmlPath::parse("\\_SB.GIO0").unwrap())
        .unwrap();
    assert_eq!(i.hid(gio, &mut h).unwrap().as_deref(), Some("QCOM060C"));
    let crs = i.crs(gio, &mut h).unwrap().unwrap();
    let r = acpi::ranges::consumed(&crs)[0];
    assert_eq!(r.base, 0x0f10_0000);
    assert!(0x30_0000 >= Controller::<Arc<Model>>::window(soc(449).unwrap()));
    assert!(format!("{crs:?}").contains("240"), "{crs:?}");

    let (events, _) = acpi::aei::events(&mut i, &mut h, gio);
    let pins: Vec<u32> = events.iter().map(|e| e.pin.pins[0]).collect();
    assert_eq!(pins, [2, 0x2c0]);
    let (m, c) = setup();
    let src = GpioSource::new(Arc::new(Pins::new(c, None)));
    let s = s();
    let two = src.claim(&s, &[2], Restriction::Input, false).unwrap();
    assert_eq!(
        two.configure(&s, 0, PinMode::Input, Pull::None),
        Err(ProviderError::Claimed)
    );
    drop(two);
    assert!(src.claim(&s, &[0x2c0], Restriction::Input, true).is_err());
    assert!(m.writes().is_empty());
}
