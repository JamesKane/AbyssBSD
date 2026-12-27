// SPDX-License-Identifier: BSD-2-Clause
//! A slot: one card's registers, driven as the standard says.
//!
//! - A request sleeps on the slot's interrupt. The filter ([`Slot::intr`])
//!   collects the status bits and wakes it; the requesting thread does the
//!   rest, programmed I/O included.
//! - Data goes by the descriptor table (ADMA2, 32-bit) if the controller
//!   has it, and otherwise through the data port. The older single-address
//!   DMA is never used: it needs a bounce buffer, and hangs the SC8280XP.
//! - After an error the command and data circuits are reset. A buffer goes
//!   back to its owner only once the controller is known to be done with it.
//! - A card that leaves fails the request in progress at once.
//!
//! Behavior reference: sys/dev/sdhci/sdhci.c.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::{Arguments, Write as _};
use core::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use mmc::proto::ocr;
use mmc::{Direction, Host, HostCaps, Ios, MmcError, Request, Response};
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::SpinLock;
use vm::dma::{DmaCoherent, DmaTag, dir};
use vm::object::IoBuf;

use crate::reg::{self, Regs, int};

static SLOT: LockClass = LockClass::new("sdhci slot", 500);

/// The largest piece one descriptor moves.
pub const SEGMENT: u64 = 32768;
/// Descriptors in a slot's table.
pub const DESCRIPTORS: usize = 128;
/// A descriptor's bytes: attributes, length, address.
const DESCRIPTOR: usize = 8;
const VALID: u32 = 0x01;
const END: u32 = 0x02;
const TRANSFER: u32 = 0x20;

/// The clock assumed for a controller that does not say (MHz).
const DEFAULT_MHZ: u32 = 50;
/// The fastest clock without the high-speed bit (`SD_SDR12_MAX`).
const NORMAL_SPEED: u32 = 25_000_000;
const ID_CLOCK: u32 = 400_000;
/// Reads of the status one interrupt may take.
const ROUNDS: usize = 16;

/// The BCM577xx's clock source register.
mod bcm {
    pub(super) const HOST_CONTROL: usize = 0x198;
    pub(super) const MASK: u16 = 0xcfff;
    pub(super) const MHZ_64: u16 = 3 << 12;
    pub(super) const ALT_BASE: u32 = 63_000_000;
    pub(super) const MAX_DIVIDER: u32 = 256;
}

/// What a controller does wrong (`SDHCI_QUIRK_*`, with FreeBSD's bits).
pub mod quirk {
    /// DMA does not work.
    pub const BROKEN_DMA: u32 = 1 << 2;
    /// Reset command and data after the bus is set.
    pub const RESET_ON_IOS: u32 = 1 << 4;
    /// DMA moves whole words only.
    pub const DMA_32BIT_SIZE: u32 = 1 << 5;
    /// Reset command and data after each request.
    pub const RESET_AFTER_REQUEST: u32 = 1 << 6;
    /// The timeout is one step short.
    pub const INCR_TIMEOUT: u32 = 1 << 7;
    /// Data is read too early.
    pub const BROKEN_TIMINGS: u32 = 1 << 8;
    /// Its base clock is lowered in PCI configuration space.
    pub const LOWER_FREQUENCY: u32 = 1 << 9;
    /// The timeout must be the longest.
    pub const BROKEN_TIMEOUT: u32 = 1 << 11;
    /// A reset shows late.
    pub const WAIT_FOR_RESET: u32 = 1 << 14;
    /// The timeout clock is 1 MHz.
    pub const TIMEOUT_1MHZ: u32 = 1 << 20;
    /// Power on needs a pulse on the card's reset line.
    pub const INTEL_POWER_UP: u32 = 1 << 19;
    /// Slow clocks come from another source.
    pub const BCM577XX_CLOCK: u32 = 1 << 16;
    /// It says the slot is embedded, and it is not.
    pub const SLOT_TYPE: u32 = 1 << 31;
}

/// What a slot needs of the kernel.
pub trait Os: Send + Sync {
    /// Sleeps until `cond` holds or `ns` nanoseconds pass; whether it
    /// held. [`Os::wake`] has it looked at again.
    fn wait(&self, s: &Sleepable, cond: &mut dyn FnMut() -> bool, ns: u64) -> bool;
    fn wake(&self);
    fn sleep_ms(&self, s: &Sleepable, ms: u64);
    fn delay_us(&self, us: u64);
    /// Writes a console line.
    fn log(&self, line: Arguments<'_>);
}

/// The kernel.
#[derive(Debug, Default)]
pub struct Kernel(sched::WaitQueue);

impl Os for Kernel {
    fn wait(&self, s: &Sleepable, cond: &mut dyn FnMut() -> bool, ns: u64) -> bool {
        bus::manager().wait_timeout(s, &self.0, cond, ns)
    }
    fn wake(&self) {
        self.0.wake_all();
    }
    fn sleep_ms(&self, s: &Sleepable, ms: u64) {
        bus::manager().sleep_ms(s, ms);
    }
    fn delay_us(&self, us: u64) {
        bus::manager().delay_us(us);
    }
    fn log(&self, line: Arguments<'_>) {
        bus::manager().log(line);
    }
}

/// How a slot knows whether it has a card.
pub enum Detect {
    /// The controller says, and interrupts for a change.
    Controller,
    /// The card stays.
    Fixed,
    /// This says; the front end calls [`Slot::changed`].
    Outside(Box<dyn Fn(&Sleepable) -> bool + Send + Sync>),
}

impl core::fmt::Debug for Detect {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Controller => "Controller",
            Self::Fixed => "Fixed",
            Self::Outside(_) => "Outside",
        })
    }
}

