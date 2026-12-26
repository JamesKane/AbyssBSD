// SPDX-License-Identifier: BSD-2-Clause
//! A GENI serial engine running the I2C protocol, over its registers.

use core::sync::atomic::{AtomicU32, Ordering};

use bus::i2c::{Msg, Op, Wait};
use bus::provider::ProviderError;
use regs::Mmio32;
use sched::Sleepable;

/// The registers, by byte offset.
pub mod reg {
    /// Bit 0: the primary half runs a command.
    pub const STATUS: usize = 0x040;
    /// The bus clock's divider, in bits 15:4.
    pub const SER_M_CLK_CFG: usize = 0x048;
    /// The protocol loaded, in bits 15:8.
    pub const FW_REVISION: usize = 0x068;
    /// How the FIFOs' words are packed.
    pub const BYTE_GRANULARITY: usize = 0x254;
    /// 0: data goes through the FIFOs.
    pub const DMA_MODE_EN: usize = 0x258;
    /// The bytes' places in a sent word.
    pub const TX_PACKING: [usize; 2] = [0x260, 0x264];
    /// The bytes to send.
    pub const TX_TRANS_LEN: usize = 0x26c;
    /// The bytes to receive.
    pub const RX_TRANS_LEN: usize = 0x270;
    /// The bus clock's period, in bits 9:0.
    pub const SCL_COUNTERS: usize = 0x278;
    /// The bytes' places in a received word.
    pub const RX_PACKING: [usize; 2] = [0x284, 0x288];
    /// The primary half's command; writing it starts one.
    pub const M_CMD0: usize = 0x600;
    /// Cancels or aborts it.
    pub const M_CMD_CTRL: usize = 0x604;
    /// The primary half's interrupts: raised, on, and cleared by writing.
    pub const M_IRQ_STATUS: usize = 0x610;
    /// Which are on.
    pub const M_IRQ_EN: usize = 0x614;
    /// Writing a bit clears it.
    pub const M_IRQ_CLEAR: usize = 0x618;
    /// Writing a bit turns it off.
    pub const M_IRQ_EN_CLEAR: usize = 0x620;
    /// The secondary half's, which I2C does not use.
    pub const S_IRQ_EN: usize = 0x644;
    /// The FIFO of words to send.
    pub const TX_FIFO: usize = 0x700;
    /// The FIFO of words received.
    pub const RX_FIFO: usize = 0x780;
    /// The words waiting to be sent.
    pub const TX_FIFO_STATUS: usize = 0x800;
    /// The words waiting to be read.
    pub const RX_FIFO_STATUS: usize = 0x804;
    /// The words received that raise [`IRQ_RX_WATERMARK`].
    pub const RX_WATERMARK: usize = 0x810;
    /// Which halves reach the interrupt line.
    pub const IRQ_EN: usize = 0xe1c;
    /// The depth of the FIFO to send, in bits 21:16.
    pub const HW_PARAM_0: usize = 0xe24;
    /// And of the one received into.
    pub const HW_PARAM_1: usize = 0xe28;

    /// The command ended.
    pub const IRQ_CMD_DONE: u32 = 1 << 0;
    /// The target did not acknowledge.
    pub const IRQ_NACK: u32 = 1 << 10;
    /// The receive FIFO reached its mark.
    pub const IRQ_RX_WATERMARK: u32 = 1 << 26;

    /// `M_CMD0`: write to the target.
    pub const CMD_WRITE: u32 = 1 << 27;
    /// `M_CMD0`: read from it.
    pub const CMD_READ: u32 = 2 << 27;
    /// `M_CMD0`: the target's address.
    pub const CMD_ADDRESS_SHIFT: u32 = 9;
    /// `M_CMD0`: keep the bus at the end, for a repeated START.
    pub const CMD_STRETCH: u32 = 1 << 2;

    /// `M_CMD_CTRL`: abort.
    pub const CTRL_ABORT: u32 = 1 << 1;
    /// `M_CMD_CTRL`: cancel.
    pub const CTRL_CANCEL: u32 = 1 << 2;
}

/// The window the registers need.
pub const WINDOW: usize = reg::HW_PARAM_1 + 4;

/// The I2C protocol, in `FW_REVISION`.
const PROTOCOL_I2C: u32 = 3;
/// Four bytes to a word, each most significant bit first, the first byte
/// lowest.
const PACKING: [u32; 2] = [0x0007_f8fe, 0x000f_fefe];
/// `IRQ_EN`: the primary half's.
const IRQ_EN_M: u32 = 1 << 2;
/// The words in a FIFO.
const WORDS: u32 = 0x00ff_ffff;
/// The longest message the length registers take.
const MAX_LEN: usize = 0x00ff_ffff;
/// The engine's input clock.
const CLOCK_HZ: u32 = 19_200_000;
/// How long a cancel and an abort may each take, in milliseconds.
const STOP_MS: u32 = 10;

/// An engine set up for I2C.
pub struct Engine<W> {
    words: W,
    /// The FIFOs' depths, in words.
    tx_depth: usize,
    rx_depth: u32,
    speed: u32,
    /// What the filter reported and the transfer has not taken yet.
    pending: AtomicU32,
}

