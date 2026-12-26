// SPDX-License-Identifier: BSD-2-Clause
//! `gpio`: the pins of a Qualcomm SoC, its TLMM (top level mode multiplexer),
//! as ACPI describes the SC8280XP's (`QCOM060C`).
//!
//! Firmware leaves every pin in the function and with the bias its board
//! needs. Its lists of pins, though, are those of Qualcomm's reference design,
//! which a board need not follow. So:
//!
//! - Attaching changes no pin. A pin changes when a consumer configures it,
//!   and gets firmware's configuration back when its last consumer goes.
//! - A pin in a peripheral's function is that peripheral's: it can be read,
//!   but not configured, driven or made to interrupt
//!   ([`ProviderError::Claimed`]). No call changes a pin's function.
//! - Pins of the secure world are never touched, as an access to their
//!   registers faults. They are listed with no abilities.
//! - Firmware numbers some pins past the last one, for the interrupt
//!   controller that wakes the SoC. Those do not exist here.
//!
//! Pins interrupt through the device's first interrupt, by a cascaded domain.
//! An edge is acknowledged before its handler runs, and a level after it, and
//! once more before it is unmasked, as the status is latched.
//!
//! Behavior reference: the AbyssBSD Project's FreeBSD driver
//! (`sys/dev/qcom_tlmm/qcom_tlmm_acpi.c`), which ran on the Radxa Dragon Q8B,
//! and OpenBSD's sys/dev/acpi/qcgpio.c. FreeBSD has none for this SoC; the
//! class is the one its GPIO controllers take (docs/overview/deviations.md).

#![no_std]
// The tests make a `Sleepable` for the host; the driver has no unsafe code.
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};

use bus::gpio::{Gpio, PinCaps, PinMode, PinState, Pull};
use bus::provider::ProviderError;
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, ResourceError,
    StartCx, StopCx, StopReason,
};
use devtree::ids::AcpiId;
use irq::cascade::{Cascade, CascadeDomain};
use irq::{Filter, IrqDomain, IrqError, Polarity, Trigger};
use regs::{Bytes, Mmio32};
use sched::{IrqCx, Sleepable};
use sync::SpinLock;

/// A pin's registers. Each pin has a page of them.
pub mod reg {
    /// From one pin's registers to the next's.
    pub const STRIDE: usize = 0x1000;
    /// Its bias, function and direction.
    pub const CFG: usize = 0x0;
    /// Its level, and what it drives.
    pub const IO: usize = 0x4;
    /// Its interrupt.
    pub const INTR_CFG: usize = 0x8;
    /// Bit 0: its interrupt is pending. Writing 0 acknowledges it.
    pub const INTR_STATUS: usize = 0xc;

    /// `CFG`: the bias.
    pub const CFG_PULL: u32 = 3;
    /// `CFG`: pulled down.
    pub const CFG_PULL_DOWN: u32 = 1;
    /// `CFG`: pulled up.
    pub const CFG_PULL_UP: u32 = 3;
    /// `CFG`: the function; 0 is a pin of this controller's.
    pub const CFG_FUNCTION: u32 = 0xf << 2;
    /// `CFG`: an output.
    pub const CFG_OUTPUT: u32 = 1 << 9;

    /// `IO`: the pad's level.
    pub const IO_IN: u32 = 1;
    /// `IO`: the level an output drives.
    pub const IO_OUT: u32 = 1 << 1;

    /// `INTR_CFG`: the interrupt is on.
    pub const INTR_ENABLE: u32 = 1;
    /// `INTR_CFG`: a level is active high; set for edges.
    pub const INTR_HIGH: u32 = 1 << 1;
    /// `INTR_CFG`: a level (0), or which edges.
    pub const INTR_EDGES: u32 = 3 << 2;
    /// `INTR_CFG`: rising edges.
    pub const INTR_RISING: u32 = 1 << 2;
    /// `INTR_CFG`: falling edges.
    pub const INTR_FALLING: u32 = 2 << 2;
    /// `INTR_CFG`: the status is latched.
    pub const INTR_LATCH: u32 = 1 << 4;
    /// `INTR_CFG`: the processor that gets it.
    pub const INTR_TARGET: u32 = 7 << 5;
    /// `INTR_CFG`: the processor running this system. All of
    /// [`INTR_TARGET`] is nobody.
    pub const INTR_TARGET_APPS: u32 = 3 << 5;
}

