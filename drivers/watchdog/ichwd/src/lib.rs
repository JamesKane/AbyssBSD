// SPDX-License-Identifier: BSD-2-Clause
//! The Intel ICH TCO watchdog (`ichwd`), a child of `isa0` on Intel LPC
//! bridges, as FreeBSD's identify routine adds it.
//!
//! TCO version 2 (ICH6 on, including QEMU's ICH9): a countdown in 0.6 s
//! ticks from `TCO_TMR`; writing `TCO_RLD` reloads it; `TCO_TMR_HLT`
//! stops it. The first expiry sets a status bit, the second resets the
//! machine, unless the chipset's `NO_REBOOT` bit (in GCS) is set, which
//! attach clears as FreeBSD does, refusing the device if it sticks.
//!
//! TCO version 4 (the 100 series on) is the same timer reached another way:
//! the SMBus function says where its ports are, and `NO_REBOOT` is in the
//! SMBus unit's registers on the chipset's sideband, behind a bridge that
//! firmware hides ([`mod@v4`]).
//!
//! Behavior reference: sys/dev/ichwd/ichwd.c; for the 600 and 700 series,
//! which FreeBSD does not know, Intel's datasheet 680836-005 (volume 2):
//! §3.1 (the bridge), §4.2.4 (SMI enable), §6.1.17, §6.1.18 and §6.3.2 (the
//! SMBus function), §31.1 (the timer).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod v4;

use alloc::string::String;
use alloc::sync::Arc;

use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IoGrant, MmioGrant, StartCx, StopCx,
    StopReason,
};
use regs::Bytes;
use sync::SpinLock;
use watchdog::{Watchdog, WatchdogError};

/// TCO registers, from the TCO base.
const TCO_RLD: u16 = 0x00;
const TCO1_STS: u16 = 0x04;
const TCO2_STS: u16 = 0x06;
const TCO1_CNT: u16 = 0x08;
const TCO_TMR: u16 = 0x12;
const TCO_TIMEOUT: u16 = 1 << 3;
const TCO_SECOND_TO: u16 = 1 << 1;
/// Status 2: the processor did not start after a reset (before version 4).
const TCO_BOOT_STS: u16 = 1 << 2;
const TCO_TMR_HLT: u16 = 1 << 11;
/// Control 1's one bit that is firmware's to choose (NMIs become SMIs); the
/// rest must be written as zero, or strike an NMI or lock a register.
const TCO_CNT_PRESERVE: u16 = 1 << 9;
/// Version 2's timer field.
const TMR_MASK: u16 = 0x3ff;
/// The shortest and longest counts the hardware honors.
const TMR_MIN: u16 = 4;
/// Milliseconds per tick.
const TICK_MS: u64 = 600;
/// The SMI registers, from the ACPI PM base: enable, then status.
pub const SMI_OFFSET: u16 = 0x30;
/// Bytes of them.
pub const SMI_LEN: u16 = 8;
/// SMI enable: the timer's first expiry raises an SMI.
const SMI_TCO_EN: u32 = 1 << 13;

/// How a chipset's timer is reached; its bus data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    /// ICH6 to the 9 series: `NO_REBOOT` is in the root complex's GCS.
    V2,
    /// The 100 series on: it is in the SMBus unit's General Control.
    V4,
}

impl Version {
    /// `NO_REBOOT` in the register it is in: no reset on the second expiry.
    const fn no_reboot(self) -> u32 {
        match self {
            Self::V2 => 1 << 5,
            Self::V4 => 1 << 1,
        }
    }
}

/// One 32-bit register, in ports or memory.
pub trait Reg32 {
    /// Reads it.
    fn get(&self) -> u32;
    /// Writes it.
    fn set(&self, v: u32);
}

impl Reg32 for IoGrant {
    fn get(&self) -> u32 {
        self.read32(0)
    }
    fn set(&self, v: u32) {
        self.write32(0, v);
    }
}

impl Reg32 for MmioGrant<Bytes> {
    fn get(&self) -> u32 {
        self.read32(0)
    }
    fn set(&self, v: u32) {
        self.write32(0, v);
    }
}

/// Why the timer may not reset the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refused {
    /// The register reads as ones: it is not there, or firmware closed it.
    Silent,
    /// `NO_REBOOT` stays set: a strap on the board holds it.
    Held,
}

impl Refused {
    /// FreeBSD's words, and which of the two it is.
    const fn why(self) -> &'static str {
        match self {
            Self::Silent => {
                "ICH WDT present but disabled in BIOS or hardware (its NO_REBOOT register does not answer)"
            }
            Self::Held => "ICH WDT present but disabled in BIOS or hardware (NO_REBOOT stays set)",
        }
    }
}