/// What a front end knows of its slot.
#[derive(Debug)]
pub struct Config {
    /// The start of its messages: `sdhci_pci0-slot0`.
    pub name: String,
    pub quirks: u32,
    /// The capabilities, if not those in the registers.
    pub caps: Option<(u32, u32)>,
    pub detect: Detect,
}

/// Status bits collected for the request that runs.
#[derive(Default)]
struct Pending {
    bits: u32,
    acmd12: u16,
    /// What interrupts, and what of it is held back.
    mask: u32,
    held: u32,
}

/// What is set in the registers.
struct Core {
    clock: u32,
    /// The supply that is on.
    power: Option<u32>,
    control: u8,
    table: Option<DmaCoherent<u8>>,
}

/// How a request's data moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// The processor, through the data port.
    Port,
    /// The controller, by the table of descriptors.
    Table,
}

/// A slot.
pub struct Slot<R> {
    regs: R,
    os: Arc<dyn Os>,
    cfg: Config,
    version: u8,
    caps: u32,
    caps2: u32,
    quirks: u32,
    /// The base clock, in Hz.
    max_clock: u32,
    /// The timeout clock, in kHz.
    timeout_khz: u32,
    voltages: u32,
    fixed: bool,
    tag: Option<DmaTag>,
    core: Mutex<Core>,
    pending: SpinLock<Pending>,
    /// The bus has power: a card that leaves takes a request with it.
    powered: AtomicBool,
    /// The card was seen to leave.
    gone: AtomicBool,
    /// The card may have come or gone.
    change: AtomicBool,
    /// Seconds a request may take (`dev.sdhci_*.N.timeout`).
    pub timeout: Arc<AtomicI32>,
}

impl<R> core::fmt::Debug for Slot<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Slot")
            .field("name", &self.cfg.name)
            .field("caps", &format_args!("{:#x}", self.caps))
            .finish_non_exhaustive()
    }
}

/// What the descriptor table needs of its buffers.
#[must_use]
pub fn constraints() -> vm::dma::DmaConstraints {
    vm::dma::DmaConstraints {
        addr_bits: 32,
        align: 4,
        max_segment: SEGMENT,
        max_segments: 128,
        ..vm::dma::DmaConstraints::UNLIMITED
    }
}

