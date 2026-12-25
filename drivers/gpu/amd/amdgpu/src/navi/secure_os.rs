// SPDX-License-Identifier: MIT
// Copyright 2018-2024 Advanced Micro Devices, Inc. All rights reserved.
// Copyright (c) 2026 The AbyssBSD Project
//! Starting Navi 22's security processor (version 11.0.11; the reference's
//! `psp_v11_0.c` and `amdgpu_psp.c`). At power-on only its bootloader runs,
//! and the driver gives that the parts of the secure OS one after another.
//! From there on it is spoken to as [`crate::rdna2::psp`] does.

use crate::gcfw::{Error as FileError, header, le32};
use crate::rdna2::psp::{C2PMSG_81, Memory, Wait};
use crate::regs::Window;

/// `C2PMSG_35`: the bootloader's command, and in bit 31 that it is ready.
pub const C2PMSG_35: usize = 0x5818c;
/// `C2PMSG_36`: the staging buffer's address, in MiB.
pub const C2PMSG_36: usize = 0x58190;

/// The staging buffer: 1 MiB, aligned to that.
pub const STAGING_BYTES: usize = 1 << 20;

/// The parts of the secure OS's file (`navy_flounder_sos.bin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts<'a> {
    pub key_database: &'a [u8],
    pub rollback_table: &'a [u8],
    pub system_driver: &'a [u8],
    pub secure_os: &'a [u8],
    /// The table of contents, for the ring's `LOAD_TOC`.
    pub contents: &'a [u8],
}

/// Finds the parts in `file` (header version 1.3): each is described by its
/// version, its offset in the payload and its size.
///
/// # Errors
///
/// [`FileError`] for a file that is not of that version, or a part that is
/// missing, outside the payload or too big for the staging buffer.
pub fn parts(file: &[u8]) -> Result<Parts<'_>, FileError> {
    let h = header(file, true)?;
    if (h.major, h.minor) != (1, 3) {
        return Err(FileError::Version);
    }
    let slice = |offset: usize, size: usize| {
        let end = offset.checked_add(size).ok_or(FileError::Range)?;
        if size == 0 || size > STAGING_BYTES {
            return Err(FileError::Range);
        }
        h.payload.get(offset..end).ok_or(FileError::Range)
    };
    let number = |at: usize| Ok(le32(file, at).ok_or(FileError::Short)? as usize);
    let part = |at: usize| slice(number(at + 4)?, number(at + 8)?);
    Ok(Parts {
        // The system driver has no description: it is what comes before the
        // secure OS.
        system_driver: slice(0, number(0x24)?)?,
        secure_os: part(0x20)?,
        contents: part(0x2c)?,
        key_database: part(0x38)?,
        rollback_table: part(0x44)?,
    })
}

/// A step of the bootloader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    KeyDatabase,
    RollbackTable,
    SystemDriver,
    SecureOs,
}

impl Step {
    const fn command(self) -> u32 {
        match self {
            Self::KeyDatabase => 0x0008_0000,
            Self::RollbackTable => 0x1000_0000,
            Self::SystemDriver => 0x0001_0000,
            Self::SecureOs => 0x0002_0000,
        }
    }
}

/// Why the secure OS was not started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The staging buffer is not aligned to 1 MiB, or beyond 32 bits of them.
    Staging,
    /// The bootloader was not ready for the step.
    NotReady(Step),
    /// It did not finish the step.
    Unfinished(Step),
}

/// Whether the secure OS runs.
pub fn running<W: Window + ?Sized>(w: &W) -> bool {
    !matches!(w.read32(C2PMSG_81), 0 | u32::MAX)
}

