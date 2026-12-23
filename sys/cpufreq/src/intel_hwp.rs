// SPDX-License-Identifier: BSD-2-Clause
//! Intel's hardware-controlled performance states (HWP, "Speed Shift")
//! and the policy `hwpstate_intel` applies to them: the fields of the
//! capability and request MSRs, the request FreeBSD programs when it turns
//! HWP on, the scale of the `epp` knob, and the text of the debug sysctl.
//!
//! `IA32_HWP_CAPABILITIES` says what a core can do, on the hardware's own
//! scale; `IA32_HWP_REQUEST` says what the OS wants within that. FreeBSD
//! leaves the choice to the hardware (a desired performance of 0) between
//! the core's lowest and highest performance, and keeps the energy
//! preference the firmware left. With package-level control the same
//! request goes to `IA32_HWP_REQUEST_PKG`, and each core's own register
//! only says to follow it.
//!
//! Behavior reference: sys/x86/cpufreq/hwpstate_intel.c, as in 15.2:
//! `epp` is a percentage there; 16.0-CURRENT made it 0 to 255.

use alloc::string::String;
use core::fmt::Write as _;

use crate::amd_cppc::{field, with_field};

/// The registers `hwpstate_intel` uses, by MSR number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Msr {
    /// `MSR_IA32_ENERGY_PERF_BIAS`: the preference (0 to 15) of processors
    /// whose HWP request has none.
    EnergyPerfBias = 0x1b0,
    /// `MSR_IA32_PM_ENABLE`: bit 0 turns HWP on for the package, and it
    /// stays on.
    PmEnable = 0x770,
    /// `MSR_IA32_HWP_CAPABILITIES` (read-only).
    Capabilities = 0x771,
    /// `MSR_IA32_HWP_REQUEST_PKG`, with [`Features::package`] only.
    RequestPkg = 0x772,
    /// `MSR_IA32_HWP_REQUEST`.
    Request = 0x774,
}

impl Msr {
    /// The register's number.
    #[must_use]
    pub const fn number(self) -> u32 {
        self as u32
    }
}

/// The bits of `IA32_HWP_CAPABILITIES`.
pub mod caps {
    /// Highest performance.
    pub const HIGHEST: u64 = 0x0000_00ff;
    /// Guaranteed performance, which can change.
    pub const GUARANTEED: u64 = 0x0000_ff00;
    /// Most efficient performance, which can change.
    pub const EFFICIENT: u64 = 0x00ff_0000;
    /// Lowest performance.
    pub const LOWEST: u64 = 0xff00_0000;
}

/// The bits of `IA32_HWP_REQUEST`.
pub mod request {
    /// Minimum performance.
    pub const MIN: u64 = 0x0000_00ff;
    /// Maximum performance.
    pub const MAX: u64 = 0x0000_ff00;
    /// Desired performance; 0 leaves the choice to the hardware.
    pub const DESIRED: u64 = 0x00ff_0000;
    /// Energy/performance preference.
    pub const EPP: u64 = 0xff00_0000;
    /// Activity window; 0 leaves its size to the hardware.
    pub const WINDOW: u64 = 0x3ff << 32;
    /// Follow the package's request for the fields not marked valid.
    pub const PACKAGE_CONTROL: u64 = 1 << 42;
    /// The core's own preference counts under package control.
    pub const EPP_VALID: u64 = 1 << 60;
    /// The core's own desired performance counts.
    pub const DESIRED_VALID: u64 = 1 << 61;
    /// The core's own maximum counts.
    pub const MAX_VALID: u64 = 1 << 62;
    /// The core's own minimum counts.
    pub const MIN_VALID: u64 = 1 << 63;
}

/// The preference's bits in `IA32_ENERGY_PERF_BIAS`.
pub const BIAS_HINT: u64 = 0xf;

/// What CPUID leaf 6 says of HWP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features {
    /// The request register has a preference field.
    pub preference: bool,
    /// The package-level request register exists.
    pub package: bool,
    /// `IA32_ENERGY_PERF_BIAS` exists.
    pub bias: bool,
}

impl Features {
    /// From leaf 6's `eax` and `ecx`; `None` without HWP itself.
    #[must_use]
    pub const fn from_cpuid(eax: u32, ecx: u32) -> Option<Self> {
        if eax & (1 << 7) == 0 {
            return None;
        }
        Some(Self {
            preference: eax & (1 << 10) != 0,
            package: eax & (1 << 11) != 0,
            bias: ecx & (1 << 3) != 0,
        })
    }
}