impl<R: Regs> Slot<R> {
    /// The slot behind `regs`, reset, its interrupts on
    /// (`sdhci_init_slot`). `tag` makes its DMA memory ([`constraints`]).
    pub fn new(
        regs: R,
        os: Arc<dyn Os>,
        cfg: Config,
        tag: Option<DmaTag>,
        timeout: Arc<AtomicI32>,
        s: &Sleepable,
    ) -> Result<Self, &'static str> {
        let say = |a: Arguments<'_>| os.log(format_args!("{}: {a}", cfg.name));
        let version = regs.read16(reg::HOST_VERSION).to_le_bytes()[0];
        let (caps, caps2) = cfg.caps.unwrap_or_else(|| {
            let second = if version >= reg::VERSION_3 {
                regs.read32(reg::CAPABILITIES2)
            } else {
                0
            };
            (regs.read32(reg::CAPABILITIES), second)
        });
        if regs.read32(reg::PRESENT_STATE) == u32::MAX {
            return Err("the controller does not answer");
        }
        let mut quirks = cfg.quirks;
        let mut embedded = false;
        if version >= reg::VERSION_3 {
            match caps & reg::caps::SLOT_TYPE {
                0 => {}
                reg::caps::SLOT_EMBEDDED => embedded = quirks & quirk::SLOT_TYPE == 0,
                _ => {
                    say(format_args!("Driver doesn't support shared bus slots"));
                    return Err("shared bus slot");
                }
            }
        }
        let base = if version >= reg::VERSION_3 {
            0xff
        } else {
            0x3f
        };
        let mut mhz = caps >> 8 & base;
        if mhz == 0 {
            mhz = DEFAULT_MHZ;
            say(format_args!(
                "Hardware doesn't specify base clock frequency, using {mhz}MHz as default."
            ));
        }
        let mut timeout_khz = caps & reg::caps::TIMEOUT_CLOCK;
        if caps & reg::caps::TIMEOUT_MHZ != 0 {
            timeout_khz *= 1000;
        }
        if quirks & quirk::TIMEOUT_1MHZ != 0 {
            timeout_khz = 1000;
        }
        if timeout_khz == 0 {
            say(format_args!(
                "Hardware doesn't specify timeout clock frequency, setting BROKEN_TIMEOUT quirk."
            ));
            quirks |= quirk::BROKEN_TIMEOUT;
        }
        let mut voltages = 0;
        for (bit, v) in [
            (reg::caps::VDD_330, ocr::V320_330 | ocr::V330_340),
            (reg::caps::VDD_300, ocr::V290_300 | ocr::V300_310),
        ] {
            if caps & bit != 0 {
                voltages |= v;
            }
        }
        if voltages == 0 {
            say(format_args!(
                "Hardware doesn't report any support voltages."
            ));
        }
        let tag = tag.filter(|_| caps & reg::caps::ADMA2 != 0 && quirks & quirk::BROKEN_DMA == 0);
        let table = tag
            .as_ref()
            .and_then(|t| t.coherent::<u8>(DESCRIPTORS * DESCRIPTOR).ok());
        let fixed = embedded || matches!(cfg.detect, Detect::Fixed);
        let slot = Self {
            regs,
            os,
            version,
            caps,
            caps2,
            quirks,
            max_clock: mhz * 1_000_000,
            timeout_khz,
            voltages,
            fixed,
            tag: tag.filter(|_| table.is_some()),
            core: Mutex::new(
                &SLOT,
                Core {
                    clock: 0,
                    power: None,
                    control: 0,
                    table,
                },
            ),
            pending: SpinLock::new(Pending::default()),
            powered: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            change: AtomicBool::new(false),
            timeout,
            cfg,
        };
        let done = slot.init(&mut slot.core.lock(s));
        if !done {
            return Err("reset did not finish");
        }
        Ok(slot)
    }

    fn say(&self, a: Arguments<'_>) {
        self.os.log(format_args!("{}: {a}", self.cfg.name));
    }

    /// A chip's own quirks, with those found out.
    #[must_use]
    pub fn quirks(&self) -> u32 {
        self.quirks
    }

    /// `sdhci_init`: a full reset, then the interrupts on. Whether the
    /// reset finished.
    fn init(&self, core: &mut Core) -> bool {
        let done = self.reset(core, reg::reset::ALL);
        let mut mask = int::ON;
        if !self.fixed && matches!(self.cfg.detect, Detect::Controller) {
            mask |= int::CARD;
        }
        let mut p = self.pending.lock();
        *p = Pending {
            mask,
            ..Pending::default()
        };
        self.regs.write32(reg::INT_ENABLE, mask);
        self.regs.write32(reg::SIGNAL_ENABLE, mask);
        done
    }

    /// `sdhci_generic_reset`: whether it finished.
    fn reset(&self, core: &mut Core, what: u8) -> bool {
        if what & reg::reset::ALL != 0 {
            // Before the power goes: a card seen to leave now is nothing.
            self.powered.store(false, Ordering::Release);
            (core.clock, core.power, core.control) = (0, None, 0);
        }
        self.regs.write8(reg::SOFTWARE_RESET, what);
        if self.quirks & quirk::WAIT_FOR_RESET != 0 {
            for _ in 0..10_000 {
                if self.regs.read8(reg::SOFTWARE_RESET) & what == what {
                    break;
                }
                self.os.delay_us(1);
            }
        }
        for _ in 0..10_000 {
            if self.regs.read8(reg::SOFTWARE_RESET) & what == 0 {
                return true;
            }
            self.os.delay_us(10);
        }
        self.say(format_args!("Reset 0x{what:x} never completed."));
        self.log_registers();
        false
    }

    /// Stops the slot for good: no interrupts, no DMA, no power. Whether
    /// the controller confirmed it.
    pub fn shut_down(&self, s: &Sleepable) -> bool {
        let mut core = self.core.lock(s);
        self.regs.write32(reg::SIGNAL_ENABLE, 0);
        self.regs.write32(reg::INT_ENABLE, 0);
        self.reset(&mut core, reg::reset::ALL)
    }

    /// The divider for `clock`, as the clock register has it, and the base
    /// it is of.
    fn divider(&self, base: u32, clock: u32) -> u32 {
        if self.version < reg::VERSION_3 {
            // Powers of two up to 256.
            let mut div = 1;
            while div < 256 && base / div > clock {
                div <<= 1;
            }
            div >> 1
        } else if clock >= base {
            0
        } else {
            // Even ones up to 2046.
            (base.div_ceil(clock).next_multiple_of(2)).min(2046) >> 1
        }
    }

    /// `sdhci_set_clock`.
    fn set_clock(&self, core: &mut Core, clock: u32) {
        if core.clock == clock {
            return;
        }
        core.clock = clock;
        let r = &self.regs;
        let now = r.read16(reg::CLOCK_CONTROL);
        r.write16(reg::CLOCK_CONTROL, now & !reg::clock::CARD);
        if clock == 0 {
            return;
        }
        let mut base = self.max_clock;
        if self.quirks & quirk::BCM577XX_CLOCK != 0 {
            let mut source = r.read16(bcm::HOST_CONTROL) & bcm::MASK;
            if base / bcm::MAX_DIVIDER > clock {
                base = bcm::ALT_BASE;
                source |= bcm::MHZ_64;
            }
            r.write16(bcm::HOST_CONTROL, source);
        }
        let div = self.divider(base, clock);
        if bus::bootverbose() {
            self.say(format_args!("Divider {div} for freq {clock} (base {base})"));
        }
        let [low, high, ..] = div.to_le_bytes();
        let mut v = u16::from_le_bytes([(high & 3) << 6, low]);
        r.write16(reg::CLOCK_CONTROL, v);
        v |= reg::clock::INTERNAL;
        r.write16(reg::CLOCK_CONTROL, v);
        // Up to 10 ms.
        for _ in 0..1000 {
            if r.read16(reg::CLOCK_CONTROL) & reg::clock::STABLE != 0 {
                r.write16(reg::CLOCK_CONTROL, v | reg::clock::CARD);
                return;
            }
            self.os.delay_us(10);
        }
        self.say(format_args!("Internal clock never stabilised."));
        self.log_registers();
    }

    /// `sdhci_set_power`.
    fn set_power(&self, core: &mut Core, vdd: Option<u32>) {
        if core.power == vdd {
            return;
        }
        core.power = vdd;
        self.powered.store(vdd.is_some(), Ordering::Release);
        let r = &self.regs;
        r.write8(reg::POWER_CONTROL, 0);
        let Some(vdd) = vdd else {
            return;
        };
        let level = match 1u32.checked_shl(vdd).unwrap_or(0) {
            ocr::V290_300 | ocr::V300_310 => reg::power::V300,
            ocr::V320_330 | ocr::V330_340 => reg::power::V330,
            _ => reg::power::V180,
        };
        r.write8(reg::POWER_CONTROL, level);
        // Some take a second try after sleep.
        let on = level | reg::power::ON;
        let mut up = false;
        for _ in 0..20 {
            r.write8(reg::POWER_CONTROL, on);
            up = r.read8(reg::POWER_CONTROL) & reg::power::ON != 0;
            if up {
                break;
            }
            self.os.delay_us(100);
        }
        if !up {
            self.say(format_args!("Bus power failed to enable"));
        }
        if self.quirks & quirk::INTEL_POWER_UP != 0 {
            r.write8(reg::POWER_CONTROL, on | 0x10);
            self.os.delay_us(10);
            r.write8(reg::POWER_CONTROL, on);
            self.os.delay_us(300);
        }
    }

    /// The timing, for a version 3 controller (`sdhci_generic_set_uhs_timing`
    /// without the 1.8 V modes).
    fn set_timing(&self, core: &mut Core, clock: u32) {
        if self.version < reg::VERSION_3 {
            return;
        }
        self.set_clock(core, 0);
        let v = self.regs.read16(reg::HOST_CONTROL2) & !0x7;
        let timing = u16::from(clock > NORMAL_SPEED);
        self.regs.write16(reg::HOST_CONTROL2, v | timing);
        self.set_clock(core, clock);
    }

    /// The interrupt: whether it was the slot's.
    pub fn intr(&self) -> bool {
        let mut seen = 0;
        {
            let mut p = self.pending.lock();
            // Until nothing is left: a message is sent for a rising edge.
            for _ in 0..ROUNDS {
                let status = self.regs.read32(reg::INT_STATUS);
                if status == u32::MAX {
                    break;
                }
                let status = status & (p.mask | int::ERROR);
                if status == 0 {
                    break;
                }
                seen |= status;
                if status & int::CARD != 0 {
                    // One of the two is on, as the bit stays set while
                    // the card is there, or is not.
                    let here = status & int::CARD_INSERT != 0;
                    p.mask = p.mask & !int::CARD
                        | if here {
                            int::CARD_REMOVE
                        } else {
                            int::CARD_INSERT
                        };
                    self.regs.write32(reg::INT_ENABLE, p.mask);
                    self.regs.write32(reg::SIGNAL_ENABLE, p.mask & !p.held);
                }
                if status & int::ACMD12 != 0 {
                    p.acmd12 = self.regs.read16(reg::ACMD12_ERR);
                }
                self.regs.write32(reg::INT_STATUS, status);
                p.bits |= status & !int::CARD;
            }
        }
        if seen & int::CARD != 0 {
            if self.regs.read32(reg::PRESENT_STATE) & reg::state::CARD_PRESENT == 0
                && self.powered.load(Ordering::Acquire)
            {
                self.gone.store(true, Ordering::Release);
            }
            self.change.store(true, Ordering::Release);
        }
        if seen != 0 {
            self.os.wake();
        }
        seen != 0
    }

    /// Whether the slot has a card (`sdhci_generic_get_card_present`).
    pub fn present(&self, s: &Sleepable) -> bool {
        match &self.cfg.detect {
            _ if self.fixed => true,
            Detect::Fixed => true,
            Detect::Controller => {
                let v = self.regs.read32(reg::PRESENT_STATE);
                v != u32::MAX && v & reg::state::CARD_PRESENT != 0
            }
            Detect::Outside(f) => f(s),
        }
    }

    /// The card stays for good.
    #[must_use]
    pub fn is_fixed(&self) -> bool {
        self.fixed
    }

    /// The front end's card detection saw a change; `here` is what it is
    /// now, if known.
    pub fn changed(&self, here: Option<bool>) {
        if here == Some(false) {
            self.gone.store(true, Ordering::Release);
        }
        self.change.store(true, Ordering::Release);
        self.os.wake();
    }

    /// Takes the word that the card may have come or gone.
    pub fn take_change(&self) -> bool {
        self.change.swap(false, Ordering::AcqRel)
    }

    /// Whether the card was seen to leave since [`Slot::arrived`].
    #[must_use]
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }

    /// A card is about to be used.
    pub fn arrived(&self) {
        self.gone.store(false, Ordering::Release);
    }

    /// Holds back the interrupts in `held`.
    fn hold(&self, held: u32) {
        let mut p = self.pending.lock();
        (p.bits, p.acmd12) = (0, 0);
        if p.held != held {
            p.held = held;
            self.regs.write32(reg::SIGNAL_ENABLE, p.mask & !held);
        }
    }

    /// The timeout control's value: a second or more.
    fn timeout_control(&self) -> u8 {
        if self.quirks & quirk::BROKEN_TIMEOUT != 0 {
            return 0xe;
        }
        let mut div = 0;
        let mut us = (1u64 << 13) * 1000 / u64::from(self.timeout_khz.max(1));
        while us < 1_000_000 && div < 0xe {
            div += 1;
            us <<= 1;
        }
        if self.quirks & quirk::INCR_TIMEOUT != 0 && div < 0xe {
            div += 1;
        }
        div
    }

    /// Runs `req` from its command to its end. The buffer is in `req` for
    /// [`By::Port`], and mapped for [`By::Table`]. After an error the
    /// circuits have been reset; `Err`'s second part says whether that
    /// worked, and the controller has let go of the buffer.
    fn run(
        &self,
        s: &Sleepable,
        core: &mut Core,
        req: &mut Request,
        len: usize,
        by: By,
    ) -> Result<(), (MmcError, bool)> {
        let r = self.attempt(s, core, req, len, by);
        if r.is_ok() && self.quirks & quirk::RESET_AFTER_REQUEST == 0 {
            return Ok(());
        }
        let cmd = self.reset(core, reg::reset::CMD);
        let data = self.reset(core, reg::reset::DATA);
        match r {
            Err(e) => Err((e, cmd && data)),
            Ok(()) if cmd && data => Ok(()),
            // The transfer had ended.
            Ok(()) => Err((MmcError::Failed, true)),
        }
    }

    fn attempt(
        &self,
        s: &Sleepable,
        core: &mut Core,
        req: &mut Request,
        len: usize,
        by: By,
    ) -> Result<(), MmcError> {
        let r = &self.regs;
        let read = req.direction == Some(Direction::Read);
        let busy = req.response == Response::Busy;
        let ends = req.direction.is_some() || busy;
        // Wait for the last one to be over; a stop is for the data that
        // holds the lines.
        let mut inhibit = reg::state::CMD_INHIBIT;
        if ends && req.opcode != mmc::proto::cmd::STOP_TRANSMISSION {
            inhibit |= reg::state::DAT_INHIBIT;
        }
        let mut tries = 0;
        while r.read32(reg::PRESENT_STATE) & inhibit != 0 {
            if self.is_gone() {
                return Err(MmcError::Gone);
            }
            if tries == 250 {
                self.say(format_args!("Controller never released inhibit bit(s)."));
                self.log_registers();
                return Err(MmcError::Failed);
            }
            tries += 1;
            self.os.sleep_ms(s, 1);
        }
        // The end is all that matters if there is one.
        let mut held = if ends { int::RESPONSE } else { 0 };
        if by == By::Table {
            held |= int::DATA_AVAIL | int::SPACE_AVAIL | int::DMA_END;
        }
        self.hold(held);

        if ends {
            r.write8(reg::TIMEOUT_CONTROL, self.timeout_control());
        }
        let mut mode = 0;
        if req.direction.is_some() {
            let block = len.min(512);
            let count = len.div_ceil(512);
            r.write16(reg::BLOCK_SIZE, u16::try_from(block).unwrap_or(512));
            r.write16(
                reg::BLOCK_COUNT,
                u16::try_from(count).map_err(|_| MmcError::Invalid)?,
            );
            mode = reg::mode::BLOCK_COUNT;
            if count > 1 {
                mode |= reg::mode::MULTI;
            }
            if req.stop {
                mode |= reg::mode::ACMD12;
            }
            if read {
                mode |= reg::mode::READ;
            }
            core.control &= !reg::ctrl::DMA_MASK;
            if by == By::Table
                && let Some(t) = &core.table
            {
                mode |= reg::mode::DMA;
                core.control |= reg::ctrl::ADMA2;
                let at = u32::try_from(t.bus_addr()).map_err(|_| MmcError::Invalid)?;
                r.write32(reg::ADMA_ADDRESS_LO, at);
            }
        }
        r.write8(reg::HOST_CONTROL, core.control | reg::ctrl::LED);
        r.write32(reg::ARGUMENT, req.arg);
        r.write16(reg::TRANSFER_MODE, mode);
        let mut flags = match req.response {
            Response::None => 0,
            Response::Long => reg::flag::LONG | reg::flag::CRC,
            Response::Unchecked => reg::flag::SHORT,
            Response::Short => reg::flag::SHORT | reg::flag::CRC | reg::flag::INDEX,
            Response::Busy => reg::flag::SHORT_BUSY | reg::flag::CRC | reg::flag::INDEX,
        };
        if req.direction.is_some() {
            flags |= reg::flag::DATA;
        }
        if req.opcode == mmc::proto::cmd::STOP_TRANSMISSION {
            flags |= reg::flag::ABORT;
        }
        // The descriptors and data are in memory before the command is.
        hal::dma::doorbell_barrier();
        r.write16(reg::COMMAND, u16::from(req.opcode & 0x3f) << 8 | flags);
        let result = self.finish(s, req, len, by, ends);
        r.write8(reg::HOST_CONTROL, core.control);
        result
    }

    /// Waits for the command's end, moving its data if the processor does.
    fn finish(
        &self,
        s: &Sleepable,
        req: &mut Request,
        len: usize,
        by: By,
        ends: bool,
    ) -> Result<(), MmcError> {
        let read = req.direction == Some(Direction::Read);
        let port = req.direction.is_some() && by == By::Port;
        let mut data: Vec<u8> = match (port, read) {
            (true, true) => alloc::vec![0; len],
            (true, false) => req.buf.to_vec(),
            _ => Vec::new(),
        };
        let mut moved = 0;
        let (mut answered, mut ended) = (false, !ends);
        let limit = u64::from(self.timeout.load(Ordering::Relaxed).max(1).unsigned_abs());
        while !(answered && ended) {
            let mut now = Pending::default();
            let woken = self.os.wait(
                s,
                &mut || {
                    let mut p = self.pending.lock();
                    now.bits = core::mem::take(&mut p.bits);
                    now.acmd12 = p.acmd12;
                    now.bits != 0 || self.is_gone()
                },
                limit * 1_000_000_000,
            );
            if self.is_gone() {
                return Err(MmcError::Gone);
            }
            if !woken {
                self.say(format_args!("Controller timeout"));
                self.log_registers();
                return Err(MmcError::Timeout);
            }
            self.errors(&now)?;
            if port && now.bits & (int::DATA_AVAIL | int::SPACE_AVAIL | int::DATA_END) != 0 {
                self.move_blocks(read, &mut data, &mut moved);
            }
            if now.bits & int::RESPONSE != 0 {
                answered = true;
                self.answer(req);
            }
            ended |= now.bits & int::DATA_END != 0;
        }
        if port {
            if moved != len {
                return Err(MmcError::Failed);
            }
            if read {
                req.buf.copy_from(&data);
            }
        }
        if req.stop {
            req.stopped = self.regs.read32(reg::RESPONSE + 12);
        }
        Ok(())
    }

    /// The error in the status bits, if there is one.
    fn errors(&self, p: &Pending) -> Result<(), MmcError> {
        let has = |bits| p.bits & bits != 0;
        if has(int::BUS_POWER) {
            self.say(format_args!("Card is consuming too much power!"));
            return Err(MmcError::Failed);
        }
        if has(int::ACMD12) {
            self.say(format_args!("Got AutoCMD12 error 0x{:04x}", p.acmd12));
            return Err(MmcError::Failed);
        }
        if has(int::ADMA) {
            let state = self.regs.read8(reg::ADMA_ERR);
            self.say(format_args!("Got ADMA2 error 0x{state:02x}"));
            return Err(MmcError::Failed);
        }
        if has(int::TIMEOUT | int::DATA_TIMEOUT) {
            return Err(MmcError::Timeout);
        }
        if has(int::CRC | int::DATA_CRC | int::DATA_END_BIT) {
            return Err(MmcError::BadCrc);
        }
        if has(int::END_BIT | int::INDEX) {
            return Err(MmcError::Fifo);
        }
        Ok(())
    }

    /// `sdhci_transfer_pio`: the blocks the controller has, or has room for.
    fn move_blocks(&self, read: bool, data: &mut [u8], moved: &mut usize) {
        let ready = if read {
            reg::state::DATA_AVAILABLE
        } else {
            reg::state::SPACE_AVAILABLE
        };
        while *moved < data.len() {
            let state = self.regs.read32(reg::PRESENT_STATE);
            if state & ready == 0 || state == u32::MAX {
                return;
            }
            let end = (*moved + 512).min(data.len());
            // If we are too fast, broken controllers return zeroes.
            if read && self.quirks & quirk::BROKEN_TIMINGS != 0 {
                self.os.delay_us(10);
            }
            for word in data[*moved..end].chunks_mut(4) {
                let mut w = [0; 4];
                if read {
                    w = self.regs.read32(reg::BUFFER).to_le_bytes();
                    word.copy_from_slice(&w[..word.len()]);
                } else {
                    w[..word.len()].copy_from_slice(word);
                    self.regs.write32(reg::BUFFER, u32::from_le_bytes(w));
                }
            }
            *moved = end;
        }
    }

    /// Reads the command's answer.
    fn answer(&self, req: &mut Request) {
        if req.response != Response::Long {
            req.answer[0] = self.regs.read32(reg::RESPONSE);
            return;
        }
        // The controller drops the last byte, the checksum.
        let mut low = 0;
        for (i, word) in req.answer.iter_mut().rev().enumerate() {
            let v = self.regs.read32(reg::RESPONSE + i * 4);
            *word = v << 8 | low;
            low = v >> 24;
        }
    }

    /// Runs `req` with its data by descriptors, or through the port if the
    /// buffer cannot be described.
    fn by_table<D: vm::dma::Direction>(
        &self,
        s: &Sleepable,
        core: &mut Core,
        req: &mut Request,
        tag: &DmaTag,
    ) -> Result<(), MmcError> {
        let len = req.buf.len();
        let buf: IoBuf = core::mem::take(&mut req.buf);
        let mapped = match tag.map::<D, _>(buf) {
            Ok(m) => m,
            Err((buf, _)) => {
                req.buf = buf;
                return self.run(s, core, req, len, By::Port).map_err(|e| e.0);
            }
        };
        let described = core
            .table
            .as_ref()
            .is_some_and(|t| describe(t, mapped.segments()));
        if !described {
            req.buf = mapped.unmap();
            return self.run(s, core, req, len, By::Port).map_err(|e| e.0);
        }
        match self.run(s, core, req, len, By::Table) {
            Ok(()) => {
                req.buf = mapped.unmap();
                Ok(())
            }
            Err((e, true)) => {
                req.buf = mapped.unmap();
                Err(e)
            }
            Err((e, false)) => {
                mapped.keep();
                Err(e)
            }
        }
    }

    /// `sdhci_dumpregs`, in lines.
    pub fn registers(&self) -> String {
        let r = &self.regs;
        let mut out = String::new();
        let mut line = |a: Arguments<'_>| {
            let _ = writeln!(out, "{}: {a}", self.cfg.name);
        };
        let b = |at| u32::from(r.read8(at));
        let h = |at| u32::from(r.read16(at));
        let w = |at| r.read32(at);
        line(format_args!("============== REGISTER DUMP =============="));
        for (left, a, right, c) in [
            (
                "Sys addr: ",
                w(reg::DMA_ADDRESS),
                "Version:  ",
                h(reg::HOST_VERSION),
            ),
            (
                "Blk size: ",
                h(reg::BLOCK_SIZE),
                "Blk cnt:  ",
                h(reg::BLOCK_COUNT),
            ),
            (
                "Argument: ",
                w(reg::ARGUMENT),
                "Trn mode: ",
                h(reg::TRANSFER_MODE),
            ),
            (
                "Present:  ",
                w(reg::PRESENT_STATE),
                "Host ctl: ",
                b(reg::HOST_CONTROL),
            ),
            (
                "Power:    ",
                b(reg::POWER_CONTROL),
                "Blk gap:  ",
                b(reg::BLOCK_GAP_CONTROL),
            ),
            (
                "Wake-up:  ",
                b(reg::WAKE_UP_CONTROL),
                "Clock:    ",
                h(reg::CLOCK_CONTROL),
            ),
            (
                "Timeout:  ",
                b(reg::TIMEOUT_CONTROL),
                "Int stat: ",
                w(reg::INT_STATUS),
            ),
            (
                "Int enab: ",
                w(reg::INT_ENABLE),
                "Sig enab: ",
                w(reg::SIGNAL_ENABLE),
            ),
            (
                "AC12 err: ",
                h(reg::ACMD12_ERR),
                "Host ctl2:",
                h(reg::HOST_CONTROL2),
            ),
            (
                "Caps:     ",
                w(reg::CAPABILITIES),
                "Caps2:    ",
                w(reg::CAPABILITIES2),
            ),
            (
                "Max curr: ",
                w(reg::MAX_CURRENT),
                "ADMA err: ",
                b(reg::ADMA_ERR),
            ),
            (
                "ADMA addr:",
                w(reg::ADMA_ADDRESS_LO),
                "Slot int: ",
                h(reg::SLOT_INT_STATUS),
            ),
        ] {
            line(format_args!("{left}0x{a:08x} | {right}0x{c:08x}"));
        }
        line(format_args!("==========================================="));
        out
    }

    fn log_registers(&self) {
        for l in self.registers().lines() {
            self.os.log(format_args!("{l}"));
        }
    }

    /// `sdhci_dumpcaps`: the line it prints.
    #[must_use]
    pub fn capabilities(&self) -> String {
        let has = |bit, text| if self.caps & bit != 0 { text } else { "" };
        format!(
            "{}: {}MHz{} 4bits VDD:{}{} VCCQ: 3.3V DRV: B{}{}{} {} {}\n",
            self.cfg.name,
            self.max_clock / 1_000_000,
            has(reg::caps::HIGH_SPEED, " HS"),
            has(reg::caps::VDD_330, " 3.3V"),
            has(reg::caps::VDD_300, " 3.0V"),
            if self.caps2 & 0x10 != 0 { "A" } else { "" },
            if self.caps2 & 0x20 != 0 { "C" } else { "" },
            if self.caps2 & 0x40 != 0 { "D" } else { "" },
            if self.tag.is_some() { "DMA" } else { "PIO" },
            if self.version >= reg::VERSION_3
                && self.caps & reg::caps::SLOT_TYPE == reg::caps::SLOT_EMBEDDED
                && self.quirks & quirk::SLOT_TYPE == 0
            {
                "embedded"
            } else if self.fixed {
                "non-removable"
            } else {
                "removable"
            }
        )
    }

    /// Waits up to `ns` for the card to have come or gone, or `stop`.
    pub fn wait_change(&self, s: &Sleepable, stop: &AtomicBool, ns: u64) {
        self.os.wait(
            s,
            &mut || self.change.load(Ordering::Acquire) || stop.load(Ordering::Acquire),
            ns,
        );
    }

    /// Wakes [`Slot::wait_change`].
    pub fn wake(&self) {
        self.os.wake();
    }
}

