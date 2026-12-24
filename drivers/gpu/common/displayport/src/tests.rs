// SPDX-License-Identifier: BSD-2-Clause
//! A sink in memory, for the messages and the training.

use core::cell::{Cell, RefCell};
use std::vec::Vec;

use crate::aux::{Aux, Channel, Error, LONGEST};
use crate::dpcd::{Caps, Drive, Rate};
use crate::link::{Limits, Link};
use crate::train::{self, Pattern, Source, holds, train, wake};

struct Sink {
    data: RefCell<Vec<u8>>,
    id: Vec<u8>,
    /// Where the I2C device reads next, and its segment.
    at: Cell<usize>,
    segment: Cell<usize>,
    open: Cell<bool>,
    /// Asks for time this often.
    busy: Cell<u32>,
    dead: Cell<bool>,
    /// What it needs to find the clock, and to tell lanes apart.
    clock_needs: Cell<Drive>,
    lanes_need: Cell<Drive>,
    fastest: Cell<Rate>,
    good_lanes: Cell<u8>,
    // The source's side.
    link: Cell<Option<Link>>,
    pattern: Cell<Pattern>,
    drive: Cell<Drive>,
    waited: Cell<u32>,
}

const CAPS: [u8; 16] = [0x12, 0x14, 0xc4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];

impl Sink {
    fn new() -> Self {
        let mut data = std::vec![0; 0x700];
        data[..16].copy_from_slice(&CAPS);
        Self {
            data: RefCell::new(data),
            id: (0..512u32).map(|n| (n % 251) as u8).collect(),
            at: Cell::new(0),
            segment: Cell::new(0),
            open: Cell::new(false),
            busy: Cell::new(0),
            dead: Cell::new(false),
            clock_needs: Cell::default(),
            lanes_need: Cell::default(),
            fastest: Cell::new(Rate::Hbr2),
            good_lanes: Cell::new(4),
            link: Cell::new(None),
            pattern: Cell::new(Pattern::Normal),
            drive: Cell::default(),
            waited: Cell::new(0),
        }
    }

    fn train(&self, khz: u32) -> Result<Link, train::Error<()>> {
        let caps = Caps::parse(&CAPS).unwrap();
        let limits = Limits::of(&caps, Rate::Hbr2, 4, 4);
        train(self, &Aux(self), &caps, limits, khz, 24)
    }

    /// The status bytes, from what is sent and what it was told.
    fn status(&self) -> [u8; 6] {
        let d = self.data.borrow();
        let Some(link) = self.link.get() else {
            return [0; 6];
        };
        let told = d[0x100] == link.rate.code() && d[0x101] == link.lanes | 0x80;
        let drive = self.drive.get();
        let same_drive = d[0x103] & 0x1b == drive.swing | drive.emphasis << 3;
        let enough = |need: Drive| drive.swing >= need.swing && drive.emphasis >= need.emphasis;
        let clock = told
            && same_drive
            && link.rate <= self.fastest.get()
            && link.lanes <= self.good_lanes.get()
            && enough(self.clock_needs.get());
        let pattern = d[0x102];
        let apart = clock
            && matches!(
                (self.pattern.get(), pattern),
                (Pattern::Three, 0x23) | (Pattern::Normal, 0)
            )
            && enough(self.lanes_need.get());
        let lane = u8::from(clock) | if apart { 6 } else { 0 };
        let need = if clock {
            self.lanes_need.get()
        } else {
            self.clock_needs.get()
        };
        let ask = need.swing | need.emphasis << 2;
        let both = |n: u8| n << 4 | n;
        [
            both(lane),
            both(lane),
            u8::from(apart),
            0,
            both(ask),
            both(ask),
        ]
    }
}

impl Channel for Sink {
    fn exchange(&self, m: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, Error> {
        if self.dead.get() {
            return Err(Error::NoAnswer);
        }
        if self.busy.get() > 0 {
            self.busy.set(self.busy.get() - 1);
            answer[0] = if m[0] & 0x80 != 0 { 0x20 } else { 0x80 };
            return Ok(1);
        }
        let at = (usize::from(m[0]) & 0xf) << 16 | usize::from(m[1]) << 8 | usize::from(m[2]);
        let len = m.get(3).map_or(0, |n| usize::from(*n) + 1);
        answer[0] = 0;
        match m[0] >> 4 {
            8 => {
                assert_eq!(m.len(), 4 + len);
                self.data.borrow_mut()[at..at + len].copy_from_slice(&m[4..]);
                Ok(1)
            }
            9 => {
                let status = self.status();
                self.data.borrow_mut()[0x202..0x208].copy_from_slice(&status);
                answer[1..=len].copy_from_slice(&self.data.borrow()[at..at + len]);
                Ok(1 + len)
            }
            i2c => {
                self.open.set(i2c & 4 != 0);
                match (at, i2c & 3, len) {
                    (0x30, 0, 1) => self.segment.set(usize::from(m[4])),
                    (0x50, 0, 1) => self.at.set(self.segment.get() * 256 + usize::from(m[4])),
                    (0x30 | 0x50, _, 0) => {}
                    (0x50, 1, _) => {
                        // Never more than seven bytes at once.
                        let n = len.min(7);
                        let from = self.at.get();
                        answer[1..=n].copy_from_slice(&self.id[from..from + n]);
                        self.at.set(from + n);
                        return Ok(1 + n);
                    }
                    _ => answer[0] = 0x40,
                }
                Ok(1)
            }
        }
    }

    fn pause_us(&self, us: u32) {
        self.waited.set(self.waited.get() + us);
    }
}

impl Source for Sink {
    type Error = ();
    const THREE: bool = true;
    const MOST_SWING: u8 = 2;

