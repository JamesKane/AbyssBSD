// SPDX-License-Identifier: BSD-2-Clause
//! `hwpstate_intel`: Intel Speed Shift (hardware-controlled performance
//! states, HWP), a child of each `cpu` device on a processor that has it
//! (CPUID 6 EAX bit 7: Skylake and later).
//!
//! Attaching turns HWP on (which cannot be undone before a reset) and lets
//! the hardware choose between the core's lowest and highest performance,
//! with the energy preference the firmware left.
//!
//! - `dev.hwpstate_intel.N.epp`: the efficiency/performance preference,
//!   from 0 (most performant) to 100 (most efficient), as in 15.2. Also a
//!   tunable. A processor whose HWP has no preference keeps it in
//!   `IA32_ENERGY_PERF_BIAS`; without either the knob is `ENODEV`.
//! - `debug.hwpstate_intelN`: the registers, in words.
//!
//! With `machdep.hwpstate_pkg_ctrl` (on by default) and a processor that
//! can, one request serves the whole package.
//!
//! To `cpufreq` the driver is information only: `dev.cpu.N.freq` is the
//! clock rate measured on the core, and cannot be set.
//!
//! Tunable: `hint.hwpstate_intel.0.disabled=1` leaves HWP off.
//!
//! Behavior reference: sys/x86/cpufreq/hwpstate_intel.c.

use alloc::string::String;
use alloc::sync::Arc;

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use acpi::cpu::CpuChild;
use bus::{
    AttachCx, AttachError, DeviceId, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason,
};
use cpufreq::FreqDriver;
use cpufreq::intel_hwp::{self as hwp, Features, Msr, Preference, Registers, request};
use sync::SpinLock;
use sysctl::{NodeId, Number};

use crate::arch::fixup::{rdmsr_safe, wrmsr_safe};
use crate::hwpstate::{self, on_cpu};

/// One core.
struct Core {
    cpu: u32,
    features: Features,
    /// The package's request register is in use (`hwp_pkg_ctrl_en`).
    package: bool,
    /// The request last written (`sc->req`), once one was.
    request: SpinLock<Option<u64>>,
}

/// HWP's features, on an Intel processor that has it.
fn features() -> Option<Features> {
    let id = core::arch::x86_64::__cpuid(0);
    let intel = (id.ebx, id.edx, id.ecx) == (0x756e_6547, 0x4965_6e69, 0x6c65_746e);
    if !intel || id.eax < 6 {
        return None;
    }
    let power = core::arch::x86_64::__cpuid(6);
    Features::from_cpuid(power.eax, power.ecx)
}

/// Reads one of HWP's registers, or the bias register, on this CPU.
fn read(msr: Msr) -> Option<u64> {
    // SAFETY: reading any `Msr` has no side effects; one the processor lacks
    // faults, which the read survives.
    unsafe { rdmsr_safe(msr.number()) }.ok()
}

/// Writes one of HWP's registers, or the bias register, on this CPU.
fn write(msr: Msr, value: u64) -> Option<()> {
    // SAFETY: every `Msr` only tells the core's performance controller what
    // to do; a write the processor refuses faults, which it survives.
    unsafe { wrmsr_safe(msr.number(), value) }.ok()
}

impl Core {
    /// Turns HWP on and programs the request (`set_autonomous_hwp_cb`), on
    /// the core. The error says what failed.
    fn enable(&self) -> Result<(), &'static str> {
        // A package register, of which only the first write counts.
        write(Msr::PmEnable, 1).ok_or("Failed to enable HWP")?;
        let held = read(Msr::Request).ok_or("Failed to read HWP request MSR")?;
        let caps = read(Msr::Capabilities).ok_or("Failed to read HWP capabilities MSR")?;
        self.store(hwp::initial_request(held, caps))
            .ok_or("Failed to setup autonomous HWP")
    }

    /// Writes `req` to the core, or to its package with the core told to
    /// follow it, and remembers it. On the core.
    fn store(&self, req: u64) -> Option<()> {
        let req = req & !request::PACKAGE_CONTROL;
        if self.package {
            write(Msr::Request, req | request::PACKAGE_CONTROL)?;
            write(Msr::RequestPkg, req)?;
        } else {
            write(Msr::Request, req)?;
        }
        *self.request.lock() = Some(req);
        Some(())
    }

    /// The register the preference is in, on the core.
    fn preference(&self) -> Result<(Preference, u64), Errno> {
        let at = Preference::of(self.features).ok_or(Errno::ENODEV)?;
        let reg = match at {
            Preference::Request => *self.request.lock(),
            Preference::Bias => read(Msr::EnergyPerfBias),
        };
        Ok((at, reg.ok_or(Errno::EIO)?))
    }

    /// Sets the preference to `percent`, on the core.
    fn set_preference(&self, percent: u64) -> Result<(), Errno> {
        let (at, reg) = self.preference()?;
        let new = at.with_percent(reg, percent).ok_or(Errno::EINVAL)?;
        match at {
            Preference::Request => self.store(new),
            Preference::Bias => write(Msr::EnergyPerfBias, new),
        }
        .ok_or(Errno::EFAULT)
    }

    /// The registers for the debug sysctl, on the core.
    fn registers(&self) -> Registers {
        Registers {
            enabled: read(Msr::PmEnable),
            capabilities: read(Msr::Capabilities),
            request: read(Msr::Request),
            package: self.features.package.then(|| read(Msr::RequestPkg)),
        }
    }
}