/// Writes the descriptors of `segments`; whether they can be described.
fn describe(table: &DmaCoherent<u8>, segments: &[vm::dma::Segment]) -> bool {
    let fits = segments.len() <= DESCRIPTORS
        && !segments.is_empty()
        && segments.iter().all(|g| {
            g.bus.is_multiple_of(4)
                && g.len.is_multiple_of(4)
                && g.len != 0
                && g.len <= SEGMENT
                && g.bus + g.len <= 1 << 32
        });
    if !fits {
        return false;
    }
    for (i, g) in segments.iter().enumerate() {
        let (Ok(at), Ok(len)) = (u32::try_from(g.bus), u32::try_from(g.len)) else {
            return false;
        };
        let end = if i + 1 == segments.len() { END } else { 0 };
        table.write_at::<u32>(i * DESCRIPTOR, len << 16 | TRANSFER | VALID | end);
        table.write_at::<u32>(i * DESCRIPTOR + 4, at);
    }
    true
}

impl<R: Regs> Host for Slot<R> {
    fn caps(&self) -> HostCaps {
        HostCaps {
            voltages: self.voltages,
            max_clock: self.max_clock,
            high_speed: self.caps & reg::caps::HIGH_SPEED != 0,
            four_bit: true,
            max_blocks: 65535,
        }
    }

