// SPDX-License-Identifier: BSD-2-Clause
//! `drmn` for AMD GPUs, as `drmn0` under `vgapci0`.
//!
//! `drmn` is the name FreeBSD's `drm-kmod` gives a graphics device's node
//! (`drmn0`): the device a native GPU driver attaches as, under the
//! display function's `vgapci` node. "DRM" is the Direct Rendering
//! Manager, the kernel's graphics interface. NVIDIA's driver has the same
//! name (`drmn-nvidia`); `vgapci` gives each vendor's child its own
//! identity. It is loaded as `amdgpu.ko`, FreeBSD's name for it.
//!
//! By generation ([`amd`]): it reads two fixed registers at attach; the IP
//! discovery table and the display state the firmware left are read on
//! request.
//!
//! At attach nothing is written to the GPU, no bus mastering is turned on,
//! and the display (which firmware set up and `gop-kms` keeps showing) is not
//! touched: that is for the start, unless `hw.drmn.kms` is 0. A chip it does not know, or a device that does not answer, is
//! declined (the node stays in the tree without a driver).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod amd;

use alloc::string::String;
use alloc::sync::Arc;

use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use vgapci::Registers;

const VENDOR_AMD: u16 = 0x1002;

/// Whether a Radeon's display becomes a graphics card (`hw.drmn.kms`, on
/// unless set to 0). A Southern Islands GPU is not started at all without it. It does only if the firmware's display is running and
/// is the console's (`amd::rdna2::kms::card`), so the setting is for turning a working
/// card off.
static KMS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// Whether the bring-up and probe triggers are published (`hw.drmn.debug`,
/// on unless set to 0).
static DEBUG: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// Whether the debug triggers are published.
pub(crate) fn debug_enabled() -> bool {
    // Relaxed: a tunable, read at attach.
    DEBUG.load(core::sync::atomic::Ordering::Relaxed)
}

/// Takes the loader tunables (`TUNABLE_INT_FETCH`), at attach.
fn read_tunables() {
    if let Some(v) = drm::tunable("hw.drmn.debug") {
        // Relaxed: a tunable, read at attach.
        DEBUG.store(v != 0, core::sync::atomic::Ordering::Relaxed);
    }
    if let Some(v) = drm::tunable("hw.drmn.kms") {
        // Relaxed: a tunable, read at start.
        KMS.store(v != 0, core::sync::atomic::Ordering::Relaxed);
    }
}

/// What is behind a `drmn` node.
#[derive(Debug)]
enum Backend {
    Amd(Arc<amd::rdna2::Amd>),
    /// A Navi 22: the same device, with more to start.
    Navi(Arc<amd::rdna2::Amd>),
    /// A Southern Islands part.
    SouthernIslands {
        power: Arc<amd::si::power::SiPower>,
        engines: Arc<amd::si::engines::SiEngines>,
        display: Arc<amd::si::display::SiDisplay>,
    },
}

/// `drmnN` on an AMD GPU.
#[derive(Debug)]
pub struct Drmn {
    backend: Backend,
}

