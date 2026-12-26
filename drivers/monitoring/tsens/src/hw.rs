// SPDX-License-Identifier: BSD-2-Clause
//! A controller over its registers, the sensors' names, and the watch for a
//! temperature that is too high.

/// Zero degrees Celsius in deciKelvin.
pub const ZERO_C_TO_K: i32 = 2731;
/// The sensors one controller can have.
pub const SENSORS: usize = 16;

/// The configuration window's control register.
pub const CTRL: usize = 0x04;
/// The controller is on.
const CTRL_ENABLE: u32 = 1 << 0;
/// Sensor 0 is on; the others' bits follow.
const CTRL_SENSOR_SHIFT: usize = 3;

/// The temperature window's register of sensor `n`.
#[must_use]
pub const fn status(n: usize) -> usize {
    0xa0 + 4 * n
}
/// The register holds a finished measurement.
const STATUS_VALID: u32 = 1 << 21;
/// The temperature: tenths of a degree Celsius, twelve bits, signed.
const STATUS_TEMP: u32 = 0xfff;
/// Reads of a register whose measurement is not finished.
const TRIES: usize = 10;

/// At this temperature the machine is too hot: 110 °C, the critical trip
/// point the firmware's devicetree gives nearly all of the sensors.
pub const CRITICAL: i32 = 1100 + ZERO_C_TO_K;
/// Checks in a row a critical temperature must hold for (`VALIDCHECKS` of
/// `acpi_thermal.c`): one absurd reading does not power the machine off.
pub const CHECKS: u8 = 3;

/// A register's temperature in deciKelvin, if it holds one.
#[must_use]
pub fn decode(reg: u32) -> Option<i32> {
    // All ones is no register at all.
    if reg == u32::MAX || reg & STATUS_VALID == 0 {
        return None;
    }
    // The sign is the field's top bit.
    let raw = i32::try_from(reg & STATUS_TEMP).ok()?;
    let celsius = if raw & 0x800 != 0 { raw - 0x1000 } else { raw };
    Some(celsius + ZERO_C_TO_K)
}

/// Which sensors are on, one bit each, by the control register: none if the
/// controller is off.
#[must_use]
pub fn enabled(ctrl: u32) -> u16 {
    if ctrl == u32::MAX || ctrl & CTRL_ENABLE == 0 {
        return 0;
    }
    u16::try_from((ctrl >> CTRL_SENSOR_SHIFT) & 0xffff).unwrap_or(0)
}

/// Sensor `n`'s temperature in deciKelvin, by `read`, which reads the
/// temperature window and waits a microsecond before a repeated read.
#[must_use]
pub fn temperature(n: usize, mut read: impl FnMut(usize) -> u32) -> Option<i32> {
    if n >= SENSORS {
        return None;
    }
    (0..TRIES).find_map(|_| decode(read(status(n))))
}

/// The names of one controller's sensors: what each is beside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Names {
    /// The physical base of the controller's temperature window.
    pub base: u64,
    /// By sensor; empty if the firmware does not say.
    pub sensors: &'static [&'static str],
}

/// The SC8280XP's sensors, as the thermal zones of its firmware's devicetree
/// name them. `cpuN-0` and `cpuN-1` are both of CPU N.
pub const NAMES: [Names; 4] = [
    Names {
        base: 0x0c26_3000,
        sensors: &[
            "aoss-0", "cpu0-0", "cpu1-0", "cpu2-0", "cpu3-0", "cpu4-0", "cpu5-0", "cpu6-0",
            "cpu7-0", "cluster0", "nsp0-0", "", "smss-0", "camss-0",
        ],
    },
    Names {
        base: 0x0c26_5000,
        sensors: &[
            "aoss-1", "cpu0-1", "cpu1-1", "cpu2-1", "cpu3-1", "cpu4-1", "cpu5-1", "cpu6-1",
            "cpu7-1", "cluster1", "nsp0-2", "", "smss-1", "camss-1", "pcie-0", "mem-0",
        ],
    },
    Names {
        base: 0x0c25_1000,
        sensors: &[
            "aoss-2", "gpuss-0", "gpuss-1", "gpuss-2", "gpuss-3", "pcie-1", "mem-1", "audio",
            "video", "nsp0-1", "",
        ],
    },
    Names {
        base: 0x0c25_2000,
        sensors: &["aoss-3", "gpuss-4", "gpuss-5", "gpuss-6", "gpuss-7"],
    },
];

/// The name of sensor `n` of the controller whose window is at `base`.
#[must_use]
pub fn name(base: u64, n: usize) -> Option<&'static str> {
    let names = NAMES.iter().find(|c| c.base == base)?;
    names.sensors.get(n).copied().filter(|s| !s.is_empty())
}

/// The CPU the sensor named `name` is of.
#[must_use]
pub fn cpu(name: &str) -> Option<u32> {
    name.strip_prefix("cpu")?.split_once('-')?.0.parse().ok()
}

/// What to do about a sensor's temperature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alarm {
    /// It has just become critical: say so.
    Warn,
    /// It has stayed critical: power off.
    PowerOff,
}

/// How long each sensor has been critical, in checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watch([u8; SENSORS]);

impl Watch {
    /// Takes a reading of sensor `n`. One that failed says nothing about the
    /// temperature, so it changes nothing.
    pub fn check(&mut self, n: usize, reading: Option<i32>) -> Option<Alarm> {
        let (held, t) = (self.0.get_mut(n)?, reading?);
        if t < CRITICAL {
            *held = 0;
            return None;
        }
        *held = held.saturating_add(1);
        match *held {
            1 => Some(Alarm::Warn),
            CHECKS => Some(Alarm::PowerOff),
            _ => None,
        }
    }
}