/// `hwpstate_intelN`.
pub(crate) struct HwpstateIntel {
    core: Arc<Core>,
    cpu_device: DeviceId,
    unit: u32,
    /// `debug.hwpstate_intelN`, which is not under the device's own node.
    debug: SpinLock<Option<NodeId>>,
}

impl core::fmt::Debug for HwpstateIntel {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("HwpstateIntel")
            .field("cpu", &self.core.cpu)
            .field("features", &self.core.features)
            .finish_non_exhaustive()
    }
}

/// `dev.hwpstate_intel.N.epp` (`sysctl_epp_select`).
fn epp(core: &Arc<Core>) -> sysctl::QueryFn {
    let core = Arc::clone(core);
    Arc::new(move |written, out| {
        let (at, reg) = on_cpu(core.cpu, || core.preference())?;
        if let Some(w) = written {
            let w: [u8; 4] = w.try_into().map_err(|_| Errno::EINVAL)?;
            let percent = u64::from(u32::from_ne_bytes(w));
            on_cpu(core.cpu, || core.set_preference(percent))?;
        }
        let percent = u32::try_from(at.percent(reg)).unwrap_or(0);
        out.extend_from_slice(&percent.to_ne_bytes());
        Ok(())
    })
}

/// `debug.hwpstate_intelN`.
fn dump(core: &Arc<Core>) -> sysctl::QueryFn {
    let core = Arc::clone(core);
    Arc::new(move |written, out| {
        if written.is_some() {
            return Err(Errno::EPERM);
        }
        let r = on_cpu(core.cpu, || core.registers());
        out.extend_from_slice(hwp::dump(core.cpu, &r).as_bytes());
        out.push(0);
        Ok(())
    })
}

impl Driver for HwpstateIntel {
    const NAME: &'static str = "hwpstate_intel";
    const IDS: Ids = Ids::Nexus(&["hwpstate_intel"]);

    fn describe(_: &Ident) -> String {
        "Intel Speed Shift".into()
    }

    /// Its CPU's unit (`BUS_ADD_CHILD(parent, 10, "hwpstate_intel",
    /// device_get_unit(parent))`).
    fn unit(_: &Ident, bus_data: Option<&(dyn core::any::Any + Send + Sync)>) -> Option<u32> {
        bus_data?.downcast_ref::<CpuChild>().map(|c| c.cpu)
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let child = cx.bus_data_arc::<CpuChild>().ok_or(AttachError::Decline)?;
        let features = features().ok_or(AttachError::Decline)?;
        if crate::boot::value("hint.hwpstate_intel.0.disabled") == Some("1") {
            return Err(AttachError::Decline);
        }
        let unit = cx.unit();
        let cpu = child.cpu;
        let core = Arc::new(Core {
            cpu,
            features,
            package: features.package && hwpstate::pkg_ctrl(),
            request: SpinLock::new(None),
        });
        let log = |what: &str| {
            bus::manager().log(format_args!("hwpstate_intel{unit}: {what} for cpu{cpu}"));
        };
        // HWP stays on once enabled, so attach even if the rest failed, as
        // FreeBSD does: the clock rate can still be read.
        if let Err(what) = on_cpu(cpu, || core.enable()) {
            log(what);
        }
        if let Some(v) = crate::boot::value(&alloc::format!("dev.hwpstate_intel.{unit}.epp")) {
            let set = v
                .trim()
                .parse()
                .map_err(|_| Errno::EINVAL)
                .and_then(|p| on_cpu(cpu, || core.set_preference(p)));
            if set.is_err() {
                log("Failed to set the epp tunable");
            }
        }
        Ok(Self {
            core,
            cpu_device: child.cpu_device,
            unit,
            debug: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let unit = self.unit;
        let s = cx.sleepable();
        hwpstate::add_globals(s);
        let name = alloc::format!("{}{unit}", Self::NAME);
        bus::manager().sysctl(s, &mut |t| {
            if let Some(debug) = t.child(t.root(), "debug") {
                *self.debug.lock() = t
                    .add_query(
                        debug,
                        Number::Auto,
                        &name,
                        "",
                        ctltype::STRING | ctlflag::RD | ctlflag::SKIP | ctlflag::MPSAFE,
                        "A",
                        dump(&self.core),
                    )
                    .ok();
            }
            if let Some(node) = bus::device_node(t, Self::NAME, unit) {
                let _ = t.add_query(
                    node,
                    Number::Auto,
                    "epp",
                    "Efficiency/Performance Preference (range from 0, most performant, \
                     through 100, most efficient)",
                    ctltype::INT | ctlflag::RW | ctlflag::TUN | ctlflag::MPSAFE,
                    "I",
                    epp(&self.core),
                );
            }
        });
        let driver: Arc<dyn FreqDriver> = Arc::new(hwpstate::Info);
        cpufreq::register(s, self.cpu_device, cx.node(), self.core.cpu, name, driver);
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        if let Some(node) = self.debug.lock().take() {
            bus::manager().sysctl(cx.sleepable(), &mut |t| {
                t.remove(node);
            });
        }
    }
}

/// The declaration for the kernel's driver list.
pub(crate) const DRIVER: DriverDecl = DriverDecl::of::<HwpstateIntel>();