/// A SoC's pins.
#[derive(Debug, PartialEq, Eq)]
pub struct Soc {
    /// What its firmware's `\_SB.SOID` says.
    pub id: u64,
    /// How many pins it has.
    pub pins: u32,
    /// The secure world's: first and count.
    pub secure: &'static [(u32, u32)],
}

/// The SoCs known.
pub const SOCS: &[Soc] = &[
    // The SC8280XP.
    Soc {
        id: 449,
        pins: 228,
        secure: &[(74, 6), (83, 4), (125, 2), (128, 2)],
    },
];

/// The SoC whose `\_SB.SOID` is `id`.
#[must_use]
pub fn soc(id: u64) -> Option<&'static Soc> {
    SOCS.iter().find(|s| s.id == id)
}

/// 64-bit words for the pins of any SoC.
const MAP: usize = 4;

/// A SoC's pins, over their registers.
pub struct Controller<W> {
    words: W,
    soc: &'static Soc,
    /// `CFG` and `IO` as firmware left them, by pin.
    firmware: Box<[(u32, u32)]>,
    /// Pins whose interrupt is on: those the parent interrupt looks at.
    on: [AtomicU64; MAP],
    /// Serializes read-modify-writes.
    lock: SpinLock<()>,
}

impl<W> core::fmt::Debug for Controller<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Controller")
            .field("soc", &self.soc)
            .finish_non_exhaustive()
    }
}

impl<W: Mmio32> Controller<W> {
    /// Takes over `soc`'s pins as they are. Only an interrupt somebody left on
    /// for this processor is turned off.
    pub fn new(words: W, soc: &'static Soc) -> Self {
        let mut c = Self {
            words,
            soc,
            firmware: Box::default(),
            on: [const { AtomicU64::new(0) }; MAP],
            lock: SpinLock::new(()),
        };
        c.firmware = (0..soc.pins)
            .map(|p| {
                if c.check(p).is_err() {
                    return (0, 0);
                }
                let v = c.read(p, reg::INTR_CFG);
                if v & reg::INTR_ENABLE != 0 && v & reg::INTR_TARGET == reg::INTR_TARGET_APPS {
                    c.write(p, reg::INTR_CFG, v & !reg::INTR_ENABLE);
                }
                (c.read(p, reg::CFG), c.read(p, reg::IO))
            })
            .collect();
        c
    }

    /// The bytes of registers `soc` has.
    #[must_use]
    pub fn window(soc: &Soc) -> usize {
        soc.pins as usize * reg::STRIDE
    }

    /// Whether `pin` may be touched at all.
    fn check(&self, pin: u32) -> Result<(), ProviderError> {
        let secure = |&(first, n): &(u32, u32)| (first..first + n).contains(&pin);
        if pin >= self.soc.pins || self.soc.secure.iter().any(secure) {
            return Err(ProviderError::NoSuchLine);
        }
        Ok(())
    }

    /// The caller has checked `pin`.
    fn read(&self, pin: u32, at: usize) -> u32 {
        self.words.read32(pin as usize * reg::STRIDE + at)
    }

    /// The caller has checked `pin`.
    fn write(&self, pin: u32, at: usize, v: u32) {
        self.words.write32(pin as usize * reg::STRIDE + at, v);
    }

    /// Changes a register of `pin`'s, which the caller has checked, if that
    /// makes a difference; with the lock held.
    fn update(&self, pin: u32, at: usize, clear: u32, set: u32) {
        let v = self.read(pin, at);
        let n = v & !clear | set;
        if n != v {
            self.write(pin, at, n);
        }
    }

    /// Whether `pin` is this controller's to change.
    fn ours(&self, pin: u32) -> Result<(), ProviderError> {
        self.check(pin)?;
        if self.read(pin, reg::CFG) & reg::CFG_FUNCTION != 0 {
            return Err(ProviderError::Claimed);
        }
        Ok(())
    }

