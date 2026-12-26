// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's GENI UART (a `QUPv3` serial engine running the UART protocol):
//! output polled, input polled or by interrupt.
//!
//! The engine has two halves that run commands: the primary one sends, the
//! secondary one receives. Firmware leaves the speed, the framing, the FIFO
//! packing (one to four bytes in each 32-bit word, lowest first) and a running
//! receive command, and all of that stays; the packing is read from the
//! engine. Sending is a command for a number of bytes, then the words.
//!
//! Written from the clean-room specification `specs/qcom-sc8280xp`, 01 §2
//! and §3. FreeBSD 15.2 has no driver for it.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use core::sync::atomic::{AtomicU64, Ordering};

/// The receive and transmit FIFOs' packing, two registers each.
const RX_PACKING: usize = 0x020;
const TX_PACKING: usize = 0x028;
/// `SE_GENI_STATUS`: which halves run a command.
const STATUS: usize = 0x040;
const STATUS_M_ACTIVE: u32 = 1 << 0;
const STATUS_S_ACTIVE: u32 = 1 << 12;
const TX_TRANS_LEN: usize = 0x270;
const LOOPBACK: usize = 0x290;
const M_CMD0: usize = 0x600;
const M_CMD_CTRL: usize = 0x604;
const M_IRQ_STATUS: usize = 0x610;
const M_IRQ_EN: usize = 0x614;
const M_IRQ_CLEAR: usize = 0x618;
const S_CMD0: usize = 0x630;
const S_IRQ_STATUS: usize = 0x640;
const S_IRQ_EN: usize = 0x644;
const S_IRQ_CLEAR: usize = 0x648;
const TX_FIFO: usize = 0x700;
const RX_FIFO: usize = 0x780;
const RX_FIFO_STATUS: usize = 0x804;
const RX_WATERMARK: usize = 0x810;
/// `SE_IRQ_EN`: which sources reach the engine's interrupt line.
const SE_IRQ_EN: usize = 0xe14;

/// `UART_START_TX` and `UART_START_READ`: opcode 1 of either half.
const CMD_START: u32 = 1 << 27;
const CTRL_CANCEL: u32 = 1 << 1;
const CTRL_ABORT: u32 = 1 << 2;
/// The words waiting in the receive FIFO.
const RX_WORDS: u32 = 0x01ff_ffff;
/// The last word waiting is the end of what came in one go, and how many of
/// its bytes are data (0: all).
const RX_LAST: u32 = 1 << 31;
const RX_LAST_VALID: u32 = 7 << 28;
/// `RX_FIFO_WATERMARK` and `RX_FIFO_LAST`, at the same bits in both halves.
const RX_INTERRUPTS: u32 = (1 << 26) | (1 << 27);
/// `SEC_IRQ`: the secondary half's interrupts, through the primary's.
const M_SEC_IRQ: u32 = 1 << 31;
/// `GENI_M` and `GENI_S` in `SE_IRQ_EN`.
const SE_IRQ_GENI: u32 = (1 << 2) | (1 << 3);

/// Bytes in one command: they fit the transmit FIFO's 16 words with one byte
/// in each.
const TX_DEPTH: usize = 16;

/// Polls before giving up on a stuck transmitter. A full FIFO takes 1.4 ms
/// at 115200, and a poll is an uncached read of 100 ns or so.
const SPIN_LIMIT: u32 = 200_000;

/// The engine's registers, by byte offset: 32-bit accesses only.
pub trait Registers {
    /// Reads the register at `offset`.
    fn read(&self, offset: usize) -> u32;
    /// Writes the register at `offset`.
    fn write(&self, offset: usize, v: u32);
}

impl Registers for regs::Mmio {
    fn read(&self, offset: usize) -> u32 {
        self.read32(offset)
    }
    fn write(&self, offset: usize, v: u32) {
        self.write32(offset, v);
    }
}

/// A GENI serial engine running as a UART.
#[derive(Debug)]
pub struct Uart<R = regs::Mmio> {
    regs: R,
    /// Bytes in a word of the transmit FIFO.
    tx_word: usize,
    /// Bytes in a word of the receive FIFO.
    rx_word: u32,
    /// Bytes taken from the receive FIFO and not returned yet: the bytes,
    /// next one lowest, and from bit 32 how many. The callers hold the
    /// console's lock, so the order does not matter.
    taken: AtomicU64,
}

/// Bytes in a FIFO word, from the packing registers at `offset`: up to four
/// 10-bit vectors, two in each register, of which bit 0 marks the last.
fn bytes_per_word<R: Registers>(regs: &R, offset: usize) -> u32 {
    let (a, b) = (regs.read(offset), regs.read(offset + 4));
    match (a & 1, a >> 10 & 1, b & 1) {
        (1, ..) => 1,
        (_, 1, _) => 2,
        (_, _, 1) => 3,
        _ => 4,
    }
}

