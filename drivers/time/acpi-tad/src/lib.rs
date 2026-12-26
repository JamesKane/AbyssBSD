// SPDX-License-Identifier: BSD-2-Clause
//! `acpi_tad`: ACPI's Time and Alarm Device (`ACPI000E`, ACPI 6.5 §9.17), as
//! a time-of-day clock.
//!
//! Firmware has the clock, and methods for it: `_GRT` reads the time and
//! `_SRT` sets it. How they reach the clock is firmware's business: the Radxa
//! Dragon Q8B's go over I2C, through the `GenericSerialBus` region its
//! controller's `iicbus` serves.
//!
//! - The driver attaches where `_GCP` says that the device has the time (bit
//!   2). Its alarms are not used.
//! - A time firmware marks as not valid is no time (`EINVAL`), so the kernel
//!   goes on to its next clock.
//! - A time with a time zone is moved to UTC, and one without is taken as it
//!   is, as `efirtc` does; times are written as UTC.
//!
//! FreeBSD has no driver for it.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use abi::errno::Errno;
use acpi::AcpiDevice;
use aml::{Host, Interpreter, NodeId, Value};
use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use clock::{DateTime, RealTimeClock, Timespec};
use devtree::ids::AcpiId;
use sched::Sleepable;

/// `_GCP`: the device has `_GRT` and `_SRT`.
const HAS_TIME: u64 = 1 << 2;
/// The buffer `_GRT` returns and `_SRT` takes.
const LEN: usize = 16;
/// A time zone nobody stated.
const NO_ZONE: i16 = 2047;
/// The furthest a time zone is from UTC, in minutes.
const MAX_ZONE: i16 = 1440;

/// The time in a `_GRT` buffer, in UTC.
#[must_use]
pub fn decode(b: &[u8]) -> Option<DateTime> {
    let b: &[u8; LEN] = b.get(..LEN)?.try_into().ok()?;
    // The byte that says whether the time is valid.
    if b[7] == 0 {
        return None;
    }
    let ms = u16::from_le_bytes([b[8], b[9]]);
    let zone = i16::from_le_bytes([b[10], b[11]]);
    let t = DateTime {
        year: u16::from_le_bytes([b[0], b[1]]),
        month: b[2],
        day: b[3],
        hour: b[4],
        minute: b[5],
        second: b[6],
        nanosecond: if ms < 1000 {
            u32::from(ms) * 1_000_000
        } else {
            0
        },
    };
    if !t.valid() {
        return None;
    }
    if zone == NO_ZONE || zone == 0 {
        return Some(t);
    }
    if !(-MAX_ZONE..=MAX_ZONE).contains(&zone) {
        return None;
    }
    // Local time is UTC less the zone.
    let secs = t.unix_seconds()?.checked_add_signed(i64::from(zone) * 60)?;
    Some(DateTime::from_unix(secs, t.nanosecond))
}

/// The `_SRT` buffer for `t`, in UTC.
#[must_use]
pub fn encode(t: &DateTime) -> Vec<u8> {
    let mut b = vec![0; LEN];
    b[..2].copy_from_slice(&t.year.to_le_bytes());
    b[2..7].copy_from_slice(&[t.month, t.day, t.hour, t.minute, t.second]);
    // Below 1000.
    let ms = u16::try_from(t.nanosecond / 1_000_000).unwrap_or(0);
    b[8..10].copy_from_slice(&ms.to_le_bytes());
    b
}

/// Whether the device at `node` has the time.
pub fn has_time(i: &mut Interpreter, h: &mut dyn Host, node: NodeId) -> bool {
    matches!(
        i.evaluate_child(node, "_GCP", Vec::new(), h),
        Ok(Some(Value::Integer(v))) if v & HAS_TIME != 0
    )
}

/// `_GRT`.
///
/// # Errors
///
/// `EIO` if the method fails, `EINVAL` if firmware has no valid time.
pub fn get(i: &mut Interpreter, h: &mut dyn Host, node: NodeId) -> Result<DateTime, Errno> {
    match i.evaluate_child(node, "_GRT", Vec::new(), h) {
        Ok(Some(Value::Buffer(b))) => decode(&b).ok_or(Errno::EINVAL),
        _ => Err(Errno::EIO),
    }
}

/// `_SRT`.
///
/// # Errors
///
/// `EIO` if the method fails, or firmware says that it did not set the time.
pub fn set(i: &mut Interpreter, h: &mut dyn Host, node: NodeId, t: &DateTime) -> Result<(), Errno> {
    match i.evaluate_child(node, "_SRT", vec![Value::Buffer(encode(t))], h) {
        Ok(Some(Value::Integer(0))) => Ok(()),
        _ => Err(Errno::EIO),
    }
}

/// The clock behind the device.
#[derive(Debug)]
struct TadClock {
    name: String,
    node: NodeId,
}

impl RealTimeClock for TadClock {
    fn name(&self) -> &str {
        &self.name
    }

    fn gettime(&self, s: &Sleepable) -> Result<DateTime, Errno> {
        let node = self.node;
        let r = acpi::service()
            .ok_or(Errno::ENXIO)?
            .run(s, move |i, h| get(i, h, node));
        match &r {
            Ok(t) => clock::dbgprint(&self.name, clock::rtc::DBG_READ, t),
            Err(e) => clock::rtc::dbgprint_err(&self.name, clock::rtc::DBG_READ, *e),
        }
        r
    }

    fn settime(&self, s: &Sleepable, ts: Timespec) -> Result<(), Errno> {
        let node = self.node;
        let t = ts.to_datetime().ok_or(Errno::EINVAL)?;
        clock::dbgprint(&self.name, clock::rtc::DBG_WRITE, &t);
        acpi::service()
            .ok_or(Errno::ENXIO)?
            .run(s, move |i, h| set(i, h, node, &t))
    }
}

/// `acpi_tadN`.
#[derive(Debug)]
pub struct AcpiTad {
    clock: Arc<TadClock>,
}

impl Driver for AcpiTad {
    const NAME: &'static str = "acpi_tad";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("ACPI000E")]);

    fn describe(_: &Ident) -> String {
        "ACPI Time and Alarm Device".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let node = cx
            .bus_data::<AcpiDevice>()
            .ok_or(AttachError::Decline)?
            .node;
        let svc = acpi::service().ok_or(AttachError::Decline)?;
        if !svc.run(cx.sleepable(), move |i, h| has_time(i, h, node)) {
            return Err(AttachError::Device("it does not have the time"));
        }
        Ok(Self {
            clock: Arc::new(TadClock {
                name: alloc::format!("{}{}", Self::NAME, cx.unit()),
                node,
            }),
        })
    }

    fn start(&self, _: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let c: Arc<dyn RealTimeClock> = Arc::clone(&self.clock) as _;
        // To the second, and written just after the top of one.
        clock::register(Arc::clone(&c), 1_000_000, 0);
        clock::schedule(&c, 1);
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let c: Arc<dyn RealTimeClock> = Arc::clone(&self.clock) as _;
        clock::unregister(cx.sleepable(), &c);
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<AcpiTad>();

#[cfg(test)]
mod tests;