    /// Sets `pin`'s direction and bias; an output's level first, so that it
    /// does not glitch.
    ///
    /// # Errors
    ///
    /// With nothing changed: [`ProviderError::NoSuchLine`] for a pin that is
    /// not there or the secure world's, [`ProviderError::Claimed`] for a
    /// peripheral's.
    pub fn configure(&self, pin: u32, mode: PinMode, pull: Pull) -> Result<(), ProviderError> {
        let _g = self.lock.lock();
        self.ours(pin)?;
        let (bias, set) = match pull {
            Pull::Default => (0, 0),
            Pull::None => (reg::CFG_PULL, 0),
            Pull::Up => (reg::CFG_PULL, reg::CFG_PULL_UP),
            Pull::Down => (reg::CFG_PULL, reg::CFG_PULL_DOWN),
        };
        match mode {
            PinMode::Input => self.update(pin, reg::CFG, bias | reg::CFG_OUTPUT, set),
            PinMode::Output { high } => {
                self.update(
                    pin,
                    reg::IO,
                    reg::IO_OUT,
                    if high { reg::IO_OUT } else { 0 },
                );
                self.update(pin, reg::CFG, bias, set | reg::CFG_OUTPUT);
            }
        }
        Ok(())
    }

    /// The level on `pin`'s pad.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NoSuchLine`], as [`Controller::configure`].
    pub fn level(&self, pin: u32) -> Result<bool, ProviderError> {
        self.check(pin)?;
        Ok(self.read(pin, reg::IO) & reg::IO_IN != 0)
    }

    /// Sets what `pin` drives to `level` of what it drives now.
    ///
    /// # Errors
    ///
    /// As [`Controller::configure`].
    pub fn drive(&self, pin: u32, level: impl Fn(bool) -> bool) -> Result<(), ProviderError> {
        let _g = self.lock.lock();
        self.ours(pin)?;
        let now = self.read(pin, reg::IO) & reg::IO_OUT != 0;
        let set = if level(now) { reg::IO_OUT } else { 0 };
        self.update(pin, reg::IO, reg::IO_OUT, set);
        Ok(())
    }

    /// What `pin` is doing, and its bias. The secure world's are a
    /// peripheral's.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NoSuchLine`] for a pin that is not there.
    pub fn state(&self, pin: u32) -> Result<(PinState, Pull), ProviderError> {
        if pin >= self.soc.pins {
            return Err(ProviderError::NoSuchLine);
        }
        if self.check(pin).is_err() {
            return Ok((PinState::Peripheral, Pull::Default));
        }
        let cfg = self.read(pin, reg::CFG);
        let state = if cfg & reg::CFG_FUNCTION != 0 {
            PinState::Peripheral
        } else if cfg & reg::CFG_OUTPUT != 0 {
            PinState::Output
        } else {
            PinState::Input
        };
        let pull = match cfg & reg::CFG_PULL {
            0 => Pull::None,
            reg::CFG_PULL_DOWN => Pull::Down,
            reg::CFG_PULL_UP => Pull::Up,
            _ => Pull::Default,
        };
        Ok((state, pull))
    }

    /// `pin`'s last consumer is gone: it is as firmware left it.
    pub fn restore(&self, pin: u32) {
        let _g = self.lock.lock();
        let (Ok(()), Some(&(cfg, io))) = (self.ours(pin), self.firmware.get(pin as usize)) else {
            return;
        };
        self.update(pin, reg::IO, reg::IO_OUT, io & reg::IO_OUT);
        self.update(pin, reg::CFG, u32::MAX, cfg);
    }

    /// Turns `pin`'s interrupt on or off, for a pin with one set up.
    fn switch(&self, pin: u32, on: bool) {
        if self.check(pin).is_err() {
            return;
        }
        let bit = 1 << (pin % 64);
        let Some(map) = self.on.get(pin as usize / 64) else {
            return;
        };
        let _g = self.lock.lock();
        if on {
            map.fetch_or(bit, Ordering::Release);
            if self.is_level(pin) {
                // Latched while the handler dealt with it.
                self.acknowledge(pin);
            }
            self.update(pin, reg::INTR_CFG, 0, reg::INTR_ENABLE);
        } else {
            self.update(pin, reg::INTR_CFG, reg::INTR_ENABLE, 0);
            map.fetch_and(!bit, Ordering::Release);
        }
    }

    fn is_level(&self, pin: u32) -> bool {
        self.read(pin, reg::INTR_CFG) & reg::INTR_EDGES == 0
    }

    fn acknowledge(&self, pin: u32) {
        self.write(pin, reg::INTR_STATUS, 0);
    }

