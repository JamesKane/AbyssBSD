// SPDX-License-Identifier: BSD-2-Clause
//! Navi 22 (Radeon RX 6750 XT) for whoever looks after it: its registers, a
//! group at a time, and each step of its start by a sysctl. The device is
//! [`Amd`], which starts by itself (`Amd::start_card`) unless told not to.

use alloc::sync::Arc;

use abi::errno::Errno;
use amdgpu::navi::{self, Group};
use amdgpu::rdna2::smu;

use crate::amd::rdna2::{Amd, Bar5, gated, on_thread};

/// Logs the blocks that the discovery table lists.
fn blocks(a: &Amd) -> Result<(), Errno> {
    let table = a.table().clone();
    let d = table.ok_or(Errno::ENXIO)?;
    a.log(format_args!("fused off: {:?}", d.harvest));
    for ip in d.dies.iter().flat_map(|die| &die.ips) {
        a.log(format_args!(
            "  block {} instance {}: {}.{}.{} at {:x?}",
            ip.hw_id, ip.instance, ip.major, ip.minor, ip.revision, ip.bases
        ));
    }
    a.log(format_args!("  graphics: {:?}", d.gc));
    Ok(())
}

/// Logs the registers of `group`, each as it is read.
fn survey(a: &Amd, group: Group) -> Result<(), Errno> {
    let gpu = a.gpu()?;
    let table = a.table().clone();
    let d = table.ok_or(Errno::ENXIO)?;
    let w = Bar5(&gpu);
    navi::read(&w, &d, group, &mut |r| {
        a.log(format_args!(
            "{}: {} @{:#07x} = {:#010x}",
            group.name(),
            r.name,
            r.offset,
            r.value
        ));
    })
    .map_err(|e| {
        a.log(format_args!("{}: not read: {e:?}", group.name()));
        Errno::ENXIO
    })?;
    if group == Group::Power {
        let flags = {
            let _index = a.table();
            smu::read(&w, smu::FIRMWARE_FLAGS)
        };
        a.log(format_args!("power: firmware flags {flags:#010x}"));
    }
    Ok(())
}

/// Logs the video BIOS.
fn dump(a: &Amd) -> Result<(), Errno> {
    let image = a.vbios_image().ok_or(Errno::ENOENT)?;
    crate::amd::log_video_bios(&image, &|l| a.log(l));
    Ok(())
}

/// The sysctls of what it did, and of each group of registers and each step of
/// the start.
pub(crate) fn publish(t: &mut sysctl::Tree, node: sysctl::NodeId, a: &Arc<Amd>) {
    crate::amd::rdna2::publish_work(t, node, a);
    let screen = Arc::clone(a);
    let _ = t.add_value(
        node,
        sysctl::Number::Auto,
        "events",
        "The display's frames, and how often it ran out of pixels",
        sysctl::Value::Str(alloc::boxed::Box::new(move |out| {
            out.push_str(&screen.screen_events());
        })),
    );
    if !crate::debug_enabled() {
        return;
    }
    for group in Group::ALL {
        sysctl::add_trigger(
            t,
            node,
            group.name(),
            "Write 1 to log these registers as they are (reads only)",
            gated(a, move |a| survey(a, group)),
        );
    }
    type Step = fn(&Arc<Amd>) -> Result<(), Errno>;
    let steps: [(&str, &str, Step); 19] = [
        ("vbios_dump", "Write 1 to log the video BIOS in hex", |a| {
            dump(a)
        }),
        (
            "memory_place",
            "Write 1 to log where video memory is in the GPU's addresses (reads only)",
            |a| a.memory_place(),
        ),
        (
            "blocks",
            "Write 1 to log the blocks of the chip, from its discovery table",
            |a| blocks(a),
        ),
        ("hubs", "Write 1 to set the two translation hubs up", |a| {
            a.hubs_up()
        }),
        (
            "psp",
            "Write 1 to start the security processor and load the power firmware (on a kernel thread; see the log)",
            |a| on_thread(a, "amd-psp", |a, s| a.psp_bring_up(s)),
        ),
        (
            "gc_fw",
            "Write 1 to load the engines' firmware and start power management (on a kernel thread; see the log)",
            |a| on_thread(a, "amd-gc", |a, s| a.gc_load(s)),
        ),
        (
            "engines",
            "Write 1 to start the graphics, compute and DMA rings and test them (on a kernel thread; see the log)",
            |a| {
                on_thread(a, "amd-gfx", |a, s| {
                    let r = a.ensure_gfx(s);
                    a.log(format_args!("engines: {r:?}"));
                })
            },
        ),
        (
            "render_node",
            "Write 1 to start the engines and let programs draw (on a kernel thread; see the log)",
            |a| {
                on_thread(a, "amd-gfx", |a, s| {
                    if let Err(e) = a.render_node(s) {
                        a.log(format_args!("no render node: {e:?}"));
                    }
                })
            },
        ),
        (
            "graphics_card",
            "Write 1 to start the engines and the display, for programs to draw and show (on a kernel thread; see the log)",
            |a| on_thread(a, "amd-card", |a, s| a.start_card(s)),
        ),
        (
            "metrics",
            "Write 1 to log clocks, power and temperatures",
            |a| a.power_metrics(),
        ),
        (
            "chip_reset",
            "Write 1 to reset the whole chip, which darkens the display, and start it again (on a kernel thread; see the log)",
            |a| a.chip_reset_trigger(),
        ),
        (
            "display_state",
            "Write 1 to log the display's pipe, outputs and links (reads only)",
            |a| a.display_state(),
        ),
        (
            "display_sound",
            "Write 1 to log the state of each output's sound (changes nothing)",
            |a| a.sound_state(),
        ),
        (
            "display_fw",
            "Write 1 to load the display microcontroller's firmware (on a kernel thread; see the log)",
            |a| on_thread(a, "amd-display", |a, s| a.dmcub_load(s)),
        ),
        (
            "display_sink",
            "Write 1 to ask the monitors on DisplayPort outputs what they are (on a kernel thread; see the log)",
            |a| on_thread(a, "amd-display", |a, _| a.display_step(Amd::display_sinks)),
        ),
        (
            "display_pipe",
            "Write 1 to set the display's clocks and start the pipe, blank, in the firmware's mode (on a kernel thread; see the log)",
            |a| on_thread(a, "amd-display", |a, _| a.display_step(Amd::display_pipe)),
        ),
        (
            "display_on",
            "Write 1 to show the console on the monitor the firmware showed it on (on a kernel thread; see the log)",
            |a| on_thread(a, "amd-display", |a, _| a.display_step(Amd::display_on)),
        ),
        (
            "display_off",
            "Write 1 to turn that monitor and the pipe off (on a kernel thread; see the log)",
            |a| on_thread(a, "amd-display", |a, _| a.display_step(Amd::display_off)),
        ),
        (
            "gc_fault",
            "Write 1 to log the translation hubs' fault state (reads only)",
            |a| a.gc_fault(),
        ),
    ];
    for (name, help, step) in steps {
        sysctl::add_trigger(t, node, name, help, gated(a, step));
    }
}