/// Starts the secure OS unless it runs, through the staging buffer at GPU
/// address `staging`. Returns whether it had to.
///
/// # Errors
///
/// [`Error`]; only a reset of the chip brings the bootloader back then.
pub fn start<W: Window + ?Sized, M: Memory + ?Sized>(
    w: &W,
    m: &M,
    parts: &Parts<'_>,
    staging: u64,
    wait: Wait,
    pause_us: &dyn Fn(u32),
) -> Result<bool, Error> {
    if running(w) {
        return Ok(false);
    }
    if !staging.is_multiple_of(STAGING_BYTES as u64) {
        return Err(Error::Staging);
    }
    let address = u32::try_from(staging / STAGING_BYTES as u64).map_err(|_| Error::Staging)?;
    let poll = |done: &dyn Fn() -> bool| {
        (0..wait.polls).any(|_| {
            done() || {
                pause_us(wait.pause_us);
                false
            }
        })
    };
    let ready = || {
        let v = w.read32(C2PMSG_35);
        v != u32::MAX && v >> 31 != 0
    };
    for (step, data) in [
        (Step::KeyDatabase, parts.key_database),
        (Step::RollbackTable, parts.rollback_table),
        (Step::SystemDriver, parts.system_driver),
        (Step::SecureOs, parts.secure_os),
    ] {
        if !poll(&ready) {
            return Err(Error::NotReady(step));
        }
        // The rest of the buffer is zero, as the reference leaves it.
        let zeros = [0; 1024];
        for at in (0..STAGING_BYTES).step_by(zeros.len()) {
            m.write(staging + at as u64, &zeros);
        }
        let (words, rest) = data.as_chunks::<4>();
        let whole = words.len() * 4;
        m.write(staging, &data[..whole]);
        if !rest.is_empty() {
            let mut last = [0; 4];
            last[..rest.len()].copy_from_slice(rest);
            m.write(staging + whole as u64, &last);
        }
        m.flush();
        w.write32(C2PMSG_36, address);
        w.write32(C2PMSG_35, step.command());
        let done = if step == Step::SecureOs {
            // The reference waits here before it looks.
            pause_us(20_000);
            poll(&|| running(w))
        } else {
            poll(&ready)
        };
        if !done {
            return Err(Error::Unfinished(step));
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;
    use core::cell::{Cell, RefCell};

    const WAIT: Wait = Wait {
        polls: 3,
        pause_us: 1,
    };

    fn put(f: &mut [u8], at: usize, v: usize) {
        f[at..at + 4].copy_from_slice(&u32::try_from(v).unwrap().to_le_bytes());
    }

    /// A file with parts of 8, 12, 4, 8 and 5 bytes: the system driver, the
    /// secure OS, the contents, the keys, the rollback table.
    fn file() -> Vec<u8> {
        let mut payload = Vec::new();
        for (fill, n) in [(1u8, 8), (2, 12), (3, 4), (4, 8), (5, 5)] {
            payload.extend(vec![fill; n]);
        }
        let mut f = vec![0; 0x100];
        put(&mut f, 0, 0x100 + payload.len());
        put(&mut f, 4, 0x74);
        f[8] = 1;
        f[10] = 3;
        put(&mut f, 0x14, payload.len());
        put(&mut f, 0x18, 0x100);
        for (at, offset, size) in [(0x20, 8, 12), (0x2c, 20, 4), (0x38, 24, 8), (0x44, 32, 5)] {
            put(&mut f, at + 4, offset);
            put(&mut f, at + 8, size);
        }
        f.extend(payload);
        f
    }

    /// A bootloader that takes each command and records what was staged.
    struct Model {
        staged: RefCell<Vec<u8>>,
        address: Cell<u32>,
        taken: RefCell<Vec<(u32, Vec<u8>)>>,
        sos: Cell<u32>,
        /// The command it hangs on.
        stuck: u32,
        ready: Cell<bool>,
    }

    impl Model {
        fn new(stuck: u32) -> Self {
            Self {
                staged: RefCell::new(vec![0xee; STAGING_BYTES]),
                address: Cell::new(0),
                taken: RefCell::new(Vec::new()),
                sos: Cell::new(0),
                stuck,
                ready: Cell::new(true),
            }
        }
    }

    const STAGING: u64 = 0x80_0a10_0000;

    impl Window for Model {
        fn read32(&self, o: usize) -> u32 {
            match o {
                C2PMSG_35 => u32::from(self.ready.get()) << 31,
                C2PMSG_81 => self.sos.get(),
                _ => 0,
            }
        }
        fn write32(&self, o: usize, v: u32) {
            match o {
                C2PMSG_36 => self.address.set(v),
                C2PMSG_35 => {
                    assert_eq!(self.address.get(), 0x800a1);
                    let staged = self.staged.borrow();
                    let end = staged.iter().rposition(|b| *b != 0).unwrap() + 1;
                    self.taken.borrow_mut().push((v, staged[..end].to_vec()));
                    self.ready.set(v != self.stuck);
                    if v == 0x2_0000 && v != self.stuck {
                        self.sos.set(0x22_100c);
                    }
                }
                _ => {}
            }
        }
    }

    impl Memory for Model {
        fn write(&self, gpu: u64, data: &[u8]) {
            assert_eq!(data.len() % 4, 0, "whole words only");
            let at = usize::try_from(gpu - STAGING).unwrap();
            self.staged.borrow_mut()[at..at + data.len()].copy_from_slice(data);
        }
        fn read32(&self, _: u64) -> u32 {
            0
        }
        fn flush(&self) {}
        fn invalidate(&self) {}
    }

    #[test]
    fn the_parts_go_to_the_bootloader_in_its_order() {
        let f = file();
        let p = parts(&f).unwrap();
        assert_eq!(p.contents, [3; 4]);
        let m = Model::new(0);
        assert_eq!(start(&m, &m, &p, STAGING, WAIT, &|_| {}), Ok(true));
        assert_eq!(
            *m.taken.borrow(),
            [
                (0x8_0000, vec![4; 8]),
                (0x1000_0000, vec![5; 5]),
                (0x1_0000, vec![1; 8]),
                (0x2_0000, vec![2; 12]),
            ]
        );
        // Running now: nothing is sent again.
        assert_eq!(start(&m, &m, &p, STAGING, WAIT, &|_| {}), Ok(false));
        assert_eq!(m.taken.borrow().len(), 4);
    }

    #[test]
    fn a_bootloader_that_stops_is_reported_with_the_step() {
        let f = file();
        let p = parts(&f).unwrap();
        for (stuck, step) in [
            (0x1000_0000, Step::RollbackTable),
            (0x2_0000, Step::SecureOs),
        ] {
            let m = Model::new(stuck);
            assert_eq!(
                start(&m, &m, &p, STAGING, WAIT, &|_| {}),
                Err(Error::Unfinished(step))
            );
        }
        let m = Model::new(0);
        m.ready.set(false);
        assert_eq!(
            start(&m, &m, &p, STAGING, WAIT, &|_| {}),
            Err(Error::NotReady(Step::KeyDatabase))
        );
        assert_eq!(
            start(&m, &m, &p, STAGING + 4096, WAIT, &|_| {}),
            Err(Error::Staging)
        );
        assert!(m.taken.borrow().is_empty());
    }

    #[test]
    fn a_bad_file_is_refused() {
        assert_eq!(parts(&[]), Err(FileError::Short));
        let mut f = file();
        f[10] = 2;
        assert_eq!(parts(&f), Err(FileError::Version));
        for at in [0x24, 0x28, 0x30, 0x40, 0x4c] {
            for bad in [0xffff_ff00, 0x20_0000] {
                let mut f = file();
                put(&mut f, at, bad);
                assert_eq!(parts(&f), Err(FileError::Range), "{at:#x} {bad:#x}");
            }
        }
        let mut f = file();
        put(&mut f, 0x40, 0);
        assert_eq!(parts(&f), Err(FileError::Range));
    }
}