/// Clears `NO_REBOOT` in `reg`, if the chipset lets it go.
fn allow_reboot(reg: &impl Reg32, version: Version) -> Result<(), Refused> {
    let v = reg.get();
    if v == u32::MAX {
        return Err(Refused::Silent);
    }
    reg.set(v & !version.no_reboot());
    if reg.get() & version.no_reboot() == 0 {
        Ok(())
    } else {
        Err(Refused::Held)
    }
}

/// Stops the timer's first expiry from raising an SMI: some firmware's
/// handler stops the timer there, and the machine never resets. Returns
/// whether it did raise one.
fn smi_off(reg: &impl Reg32) -> bool {
    let v = reg.get();
    reg.set(v & !SMI_TCO_EN);
    v & SMI_TCO_EN != 0
}

/// Lets it raise one again.
fn smi_on(reg: &impl Reg32) {
    reg.set(reg.get() | SMI_TCO_EN);
}

/// The 16-bit TCO registers (I/O ports on real hardware).
pub trait TcoRegs: Send + Sync {
    /// Reads the register at `off`.
    fn read16(&self, off: u16) -> u16;
    /// Writes the register at `off`.
    fn write16(&self, off: u16, v: u16);
}

impl TcoRegs for IoGrant {
    fn read16(&self, off: u16) -> u16 {
        IoGrant::read16(self, off)
    }
    fn write16(&self, off: u16, v: u16) {
        IoGrant::write16(self, off, v);
    }
}

/// The TCO timer's logic, over its registers.
pub struct Tco<R: TcoRegs> {
    regs: R,
}

impl<R: TcoRegs> core::fmt::Debug for Tco<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Tco").finish_non_exhaustive()
    }
}

impl<R: TcoRegs> Tco<R> {
    /// The timer over `regs`.
    pub const fn new(regs: R) -> Self {
        Self { regs }
    }

    fn clear_status(&self) {
        self.regs.write16(TCO1_STS, TCO_TIMEOUT);
        self.regs.write16(TCO2_STS, TCO_SECOND_TO);
    }

    /// Whether the timer reset the machine before this start (unless
    /// firmware cleared the bit first).
    pub fn fired(&self) -> bool {
        let sts = self.regs.read16(TCO2_STS);
        sts != u16::MAX && sts & TCO_SECOND_TO != 0
    }

    /// Clears what the last run left in the status registers.
    fn reset_status(&self, version: Version) {
        self.clear_status();
        // Not in the same write as the second expiry's bit.
        if version == Version::V2 {
            self.regs.write16(TCO2_STS, TCO_BOOT_STS);
        }
    }

    /// Stops the countdown.
    pub fn halt(&self) {
        let cnt = self.regs.read16(TCO1_CNT) & TCO_CNT_PRESERVE;
        self.regs.write16(TCO1_CNT, cnt | TCO_TMR_HLT);
    }

    /// Restarts the countdown from its initial value.
    pub fn reload(&self) {
        self.regs.write16(TCO_RLD, 1);
    }

    /// Sets the timeout, reloads, clears the expiry status, and starts it;
    /// returns the timeout in milliseconds as counted.
    pub fn arm(&self, timeout_ms: u64) -> Result<u64, WatchdogError> {
        let ticks = timeout_ms.div_ceil(TICK_MS);
        let ticks = u16::try_from(ticks)
            .ok()
            .filter(|&t| t <= TMR_MASK)
            .ok_or(WatchdogError::OutOfRange)?
            .max(TMR_MIN);
        let tmr = self.regs.read16(TCO_TMR);
        self.regs.write16(TCO_TMR, (tmr & !TMR_MASK) | ticks);
        self.reload();
        self.clear_status();
        let cnt = self.regs.read16(TCO1_CNT) & TCO_CNT_PRESERVE;
        self.regs.write16(TCO1_CNT, cnt);
        Ok(u64::from(ticks) * TICK_MS)
    }

    /// Milliseconds left on the countdown.
    pub fn remaining_ms(&self) -> u64 {
        u64::from(self.regs.read16(TCO_RLD) & TMR_MASK) * TICK_MS
    }

    /// Whether it is counting.
    pub fn running(&self) -> bool {
        self.regs.read16(TCO1_CNT) & TCO_TMR_HLT == 0
    }
}