    /// The parent interrupt's work: each pending pin runs its handlers through
    /// `dispatch`. A pin `dispatch` has no handler for is turned off. False if
    /// nothing was pending.
    pub fn service(&self, mut dispatch: impl FnMut(u32) -> bool) -> bool {
        let mut any = false;
        for (first, map) in (0u32..).step_by(64).zip(&self.on) {
            let mut left = map.load(Ordering::Acquire);
            while left != 0 {
                let pin = first + left.trailing_zeros();
                left &= left - 1;
                if self.read(pin, reg::INTR_STATUS) & 1 == 0 {
                    continue;
                }
                any = true;
                let level = self.is_level(pin);
                if !level {
                    self.acknowledge(pin);
                }
                if !dispatch(pin) {
                    self.switch(pin, false);
                }
                if level {
                    self.acknowledge(pin);
                }
                // The parent is a level: the writes land before it is asked
                // again.
                let _ = self.read(pin, reg::INTR_STATUS);
            }
        }
        any
    }
}

impl<W: Mmio32> Cascade for Controller<W> {
    fn name(&self) -> &'static str {
        "gpio"
    }

    fn inputs(&self) -> u32 {
        self.soc.pins
    }

    fn configure(&self, hw: u32, trigger: Trigger, polarity: Polarity) -> Result<(), IrqError> {
        let kind = match (trigger, polarity) {
            (Trigger::Level, Polarity::Low) => 0,
            (Trigger::Level, Polarity::High) => reg::INTR_HIGH,
            (Trigger::Edge, Polarity::High) => reg::INTR_RISING | reg::INTR_HIGH,
            (Trigger::Edge, Polarity::Low) => reg::INTR_FALLING | reg::INTR_HIGH,
            (Trigger::Edge, Polarity::Both) => reg::INTR_EDGES | reg::INTR_HIGH,
            (Trigger::Level, Polarity::Both) => return Err(IrqError::Unsupported),
        };
        let _g = self.lock.lock();
        self.ours(hw).map_err(|e| match e {
            ProviderError::Claimed => IrqError::Busy,
            _ => IrqError::NoSuchInput,
        })?;
        self.update(
            hw,
            reg::INTR_CFG,
            reg::INTR_ENABLE | reg::INTR_HIGH | reg::INTR_EDGES | reg::INTR_TARGET,
            kind | reg::INTR_LATCH | reg::INTR_TARGET_APPS,
        );
        // Not for an edge from before.
        self.acknowledge(hw);
        Ok(())
    }

    fn release(&self, hw: u32) {
        self.switch(hw, false);
        if self.check(hw).is_ok() {
            let _g = self.lock.lock();
            self.update(hw, reg::INTR_CFG, 0, reg::INTR_TARGET);
            self.acknowledge(hw);
        }
    }

    fn mask(&self, hw: u32) {
        self.switch(hw, false);
    }

    fn unmask(&self, hw: u32) {
        self.switch(hw, true);
    }
}

/// The pins as a GPIO provider, and the domain they interrupt in.
pub struct Pins<W> {
    ctl: Arc<Controller<W>>,
    domain: Option<&'static dyn IrqDomain>,
}

impl<W> core::fmt::Debug for Pins<W> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.ctl.fmt(f)
    }
}

impl<W: Mmio32> Pins<W> {
    /// `ctl`'s pins, interrupting in `domain`.
    pub fn new(ctl: Arc<Controller<W>>, domain: Option<&'static dyn IrqDomain>) -> Self {
        Self { ctl, domain }
    }
}

impl<W: Mmio32> Gpio for Pins<W> {
    fn pins(&self) -> u32 {
        self.ctl.soc.pins
    }

    fn configure(
        &self,
        _: &Sleepable,
        pin: u32,
        mode: PinMode,
        pull: Pull,
    ) -> Result<(), ProviderError> {
        self.ctl.configure(pin, mode, pull)
    }

    fn get(&self, _: &Sleepable, pin: u32) -> Result<bool, ProviderError> {
        self.ctl.level(pin)
    }

    fn set(&self, _: &Sleepable, pin: u32, high: bool) -> Result<(), ProviderError> {
        self.ctl.drive(pin, |_| high)
    }

    fn toggle(&self, _: &Sleepable, pin: u32) -> Result<(), ProviderError> {
        self.ctl.drive(pin, |now| !now)
    }

