// SPDX-License-Identifier: BSD-2-Clause
//! `sdhci_acpi`: controllers firmware describes: Intel's and AMD's, and
//! Qualcomm's (`QCOM2466` on the SC8280XP), which FreeBSD does not drive.
//!
//! Qualcomm's controller has its supplies switched by the power management
//! chip. After each write that may change them it raises a request, and
//! goes on only when software has answered it ([`Window`]). Firmware keeps
//! the supplies on, so the answer is that it is done. The supply for the
//! card's signals stays at 3 V: the 1.8 V modes are left out of the
//! capabilities.
//!
//! Its card detection is a pin of the pin controller, low for a card.
//!
//! Behavior reference: sys/dev/sdhci/sdhci_acpi.c and sdhci_fdt_gpio.c. The
//! power requests are from the clean-room specification of the SC8280XP.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::AtomicI32;

use bus::gpio::{GpioPins, PinMode, Pull};
use bus::{
    AttachCx, AttachError, Concurrency, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant,
    StartCx, StopCx, StopReason,
};
use devtree::ids::AcpiId;
use devtree::matching::Matches as _;
use irq::Filter;
use regs::Bytes;
use sched::{IrqCx, Sleepable};
use sync::SpinLock;

use crate::reg::{self, Regs, caps};
use crate::slot::{self, Config, Detect, Kernel, Os, Slot, quirk};
use crate::watch::{self, Watched};

/// The power requests (`PWRCTL`).
mod pwrctl {
    pub(super) const STATUS: usize = 0x240;
    pub(super) const MASK: usize = 0x244;
    pub(super) const CLEAR: usize = 0x248;
    pub(super) const CONTROL: usize = 0x24c;
    pub(super) const ALL: u32 = 0xf;
    /// The bus supply is to go off or on, or the signals' low or high.
    pub(super) const BUS: u32 = 0x3;
    pub(super) const IO: u32 = 0xc;
    pub(super) const BUS_DONE: u32 = 0x1;
    pub(super) const IO_DONE: u32 = 0x4;
    pub(super) const WINDOW: usize = 0x250;
}

/// The second capabilities register's 1.8 V modes.
const UHS_MODES: u32 = 0x7;
const QUALCOMM: &str = "Qualcomm SDHCI-MSM SD Controller";

/// Hardware ID, `_UID` if it matters, description, quirks.
const KNOWN: &[(&str, &str, &str, u32)] = &[
    (
        "80860F14",
        "1",
        "Intel Bay Trail/Braswell eMMC 4.5/4.5.1 Controller",
        quirk::INTEL_POWER_UP,
    ),
    (
        "80860F14",
        "3",
        "Intel Bay Trail/Braswell SDXC Controller",
        0,
    ),
    (
        "80860F16",
        "",
        "Intel Bay Trail/Braswell SDXC Controller",
        0,
    ),
    (
        "80865ACA",
        "",
        "Intel Apollo Lake SDXC Controller",
        quirk::BROKEN_DMA,
    ),
    (
        "80865ACC",
        "",
        "Intel Apollo Lake eMMC 5.0 Controller",
        quirk::BROKEN_DMA | quirk::INTEL_POWER_UP,
    ),
    (
        "AMDI0040",
        "",
        "AMD eMMC 5.0 Controller",
        quirk::DMA_32BIT_SIZE,
    ),
    ("QCOM2466", "", QUALCOMM, 0),
];

const IDS: [AcpiId; KNOWN.len()] = {
    let mut t = [AcpiId::new(""); KNOWN.len()];
    let mut i = 0;
    while i < KNOWN.len() {
        t[i] = AcpiId::new(KNOWN[i].0);
        i += 1;
    }
    t
};

/// The controller's registers; Qualcomm's with its power requests.
pub struct Window<R> {
    regs: R,
    /// To answer them with.
    power: Option<Arc<dyn Os>>,
}

impl<R: Regs> Window<R> {
    /// Registers with nothing special.
    pub fn plain(regs: R) -> Self {
        Self { regs, power: None }
    }

    /// Qualcomm's: what is left of earlier requests is dropped, and the
    /// status shows new ones.
    pub fn qualcomm(regs: R, os: Arc<dyn Os>) -> Self {
        regs.write32(pwrctl::CLEAR, pwrctl::ALL);
        regs.write32(pwrctl::MASK, pwrctl::ALL);
        Self {
            regs,
            power: Some(os),
        }
    }

    /// Answers the power request that the write just made may have raised.
    fn answer(&self) {
        let Some(os) = &self.power else {
            return;
        };
        for _ in 0..1000 {
            let asked = self.regs.read32(pwrctl::STATUS) & pwrctl::ALL;
            if asked != 0 {
                let mut done = 0;
                if asked & pwrctl::BUS != 0 {
                    done |= pwrctl::BUS_DONE;
                }
                if asked & pwrctl::IO != 0 {
                    done |= pwrctl::IO_DONE;
                }
                self.regs.write32(pwrctl::CLEAR, asked);
                self.regs.write32(pwrctl::CONTROL, done);
                return;
            }
            os.delay_us(10);
        }
        // It raised none: nothing changed.
    }
}

impl<R: Regs> Regs for Window<R> {
    fn read8(&self, at: usize) -> u8 {
        self.regs.read8(at)
    }
    fn read16(&self, at: usize) -> u16 {
        self.regs.read16(at)
    }
    fn read32(&self, at: usize) -> u32 {
        self.regs.read32(at)
    }
    fn write8(&self, at: usize, v: u8) {
        self.regs.write8(at, v);
        if matches!(at, reg::POWER_CONTROL | reg::SOFTWARE_RESET) {
            self.answer();
        }
    }
    fn write16(&self, at: usize, v: u16) {
        self.regs.write16(at, v);
        if at == reg::HOST_CONTROL2 {
            self.answer();
        }
    }
    fn write32(&self, at: usize, v: u32) {
        self.regs.write32(at, v);
    }
}

