// SPDX-License-Identifier: BSD-2-Clause
//! `drmn` for NVIDIA GPUs, as `drmn0` under `vgapci0`.
//!
//! `drmn` is the name FreeBSD's `drm-kmod` gives a graphics device's node, the device a native
//! GPU driver attaches as under the display function's `vgapci` node. ("DRM" is the Direct
//! Rendering Manager, the kernel's graphics interface.) AMD's driver has the same name
//! (`drmn-amd`); `vgapci` gives each vendor's child its own identity.
//!
//! It reads the identification registers and the Video BIOS at attach; the stages that write to
//! the GPU run only on request, through sysctls. It is loaded as `nvgpu.ko`.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod nvidia;

use alloc::string::String;
use alloc::sync::Arc;

use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use nvgpu::chip::Identity;
use nvidia::control::{self, Control};
use vgapci::Registers;

/// `drmnN` on an NVIDIA GPU.
#[derive(Debug)]
pub struct Drmn {
    identity: Identity,
    control: Arc<Control>,
}

impl Driver for Drmn {
    const NAME: &'static str = "drmn";
    const IDS: Ids = Ids::Nexus(&["drmn-nvidia"]);

    fn describe(_: &Ident) -> String {
        "NVIDIA GPU".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let registers = cx.bus_data_arc::<Registers>().ok_or(AttachError::Decline)?;
        let aperture = registers.0.upgrade().ok_or(AttachError::Decline)?;
        let name = alloc::format!("{}{}", Self::NAME, cx.unit());
        let log = |args: core::fmt::Arguments<'_>| {
            bus::manager().log(format_args!("{name}: {args}"));
        };
        let (identity, control) = nvidia::attach(&aperture, &name, registers.0.clone(), &log)?;
        Ok(Self { identity, control })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let unit = cx.unit();
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            if let Some(node) = bus::device_node(t, Self::NAME, unit) {
                control::publish(t, node, &self.control);
            }
        });
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        let _ = self.identity;
        // The flush registers must not point at memory that is freed.
        self.control.release();
    }
}

/// The declaration for the module's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Drmn>();