    fn start(&self, link: Link, enhanced: bool) -> Result<(), ()> {
        assert!(enhanced);
        self.link.set(Some(link));
        self.pattern.set(Pattern::One);
        Ok(())
    }
    fn send(&self, pattern: Pattern) {
        self.pattern.set(pattern);
    }
    fn drive(&self, drive: Drive) {
        assert!(drive.swing <= Self::MOST_SWING && drive.swing + drive.emphasis <= 3);
        self.drive.set(drive);
    }
}

#[test]
fn reads_and_writes_of_any_length() {
    let s = Sink::new();
    let aux = Aux(&s);
    let bytes: Vec<u8> = (1..=37).collect();
    aux.write(0x300, &bytes).unwrap();
    let mut back = [0; 37];
    s.busy.set(3);
    aux.read(0x300, &mut back).unwrap();
    assert_eq!((back.as_slice(), s.waited.get()), (&bytes[..], 1500));
    s.busy.set(100);
    assert_eq!(aux.read(0, &mut back), Err(Error::Busy));
    s.busy.set(0);
    s.dead.set(true);
    assert_eq!(aux.read(0, &mut back), Err(Error::NoAnswer));
}

#[test]
fn an_identification_through_the_sink() {
    let s = Sink::new();
    let aux = Aux(&s);
    let mut b = [0; 128];
    aux.i2c_read(0x50, None, 128, &mut b).unwrap();
    assert_eq!(b, s.id[128..256]);
    aux.i2c_read(0x50, Some(1), 128, &mut b).unwrap();
    assert_eq!(b, s.id[384..512]);
    assert!(!s.open.get());
    assert_eq!(aux.i2c_read(0x40, None, 0, &mut b), Err(Error::Refused));
    // Not left waiting.
    assert!(!s.open.get());
}

#[test]
fn a_link_with_the_drive_the_sink_asks_for() {
    let drive = |swing, emphasis| Drive { swing, emphasis };
    for (clock, lanes) in [
        (drive(0, 0), drive(0, 0)),
        (drive(1, 0), drive(1, 1)),
        (drive(0, 1), drive(0, 3)),
        (drive(2, 0), drive(2, 1)),
    ] {
        let s = Sink::new();
        s.clock_needs.set(clock);
        s.lanes_need.set(lanes);
        let link = s.train(148_500).unwrap();
        assert_eq!((link.rate, link.lanes), (Rate::Rbr, 4));
        assert_eq!(s.pattern.get(), Pattern::Normal);
        assert_eq!(s.data.borrow()[0x102], 0);
        assert_eq!(holds(&Aux(&s), 4), Some(true), "{clock:?}");
    }
}

#[test]
fn what_the_sink_is_told_of_the_limits() {
    let s = Sink::new();
    s.clock_needs.set(Drive {
        swing: 2,
        emphasis: 0,
    });
    s.train(148_500).unwrap();
    // Swing 2 is this source's most.
    assert_eq!(s.data.borrow()[0x103..0x107], [2 | 4; 4]);
    assert_eq!(s.data.borrow()[0x107..0x109], [0, 1]);
}

#[test]
fn another_link_when_the_first_fails() {
    // Four lanes at the least rate do; a broken pair needs two, faster.
    let s = Sink::new();
    s.good_lanes.set(2);
    let link = s.train(148_500).unwrap();
    assert_eq!((link.rate, link.lanes), (Rate::Hbr, 2));
    // One that wants a fast link that does not work, and none slower fits.
    let s = Sink::new();
    s.fastest.set(Rate::Hbr);
    assert_eq!(s.train(533_250), Err(train::Error::Clock));
    s.dead.set(true);
    assert_eq!(s.train(148_500), Err(train::Error::Sink(Error::NoAnswer)));
    assert_eq!(holds(&Aux(&s), 4), None);
    // A mode no link carries.
    assert_eq!(Sink::new().train(2_000_000), Err(train::Error::Clock));
}

#[test]
fn asleep_and_awake() {
    let s = Sink::new();
    wake(&Aux(&s), false).unwrap();
    assert_eq!(s.data.borrow()[0x600], 2);
    wake(&Aux(&s), true).unwrap();
    assert_eq!(s.data.borrow()[0x600], 1);
    s.dead.set(true);
    assert!(wake(&Aux(&s), true).is_err());
}
