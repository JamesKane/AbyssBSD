// SPDX-License-Identifier: BSD-2-Clause
//! A command-buffer TPM's registers and buffers in memory. Firmware may put
//! them inside the device's resources or anywhere else: on AMD's platforms
//! the buffers are the resources, and the control area is not in one.
//!
//! Behavior reference: sys/dev/tpm/tpm_crb.c (FreeBSD 16-CURRENT).

use alloc::vec::Vec;

use bus::{AttachCx, AttachError, MmioGrant, Resource};
use regs::Bytes;
use sched::Sleepable;

use crate::command::{HEADER, MAX};
use crate::crb::{self, Buffers, CrbError, Hardware, loc, reg};
use crate::{Chip, start};

/// Bytes within one of the grants.
#[derive(Clone, Copy, Debug)]
struct Area {
    grant: usize,
    at: usize,
    len: usize,
}

/// What was granted: the device's memory resources, then what lies outside
/// them.
struct Windows(Vec<MmioGrant<Bytes>>);

/// Where `[addr, addr + len)` starts in a window of `size` bytes at `base`,
/// and how much of it the window has.
fn within(base: u64, size: usize, addr: u64, len: usize) -> Option<(usize, usize)> {
    let at = usize::try_from(addr.checked_sub(base)?).ok()?;
    (at < size).then(|| (at, len.min(size - at)))
}

impl Windows {
    fn find(&self, addr: u64, len: usize) -> Option<Area> {
        self.0.iter().enumerate().find_map(|(grant, g)| {
            let (at, len) = within(g.phys(), g.len(), addr, len)?;
            Some(Area { grant, at, len })
        })
    }

    /// The area of up to `len` bytes at `addr`, granted now if it is in no
    /// resource. Shorter if its resource ends first: firmware can give a
    /// buffer a longer length than its resource.
    fn area(&mut self, cx: &mut AttachCx<'_>, addr: u64, len: usize) -> Result<Area, AttachError> {
        if let Some(a) = self.find(addr, len) {
            return Ok(a);
        }
        self.0.push(cx.mmio_bytes_at(addr, len as u64)?);
        let grant = self.0.len() - 1;
        Ok(Area { grant, at: 0, len })
    }
}

/// The TPM.
pub(crate) struct Crb {
    windows: Windows,
    control: Area,
    locality: Option<Area>,
    command: Area,
    response: Area,
    /// The device with the start method.
    acpi: Option<aml::NodeId>,
}

/// The registers, for a thread that may sleep.
struct Access<'a> {
    windows: &'a Windows,
    control: Area,
    locality: Option<Area>,
    acpi: Option<aml::NodeId>,
    s: &'a Sleepable,
    say: &'a dyn Fn(core::fmt::Arguments<'_>),
}

impl Hardware for Access<'_> {
    fn read(&self, offset: usize) -> u32 {
        self.windows.0[self.control.grant].read32(self.control.at + offset)
    }
    fn write(&self, offset: usize, v: u32) {
        self.windows.0[self.control.grant].write32(self.control.at + offset, v);
    }
    fn read_locality(&self, offset: usize) -> Option<u32> {
        let a = self.locality?;
        Some(self.windows.0[a.grant].read32(a.at + offset))
    }
    fn write_locality(&self, offset: usize, v: u32) {
        if let Some(a) = self.locality {
            self.windows.0[a.grant].write32(a.at + offset, v);
        }
    }
    fn has_states(&self) -> bool {
        self.acpi.is_none()
    }
    fn notify(&self) -> bool {
        let Some(node) = self.acpi else { return true };
        acpi::service()
            .is_some_and(|service| service.run(self.s, move |i, h| start::invoke(i, h, node)))
    }
    fn sleep(&self) {
        bus::manager().sleep_ms(self.s, 1);
    }
    fn say(&self, what: core::fmt::Arguments<'_>) {
        (self.say)(what);
    }
}

impl Buffers for Crb {
    fn command_len(&self) -> usize {
        self.command.len
    }
    fn response_len(&self) -> usize {
        self.response.len
    }
    fn put(&self, command: &[u8]) {
        let w = &self.windows.0[self.command.grant];
        for (at, &b) in (self.command.at..).zip(command) {
            w.write8(at, b);
        }
    }
    fn get(&self, at: usize, out: &mut [u8]) {
        let w = &self.windows.0[self.response.grant];
        for (at, b) in (self.response.at + at..).zip(out) {
            *b = w.read8(at);
        }
    }
}

