// SPDX-License-Identifier: BSD-2-Clause
//! `msm`: Qualcomm's Adreno 690, the graphics processor of the SC8280XP (ACPI `QCOM0636`, on
//! the Radxa Dragon Q8B).
//!
//! Firmware leaves the whole of it without power. So far the driver can bring up the domain
//! that holds the management unit, the graphics clock controller and the graphics SMMU, and
//! say what it finds there. It does so only when `dev.msm.N.power` is written, never at attach:
//! a wrong access to this hardware resets the machine, and a driver that did that at attach
//! would keep an installed kernel from starting.
//!
//! The ACPI device stands for the display and the video codec as well; this driver takes of
//! its resources only the graphics processor's. The global clock controller's registers and the
//! SMMU's are in none of them, and are mapped by address.
//!
//! Behavior reference: the clean-room specification in
//! `~/Projects/OS/chinese-wall/specs/adreno-a690` (chapter 01). FreeBSD has no driver.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use adreno::power::{self, GLOBAL_WINDOWS, Io, Reg};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, MmioGrant, StartCx, StopCx, StopReason,
};
use devtree::ids::AcpiId;
use regs::Bytes;
use sync::SpinLock;

/// Of the device's memory resources, the one with the management unit and, further in, the
/// graphics clock controller (01 §1).
const UNIT_WINDOW: usize = 3;
const CLOCK_CONTROLLER: usize = 0x3_0000;
const CLOCK_CONTROLLER_LEN: usize = 0x9000;

/// The graphics SMMU's first page of registers, with what identifies it.
const SMMU: (u64, u64) = (0x03DA_0000, 0x1000);
const SMMU_CR0: usize = 0x00;
const SMMU_ID0: usize = 0x20;
const SMMU_ID1: usize = 0x24;
const SMMU_ID2: usize = 0x28;

/// The registers the power sequence uses.
struct Clocks {
    /// The global clock controller's two windows, in [`GLOBAL_WINDOWS`]' order.
    global: [MmioGrant<Bytes>; 2],
    /// The management unit's window, for the graphics clock controller in it.
    unit: MmioGrant<Bytes>,
}

impl Clocks {
    fn global(&self, addr: u32) -> Option<(&MmioGrant<Bytes>, usize)> {
        GLOBAL_WINDOWS
            .iter()
            .zip(&self.global)
            .find_map(|(&(base, len), grant)| {
                let off = addr.checked_sub(base).filter(|&o| o < len)?;
                Some((grant, off as usize))
            })
    }

    fn graphics(off: u32) -> Option<usize> {
        let off = off as usize;
        (off + 4 <= CLOCK_CONTROLLER_LEN).then_some(CLOCK_CONTROLLER + off)
    }
}

impl Io for Clocks {
    fn read(&self, r: Reg) -> u32 {
        match r {
            Reg::Global(a) => self.global(a).map(|(g, off)| g.read32(off)),
            Reg::Graphics(o) => Self::graphics(o).map(|off| self.unit.read32(off)),
        }
        // A register outside the windows is not there.
        .unwrap_or(u32::MAX)
    }

    fn write(&self, r: Reg, v: u32) {
        match r {
            Reg::Global(a) => {
                if let Some((g, off)) = self.global(a) {
                    g.write32(off, v);
                }
            }
            Reg::Graphics(o) => {
                if let Some(off) = Self::graphics(o) {
                    self.unit.write32(off, v);
                }
            }
        }
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }
}

/// Whether the always-on domain has power, as far as the driver made it so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Power {
    Off,
    On,
    /// And why.
    Failed(power::Error),
}

struct Device {
    unit: u32,
    clocks: Clocks,
    smmu: MmioGrant<Bytes>,
    power: SpinLock<Power>,
    /// A change of power is under way.
    changing: AtomicBool,
    /// What was read once the domain was on.
    found: SpinLock<String>,
}