/// The request FreeBSD writes when it turns HWP on (`set_autonomous_hwp`),
/// from the one the core holds and its capabilities: the hardware's own
/// choice, between the lowest and highest performance. The preference
/// stays as it was.
#[must_use]
pub const fn initial_request(held: u64, capabilities: u64) -> u64 {
    let r = held & !(request::DESIRED | request::WINDOW);
    let r = with_field(r, request::MIN, field(caps::LOWEST, capabilities));
    with_field(r, request::MAX, field(caps::HIGHEST, capabilities))
}

/// Where the preference is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preference {
    /// The HWP request, 0 to 255.
    Request,
    /// `IA32_ENERGY_PERF_BIAS`, 0 to 15.
    Bias,
}

impl Preference {
    /// Where these features keep it, if anywhere.
    #[must_use]
    pub const fn of(f: Features) -> Option<Self> {
        if f.preference {
            Some(Self::Request)
        } else if f.bias {
            Some(Self::Bias)
        } else {
            None
        }
    }

    /// The preference in register value `reg`, in percent
    /// (`raw_to_percent`, `raw_to_percent_perf_bias`): rounded so that a
    /// percentage written reads back the same where the steps allow it.
    #[must_use]
    pub const fn percent(self, reg: u64) -> u64 {
        match self {
            Self::Request => (field(request::EPP, reg) * 1000 / 0xff + 5) / 10,
            Self::Bias => (reg & BIAS_HINT) * 20 / 0xf * 5,
        }
    }

    /// `reg` with the preference set to `percent`; `None` above 100.
    #[must_use]
    pub const fn with_percent(self, reg: u64, percent: u64) -> Option<u64> {
        if percent > 100 {
            return None;
        }
        Some(match self {
            Self::Request => with_field(reg, request::EPP, 0xff * percent / 100),
            Self::Bias => with_field(reg, BIAS_HINT, (0xf * percent + 50) / 100),
        })
    }
}

/// The registers as the debug sysctl reads them, `None` where a read
/// faulted.
#[derive(Clone, Copy, Debug, Default)]
pub struct Registers {
    /// `IA32_PM_ENABLE`.
    pub enabled: Option<u64>,
    /// `IA32_HWP_CAPABILITIES`.
    pub capabilities: Option<u64>,
    /// `IA32_HWP_REQUEST`.
    pub request: Option<u64>,
    /// `IA32_HWP_REQUEST_PKG`; the outer `None` is a processor without it.
    pub package: Option<Option<u64>>,
}

const NOT_READ: &str = "Not read (fault or previous errors)";

/// `debug.hwpstate_intelN` (`intel_hwp_dump_sysctl_handler`).
#[must_use]
pub fn dump(cpu: u32, r: &Registers) -> String {
    let mut s = String::from("\n");
    // Writing to a string does not fail.
    let _ = write_dump(&mut s, cpu, r);
    s
}