/// Intel LPC bridges with a TCO version 2 watchdog, as FreeBSD's table
/// describes them (device ID, description). `isa0` adds an `ichwd` child
/// on these.
pub const CHIPSETS: &[(u16, &str)] = &[
    (0x2640, "Intel 82801FB/FR watchdog timer"),
    (0x2810, "Intel ICH8 watchdog timer"),
    (0x2812, "Intel ICH8DH watchdog timer"),
    (0x2814, "Intel ICH8DO watchdog timer"),
    (0x2912, "Intel ICH9DH watchdog timer"),
    (0x2914, "Intel ICH9DO watchdog timer"),
    (0x2916, "Intel ICH9R watchdog timer"),
    (0x2918, "Intel ICH9 watchdog timer"),
    (0x3a16, "Intel ICH10R watchdog timer"),
    (0x3a18, "Intel ICH10 watchdog timer"),
    // The C600-series (Patsburg) PCH of the Xeon E5 machines, the Mac Pro
    // (Late 2013)'s C602J among them (docs/hardware/macpro.md MP3): ICH10's TCO
    // version 2, PMBASE, RCBA and GCS (FreeBSD: ich_version 10, TCO 2).
    (0x1d40, "Intel Patsburg watchdog timer"),
    (0x1d41, "Intel Patsburg watchdog timer"),
];

/// The device: its TCO timer and name.
pub struct IchWatchdog {
    tco: SpinLock<Tco<IoGrant>>,
    name: String,
}

impl core::fmt::Debug for IchWatchdog {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("IchWatchdog")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Watchdog for IchWatchdog {
    fn name(&self) -> &str {
        &self.name
    }
    fn arm(&self, timeout_ms: u64) -> Result<u64, WatchdogError> {
        self.tco.lock().arm(timeout_ms)
    }
    fn try_arm(&self, timeout_ms: u64) -> Option<Result<u64, WatchdogError>> {
        Some(self.tco.try_lock()?.arm(timeout_ms))
    }
    fn pat(&self) {
        self.tco.lock().reload();
    }
    fn disarm(&self) {
        self.tco.lock().halt();
    }
    fn remaining_ms(&self) -> Option<u64> {
        let t = self.tco.lock();
        t.running().then(|| t.remaining_ms())
    }
}

/// An `ichwdN` instance.
#[derive(Debug)]
pub struct IchWd {
    dog: Arc<IchWatchdog>,
    /// The SMI enable register, and whether the timer raised SMIs.
    smi: IoGrant,
    smi_was_on: bool,
    version: Version,
    _no_reboot: Option<MmioGrant<Bytes>>,
}

impl Driver for IchWd {
    const NAME: &'static str = "ichwd";
    const IDS: Ids = Ids::Nexus(&["ichwd"]);

    fn describe(ident: &Ident) -> String {
        match ident {
            Ident::Child { desc, .. } => (*desc).into(),
            _ => "Intel ICH watchdog timer".into(),
        }
    }

    /// Resources: the TCO ports, the SMI ports, then the register
    /// `NO_REBOOT` is in. Firmware's AML describes the blocks they are in on
    /// many machines, and leaves the timer to the system.
    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let version = cx
            .bus_data_arc::<Version>()
            .map_or(Version::V2, |version| *version);
        let tco = Tco::new(cx.io_ports_shared(0)?);
        let smi = cx.io_ports_shared(1)?;
        let no_reboot = match version {
            // A root complex block that firmware left off.
            Version::V2 => cx.mmio_bytes_shared(0).ok(),
            Version::V4 => Some(cx.mmio_bytes_shared(0)?),
        };
        if let Some(reg) = &no_reboot {
            allow_reboot(reg, version).map_err(|refused| AttachError::Device(refused.why()))?;
        }
        let unit = cx.unit();
        if tco.fired() {
            bus::manager().log(format_args!(
                "ichwd{unit}: resuming after hardware watchdog timeout"
            ));
        }
        tco.reset_status(version);
        tco.halt();
        let smi_was_on = smi_off(&smi);
        Ok(Self {
            dog: Arc::new(IchWatchdog {
                tco: SpinLock::new(tco),
                name: alloc::format!("ichwd{unit}"),
            }),
            smi,
            smi_was_on,
            version,
            _no_reboot: no_reboot,
        })
    }

