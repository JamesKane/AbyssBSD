// SPDX-License-Identifier: BSD-2-Clause
//! The side channel's messages (VESA DisplayPort 1.4, 2.7 to 2.10): reads and
//! writes of a sink's own data, and I2C through the sink to the monitor's
//! identification. How a message goes out and its answer comes in is the
//! transmitter's.

/// Why a message had no good answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The transmitter could not send, or is gone.
    Channel,
    /// Nothing answered, or not in one piece.
    NoAnswer,
    /// The sink refused, or no device is at the I2C address.
    Refused,
    /// The sink asked for more time, too often.
    Busy,
}

/// The longest message: a header of four bytes, and sixteen of data.
pub const LONGEST: usize = 20;

/// A transmitter's side channel.
pub trait Channel {
    /// Sends `message` and puts the answer in `answer`: how many bytes it has.
    /// Tries again by itself what the wires spoilt.
    ///
    /// # Errors
    ///
    /// [`Error::Channel`] or [`Error::NoAnswer`].
    fn exchange(&self, message: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, Error>;

    fn pause_us(&self, us: u32);
}

/// What a message asks for: its first four bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Request(u8);

impl Request {
    const I2C_WRITE: Self = Self(0);
    const I2C_READ: Self = Self(1);
    const WRITE: Self = Self(8);
    const READ: Self = Self(9);

    /// An I2C transfer that goes on after this message.
    const fn and_more(self) -> Self {
        Self(self.0 | 4)
    }

    const fn native(self) -> bool {
        self.0 & 8 != 0
    }
}

/// The side channel to one sink. One user at a time; the caller sees to that.
#[derive(Debug)]
pub struct Aux<'a, C>(pub &'a C);

const CHUNK: usize = LONGEST - 4;
/// Seven at least, says the standard; a monitor's own I2C device behind the
/// sink may need many more.
const TRIES: u32 = 32;
const BUSY_US: u32 = 500;

impl<C: Channel> Aux<'_, C> {
    /// One message, sent again while the sink asks for time. How many bytes
    /// came back.
    fn ask(
        &self,
        request: Request,
        address: u32,
        data: &[u8],
        into: &mut [u8],
    ) -> Result<usize, Error> {
        let mut message = [0; LONGEST];
        let [_, high, middle, low] = address.to_be_bytes();
        message[..3].copy_from_slice(&[request.0 << 4 | high & 0xf, middle, low]);
        let length = data.len().max(into.len());
        // Without a length, it is the I2C address alone.
        let mut end = 3;
        if length > 0 {
            message[3] = u8::try_from(length - 1).map_err(|_| Error::Channel)?;
            end = 4 + data.len();
            message
                .get_mut(4..end)
                .ok_or(Error::Channel)?
                .copy_from_slice(data);
        }
        for _ in 0..TRIES {
            let mut answer = [0; LONGEST];
            let n = self.0.exchange(&message[..end], &mut answer)?;
            let code = answer[0] >> 4;
            // The sink's own word first; behind it the I2C device's.
            let code = match code & 3 {
                0 if !request.native() => code >> 2,
                own => own,
            };
            match code {
                0 => {
                    let got = n.saturating_sub(1).min(into.len());
                    into[..got].copy_from_slice(&answer[1..=got]);
                    return Ok(got);
                }
                1 => return Err(Error::Refused),
                _ => self.0.pause_us(BUSY_US),
            }
        }
        Err(Error::Busy)
    }

    /// Reads the sink's data from `address` on.
    ///
    /// # Errors
    ///
    /// [`Error`].
    pub fn read(&self, address: u32, into: &mut [u8]) -> Result<(), Error> {
        for (chunk, at) in into.chunks_mut(CHUNK).zip((address..).step_by(CHUNK)) {
            if self.ask(Request::READ, at, &[], chunk)? != chunk.len() {
                return Err(Error::NoAnswer);
            }
        }
        Ok(())
    }

    /// Writes the sink's data from `address` on.
    ///
    /// # Errors
    ///
    /// [`Error`].
    pub fn write(&self, address: u32, data: &[u8]) -> Result<(), Error> {
        for (chunk, at) in data.chunks(CHUNK).zip((address..).step_by(CHUNK)) {
            self.ask(Request::WRITE, at, chunk, &mut [])?;
        }
        Ok(())
    }

    /// Reads `into` from `offset` of the I2C device at `device` behind the
    /// sink. With `segment`, that 256-byte part of a monitor's identification.
    ///
    /// # Errors
    ///
    /// [`Error`].
    pub fn i2c_read(
        &self,
        device: u8,
        segment: Option<u8>,
        offset: u8,
        into: &mut [u8],
    ) -> Result<(), Error> {
        /// Where a monitor takes the segment (E-DDC).
        const SEGMENT: u8 = 0x30;
        let write = Request::I2C_WRITE.and_more();
        let (device, segment_at) = (u32::from(device), u32::from(SEGMENT));
        let mut parts = || {
            if let Some(segment) = segment {
                self.ask(write, segment_at, &[], &mut [])?;
                self.ask(write, segment_at, &[segment], &mut [])?;
            }
            self.ask(write, device, &[], &mut [])?;
            self.ask(write, device, &[offset], &mut [])?;
            // The start of the read.
            let read = Request::I2C_READ.and_more();
            self.ask(read, device, &[], &mut [])?;
            for chunk in into.chunks_mut(CHUNK) {
                // An answer may be a part; the rest is asked for.
                let mut done = 0;
                while done < chunk.len() {
                    match self.ask(read, device, &[], &mut chunk[done..])? {
                        0 => return Err(Error::NoAnswer),
                        n => done += n,
                    }
                }
            }
            Ok(())
        };
        let result = parts();
        // The stop, whatever happened: a device left waiting answers no more.
        let stop = self.ask(Request::I2C_READ, device, &[], &mut []);
        result.and(stop.map(|_| ()))
    }
}
