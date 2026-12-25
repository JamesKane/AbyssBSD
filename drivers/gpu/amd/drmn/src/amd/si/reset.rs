// SPDX-License-Identifier: BSD-2-Clause
//! Resetting a D700 (docs/graphics/southern-islands.md §14): the PCI half of
//! `amdgpu::si::reset`, and what the driver lets go of around it. The GPU is
//! then as it was at power on, and its engines and power management can be
//! started again.
//!
//! - `dev.drmn.N.si_reset` (write): 1 resets a GPU that no program has; 2
//!   also starts it again, as at boot. A GPU that shows a picture is refused:
//!   only a reset under its card turns that off first, and puts it back
//!   ([`super::display::Screen::leave`]).

use alloc::sync::Arc;

use abi::errno::Errno;
use amdgpu::si::bring_up;
use amdgpu::si::engines::Engines;
use amdgpu::si::reset::{self, Event, Function, Space};
use amdgpu::vbios::Image;
use pci::bus::ConfigState;
use sched::Sleepable;
use vgapci::Aperture;

use super::engines::SiEngines;
use super::power::BEFORE_A_STEP_NS;
use super::{Writing, display, sleep};

/// The message-signalled interrupt's capability, and its four dwords.
const MESSAGES: u8 = 0x05;
const MESSAGE_BYTES: u16 = 16;

/// The GPU's configuration space, and what it held with the bus not
/// mastered.
struct Pci<'a> {
    gpu: &'a Aperture,
    saved: ConfigState,
}

impl<'a> Pci<'a> {
    fn new(gpu: &'a Aperture) -> Self {
        gpu.pci().set_bus_master(false);
        Self {
            gpu,
            saved: gpu.pci().save_state(),
        }
    }

    /// The registers without which the GPU is not reached, or does not
    /// interrupt.
    fn needed(&self) -> impl Iterator<Item = u16> + '_ {
        let caps = &self.gpu.pci().function.caps;
        let messages = caps.iter().find(|c| c.id == MESSAGES);
        let messages = messages.map_or(0..0, |c| {
            u16::from(c.offset)..u16::from(c.offset) + MESSAGE_BYTES
        });
        (0x10..0x28).chain(messages).step_by(4)
    }
}

impl Function for Pci<'_> {
    fn master(&self, on: bool) {
        self.gpu.pci().set_bus_master(on);
    }

    fn request(&self) {
        // Refused only for the header and the bus's own capabilities.
        let _ = self.gpu.pci().write32(reset::REQUEST_AT, reset::REQUEST);
    }

    fn space(&self) -> Space {
        let pci = self.gpu.pci();
        let same = |at: u16, mask: u32| {
            self.saved
                .dword(at)
                .is_some_and(|was| (was ^ pci.read32(at)) & mask == 0)
        };
        if !same(0, u32::MAX) {
            Space::Away
        } else if same(4, 0xffff) && self.needed().all(|at| same(at, u32::MAX)) {
            Space::Kept
        } else {
            Space::Cleared
        }
    }

    fn restore(&self) {
        self.gpu.pci().restore_state(&self.saved);
    }
}

impl SiEngines {
    /// Resets the GPU, whatever state its engines are in: they are not
    /// turned off first, which after a fault hangs the GPU for good. Whether
    /// it is as at power on; if not, it is left alone until a power off.
    ///
    /// The caller has the turn, and no program has the GPU.
    pub(super) fn reset(&self, s: &Sleepable, engines: &mut Engines) -> bool {
        let Some(gpu) = self.aperture.upgrade() else {
            return false;
        };
        if display::has_picture(&gpu) {
            self.log(format_args!("reset refused: the GPU shows a picture"));
            return false;
        }
        let image = super::vbios_image(&gpu).map(Image::parse);
        let Some(Ok(image)) = image else {
            self.log(format_args!("reset refused: no video BIOS"));
            return false;
        };
        // Whoever reads the temperature must be out before the registers go.
        if !self.power.set_aside(s, &gpu) {
            self.log(format_args!("reset refused: power management is busy"));
            return false;
        }
        // The GPU stops mastering the bus before the memory it uses goes.
        self.unshare(&gpu);
        let function = Pci::new(&gpu);
        let registers = Writing(&gpu);
        let delay = |us| bus::manager().delay_us(us);
        let bios = bring_up::bios_registers(&registers, &delay, &super::now_us);
        let began = sched::now_ns();
        let result = reset::reset(&registers, &image, &bios, &function, &|event| {
            self.log(format_args!("reset: {event:x?}"));
            // The chip is not kept waiting between its parts.
            if event == Event::ClockOff && !self.starts_by_itself() {
                sleep(s, BEFORE_A_STEP_NS);
            }
        });
        let done = result.is_ok();
        *engines = if done {
            Engines::Untouched
        } else {
            Engines::Down
        };
        // It starts from power on, or is refused as one whose engines are
        // down: nothing reads its registers meanwhile.
        self.power.start_over(s);
        let took = sched::now_ns().saturating_sub(began) / 1_000_000;
        match result {
            Ok(mib) => self.log(format_args!(
                "reset: done in {took} ms, {mib} MiB of video memory"
            )),
            Err(why) => self.log(format_args!(
                "reset: FAILED after {took} ms: {why:x?}; power off to use it again"
            )),
        }
        done
    }
}

/// `si_reset`'s write.
pub(super) fn request(engines: &Arc<SiEngines>, number: i32) -> Result<(), Errno> {
    let again = match number {
        1 => false,
        2 => true,
        _ => return Err(Errno::EINVAL),
    };
    engines.on_a_thread(move |me, s, engines| {
        me.wait_before_steps();
        if !me.reset(s, engines) {
            return false;
        }
        if again {
            return me.bring_up(s, engines);
        }
        if let Some(gpu) = me.aperture.upgrade() {
            super::log_registers(&gpu, &|args: core::fmt::Arguments<'_>| me.log(args));
        }
        false
    })
}

/// What the sysctl says of itself.
pub(super) const HELP: &str =
    "Write 1 to reset a GPU that no program has, or 2 to start it again too";
