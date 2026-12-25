// SPDX-License-Identifier: BSD-2-Clause
//! The CIX Sky1's audio subsystem: its clock controller (`CIXH6061`,
//! `sky1_audss`) and its reset controller (`CIXH6062`, `sky1_audss_rst`),
//! the two halves of one clock-and-reset unit whose registers both reach
//! through the shared window firmware names `audss_cru` (a `CIXHA018`,
//! `sky1_syscon`). From the clean-room `sky1-audio` specification, 00 and 01.
//!
//! The subsystem is one power domain, and an access to any of its registers
//! while it is down is a fatal asynchronous error. So the clock controller
//! brings it up before anything touches it (00 §0.5, 01 §1.7):
//!
//! 1. D0: the bus has run its power resource's `_ON` before attach (power
//!    and memory repair).
//! 2. The six SCMI parent clocks, enabled at their rates.
//! 3. A pulse of the audio interconnect's reset (S5 line 31, `"noc"`).
//! 4. The audio RCSU's address remap and bus timeout.
//!
//! Then it serves its 41 outputs by the IDs firmware's `CLKA` gives its
//! consumers (the HDA controller, the DMA engine, the I2S ports, the signal
//! processor). Outputs share gate bits, so enables are counted per bit
//! (01 §1.1.1). The reset controller serves the 16 block resets in
//! `SW_RST`; it touches no register at attach (its consumers wait for the
//! clock controller, which powers the window, through firmware's `DLKL`).
//!
//! FreeBSD has no driver for them; the names are recorded in
//! docs/overview/deviations.md.

#![no_std]
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

extern crate alloc;

pub mod cru;

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use bus::provider::{Clock, ClockHandle, Hz, Micros, ProviderError, Reset, ResetHandle};
use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use devtree::ids::AcpiId;
use sched::Sleepable;
use sync::SpinLock;

use cru::{Cru, Gate, Parents, Setting};

/// The clock controller's `_HID`.
pub const CLOCK_HID: &str = "CIXH6061";
/// The reset controller's `_HID`.
pub const RESET_HID: &str = "CIXH6062";
/// The `_DSD` reference both follow to the CRU's registers.
pub const CRU_PROPERTY: &str = "audss_cru";

/// The audio RCSU's address remap word and the value it takes
/// (`sky1-soc` §2.4.2).
pub const RCSU_REMAP: usize = 0x34;
const RCSU_REMAP_VALUE: u32 = 0x2000_0000;
/// The audio RCSU's bus timeout: enabled, 0x78 cycles.
pub const RCSU_TIMEOUT: usize = 0x1000;
const RCSU_TIMEOUT_VALUE: u32 = 1 << 31 | 0x78;

fn region_error() -> ProviderError {
    ProviderError::OutOfRange
}

/// The clock outputs over the CRU's words: [`Clock`].
pub struct Outputs<C> {
    cru: C,
    parents: Parents,
    /// Enables per gate bit.
    enabled: SpinLock<BTreeMap<Gate, u32>>,
}

impl<C> core::fmt::Debug for Outputs<C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Outputs")
            .field("parents", &self.parents)
            .finish_non_exhaustive()
    }
}

impl<C: Cru> Outputs<C> {
    /// The outputs of `cru`, whose parents run at `parents`.
    pub fn new(cru: C, parents: Parents) -> Self {
        Self {
            cru,
            parents,
            enabled: SpinLock::new(BTreeMap::new()),
        }
    }

    fn gate(id: u32) -> Result<Option<Gate>, ProviderError> {
        match cru::gate_of(id) {
            Some(cru::Switch::Gated(g)) => Ok(Some(g)),
            Some(cru::Switch::Always) => Ok(None),
            None => Err(ProviderError::NoSuchLine),
        }
    }

    /// The enables standing on `id`'s gate bit.
    #[must_use]
    pub fn enables(&self, id: u32) -> u32 {
        match Self::gate(id) {
            Ok(Some(g)) => self.enabled.lock().get(&g).copied().unwrap_or(0),
            _ => 0,
        }
    }