impl Crb {
    /// The TPM whose control area is at `area`, and which is started
    /// through ACPI if `by_acpi`.
    pub(crate) fn attach(
        cx: &mut AttachCx<'_>,
        area: u64,
        by_acpi: bool,
    ) -> Result<Self, AttachError> {
        let memory = |r: &&Resource| matches!(r, Resource::Memory { .. });
        let resources = cx.resources().iter().filter(memory).count();
        let mut windows = Windows(Vec::new());
        // Firmware's methods for the TPM name its registers too. They leave
        // the TPM alone but for the start method, which this driver calls.
        for index in 0..resources {
            windows.0.push(cx.mmio_bytes_shared(index)?);
        }
        let unaligned = AttachError::Device("Cannot map CRB control area");
        if area == 0 || !area.is_multiple_of(8) {
            return Err(unaligned);
        }
        let control = windows.area(cx, area, reg::LEN)?;
        if control.len < reg::LEN || !control.at.is_multiple_of(8) {
            return Err(unaligned);
        }
        // Only the layout of the platform profile has them, at the start of
        // the resource. Elsewhere other registers may be there.
        let locality = (!by_acpi && control.at == loc::LEN).then_some(Area {
            at: 0,
            len: loc::LEN,
            ..control
        });
        let acpi = if by_acpi {
            Some(start_method(cx)?)
        } else {
            None
        };
        let unit = cx.unit();
        let say = |what: core::fmt::Arguments<'_>| {
            bus::manager().log(format_args!("tpmcrb{unit}: {what}"));
        };
        let places = crb::identify(&Access {
            windows: &windows,
            control,
            locality,
            acpi,
            s: cx.sleepable(),
            say: &say,
        })
        .map_err(|e| {
            say(format_args!("{e}"));
            AttachError::Device("no usable TPM")
        })?;
        let mut buffer = |(addr, len): (u64, u32)| {
            // `/dev/tpm0` never sends more.
            let a = windows.area(cx, addr, MAX.min(len as usize))?;
            if a.len < HEADER {
                return Err(AttachError::Device("CRB buffer too small"));
            }
            Ok(a)
        };
        let command = buffer(places.command)?;
        let response = buffer(places.response)?;
        Ok(Self {
            windows,
            control,
            locality,
            command,
            response,
            acpi,
        })
    }

    /// Sends `command` for `chip`; the response.
    pub(crate) fn transmit(
        &self,
        chip: &Chip,
        s: &Sleepable,
        command: &[u8],
    ) -> Result<Vec<u8>, CrbError> {
        let access = Access {
            windows: &self.windows,
            control: self.control,
            locality: self.locality,
            acpi: self.acpi,
            s,
            say: &|what| chip.say(what),
        };
        crb::transmit(&access, self, command)
    }
}

/// The device's node, if it has the start method.
fn start_method(cx: &AttachCx<'_>) -> Result<aml::NodeId, AttachError> {
    let missing = AttachError::Device("No ACPI start method in _DSM");
    let (Some(device), Some(service)) = (cx.bus_data::<acpi::AcpiDevice>(), acpi::service()) else {
        return Err(missing);
    };
    let node = device.node;
    if service.run(cx.sleepable(), move |i, h| start::present(i, h, node)) {
        Ok(node)
    } else {
        Err(missing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_ends_with_its_resource() {
        let (base, size) = (0x8e23_b000, 0x4000);
        assert_eq!(within(base, size, base, 4096), Some((0, 4096)));
        assert_eq!(within(base, size, base + 0x3ff0, 4096), Some((0x3ff0, 16)));
        assert_eq!(within(base, size, base + 0x4000, 4096), None);
        assert_eq!(within(base, size, base - 1, 4096), None);
        // The X870E's control area.
        assert_eq!(within(base, size, 0xf721_0510, 0x30), None);
        assert_eq!(within(base, size, u64::MAX, 1), None);
    }
}