/// The capabilities without what needs the signals at 1.8 V.
#[must_use]
pub fn without_low_voltage(first: u32, second: u32) -> (u32, u32) {
    (first & !caps::VDD_180, second & !UHS_MODES)
}

/// `sdhci_acpiN`.
#[derive(Debug)]
pub struct SdhciAcpi {
    slots: Vec<Watched<Window<MmioGrant<Bytes>>>>,
    unit: u32,
    timeout: Arc<AtomicI32>,
    irq: SpinLock<Option<IrqLine>>,
    detect: SpinLock<Option<IrqLine>>,
    period: u64,
}

impl<R> core::fmt::Debug for Window<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Window").finish_non_exhaustive()
    }
}

fn intr(d: &SdhciAcpi, _: usize, _: &IrqCx) -> Filter {
    if d.slots.iter().any(|w| w.slot.intr()) {
        Filter::Handled
    } else {
        Filter::Stray
    }
}

/// The card detection pin changed: the slot's thread looks at it.
fn detect(d: &SdhciAcpi, _: usize, _: &IrqCx) -> Filter {
    for w in &d.slots {
        w.slot.changed(None);
    }
    Filter::Handled
}

/// The card detection pin, made an input with a pull-up, as the switch
/// only closes to ground.
fn card_pin(cx: &mut AttachCx<'_>) -> Option<Arc<GpioPins>> {
    let pins = cx.gpio(0).ok()?;
    pins.configure(cx.sleepable(), 0, PinMode::Input, Pull::Up)
        .ok()?;
    Some(Arc::new(pins))
}

impl Driver for SdhciAcpi {
    const NAME: &'static str = "sdhci_acpi";
    const IDS: Ids = Ids::Acpi(&IDS);
    const CONCURRENCY: Concurrency = Concurrency::Concurrent;

    fn describe(ident: &Ident) -> String {
        find(ident).map_or("SD HCI", |k| k.2).into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let &(id, _, _, quirks) = find(cx.ident()).ok_or(AttachError::Decline)?;
        let qualcomm = id == "QCOM2466";
        let unit = cx.unit();
        let regs = cx.mmio_bytes(0)?;
        let least = if qualcomm {
            pwrctl::WINDOW
        } else {
            reg::WINDOW
        };
        if regs.len() < least {
            return Err(AttachError::Device("register window too small"));
        }
        let irq = cx.irq(0)?;
        let tag = cx.dma_tag(slot::constraints())?;
        let os: Arc<dyn Os> = Arc::new(Kernel::default());
        let (mut line, mut period) = (None, watch::IDLE_NS);
        let (caps, detect, regs) = if qualcomm {
            let caps = without_low_voltage(
                regs.read32(reg::CAPABILITIES),
                regs.read32(reg::CAPABILITIES2),
            );
            let detect = if let Some(pin) = card_pin(cx) {
                line = cx
                    .pin_interrupt(&pin, 0, irq::Trigger::Edge, irq::Polarity::Both)
                    .ok();
                if line.is_none() {
                    period = watch::POLL_NS;
                }
                // Low: a card is in. One that cannot be read is taken to be
                // in, and its commands fail if it is not.
                Detect::Outside(Box::new(move |s: &Sleepable| {
                    !pin.get(s, 0).unwrap_or(false)
                }))
            } else {
                // The slot keeps the card it has.
                Detect::Fixed
            };
            (Some(caps), detect, Window::qualcomm(regs, Arc::clone(&os)))
        } else {
            (None, Detect::Controller, Window::plain(regs))
        };
        let timeout = Arc::new(AtomicI32::new(10));
        let slot = Slot::new(
            regs,
            os,
            Config {
                name: format!("sdhci_acpi{unit}-slot0"),
                quirks,
                caps,
                detect,
            },
            Some(tag),
            Arc::clone(&timeout),
            cx.sleepable(),
        )
        .map_err(AttachError::Device)?;
        Ok(Self {
            slots: vec![Watched::new(slot)],
            unit,
            timeout,
            irq: SpinLock::new(Some(irq)),
            detect: SpinLock::new(line),
            period,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // Each taken in its own statement: installing may sleep.
        let line = self.irq.lock().take();
        if let Some(line) = line {
            cx.interrupt(line, Some(intr), None, 0)?;
        }
        let line = self.detect.lock().take();
        let mut period = self.period;
        if let Some(line) = line
            && cx.interrupt(line, Some(detect), None, 0).is_err()
        {
            period = watch::POLL_NS;
        }
        let (s, node) = (cx.sleepable(), cx.node());
        watch::sysctls(s, Self::NAME, self.unit, &self.timeout, &self.slots);
        for w in &self.slots {
            let name = format!("sdhci_acpi{}: slot0", self.unit);
            w.start(s, node, &name, period)?;
        }
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let mut done = true;
        for w in &self.slots {
            done &= w.stop(cx.sleepable());
        }
        cx.has_stopped(done, "the slot's reset did not finish");
    }
}

/// The table's entry for a device.
fn find(ident: &Ident) -> Option<&'static (&'static str, &'static str, &'static str, u32)> {
    let Ident::Acpi(i, _) = ident else {
        return None;
    };
    KNOWN.iter().find(|k| {
        AcpiId::new(k.0).rank_for(i).is_some() && (k.1.is_empty() || i.uid.as_deref() == Some(k.1))
    })
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<SdhciAcpi>();
