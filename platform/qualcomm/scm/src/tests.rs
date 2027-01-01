// SPDX-License-Identifier: BSD-2-Clause
//! The calls against a secure world made up for them.

use std::cell::{Cell, RefCell};
use std::vec;
use std::vec::Vec;

use crate::call::{Arg, BUSY_RETRIES, Call, Error, Monitor, PATIENCE, Registers, call};
use crate::start::{
    Peripheral, StartError, VideoProtection, allow_table_switches, available, protect_video, start,
    supported,
};

/// Answers from a list, and keeps what it was asked.
#[derive(Default)]
struct Fake {
    answers: RefCell<Vec<Registers>>,
    asked: RefCell<Vec<Registers>>,
    paused: Cell<u64>,
}

impl Fake {
    fn new(answers: &[Registers]) -> Self {
        let f = Self::default();
        f.answers.borrow_mut().extend(answers.iter().rev());
        f
    }
}

impl Monitor for Fake {
    fn smc(&self, regs: &Registers) -> Registers {
        self.asked.borrow_mut().push(*regs);
        self.answers.borrow_mut().pop().expect("a call too many")
    }
    fn pause(&self, ms: u64) {
        self.paused.set(self.paused.get() + ms);
    }
}

fn status(x0: i32) -> Registers {
    let mut r = [0; 8];
    r[0] = i64::from(x0).cast_unsigned();
    r
}

fn result(x1: u64) -> Registers {
    let mut r = [0; 8];
    r[1] = x1;
    r
}

/// The numbers OpenBSD's and the port's macros give.
#[test]
fn function_numbers() {
    assert_eq!(Call::InitImage.function(), 0x4200_0201);
    assert_eq!(Call::MemorySetup.function(), 0x4200_0202);
    assert_eq!(Call::AuthenticateAndReset.function(), 0x4200_0205);
    assert_eq!(Call::IsSupported.function(), 0x4200_0207);
    assert_eq!(Call::IsCallAvailable.function(), 0x4200_0601);
    assert_eq!(Call::IsCallAvailable.asked(), 0x0200_0601);
    assert_eq!(Call::AllowTableSwitches.function(), 0x4200_0C1B);
    assert_eq!(Call::ProtectVideo.function(), 0x4200_0C08);
}

/// The call that stops a processor hangs the machine: it is not among those made.
#[test]
fn nothing_stops_a_processor() {
    assert!(Call::ALL.iter().all(|c| c.function() != 0x4200_0206));
}

#[test]
fn questions() {
    let f = Fake::new(&[result(1), result(0)]);
    assert_eq!(available(&f, Call::InitImage), Ok(true));
    assert_eq!(supported(&f, Peripheral::Adsp), Ok(false));
    let asked = f.asked.borrow();
    assert_eq!(asked[0], [0x4200_0601, 1, 0x0200_0201, 0, 0, 0, 0, 0]);
    assert_eq!(asked[1], [0x4200_0207, 1, 1, 0, 0, 0, 0, 0]);
}

/// An interrupted call is made again with the status in `x0`, the firmware's `x6`, and its own
/// arguments.
#[test]
fn an_interrupted_call_goes_on() {
    let again = |x6| [1, 77, 78, 79, 80, 81, x6, 82];
    let f = Fake::new(&[again(0xabc), again(0xdef), result(5)]);
    let args = [Arg::Value(1), Arg::Buffer(0x9000)];
    assert_eq!(call(&f, Call::InitImage, &args), Ok([5, 0, 0]));
    assert_eq!(
        *f.asked.borrow(),
        vec![
            [0x4200_0201, 0x82, 1, 0x9000, 0, 0, 0, 0],
            [1, 0x82, 1, 0x9000, 0, 0, 0xabc, 0],
            [1, 0x82, 1, 0x9000, 0, 0, 0xdef, 0],
        ]
    );
    assert_eq!(f.paused.get(), 0);
}

/// The status is the low half of the register there too.
#[test]
fn an_interruption_with_an_upper_half() {
    let mut r = status(1);
    r[0] |= 0xdead << 32;
    let f = Fake::new(&[r, result(1)]);
    assert_eq!(available(&f, Call::InitImage), Ok(true));
    assert_eq!(f.asked.borrow()[1][0], 1);
}

/// One that is interrupted without end does not keep the CPU, and is not given up.
#[test]
fn a_long_call_lets_others_run() {
    let mut answers = vec![status(1); PATIENCE as usize + 3];
    answers.push(result(0));
    let f = Fake::new(&answers);
    assert!(call(&f, Call::AuthenticateAndReset, &[Arg::Value(1)]).is_ok());
    assert_eq!(f.paused.get(), 3);
}