    fn release(&self, _: &Sleepable, pin: u32) {
        self.ctl.restore(pin);
    }

    fn interrupts(&self) -> Option<&'static dyn IrqDomain> {
        self.domain
    }

    fn state(&self, _: &Sleepable, pin: u32) -> Result<PinState, ProviderError> {
        self.ctl.state(pin).map(|(s, _)| s)
    }

    fn pull(&self, _: &Sleepable, pin: u32) -> Result<Pull, ProviderError> {
        self.ctl.state(pin).map(|(_, p)| p)
    }

    fn caps(&self, pin: u32) -> PinCaps {
        let there = self.ctl.check(pin).is_ok();
        PinCaps {
            input: there,
            output: there,
            pull_up: there,
            pull_down: there,
        }
    }

    /// `gpio<pin>`, as the AbyssBSD Project's FreeBSD driver names them.
    fn name(&self, pin: u32) -> String {
        alloc::format!("gpio{pin}")
    }
}

/// `gpioN`.
pub struct Tlmm {
    ctl: Arc<Controller<MmioGrant<Bytes>>>,
    cascade: CascadeDomain,
    node: aml::NodeId,
    parent: SpinLock<Option<IrqLine>>,
}

impl core::fmt::Debug for Tlmm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.ctl.fmt(f)
    }
}

fn intr(d: &Tlmm, _: usize, cx: &IrqCx) -> Filter {
    if d.ctl.service(|pin| d.cascade.dispatch(pin, cx)) {
        Filter::Handled
    } else {
        Filter::Stray
    }
}

/// The SoC firmware says it runs on.
pub fn identify(i: &mut aml::Interpreter, h: &mut dyn aml::Host) -> Option<&'static Soc> {
    let path = aml::AmlPath::parse("\\_SB.SOID").ok()?;
    match i.evaluate(&path, alloc::vec::Vec::new(), h) {
        Ok(aml::Value::Integer(id)) => soc(id),
        _ => None,
    }
}

impl Driver for Tlmm {
    const NAME: &'static str = "gpio";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("QCOM060C")]);

    fn describe(_: &Ident) -> String {
        "Qualcomm TLMM GPIO controller".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let node = cx
            .bus_data::<acpi::AcpiDevice>()
            .ok_or(AttachError::Decline)?
            .node;
        let svc = acpi::service().ok_or(AttachError::Decline)?;
        // Which pins are the secure world's depends on it.
        let soc = svc
            .run(cx.sleepable(), |i, h| identify(i, h))
            .ok_or(AttachError::Device("an unknown SoC"))?;
        let regs = cx.mmio_bytes(0)?;
        if regs.len() < Controller::<MmioGrant<Bytes>>::window(soc) {
            return Err(AttachError::Device("register window too small"));
        }
        let parent = cx.irq(0)?;
        let ctl = Arc::new(Controller::new(regs, soc));
        let cascade = CascadeDomain::new(Arc::clone(&ctl) as Arc<dyn Cascade>)
            .map_err(|e| AttachError::from(ResourceError::Irq(e)))?;
        Ok(Self {
            ctl,
            cascade,
            node,
            parent: SpinLock::new(Some(parent)),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let source = cx.provide_gpio(Arc::new(Pins::new(
            Arc::clone(&self.ctl),
            Some(self.cascade.domain()),
        )));
        // Taken in its own statement: installing may sleep.
        let parent = self.parent.lock().take();
        if let Some(line) = parent {
            cx.interrupt(line, Some(intr), None, 0)?;
        }
        // Its bus, which adds `gpioc` and the `_AEI`'s `gpio_aei`.
        let data = gpiobus::GpioBusData {
            source,
            controller: cx.node(),
            acpi: Some(self.node),
            unit: cx.unit(),
        };
        cx.add_child(
            gpiobus::bus_ident(true),
            Some(Arc::new(data)),
            alloc::vec::Vec::new(),
        );
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        // Consumers have gone; nothing of theirs is left on.
        for pin in 0..self.ctl.soc.pins {
            if self.ctl.on[pin as usize / 64].load(Ordering::Acquire) >> (pin % 64) & 1 != 0 {
                Cascade::release(&*self.ctl, pin);
            }
        }
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Tlmm>();

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;