    fn start(&self, _: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        watchdog::register(Arc::clone(&self.dog) as _);
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        let w: Arc<dyn Watchdog> = Arc::clone(&self.dog) as _;
        watchdog::unregister(&w);
        self.dog.disarm();
        if self.smi_was_on {
            smi_on(&self.smi);
        }
        self.dog.tco.lock().reset_status(self.version);
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<IchWd>();

#[cfg(test)]
mod tests {
    extern crate std;
    use std::sync::Mutex;

    use super::*;

    /// TCO registers that behave as the timer does: a reload copies the
    /// initial value into the counter.
    #[derive(Default)]
    struct Fake {
        regs: Mutex<[u16; 0x10]>,
    }

    impl TcoRegs for Fake {
        fn read16(&self, off: u16) -> u16 {
            self.regs.lock().unwrap()[usize::from(off / 2)]
        }
        fn write16(&self, off: u16, v: u16) {
            let mut r = self.regs.lock().unwrap();
            match off {
                TCO_RLD => r[0] = r[usize::from(TCO_TMR / 2)] & TMR_MASK,
                TCO1_STS | TCO2_STS => r[usize::from(off / 2)] &= !v,
                _ => r[usize::from(off / 2)] = v,
            }
        }
    }

    #[test]
    fn patsburg_is_a_tco_v2_chipset() {
        for id in [0x1d40, 0x1d41] {
            let entry = CHIPSETS.iter().find(|(d, _)| *d == id);
            assert_eq!(
                entry.map(|(_, n)| *n),
                Some("Intel Patsburg watchdog timer"),
                "{id:#x}"
            );
        }
        let mut ids: alloc::vec::Vec<u16> = CHIPSETS.iter().map(|(d, _)| *d).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), CHIPSETS.len(), "no device twice");
    }

    #[test]
    fn arms_pats_and_halts() {
        let t = Tco::new(Fake::default());
        t.regs.regs.lock().unwrap()[usize::from(TCO1_STS / 2)] = TCO_TIMEOUT;
        assert_eq!(t.arm(30_000), Ok(30_000), "50 ticks of 0.6 s");
        assert!(t.running());
        assert_eq!(t.remaining_ms(), 30_000);
        assert_eq!(
            t.regs.read16(TCO1_STS) & TCO_TIMEOUT,
            0,
            "an old expiry cleared"
        );
        // Rounded up to whole ticks, and up to the hardware minimum.
        assert_eq!(t.arm(1000), Ok(2400));
        assert_eq!(t.arm(61_000), Ok(61_200));
        assert_eq!(t.arm(1_000_000), Err(WatchdogError::OutOfRange));
        t.halt();
        assert!(!t.running());
    }

    #[test]
    fn control_keeps_only_firmwares_bit() {
        let t = Tco::new(Fake::default());
        // The lock, an NMI being struck, and NMIs routed to SMIs.
        t.regs.regs.lock().unwrap()[usize::from(TCO1_CNT / 2)] = 0x1300;
        t.halt();
        assert_eq!(t.regs.read16(TCO1_CNT), 0x0a00);
        t.arm(30_000).unwrap();
        assert_eq!(t.regs.read16(TCO1_CNT), 0x0200);
    }

    #[test]
    fn says_when_it_reset_the_machine_and_forgets() {
        let t = Tco::new(Fake::default());
        assert!(!t.fired());
        for (version, left) in [(Version::V2, 0), (Version::V4, TCO_BOOT_STS)] {
            t.regs.regs.lock().unwrap()[usize::from(TCO2_STS / 2)] = TCO_SECOND_TO | TCO_BOOT_STS;
            assert!(t.fired());
            t.reset_status(version);
            assert!(!t.fired());
            assert_eq!(t.regs.read16(TCO2_STS), left, "{version:?}");
        }
        // Ports nothing answers.
        t.regs.regs.lock().unwrap()[usize::from(TCO2_STS / 2)] = u16::MAX;
        assert!(!t.fired());
    }

    /// A register with bits that a strap holds.
    struct Held {
        value: Mutex<u32>,
        held: u32,
    }

    impl Reg32 for Held {
        fn get(&self) -> u32 {
            *self.value.lock().unwrap() | self.held
        }
        fn set(&self, v: u32) {
            *self.value.lock().unwrap() = v;
        }
    }

    #[test]
    fn a_strap_can_forbid_the_reset() {
        for (version, bit) in [(Version::V2, 0x20), (Version::V4, 0x2)] {
            let reg = |value, held| Held {
                value: Mutex::new(value),
                held,
            };
            let open = reg(0x101 | bit, 0);
            assert_eq!(allow_reboot(&open, version), Ok(()));
            assert_eq!(open.get(), 0x101, "nothing else changed");
            assert_eq!(allow_reboot(&reg(0, bit), version), Err(Refused::Held));
            assert_eq!(
                allow_reboot(&reg(0, u32::MAX), version),
                Err(Refused::Silent)
            );
        }
    }

    #[test]
    fn the_timers_smi_goes_off_and_comes_back() {
        let reg = Held {
            value: Mutex::new(0x2033),
            held: 0,
        };
        assert!(smi_off(&reg));
        assert_eq!(reg.get(), 0x33);
        assert!(!smi_off(&reg));
        smi_on(&reg);
        assert_eq!(reg.get(), 0x2033);
    }
}