impl<W> core::fmt::Debug for Engine<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Engine")
            .field("tx_depth", &self.tx_depth)
            .field("rx_depth", &self.rx_depth)
            .field("speed", &self.speed)
            .finish_non_exhaustive()
    }
}

impl<W: Mmio32> Engine<W> {
    /// Takes over an engine firmware set up: its interrupts off, its data
    /// through the FIFOs. Nothing goes out on the bus.
    ///
    /// # Errors
    ///
    /// With nothing written, if it does not run the I2C protocol, or says it
    /// has no FIFOs.
    pub fn new(words: W) -> Result<Self, &'static str> {
        if words.read32(reg::FW_REVISION) >> 8 != PROTOCOL_I2C {
            return Err("the engine is not set up for I2C");
        }
        let depth = |at| words.read32(at) >> 16 & 0x3f;
        let (tx, rx) = (depth(reg::HW_PARAM_0), depth(reg::HW_PARAM_1));
        if tx == 0 || rx == 0 {
            return Err("the engine has no FIFOs");
        }
        let period = (words.read32(reg::SER_M_CLK_CFG) >> 4 & 0xfff)
            * (words.read32(reg::SCL_COUNTERS) & 0x3ff);
        let e = Self {
            words,
            tx_depth: tx as usize,
            rx_depth: rx,
            speed: CLOCK_HZ.checked_div(period).unwrap_or(100_000).max(1),
            pending: AtomicU32::new(0),
        };
        let w = &e.words;
        e.quiet();
        w.write32(reg::S_IRQ_EN, 0);
        w.write32(reg::DMA_MODE_EN, 0);
        w.write32(reg::BYTE_GRANULARITY, 0);
        for regs in [reg::TX_PACKING, reg::RX_PACKING] {
            for (at, v) in regs.into_iter().zip(PACKING) {
                w.write32(at, v);
            }
        }
        w.write32(reg::RX_WATERMARK, rx.saturating_sub(4).max(1));
        w.write32(reg::IRQ_EN, IRQ_EN_M);
        Ok(e)
    }

    /// The bus clock firmware chose, in Hz.
    #[must_use]
    pub fn speed(&self) -> u32 {
        self.speed
    }

    /// Turns every interrupt off, and forgets what was raised.
    pub fn quiet(&self) {
        self.words.write32(reg::M_IRQ_EN, 0);
        self.words.write32(reg::M_IRQ_CLEAR, u32::MAX);
        self.pending.store(0, Ordering::Release);
    }

    /// The filter's work: turns off and clears what is raised, and records
    /// it. `false` if nothing was (not this engine's interrupt).
    pub fn intr(&self) -> bool {
        let w = &self.words;
        let st = w.read32(reg::M_IRQ_STATUS) & w.read32(reg::M_IRQ_EN);
        if st == 0 {
            return false;
        }
        w.write32(reg::M_IRQ_EN_CLEAR, st);
        w.write32(reg::M_IRQ_CLEAR, st);
        self.pending.fetch_or(st, Ordering::AcqRel);
        true
    }

    /// Sleeps until one of `want` is raised, or `ns` pass. Returns all that
    /// was.
    fn wait_for(
        &self,
        wt: &dyn Wait,
        s: &Sleepable,
        want: u32,
        ns: u64,
    ) -> Result<u32, ProviderError> {
        self.words.write32(reg::M_IRQ_EN, want);
        let pending = &self.pending;
        wt.wait(s, &mut || pending.load(Ordering::Acquire) & want != 0, ns);
        self.words.write32(reg::M_IRQ_EN, 0);
        match pending.swap(0, Ordering::AcqRel) {
            0 => Err(ProviderError::Timeout),
            st => Ok(st),
        }
    }

    fn active(&self) -> bool {
        self.words.read32(reg::STATUS) & 1 != 0
    }

    fn unsent(&self) -> usize {
        (self.words.read32(reg::TX_FIFO_STATUS) & WORDS) as usize
    }

    /// Ends the command that runs: cancels it, or else aborts it.
    fn end(&self, wt: &dyn Wait, s: &Sleepable) {
        for how in [reg::CTRL_CANCEL, reg::CTRL_ABORT] {
            if !self.active() && self.unsent() == 0 {
                break;
            }
            self.words.write32(reg::M_CMD_CTRL, how);
            for _ in 0..STOP_MS {
                if !self.active() && self.unsent() == 0 {
                    break;
                }
                wt.sleep_ms(s, 1);
            }
        }
        self.quiet();
    }

    /// Makes sure that nothing of an earlier transfer is left.
    fn begin(&self, wt: &dyn Wait, s: &Sleepable) -> Result<(), ProviderError> {
        self.end(wt, s);
        if self.active() {
            return Err(ProviderError::BusBusy);
        }
        if self.unsent() != 0 {
            return Err(ProviderError::BusError);
        }
        self.drain(&mut [], &mut 0);
        if self.received() != 0 {
            return Err(ProviderError::BusError);
        }
        Ok(())
    }

    fn received(&self) -> u32 {
        self.words.read32(reg::RX_FIFO_STATUS) & WORDS
    }

    /// Empties the receive FIFO into `buf` from `got` on; bytes past its end
    /// are dropped.
    fn drain(&self, buf: &mut [u8], got: &mut usize) {
        // At most what the FIFO holds, whatever it says.
        for _ in 0..self.received().min(self.rx_depth) {
            for b in self.words.read32(reg::RX_FIFO).to_le_bytes() {
                if let Some(slot) = buf.get_mut(*got) {
                    *slot = b;
                    *got += 1;
                }
            }
        }
    }

    /// Queues what fits of `data`; returns what is left.
    fn fill<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        let room = self.tx_depth.saturating_sub(self.unsent());
        let (now, later) = data.split_at(data.len().min(4 * room));
        for c in now.chunks(4) {
            let mut word = [0; 4];
            word[..c.len()].copy_from_slice(c);
            self.words.write32(reg::TX_FIFO, u32::from_le_bytes(word));
        }
        later
    }

    /// Starts the command for a message.
    fn command(&self, op: u32, len_reg: usize, len: usize, address: u16, last: bool) {
        let w = &self.words;
        self.quiet();
        // At most `MAX_LEN`.
        w.write32(len_reg, u32::try_from(len).unwrap_or(0));
        let hold = if last { 0 } else { reg::CMD_STRETCH };
        w.write32(
            reg::M_CMD0,
            op | u32::from(address & 0x7f) << reg::CMD_ADDRESS_SHIFT | hold,
        );
    }

    /// How long a message may take, in milliseconds: FreeBSD's 100, and
    /// twice its bits' time.
    fn budget_ms(&self, len: usize) -> u64 {
        100 + (len as u64 + 1) * 9 * 2000 / u64::from(self.speed)
    }

    fn write(
        &self,
        wt: &dyn Wait,
        s: &Sleepable,
        address: u16,
        data: &[u8],
        last: bool,
    ) -> Result<(), ProviderError> {
        let ms = self.budget_ms(data.len());
        self.command(reg::CMD_WRITE, reg::TX_TRANS_LEN, data.len(), address, last);
        let mut left = self.fill(data);
        let mut waited = 0;
        while !left.is_empty() {
            // The engine holds the bus while it has nothing to send.
            wt.sleep_ms(s, 1);
            waited += 1;
            let st = self.words.read32(reg::M_IRQ_STATUS);
            if st & reg::IRQ_NACK != 0 {
                return Err(ProviderError::NoAck);
            }
            if st & reg::IRQ_CMD_DONE != 0 {
                return Err(ProviderError::BusError);
            }
            if waited > ms {
                return Err(ProviderError::Timeout);
            }
            left = self.fill(left);
        }
        let st = self.wait_for(wt, s, reg::IRQ_CMD_DONE | reg::IRQ_NACK, ms * 1_000_000)?;
        if st & reg::IRQ_NACK != 0 {
            return Err(ProviderError::NoAck);
        }
        Ok(())
    }

    fn read(
        &self,
        wt: &dyn Wait,
        s: &Sleepable,
        address: u16,
        buf: &mut [u8],
        last: bool,
    ) -> Result<(), ProviderError> {
        let ms = self.budget_ms(buf.len());
        self.command(reg::CMD_READ, reg::RX_TRANS_LEN, buf.len(), address, last);
        let mut got = 0;
        loop {
            let want = reg::IRQ_CMD_DONE | reg::IRQ_NACK | reg::IRQ_RX_WATERMARK;
            let st = self.wait_for(wt, s, want, ms * 1_000_000)?;
            if st & reg::IRQ_NACK != 0 {
                return Err(ProviderError::NoAck);
            }
            let before = got;
            self.drain(buf, &mut got);
            if st & reg::IRQ_CMD_DONE != 0 {
                return if got == buf.len() {
                    Ok(())
                } else {
                    Err(ProviderError::BusError)
                };
            }
            // The mark was reached with nothing new: not an engine to
            // believe.
            if got == before {
                return Err(ProviderError::BusError);
            }
        }
    }

    /// Runs `msgs` as one transfer, sleeping on `wt`.
    ///
    /// # Errors
    ///
    /// As [`bus::i2c::I2c::transfer`]. The messages after the one that
    /// failed are not run.
    pub fn transfer(
        &self,
        wt: &dyn Wait,
        s: &Sleepable,
        msgs: &mut [Msg<'_>],
    ) -> Result<(), ProviderError> {
        let odd =
            |m: &Msg<'_>| m.ten_bit || m.address > 0x7f || m.op.is_empty() || m.op.len() > MAX_LEN;
        if msgs.iter().any(odd) {
            return Err(ProviderError::Unsupported);
        }
        self.begin(wt, s)?;
        let n = msgs.len();
        for (k, m) in msgs.iter_mut().enumerate() {
            let last = k + 1 == n;
            let r = match &mut m.op {
                Op::Write(d) => self.write(wt, s, m.address, d, last),
                Op::Read(b) => self.read(wt, s, m.address, b, last),
            };
            if r.is_err() {
                self.end(wt, s);
                return r;
            }
        }
        self.quiet();
        Ok(())
    }
}