/// A busy firmware is asked anew, from the start, and not for ever.
#[test]
fn busy() {
    let f = Fake::new(&[status(-12), status(1), status(-12), result(1)]);
    assert_eq!(available(&f, Call::InitImage), Ok(true));
    let first: Vec<u64> = f.asked.borrow().iter().map(|r| r[0]).collect();
    assert_eq!(first, [0x4200_0601, 0x4200_0601, 1, 0x4200_0601]);
    assert_eq!(f.paused.get(), 60);

    let f = Fake::new(&vec![status(-12); BUSY_RETRIES as usize + 1]);
    assert_eq!(available(&f, Call::InitImage), Err(Error::Busy));
}

#[test]
fn errors() {
    for (x0, e) in [
        (-2, Error::Argument),
        (-3, Error::Address),
        (-4, Error::Unsupported),
        (-5, Error::NoMemory),
        (-1, Error::Status(-1)),
        (6, Error::Status(6)),
    ] {
        assert_eq!(
            available(&Fake::new(&[status(x0)]), Call::InitImage),
            Err(e)
        );
    }
    // Firmware that leaves the upper half of the register alone.
    let mut r = status(0);
    r[0] = 0xffff_fffc;
    assert_eq!(
        available(&Fake::new(&[r]), Call::InitImage),
        Err(Error::Unsupported)
    );
    // More arguments than registers: not asked at all.
    let f = Fake::default();
    assert_eq!(
        call(&f, Call::InitImage, &[Arg::Value(0); 5]),
        Err(Error::Argument)
    );
}

/// The image goes in after the firmware knows where it is, and before it is checked.
#[test]
fn the_order_of_a_start() {
    let f = Fake::new(&[result(0); 3]);
    let mut loaded_after = None;
    let r = start(
        &f,
        Peripheral::Adsp,
        0x5000,
        (0x86c0_0000, 0x200_0000),
        &mut || {
            loaded_after = Some(f.asked.borrow().len());
        },
    );
    assert_eq!(r, Ok(()));
    assert_eq!(loaded_after, Some(2));
    assert_eq!(
        *f.asked.borrow(),
        vec![
            [0x4200_0201, 0x82, 1, 0x5000, 0, 0, 0, 0],
            [0x4200_0202, 3, 1, 0x86c0_0000, 0x200_0000, 0, 0, 0],
            [0x4200_0205, 1, 1, 0, 0, 0, 0, 0],
        ]
    );
}

/// A refusal, by the call's status or by its own, ends the start there.
#[test]
fn a_refused_step_is_the_last() {
    let steps = [
        Call::InitImage,
        Call::MemorySetup,
        Call::AuthenticateAndReset,
    ];
    for (n, &step) in steps.iter().enumerate() {
        for (answer, e) in [
            (status(-4), Error::Unsupported),
            (result(9), Error::Status(9)),
        ] {
            let mut answers = vec![result(0); n];
            answers.push(answer);
            let f = Fake::new(&answers);
            let mut loaded = false;
            let r = start(&f, Peripheral::Adsp, 0x5000, (0x1000, 0x1000), &mut || {
                loaded = true;
            });
            assert_eq!(r, Err(StartError::Refused(step, e)));
            assert_eq!(f.asked.borrow().len(), n + 1);
            assert_eq!(loaded, n == 2);
        }
    }
}

/// The graphics processor's bank is named under a mask of all ones, and the call's status is
/// its whole answer.
#[test]
fn table_switches_are_allowed_for_one_bank() {
    let f = Fake::new(&[result(7)]);
    assert_eq!(allow_table_switches(&f, 0), Ok(()));
    let asked = f.asked.borrow();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0][..6],
        [
            0x4200_0C1B,
            4,
            0xFFFF_0000,
            0xFFFF_FFFF,
            0xFFFF_FFFF,
            0xFFFF_FFFF
        ]
    );
    let f = Fake::new(&[status(-4)]);
    assert_eq!(allow_table_switches(&f, 0), Err(Error::Unsupported));
    assert_eq!(Peripheral::Gpu.id(), 13);
}

/// The video codec's protected addresses: four values, as the Iris specification has them
/// (01 §4.2).
#[test]
fn the_video_codecs_protected_addresses() {
    let f = Fake::new(&[result(0)]);
    let p = VideoProtection {
        all: (0, 0x2580_0000),
        not_pictures: (0x0100_0000, 0x2480_0000),
    };
    assert_eq!(protect_video(&f, p), Ok(()));
    // Its own status counts.
    assert!(protect_video(&Fake::new(&[result(1)]), p).is_err());
    let asked = f.asked.borrow();
    assert_eq!(
        asked[0][..6],
        [0x4200_0C08, 4, 0, 0x2580_0000, 0x0100_0000, 0x2480_0000]
    );
    assert_eq!(Peripheral::Video.id(), 9);
}