    fn enable_id(&self, id: u32) -> Result<(), ProviderError> {
        let Some(g) = Self::gate(id)? else {
            return Ok(());
        };
        let mut on = self.enabled.lock();
        let n = on.entry(g).or_insert(0);
        if *n == 0 {
            self.cru
                .update(g.offset, 1 << g.bit, 1 << g.bit)
                .ok_or_else(region_error)?;
        }
        *n += 1;
        Ok(())
    }

    fn disable_id(&self, id: u32) -> Result<(), ProviderError> {
        let Some(g) = Self::gate(id)? else {
            return Ok(());
        };
        let mut on = self.enabled.lock();
        let n = on.entry(g).or_insert(0);
        match *n {
            0 => {}
            1 => {
                self.cru
                    .update(g.offset, 1 << g.bit, 0)
                    .ok_or_else(region_error)?;
                *n = 0;
            }
            _ => *n -= 1,
        }
        Ok(())
    }

    fn rate_of(&self, id: u32) -> Result<Hz, ProviderError> {
        Self::gate(id)?;
        let word = |o| self.cru.read(o).ok_or_else(region_error);
        let s = Setting {
            div: word(cru::CLK_DIV)?,
            mux: word(cru::CLK_MUX)?,
            mclk: word(cru::MCLK)?,
        };
        cru::rate(id, &self.parents, s)
            .map(Hz)
            .ok_or(ProviderError::Unsupported)
    }
}

impl<C: Cru> Clock for Outputs<C> {
    fn enable(&self, _: &Sleepable, id: u32) -> Result<(), ProviderError> {
        self.enable_id(id)
    }

    fn disable(&self, _: &Sleepable, id: u32) -> Result<(), ProviderError> {
        self.disable_id(id)
    }

    fn rate(&self, _: &Sleepable, id: u32) -> Result<Hz, ProviderError> {
        self.rate_of(id)
    }

    // Rates are not changed: the HDA controller runs at its fixed rates,
    // and the I2S ports' selectors and dividers come with their driver.
    fn round_rate(&self, _: &Sleepable, id: u32, _: Hz) -> Result<Hz, ProviderError> {
        self.rate_of(id)
    }

    fn set_rate(&self, _: &Sleepable, id: u32, want: Hz) -> Result<(), ProviderError> {
        if self.rate_of(id)? == want {
            Ok(())
        } else {
            Err(ProviderError::Unsupported)
        }
    }
}

/// The block resets over the CRU's words: [`Reset`].
pub struct Resets<C> {
    cru: C,
}

impl<C> core::fmt::Debug for Resets<C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Resets").finish_non_exhaustive()
    }
}

impl<C: Cru> Resets<C> {
    /// The resets of `cru`.
    pub fn new(cru: C) -> Self {
        Self { cru }
    }

    fn set(&self, line: u32, running: bool) -> Result<(), ProviderError> {
        let bit = cru::reset_bit(line).ok_or(ProviderError::NoSuchLine)?;
        self.cru
            .update(cru::SW_RST, 1 << bit, u32::from(running) << bit)
            .ok_or_else(region_error)
    }
}

impl<C: Cru> Reset for Resets<C> {
    // Active low: clear holds the block in reset.
    fn assert(&self, _: &Sleepable, line: u32) -> Result<(), ProviderError> {
        self.set(line, false)
    }

    fn deassert(&self, _: &Sleepable, line: u32) -> Result<(), ProviderError> {
        self.set(line, true)
    }
}

fn provider(e: ProviderError) -> AttachError {
    AttachError::Device(match e {
        ProviderError::Firmware(_) => "firmware refused a parent clock",
        ProviderError::Timeout => "a provider did not answer",
        _ => "a parent clock or the interconnect reset failed",
    })
}

