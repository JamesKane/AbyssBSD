// SPDX-License-Identifier: BSD-2-Clause
//! `epssN`: a group of cores, as cpufreq(4) drives it.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, MmioGrant, StartCx, StopCx, StopReason,
};
use cpufreq::{FreqDriver, Setting, VAL_UNKNOWN};
use regs::Bytes;
use sync::SpinLock;
use sysctl::Number;

use crate::hw::{Domain, Registers, WINDOW};

/// The groups: the base of each one's registers, and its first CPU.
const GROUPS: [(u64, u32); 2] = [(0x1859_1000, 0), (0x1859_2000, 4)];
/// The CPUs of a group.
const GROUP: usize = 4;

struct Window(MmioGrant<Bytes>);

impl Registers for Window {
    fn read(&self, at: usize) -> u32 {
        self.0.read32(at)
    }
    fn write(&self, at: usize, v: u32) {
        self.0.write32(at, v);
    }
}

/// A group of cores.
struct Group {
    regs: Window,
    domain: Domain,
    /// Whether votes are taken: not after the driver stopped.
    open: SpinLock<bool>,
}

impl Group {
    fn restore(&self) {
        let mut open = self.open.lock();
        *open = false;
        self.domain.restore(&self.regs);
    }
}

impl FreqDriver for Group {
    fn settings(&self) -> Vec<Setting> {
        self.domain
            .steps
            .iter()
            .rev()
            .map(|s| Setting {
                freq: s.mhz(),
                power: VAL_UNKNOWN,
            })
            .collect()
    }

    fn get(&self) -> Option<i32> {
        self.domain.current(&self.regs)
    }

    fn set(&self, freq: i32) -> Result<(), Errno> {
        let open = self.open.lock();
        if !*open {
            return Err(Errno::ENXIO);
        }
        if self.domain.set(&self.regs, freq) {
            Ok(())
        } else {
            Err(Errno::EINVAL)
        }
    }
}

/// `epssN`.
pub struct Epss {
    group: Arc<Group>,
    /// The group's first CPU.
    head: u32,
    unit: u32,
}

impl core::fmt::Debug for Epss {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Epss")
            .field("head", &self.head)
            .field("domain", &self.group.domain)
            .finish_non_exhaustive()
    }
}

impl Driver for Epss {
    const NAME: &'static str = "epss";
    const IDS: Ids = Ids::Nexus(&["epss"]);

    fn describe(_: &Ident) -> String {
        "Qualcomm EPSS CPU frequency control".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let regs = cx.mmio_bytes(0)?;
        if regs.len() < WINDOW {
            return Err(AttachError::Device("register window too small"));
        }
        let head = GROUPS
            .iter()
            .find(|g| g.0 == regs.phys())
            .ok_or(AttachError::Device("not a group of cores it knows"))?
            .1;
        let regs = Window(regs);
        let domain = Domain::read(&regs, GROUP).map_err(|e| AttachError::Device(e.0))?;
        Ok(Self {
            group: Arc::new(Group {
                regs,
                domain,
                open: SpinLock::new(true),
            }),
            head,
            unit: cx.unit(),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let (s, unit) = (cx.sleepable(), self.unit);
        let m = bus::manager();
        let cpu = m
            .lookup(&alloc::format!("cpu{}", self.head), s)
            .ok_or(AttachError::Device("its CPU has no device"))?;
        let steps = &self.group.domain.steps;
        if let [slow, .., fast] = steps.as_slice() {
            m.log(format_args!(
                "epss{unit}: CPUs {}-{}: {} steps, {} to {} MHz",
                self.head,
                self.head as usize + GROUP - 1,
                steps.len(),
                slow.mhz(),
                fast.mhz(),
            ));
        }
        m.sysctl(s, &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let g = Arc::clone(&self.group);
            let _ = t.add_query(
                node,
                Number::Auto,
                "current_mhz",
                "Frequency the hardware runs the CPUs at (MHz)",
                ctltype::INT | ctlflag::RD | ctlflag::MPSAFE,
                "I",
                Arc::new(move |written, out| {
                    if written.is_some() {
                        return Err(Errno::EPERM);
                    }
                    out.extend_from_slice(&g.get().ok_or(Errno::ENXIO)?.to_ne_bytes());
                    Ok(())
                }),
            );
        });
        cpufreq::add_settings_sysctl(s, Self::NAME, unit, &self.group.settings());
        let driver: Arc<dyn FreqDriver> = self.group.clone();
        cpufreq::register(cx, cpu, self.head, alloc::format!("epss{unit}"), driver);
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        self.group.restore();
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Epss>();