fn write_dump(s: &mut String, cpu: u32, r: &Registers) -> core::fmt::Result {
    match r.enabled {
        None => writeln!(s, "CPU{cpu}: IA32_PM_ENABLE: {NOT_READ}")?,
        Some(e) => {
            let state = if e & 1 != 0 { "En" } else { "Dis" };
            writeln!(s, "CPU{cpu}: HWP {state}abled")?;
        }
    }
    // The other registers fault until HWP is on.
    if r.enabled.is_none_or(|e| e == 0) {
        return Ok(());
    }
    match r.capabilities {
        None => writeln!(s, "IA32_HWP_CAPABILITIES: {NOT_READ}")?,
        Some(c) => {
            for (name, bits) in [
                ("Highest", caps::HIGHEST),
                ("Guaranteed", caps::GUARANTEED),
                ("Efficient", caps::EFFICIENT),
                ("Lowest", caps::LOWEST),
            ] {
                writeln!(s, "\t{name} Performance: {:03}", field(bits, c))?;
            }
            s.push('\n');
        }
    }
    match (r.request, r.package) {
        (None, _) => writeln!(s, "IA32_HWP_REQUEST: {NOT_READ}")?,
        (_, Some(None)) => writeln!(s, "IA32_HWP_REQUEST_PKG: {NOT_READ}")?,
        (Some(own), package) => {
            let package = package.flatten();
            for (name, valid, bits) in [
                (
                    "Efficiency Performance Preference",
                    request::EPP_VALID,
                    request::EPP,
                ),
                (
                    "Desired Performance",
                    request::DESIRED_VALID,
                    request::DESIRED,
                ),
                ("Maximum Performance", request::MAX_VALID, request::MAX),
                ("Minimum Performance", request::MIN_VALID, request::MIN),
            ] {
                let from = match package {
                    Some(p) if own & valid == 0 => p,
                    _ => own,
                };
                writeln!(s, "\tRequested {name}: {:03}", field(bits, from))?;
            }
        }
    }
    s.push('\n');
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Dell OptiPlex 3060's Core i3-8100T under FreeBSD 15.2: CPUID 6,
    /// and the registers once its driver had run.
    const DELL_EAX: u32 = 0x27f5;
    const DELL_ECX: u32 = 0x9;
    const DELL_CAPS: u64 = 0x0109_1f1f;
    const DELL_REQUEST: u64 = 0x8000_1f01;

    #[test]
    fn features_come_from_cpuid() {
        assert_eq!(
            Features::from_cpuid(DELL_EAX, DELL_ECX),
            Some(Features {
                preference: true,
                package: false,
                bias: true,
            })
        );
        assert_eq!(Features::from_cpuid(DELL_EAX & !0x80, DELL_ECX), None);
    }

    #[test]
    fn the_request_is_the_one_freebsd_leaves() {
        assert_eq!(initial_request(0x8000_ff01, DELL_CAPS), DELL_REQUEST);
        // A desired performance and a window go; the preference and the
        // bits above stay.
        assert_eq!(
            initial_request(1 << 63 | 0x2a << 32 | 0x4011_2233, DELL_CAPS),
            1 << 63 | 0x4000_1f01
        );
    }

    #[test]
    fn the_preference_is_a_percentage() {
        let p = Preference::Request;
        assert_eq!(p.percent(DELL_REQUEST), 50);
        assert_eq!(p.with_percent(DELL_REQUEST, 0), Some(0x0000_1f01));
        assert_eq!(p.with_percent(DELL_REQUEST, 100), Some(0xff00_1f01));
        assert_eq!(p.with_percent(DELL_REQUEST, 101), None);
        for v in 0..=100 {
            assert_eq!(p.percent(p.with_percent(0, v).unwrap()), v);
        }
    }

    #[test]
    fn the_bias_register_has_sixteen_steps() {
        let p = Preference::Bias;
        assert_eq!(p.with_percent(0xf0, 100), Some(0xff));
        assert_eq!(p.percent(6), 40);
        assert_eq!(p.percent(0xff), 100);
        // Each step reads as a percentage that writes the same step.
        for step in 0..=15 {
            assert_eq!(p.with_percent(0, p.percent(step)), Some(step));
        }
    }

    #[test]
    fn the_preference_is_in_the_request_if_it_can_be() {
        let f = |preference, bias| Features {
            preference,
            package: false,
            bias,
        };
        assert_eq!(Preference::of(f(true, true)), Some(Preference::Request));
        assert_eq!(Preference::of(f(false, true)), Some(Preference::Bias));
        assert_eq!(Preference::of(f(false, false)), None);
    }

    #[test]
    fn the_dump_is_freebsds() {
        let r = Registers {
            enabled: Some(1),
            capabilities: Some(0x010a_1f1f),
            request: Some(DELL_REQUEST),
            package: None,
        };
        // As `sysctl debug.hwpstate_intel0` printed on the Dell.
        assert_eq!(
            dump(0, &r),
            "\nCPU0: HWP Enabled\n\
             \tHighest Performance: 031\n\
             \tGuaranteed Performance: 031\n\
             \tEfficient Performance: 010\n\
             \tLowest Performance: 001\n\n\
             \tRequested Efficiency Performance Preference: 128\n\
             \tRequested Desired Performance: 000\n\
             \tRequested Maximum Performance: 031\n\
             \tRequested Minimum Performance: 001\n\n"
        );
    }

    #[test]
    fn the_dump_says_what_did_not_read() {
        assert_eq!(
            dump(3, &Registers::default()),
            "\nCPU3: IA32_PM_ENABLE: Not read (fault or previous errors)\n"
        );
        let off = Registers {
            enabled: Some(0),
            ..Registers::default()
        };
        assert_eq!(dump(1, &off), "\nCPU1: HWP Disabled\n");
        let faulted = Registers {
            enabled: Some(1),
            request: Some(0),
            package: Some(None),
            ..Registers::default()
        };
        assert_eq!(
            dump(1, &faulted),
            "\nCPU1: HWP Enabled\n\
             IA32_HWP_CAPABILITIES: Not read (fault or previous errors)\n\
             IA32_HWP_REQUEST_PKG: Not read (fault or previous errors)\n\n"
        );
    }

    #[test]
    fn under_package_control_only_valid_fields_are_the_cores_own() {
        let r = Registers {
            enabled: Some(1),
            capabilities: Some(DELL_CAPS),
            request: Some(request::PACKAGE_CONTROL | request::MAX_VALID | 0x1111_1111),
            package: Some(Some(0x2222_2222)),
        };
        let text = dump(0, &r);
        assert!(text.contains("Requested Maximum Performance: 017"));
        assert!(text.contains("Requested Minimum Performance: 034"));
        assert!(text.contains("Preference: 034"));
    }
}
