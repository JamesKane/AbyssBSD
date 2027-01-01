// SPDX-License-Identifier: BSD-2-Clause
//! A DisplayPort controller's side channel (chapter 02 §2.1, §2.2, §3.2): one message out and
//! its answer in, for the shared code that speaks to the sink
//! ([`displayport::aux`]).
//!
//! The controller is used as firmware left it, enabled and with its interrupts off: a message
//! is waited for by reading its status. Nothing here resets the channel or touches the
//! transceiver.

use displayport::aux::{Channel, Error, LONGEST};

use crate::Io;
use crate::regs;

/// How long a message may take, in steps of [`STEP_US`]: 50 ms.
const STEPS: u32 = 500;
const STEP_US: u32 = 100;

/// The side channel of DisplayPort controller `dp`.
pub struct Aux<'a> {
    pub io: &'a dyn Io,
    pub dp: usize,
    /// Waits so many microseconds.
    pub pause: &'a dyn Fn(u32),
    /// What the controller raised for the last message.
    pub last: core::cell::Cell<u32>,
}

impl core::fmt::Debug for Aux<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Aux({})", self.dp)
    }
}

impl Aux<'_> {
    fn at(&self, reg: u32) -> u32 {
        regs::DISPLAYPORT[self.dp % regs::DISPLAYPORT.len()] + reg
    }

    /// Whether firmware left the channel enabled and out of reset.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.io.read(self.at(regs::DP_AUX_CTRL)) & 3 == regs::DP_AUX_CTRL_ENABLE
    }
}

impl Aux<'_> {
    /// Reads `into` from `offset` of the I2C device at `device` behind the sink: the offset
    /// as a write, then reads of sixteen bytes, each as a message that another follows, and
    /// one more byte read as the message that ends the transfer.
    ///
    /// On the Radxa Dragon Q8B the controller completes only I2C messages that another
    /// follows; for the one that ends the transfer it raises
    /// [`regs::DP_AUX_WRONG_ADDRESS`], which is not looked at. It sends no message of an
    /// address alone.
    ///
    /// # Errors
    ///
    /// [`Error`].
    pub fn i2c_read(&self, device: u8, offset: u8, into: &mut [u8]) -> Result<(), Error> {
        const WRITE_MORE: u8 = 0x40;
        const READ: u8 = 0x10;
        const READ_MORE: u8 = 0x50;
        const TRIES: usize = 8;
        let ask = |message: &[u8], answer: &mut [u8; LONGEST]| -> Result<usize, Error> {
            for _ in 0..TRIES {
                let n = self.exchange(message, answer)?;
                match answer[0] >> 4 {
                    0 => return Ok(n - 1),
                    // The device said no, or nothing is there.
                    4 => return Err(Error::Refused),
                    _ => (self.pause)(500),
                }
            }
            Err(Error::Busy)
        };
        let mut answer = [0; LONGEST];
        let mut read = || {
            ask(&[WRITE_MORE, 0, device, 0, offset], &mut answer)?;
            for chunk in into.chunks_mut(LONGEST - 4) {
                let length = u8::try_from(chunk.len() - 1).map_err(|_| Error::Channel)?;
                if ask(&[READ_MORE, 0, device, length], &mut answer)? != chunk.len() {
                    return Err(Error::NoAnswer);
                }
                chunk.copy_from_slice(&answer[1..=chunk.len()]);
            }
            Ok(())
        };
        let result = read();
        // The end, whatever happened: a device left waiting answers no more.
        let _ = self.exchange(&[READ, 0, device, 0], &mut [0; LONGEST]);
        result
    }
}

impl Channel for Aux<'_> {
    fn exchange(&self, message: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, Error> {
        let (io, status_at) = (self.io, self.at(regs::DP_INTR_STATUS[0]));
        if message.len() < 3 || message.len() > LONGEST || !self.enabled() {
            return Err(Error::Channel);
        }
        let request = message[0] >> 4;
        let (reads, native, more) = (request & 1 != 0, request & 8 != 0, request & 4 != 0);
        // A message without a length is an I2C address alone.
        let sized = message.len() > 3;
        let data = message.get(4..).unwrap_or(&[]);
        let wanted = if reads && sized {
            usize::from(message[3]) + 1
        } else {
            0
        };
        if wanted > LONGEST - 4 || (reads && !data.is_empty()) {
            return Err(Error::Channel);
        }
        // What an earlier message left raised is forgotten, with the enable bits as they are.
        let stale = io.read(status_at);
        io.write(
            status_at,
            stale & regs::DP_AUX_ENABLES | (stale & regs::DP_AUX_CAUSES) << 1,
        );
        // The four bytes of the header, then what is written.
        let header = [
            message[0],
            message[1],
            message[2],
            message.get(3).copied().unwrap_or(0),
        ];
        for (i, &b) in header.iter().chain(data).enumerate() {
            let first = if i == 0 {
                regs::DP_AUX_DATA_INDEX_WRITE
            } else {
                0
            };
            io.write(self.at(regs::DP_AUX_DATA), u32::from(b) << 8 | first);
        }
        // At most sixteen bytes follow the header.
        let mut go = regs::DP_AUX_TRANS_GO | (3 + u32::try_from(data.len()).unwrap_or(0));
        if !native {
            go |= regs::DP_AUX_TRANS_I2C;
            if more {
                go |= regs::DP_AUX_TRANS_NO_STOP;
                if !sized {
                    go |= regs::DP_AUX_TRANS_NO_ADDRESS;
                }
            }
        }
        io.write(self.at(regs::DP_AUX_TRANS_CTRL), go);
        let mut status = 0;
        for _ in 0..STEPS {
            status = io.read(status_at);
            if status == u32::MAX {
                return Err(Error::Channel);
            }
            if status & regs::DP_AUX_CAUSES != 0 {
                break;
            }
            (self.pause)(STEP_US);
        }
        io.write(
            self.at(regs::DP_AUX_TRANS_CTRL),
            go & !regs::DP_AUX_TRANS_GO,
        );
        io.write(
            status_at,
            status & regs::DP_AUX_ENABLES | (status & regs::DP_AUX_CAUSES) << 1,
        );
        let causes = status & regs::DP_AUX_CAUSES;
        self.last.set(status);
        // The controller keeps the sink's own word to itself: what it raised says which it
        // was. A refusal is told as the sink would, for a native message or an I2C one.
        if causes & regs::DP_AUX_DONE == 0 {
            if causes & regs::DP_AUX_TRANSCEIVER != 0 {
                return Err(Error::Channel);
            }
            if causes & (regs::DP_AUX_REFUSED | regs::DP_AUX_WRONG_ADDRESS) != 0 {
                answer[0] = if native { 0x10 } else { 0x40 };
                return Ok(1);
            }
            return Err(Error::NoAnswer);
        }
        answer[0] = 0;
        if wanted == 0 {
            return Ok(1);
        }
        io.write(
            self.at(regs::DP_AUX_DATA),
            regs::DP_AUX_DATA_INDEX_WRITE | regs::DP_AUX_DATA_READ,
        );
        // The first read gives nothing of this answer.
        let _ = io.read(self.at(regs::DP_AUX_DATA));
        let mut got = 0;
        while got < wanted {
            let v = io.read(self.at(regs::DP_AUX_DATA));
            // A byte says which it is, from 0: one out of turn is past what came.
            if (v >> 16 & 0xFF) as usize != got {
                break;
            }
            answer[1 + got] = v.to_le_bytes()[1];
            got += 1;
        }
        Ok(1 + got)
    }

    fn pause_us(&self, us: u32) {
        (self.pause)(us);
    }
}