    /// `sdhci_generic_update_ios`.
    fn set_ios(&self, s: &Sleepable, ios: &Ios) {
        let mut core = self.core.lock(s);
        if ios.vdd.is_none() {
            // A full reset, to clear any state.
            self.regs.write32(reg::SIGNAL_ENABLE, 0);
            self.init(&mut core);
        }
        self.set_clock(&mut core, ios.clock);
        self.set_power(&mut core, ios.vdd);
        core.control &= !(reg::ctrl::FOUR_BIT | reg::ctrl::HIGH_SPEED);
        if ios.four_bit {
            core.control |= reg::ctrl::FOUR_BIT;
        }
        if ios.clock > NORMAL_SPEED {
            core.control |= reg::ctrl::HIGH_SPEED;
        }
        self.regs.write8(reg::HOST_CONTROL, core.control);
        self.set_timing(&mut core, ios.clock);
        if self.quirks & quirk::RESET_ON_IOS != 0 {
            self.reset(&mut core, reg::reset::CMD | reg::reset::DATA);
        }
    }

    fn request(&self, s: &Sleepable, req: &mut Request) -> Result<(), MmcError> {
        if self.is_gone() || !self.present(s) {
            return Err(MmcError::Gone);
        }
        let mut core = self.core.lock(s);
        if core.power.is_none() || core.clock == 0 {
            self.say(format_args!(
                "Cannot issue a command (power={} clock={})",
                core.power.unwrap_or(0),
                core.clock
            ));
            return Err(MmcError::Failed);
        }
        (req.answer, req.stopped) = ([0; 4], 0);
        let len = req.buf.len();
        let slow = self.quirks & quirk::BROKEN_TIMINGS != 0 && len <= 512;
        let result = match (&self.tag, req.direction) {
            (Some(tag), Some(d)) if !slow && len.is_multiple_of(4) => match d {
                Direction::Read => self.by_table::<dir::FromDevice>(s, &mut core, req, tag),
                Direction::Write => self.by_table::<dir::ToDevice>(s, &mut core, req, tag),
            },
            _ => self.run(s, &mut core, req, len, By::Port).map_err(|e| e.0),
        };
        // An error that is the card's leaving.
        match result {
            Err(_) if self.is_gone() => Err(MmcError::Gone),
            r => r,
        }
    }

    fn read_only(&self) -> bool {
        self.regs.read32(reg::PRESENT_STATE) & reg::state::WRITE_PROTECT == 0
    }

    fn sleep_ms(&self, s: &Sleepable, ms: u64) {
        self.os.sleep_ms(s, ms);
    }
}

/// The identification clock is reachable: every base clock can be divided
/// down to it.
const _: () = assert!(255_000_000 / 2046 <= ID_CLOCK && 63_000_000 / 256 <= ID_CLOCK);