impl<R: Registers> Uart<R> {
    /// Takes over a UART firmware already configured, and starts receiving
    /// if firmware does not.
    pub fn init(regs: R) -> Self {
        let u = Self {
            tx_word: bytes_per_word(&regs, TX_PACKING) as usize,
            rx_word: bytes_per_word(&regs, RX_PACKING),
            taken: AtomicU64::new(0),
            regs,
        };
        if u.regs.read(STATUS) & STATUS_S_ACTIVE == 0 {
            u.regs.write(S_CMD0, CMD_START);
        }
        u
    }

    /// Waits for the last send to end; whether it did.
    fn sent(&self) -> bool {
        for _ in 0..SPIN_LIMIT {
            if self.regs.read(STATUS) & STATUS_M_ACTIVE == 0 {
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }

    /// Whether the transmitter is free, after canceling and then aborting a
    /// send that does not end.
    fn ready(&self) -> bool {
        self.sent()
            || [CTRL_CANCEL, CTRL_ABORT].into_iter().any(|c| {
                self.regs.write(M_CMD_CTRL, c);
                self.sent()
            })
    }

    /// Sends up to a FIFO's worth of bytes with one command. A transmitter
    /// that stays stuck loses them.
    fn send(&self, bytes: &[u8]) {
        debug_assert!(bytes.len() <= TX_DEPTH);
        if bytes.is_empty() || !self.ready() {
            return;
        }
        // No more than the FIFO's depth, so it fits.
        self.regs
            .write(TX_TRANS_LEN, u32::try_from(bytes.len()).unwrap_or(0));
        self.regs.write(M_CMD0, CMD_START);
        for word in bytes.chunks(self.tx_word) {
            let mut w = [0; 4];
            w[..word.len()].copy_from_slice(word);
            self.regs.write(TX_FIFO, u32::from_le_bytes(w));
        }
    }

    /// Sends one byte, after those before it.
    pub fn put(&self, b: u8) {
        self.send(&[b]);
    }

    /// The next byte of the word taken last, or of the FIFO's next word.
    fn take(&self) -> Option<u8> {
        let taken = self.taken.load(Ordering::Relaxed);
        let (mut bytes, mut n) = (taken & 0xffff_ffff, taken >> 32);
        if n == 0 {
            let s = self.regs.read(RX_FIFO_STATUS);
            let words = s & RX_WORDS;
            if words == 0 {
                return None;
            }
            // Only the last word can be partly filled.
            let valid = (s & RX_LAST_VALID) >> 28;
            n = u64::from(if words == 1 && s & RX_LAST != 0 && valid != 0 {
                valid.min(self.rx_word)
            } else {
                self.rx_word
            });
            bytes = u64::from(self.regs.read(RX_FIFO));
        }
        self.taken
            .store((n - 1) << 32 | bytes >> 8, Ordering::Relaxed);
        Some(bytes.to_le_bytes()[0])
    }

    /// A received byte, if one is waiting.
    ///
    /// The receive interrupt's status stays set until cleared, and is set
    /// again while the FIFO has a word. So it is cleared once the FIFO is
    /// empty, and the FIFO looked at again: a byte that came in between is
    /// returned, and a later one interrupts.
    pub fn get(&self) -> Option<u8> {
        self.take().or_else(|| {
            let s = self.regs.read(S_IRQ_STATUS);
            let m = self.regs.read(M_IRQ_STATUS);
            if s != 0 {
                self.regs.write(S_IRQ_CLEAR, s);
            }
            if m != 0 {
                self.regs.write(M_IRQ_CLEAR, m);
            }
            if s | m == 0 { None } else { self.take() }
        })
    }

    /// Loops what is sent back to the receiver instead of the line (for
    /// tests of the receive path).
    pub fn set_loopback(&self, on: bool) {
        self.regs.write(LOOPBACK, u32::from(on));
    }

    /// Interrupts when data arrives: from the first word in the FIFO.
    pub fn enable_rx_interrupt(&self) {
        self.regs.write(RX_WATERMARK, 1);
        self.regs
            .write(SE_IRQ_EN, self.regs.read(SE_IRQ_EN) | SE_IRQ_GENI);
        self.set_rx_interrupt(true);
    }

    /// Masks the receive interrupts (`false`) while what was read waits
    /// to be taken, leaving new bytes in the FIFO; unmasked, bytes
    /// waiting there raise them again.
    pub fn set_rx_interrupt(&self, on: bool) {
        let (m, s) = if on {
            (M_SEC_IRQ | RX_INTERRUPTS, RX_INTERRUPTS)
        } else {
            (0, 0)
        };
        self.regs.write(S_IRQ_EN, s);
        self.regs.write(M_IRQ_EN, m);
    }
}

impl<R: Registers> core::fmt::Write for Uart<R> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let mut buf = [0u8; TX_DEPTH];
        let mut n = 0;
        for b in s.bytes() {
            // Room for a line's end, which is two bytes.
            if n + 2 > TX_DEPTH {
                self.send(&buf[..n]);
                n = 0;
            }
            if b == b'\n' {
                buf[n] = b'\r';
                n += 1;
            }
            buf[n] = b;
            n += 1;
        }
        self.send(&buf[..n]);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