/// `sky1_audss`: the clock controller, which powers the subsystem up.
pub struct Sky1Audss {
    outputs: Arc<Outputs<bus::region::RegionHandle>>,
    /// The parents, kept enabled while the subsystem is up (01 §1.2.1).
    _parents: Vec<ClockHandle>,
    _noc: ResetHandle,
}

impl core::fmt::Debug for Sky1Audss {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.outputs.fmt(f)
    }
}

impl Driver for Sky1Audss {
    const NAME: &'static str = "sky1_audss";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new(CLOCK_HID)]);

    fn describe(_: &Ident) -> String {
        "CIX Sky1 audio subsystem".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let s = cx.sleepable();
        let unit = cx.unit();
        let log = |args: core::fmt::Arguments<'_>| {
            if bus::bootverbose() {
                bus::manager().log(format_args!("sky1_audss{unit}: {args}"));
            }
        };
        // Everything it needs before touching the subsystem: the CRU
        // window (not read yet), the RCSU, the parents, the reset.
        let cru = cx.region(CRU_PROPERTY)?;
        // AML's power resource writes the RCSU's power mask: shared.
        let rcsu = cx.mmio_bytes_shared(0)?;
        if rcsu.len() < RCSU_TIMEOUT + 4 {
            return Err(AttachError::Device("audio RCSU window too small"));
        }
        let mut noc = cx.reset(Some("noc"))?;
        // 2. The parents, running at their rates.
        let mut parents = Vec::new();
        let mut rates: Parents = [0; 6];
        for (k, (name, hz)) in cru::PARENTS.iter().enumerate() {
            let mut c = cx.clock(Some(name))?;
            c.enable(s).map_err(provider)?;
            c.set_rate(s, Hz(*hz)).map_err(provider)?;
            rates[k] = c.rate(s).map_err(provider)?.0;
            log(format_args!("{name}: {} Hz", rates[k]));
            parents.push(c);
        }
        // 3. The interconnect out of reset, with its clocks running.
        noc.pulse(s, Micros(2)).map_err(provider)?;
        // 4. The RCSU, then the CRU may be touched.
        rcsu.write32(RCSU_REMAP, RCSU_REMAP_VALUE);
        rcsu.write32(RCSU_TIMEOUT, RCSU_TIMEOUT_VALUE);
        log(format_args!(
            "up: gates {:#x}, dividers {:#x}, muxes {:#x}, resets {:#x}",
            cru.read(cru::CLK_GATE).unwrap_or(0),
            cru.read(cru::CLK_DIV).unwrap_or(0),
            cru.read(cru::CLK_MUX).unwrap_or(0),
            cru.read(cru::SW_RST).unwrap_or(0)
        ));
        Ok(Self {
            outputs: Arc::new(Outputs::new(cru, rates)),
            _parents: parents,
            _noc: noc,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        cx.provide_clocks(Arc::clone(&self.outputs) as Arc<dyn Clock>);
        Ok(())
    }

    // The subsystem stays up: nothing powers it down before suspend exists.
    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// `sky1_audss_rst`: the reset controller.
pub struct Sky1AudssRst {
    resets: Arc<Resets<bus::region::RegionHandle>>,
}

impl core::fmt::Debug for Sky1AudssRst {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.resets.fmt(f)
    }
}

impl Driver for Sky1AudssRst {
    const NAME: &'static str = "sky1_audss_rst";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new(RESET_HID)]);

    fn describe(_: &Ident) -> String {
        "CIX Sky1 audio reset controller".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        // The window is leased, never read here: the subsystem may still
        // be down.
        let cru = cx.region(CRU_PROPERTY)?;
        Ok(Self {
            resets: Arc::new(Resets::new(cru)),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        cx.provide_resets(Arc::clone(&self.resets) as Arc<dyn Reset>);
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// The clock controller's declaration for the build's driver table.
pub const CLOCKS: DriverDecl = DriverDecl::of::<Sky1Audss>();
/// The reset controller's declaration.
pub const RESETS: DriverDecl = DriverDecl::of::<Sky1AudssRst>();

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;