/// Ends the bus mastering firmware may have left on (Apple's does on both of
/// the Mac Pro's GPUs): the GPU reaches system memory only once its backend
/// says so. The display firmware set up
/// reads video memory, which needs none.
fn keep_off_the_bus(gpu: &vgapci::Aperture, log: &dyn Fn(core::fmt::Arguments<'_>)) {
    if gpu.pci().is_bus_master() {
        gpu.pci().set_bus_master(false);
        log(format_args!("firmware left bus mastering on; now off"));
    }
}

impl Driver for Drmn {
    const NAME: &'static str = "drmn";
    const IDS: Ids = Ids::Nexus(&["drmn-amd"]);

    fn describe(_: &Ident) -> String {
        "AMD GPU".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let registers = cx.bus_data_arc::<Registers>().ok_or(AttachError::Decline)?;
        let aperture = registers.0.upgrade().ok_or(AttachError::Decline)?;
        let name = alloc::format!("{}{}", Self::NAME, cx.unit());
        let log = |args: core::fmt::Arguments<'_>| {
            bus::manager().log(format_args!("{name}: {args}"));
        };
        read_tunables();
        match registers.1 {
            // Before the RDNA2 path, whose registers are others here.
            VENDOR_AMD
                if let Some(chip) = amdgpu::si::Chip::from_device_id(
                    aperture.pci().function.header.ident.device,
                ) =>
            {
                let by_hand = !KMS.load(core::sync::atomic::Ordering::Relaxed);
                amd::si::identify(&aperture, chip, by_hand, &log)?;
                keep_off_the_bus(&aperture, &log);
                let turn = Arc::new(amd::si::Turn::default());
                let power = Arc::new(amd::si::power::SiPower::new(
                    name.clone(),
                    registers.0.clone(),
                    Arc::clone(&turn),
                ));
                let display = Arc::new(amd::si::display::SiDisplay::new(
                    name.clone(),
                    registers.0.clone(),
                    Arc::clone(&turn),
                    Arc::clone(&power),
                ));
                let engines = amd::si::engines::SiEngines::new(
                    name,
                    registers.0.clone(),
                    turn,
                    Arc::clone(&power),
                    Arc::clone(&display),
                );
                Ok(Self {
                    backend: Backend::SouthernIslands {
                        power,
                        engines,
                        display,
                    },
                })
            }
            VENDOR_AMD => match amd::rdna2::identify(&aperture) {
                Some(id) => {
                    log(format_args!(
                        "AMD GPU 1002:{:04x} (revision {:02x}), {} MiB of video memory, \
                         platform security processor {}",
                        id.device,
                        id.revision,
                        id.vram_mib,
                        if id.psp_ready { "ready" } else { "not ready" },
                    ));
                    keep_off_the_bus(&aperture, &log);
                    if amdgpu::navi::is_navi22(id.device) {
                        let navi = Arc::new_cyclic(|me| {
                            amd::rdna2::Amd::new(name, registers.0.clone(), me.clone())
                        });
                        // Logged if it fails; the triggers then refuse.
                        let _ = navi.discover();
                        return Ok(Self {
                            backend: Backend::Navi(navi),
                        });
                    }
                    Ok(Self {
                        backend: Backend::Amd(Arc::new_cyclic(|me| {
                            amd::rdna2::Amd::new(name, registers.0.clone(), me.clone())
                        })),
                    })
                }
                None => {
                    log(format_args!("AMD GPU does not answer"));
                    Err(AttachError::Decline)
                }
            },
            _ => Err(AttachError::Decline),
        }
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let unit = cx.unit();
        if KMS.load(core::sync::atomic::Ordering::Relaxed) {
            match &self.backend {
                Backend::Amd(a) => a.register_kms(cx.sleepable()),
                Backend::Navi(a) => a.start_card(cx.sleepable()),
                Backend::SouthernIslands { engines, .. } => engines.start(cx.sleepable()),
            }
        }
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            match &self.backend {
                Backend::Amd(a) => amd::rdna2::publish(t, node, a),
                Backend::Navi(n) => amd::navi::publish(t, node, n),
                Backend::SouthernIslands {
                    power,
                    engines,
                    display,
                } => {
                    amd::si::display::publish(t, node, display);
                    amd::si::power::publish(t, node, power);
                    amd::si::engines::publish(t, node, engines);
                }
            }
        });
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, why: StopReason) {
        match &self.backend {
            Backend::SouthernIslands {
                power,
                engines,
                display,
            } => {
                display.stop(
                    cx.sleepable(),
                    !matches!(why, StopReason::Shutdown | StopReason::Reset),
                );
                // Whatever the reason: each acts only on what a trigger
                // started. The engines shut power management down before
                // they go, if it runs on them; its own stop goes last, and
                // lets nothing start again.
                engines.stop(cx.sleepable());
                power.stop(cx.sleepable());
            }
            Backend::Amd(a) | Backend::Navi(a) => a.stop(
                cx.sleepable(),
                !matches!(why, StopReason::Shutdown | StopReason::Reset),
            ),
        }
    }
}

/// The declaration for the module's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Drmn>();