impl Device {
    fn log(&self, what: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("msm{}: {what}", self.unit));
    }

    /// Switches the domain on or off. One change at a time.
    fn set_power(&self, on: bool) -> Result<(), Errno> {
        if self.changing.swap(true, Ordering::Acquire) {
            return Err(Errno::EBUSY);
        }
        let now = *self.power.lock();
        let r = match (now, on) {
            (Power::On, true) | (Power::Off | Power::Failed(_), false) => Ok(()),
            (Power::On, false) => {
                power::down(&self.clocks);
                *self.power.lock() = Power::Off;
                self.log(format_args!("always-on domain off"));
                Ok(())
            }
            (Power::Off | Power::Failed(_), true) => match power::up(&self.clocks) {
                Ok(()) => {
                    *self.power.lock() = Power::On;
                    self.identify();
                    Ok(())
                }
                Err(e) => {
                    *self.power.lock() = Power::Failed(e);
                    self.log(format_args!("always-on domain not started: {e:?}"));
                    Err(Errno::EIO)
                }
            },
        };
        self.changing.store(false, Ordering::Release);
        r
    }

    /// Reads what tells that the domain is on and what the SMMU is. The domain must be on.
    fn identify(&self) {
        let c = &self.clocks;
        let text = format!(
            "domain {:#010x} status {:#010x} unit clock {:#010x}; SMMU CR0 {:#010x} ID0 {:#010x} \
             ID1 {:#010x} ID2 {:#010x}",
            c.read(Reg::Graphics(0x106C)),
            c.read(Reg::Graphics(0x1540)),
            c.read(Reg::Graphics(0x1098)),
            self.smmu.read32(SMMU_CR0),
            self.smmu.read32(SMMU_ID0),
            self.smmu.read32(SMMU_ID1),
            self.smmu.read32(SMMU_ID2),
        );
        self.log(format_args!("always-on domain on: {text}"));
        *self.found.lock() = text;
    }
}

/// `msm0`.
pub struct Msm {
    dev: Arc<Device>,
}

impl core::fmt::Debug for Msm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Msm")
            .field("power", &*self.dev.power.lock())
            .finish_non_exhaustive()
    }
}

impl Driver for Msm {
    const NAME: &'static str = "msm";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("QCOM0636")]);

    fn describe(_: &Ident) -> String {
        "Qualcomm Adreno 690".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        // Mapped, and not touched: nothing here has power yet.
        let unit = cx.mmio_bytes(UNIT_WINDOW)?;
        if unit.len() < CLOCK_CONTROLLER + CLOCK_CONTROLLER_LEN {
            return Err(AttachError::Device("management unit window too small"));
        }
        let [a, b] = GLOBAL_WINDOWS;
        let global = [
            cx.mmio_bytes_at(u64::from(a.0), u64::from(a.1))?,
            cx.mmio_bytes_at(u64::from(b.0), u64::from(b.1))?,
        ];
        let smmu = cx.mmio_bytes_at(SMMU.0, SMMU.1)?;
        Ok(Self {
            dev: Arc::new(Device {
                unit: cx.unit(),
                clocks: Clocks { global, unit },
                smmu,
                power: SpinLock::new(Power::Off),
                changing: AtomicBool::new(false),
                found: SpinLock::new(String::new()),
            }),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let unit = self.dev.unit;
        let (show, set, found) = (
            Arc::clone(&self.dev),
            Arc::clone(&self.dev),
            Arc::clone(&self.dev),
        );
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let (show, set, found) = (Arc::clone(&show), Arc::clone(&set), Arc::clone(&found));
            let _ = t.add_writable(
                node,
                sysctl::Number::Auto,
                "power",
                "Whether the always-on domain has power (write 1 to switch it on, 0 off)",
                0,
                sysctl::Value::Int(Box::new(move || i32::from(*show.power.lock() == Power::On))),
                sysctl::int_writer(move |v| match v {
                    0 => set.set_power(false),
                    1 => set.set_power(true),
                    _ => Err(Errno::EINVAL),
                }),
            );
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "found",
                "What was read when the always-on domain came on",
                sysctl::Value::Str(Box::new(move |out| out.push_str(&found.found.lock()))),
            );
        });
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        // As firmware left it, for whatever starts next. A change under way has the registers.
        let _ = self.dev.set_power(false);
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Msm>();
