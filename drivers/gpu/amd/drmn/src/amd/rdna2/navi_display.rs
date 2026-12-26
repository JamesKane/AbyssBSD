// SPDX-License-Identifier: MIT
// Copyright 2012-15 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! Navi 22's display by hand: the picture the firmware showed, started again
//! after the memory's training stopped it. The order of the steps is the
//! reference's (`dcn20_hwseq.c`, `link_dpms.c`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use amdgpu::navi::clocks::{self, Most};
use amdgpu::navi::kept::{self, Kept};
use amdgpu::navi::link::{Hands, NotTaken, Wire};
use amdgpu::navi::outputs::{self, Kind, Output};
use amdgpu::navi::pipe::{self, Found};
use amdgpu::rdna2::{dmcub, flip, hpd, modeset};
use amdgpu::regs::Window;
use amdgpu::si::outputs::{Monitor, ask};
use amdgpu::sound::Sink;
use displayport::aux::{Aux, Error as AuxError};
use displayport::dpcd::Caps;
use displayport::link::{Limits, Link};
use displayport::train;
use kms_check::Mode;
use vgapci::Aperture;

use crate::amd::rdna2::{Amd, Bar5, psp, video_memory};

/// Bits of a pixel on the wires: 8 a colour.
pub(super) const BITS: u32 = 24;

/// What is known of the display.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct State {
    /// The pipe as the firmware set it up, read before anything stopped it.
    found: Option<Found>,
    /// The output the firmware's picture was on.
    output: Option<Output>,
    /// The transmitters were initialised since the microcontroller started.
    initialised: bool,
}

/// Why a step did not do what it is for.
#[derive(Debug)]
#[allow(dead_code, reason = "the data is shown through Debug in the log")]
pub(crate) enum Failed {
    Gone,
    /// The firmware set no mode, or its picture was on no output known.
    NothingFound,
    /// The pipe did not get its power.
    Unpowered,
    /// The display microcontroller's firmware does not run.
    NoMicrocontroller,
    /// The power firmware does not run.
    NoPower,
    NotTaken(NotTaken),
    Monitor(AuxError),
    /// What the monitor says its receiver can do makes no sense.
    Receiver,
    /// The monitor's modes have not the firmware's.
    NoMode,
    Clocks(clocks::Error),
    Pipe(modeset::Error),
    Link(train::Error<NotTaken>),
    /// The encoder does not send.
    NoStream,
}

/// What the monitor and the board can do of a link.
pub(super) fn limits(output: Output, caps: &Caps) -> Limits {
    Limits::of(caps, output.rate, 4, 4)
}

/// What the monitor plays, if it does.
pub(super) fn sink(monitor: &Monitor) -> Option<Sink> {
    Sink::new(&edid::parse(&monitor.identification).ok()?)
}

fn pause(us: u32) {
    bus::manager().delay_us(u64::from(us));
}

impl Amd {
    fn outputs(&self) -> Vec<Output> {
        self.vbios_image()
            .and_then(|rom| amdgpu::vbios::Image::parse(rom).ok())
            .map(|image| outputs::outputs(&image))
            .unwrap_or_default()
    }

    /// Keeps what the firmware set the display up as, once.
    pub(super) fn remember_display(&self, gpu: &Arc<Aperture>) {
        if self.outputs.lock().found.is_some() {
            return;
        }
        let w = Bar5(gpu);
        let found = Found::read(&w);
        let output = self.outputs().into_iter().find(|o| {
            let hands = Hands {
                command: &|_| false,
                pause_us: &pause,
            };
            Wire::new(&w, *o, hands).is_streaming()
        });
        self.log(format_args!("display: found {found:x?} on {output:?}"));
        let mut state = self.outputs.lock();
        state.found = found;
        state.output = output;
    }

    /// The display microcontroller starts anew, and knows no transmitter.
    pub(super) fn forget_transmitters(&self) {
        self.outputs.lock().initialised = false;
    }

    /// The chip was reset: nothing is left of what the firmware set up. The
    /// card's screen has what it takes to put it back
    /// ([`Self::display_again`]); without one it is as if there had been none.
    pub(super) fn forget_display(&self) {
        let screen = self.screen.lock().is_some();
        if !screen {
            *self.outputs.lock() = State::default();
        }
        self.forget_transmitters();
        self.dmcub_up.store(false, Ordering::Release);
    }

    /// Has the display microcontroller run a command. Whether it took it.
    fn command(&self, gpu: &Arc<Aperture>, bytes: &[u8]) -> bool {
        let base = video_memory(gpu);
        let inbox = dmcub::Inbox::new(base + super::dmcub::MAILBOXES_AT as u64);
        let mem = psp::vram_memory(gpu, base);
        inbox
            .submit(&Bar5(gpu), &mem, bytes, 200, 1000, &pause)
            .inspect_err(|e| self.log(format_args!("display: command {bytes:02x?}: {e:?}")))
            .is_ok()
    }

    /// Runs `work` with the registers and transmitter of `output`.
    fn with_wire<R>(
        &self,
        gpu: &Arc<Aperture>,
        output: Output,
        work: impl FnOnce(&Wire<'_, Bar5<'_>>) -> R,
    ) -> R {
        let w = Bar5(gpu);
        let command = |bytes: &[u8]| self.command(gpu, bytes);
        let hands = Hands {
            command: &command,
            pause_us: &pause,
        };
        work(&Wire::new(&w, output, hands))
    }

    /// Logs the display as it is. Reads only.
    pub(crate) fn display_state(&self) -> Result<(), abi::errno::Errno> {
        let gpu = self.gpu()?;
        let w = Bar5(&gpu);
        self.log(format_args!("display: {:x?}", *self.outputs.lock()));
        for (name, at) in pipe::STATE {
            let value = w.read32(*at);
            self.log(format_args!("  {name} @{at:#07x} = {value:#010x}"));
        }
        for output in self.outputs() {
            let (plugged, on, streaming) = self.with_wire(&gpu, output, |wire| {
                (wire.plugged(), wire.is_on(), wire.is_streaming())
            });
            self.log(format_args!(
                "  {output:?}: plugged {plugged}, wires on {on}, sending {streaming}"
            ));
        }
        self.log(format_args!(
            "  microcontroller running {}, scratch0 {:#x}",
            dmcub::running(&w),
            w.read32(dmcub::SCRATCH0)
        ));
        Ok(())
    }

    /// Runs one step, alone, and logs how it went.
    pub(crate) fn display_step(&self, step: fn(&Self, &Arc<Aperture>) -> Result<(), Failed>) {
        // The graphics card's screen has it otherwise.
        if self.screen.lock().is_some() || self.modeset_busy.swap(true, Ordering::AcqRel) {
            self.log(format_args!("display: busy"));
            return;
        }
        let began = sched::now_ns();
        let r = match self.gpu() {
            Ok(gpu) => {
                self.remember_display(&gpu);
                step(self, &gpu)
            }
            Err(_) => Err(Failed::Gone),
        };
        let took = sched::now_ns().saturating_sub(began) / 1_000_000;
        self.log(format_args!("display: {r:x?} in {took} ms"));
        self.modeset_busy.store(false, Ordering::Release);
    }

    /// What is on every `DisplayPort` output.
    pub(crate) fn display_sinks(&self, gpu: &Arc<Aperture>) -> Result<(), Failed> {
        for output in self.outputs() {
            if output.kind != Kind::DisplayPort {
                continue;
            }
            let answer = self.with_wire(gpu, output, |wire| {
                wire.plugged().then(|| {
                    wire.set_channel_up();
                    ask(wire)
                })
            });
            match answer {
                None => self.log(format_args!("display: {output:?}: nothing plugged in")),
                Some(Err(e)) => self.log(format_args!("display: {output:?}: {e:?}")),
                Some(Ok(monitor)) => self.log_monitor(output, &monitor),
            }
        }
        Ok(())
    }

    fn log_monitor(&self, output: Output, monitor: &Monitor) {
        self.log(format_args!(
            "display: {output:?}: {:?}, link {:x?}, holds {}",
            monitor.receiver, monitor.link, monitor.holds
        ));
        match edid::parse(&monitor.identification) {
            Ok(e) => {
                for m in &e.modes {
                    self.log(format_args!(
                        "  {}x{} of {}x{} at {} kHz",
                        m.hdisplay, m.vdisplay, m.htotal, m.vtotal, m.clock_khz
                    ));
                }
            }
            Err(e) => self.log(format_args!("  its identification: {e:?}")),
        }
    }

    /// What [`Self::remember_display`] kept.
    pub(super) fn display_as_found(&self) -> (Option<Found>, Option<Output>) {
        let state = self.outputs.lock();
        (state.found, state.output)
    }

    /// The pipe as found and the output it was on.
    pub(super) fn display_found(&self) -> Result<(Found, Output), Failed> {
        let state = *self.outputs.lock();
        state.found.zip(state.output).ok_or(Failed::NothingFound)
    }

    /// What the monitor is, and which of its modes the firmware had set.
    pub(super) fn display_mode(
        &self,
        gpu: &Arc<Aperture>,
        found: &Found,
        output: Output,
    ) -> Result<(Monitor, Mode), Failed> {
        let monitor = self
            .with_wire(gpu, output, |wire| {
                wire.set_channel_up();
                ask(wire)
            })
            .map_err(Failed::Monitor)?;
        let modes = edid::parse(&monitor.identification).map_or_else(|_| Vec::new(), |e| e.modes);
        let mode = modes.into_iter().find(|m| found.is(m));
        Ok((monitor, mode.ok_or(Failed::NoMode)?))
    }

    /// Sets the clocks for a link of `link_khz`, then has the pipe run `mode`,
    /// blank. `surface` is told when the surface of that mode can be set.
    fn start_pipe(
        &self,
        gpu: &Arc<Aperture>,
        found: &Found,
        mode: &Mode,
        link_khz: u32,
        surface: &dyn Fn(),
    ) -> Result<(), Failed> {
        let w = Bar5(gpu);
        if pipe::is_running(&w) {
            pipe::stop(&w, &pause).map_err(Failed::Pipe)?;
        }
        let most = self.display_clocks(gpu)?;
        let granted = clocks::set(&w, &most, mode.clock_khz, link_khz, &pause);
        self.log(format_args!("display: clocks: {most:?}, {granted:?}"));
        granted.map_err(Failed::Clocks)?;
        pipe::set(&w, found, mode).map_err(Failed::Pipe)?;
        surface();
        pipe::start(&w, &pause).map_err(Failed::Pipe)
    }

    /// The highest frequencies of the display's clocks.
    pub(super) fn display_clocks(&self, gpu: &Aperture) -> Result<Most, Failed> {
        if self.psp.lock().is_none() {
            return Err(Failed::NoPower);
        }
        Most::read(&Bar5(gpu), &pause).map_err(Failed::Clocks)
    }

    /// Logs how many frames the pipe counts in 200 ms, and whether it ran dry.
    fn log_frames(&self, gpu: &Arc<Aperture>, when: &str) {
        let w = Bar5(gpu);
        // What went before does not count.
        pause(50_000);
        pipe::clear_dry(&w);
        let (first, began) = (flip::frame_count(&w), sched::now_ns());
        pause(200_000);
        let frames = flip::frames_between(first, flip::frame_count(&w));
        let took_us = sched::now_ns().saturating_sub(began) / 1000;
        self.log(format_args!(
            "display: {when}: {frames} frames, {:?} mHz, ran dry: {}",
            flip::refresh_millihz(frames, took_us),
            pipe::ran_dry(&w)
        ));
    }

    /// The pipe alone: nothing leaves the card.
    pub(crate) fn display_pipe(&self, gpu: &Arc<Aperture>) -> Result<(), Failed> {
        let (found, output) = self.display_found()?;
        let (_, mode) = self.display_mode(gpu, &found, output)?;
        self.start_pipe(gpu, &found, &mode, output.rate.khz(), &|| {})?;
        self.log_frames(gpu, "the pipe, blank");
        Ok(())
    }

    /// The whole way to the monitor.
    pub(crate) fn display_on(&self, gpu: &Arc<Aperture>) -> Result<(), Failed> {
        let (found, output) = self.display_found()?;
        self.ready_transmitters(gpu)?;
        let (monitor, mode) = self.display_mode(gpu, &found, output)?;
        let caps = monitor.receiver.map_err(|_| Failed::Receiver)?;
        let sink = sink(&monitor);
        let to = (output, &caps, sink.as_ref());
        self.show_mode(gpu, &found, to, &mode, &|| {})?;
        self.log_frames(gpu, "on");
        Ok(())
    }

    /// Initialises the transmitters of the `DisplayPort` outputs, unless they
    /// are.
    pub(super) fn ready_transmitters(&self, gpu: &Arc<Aperture>) -> Result<(), Failed> {
        if !self.dmcub_up.load(Ordering::Acquire) || !dmcub::running(&Bar5(gpu)) {
            return Err(Failed::NoMicrocontroller);
        }
        if self.outputs.lock().initialised {
            return Ok(());
        }
        // The others' pads are for another kind of side channel.
        let outputs = self.outputs().into_iter();
        for output in outputs.filter(|o| o.kind == Kind::DisplayPort) {
            self.with_wire(gpu, output, |wire| {
                // It has to be still for this.
                wire.stop_stream();
                wire.off().and_then(|()| wire.initialise())
            })
            .map_err(Failed::NotTaken)?;
        }
        self.outputs.lock().initialised = true;
        self.log(format_args!("display: transmitters initialised"));
        Ok(())
    }

    /// Has the pipe run `mode` and the monitor show it, and play sound if it
    /// can. `surface` is told when
    /// the surface of that mode can be set. The pipe runs too after
    /// [`Failed::Link`] and [`Failed::NoStream`].
    pub(super) fn show_mode(
        &self,
        gpu: &Arc<Aperture>,
        found: &Found,
        (output, caps, sink): (Output, &Caps, Option<&Sink>),
        mode: &Mode,
        surface: &dyn Fn(),
    ) -> Result<Link, Failed> {
        let w = Bar5(gpu);
        self.with_wire(gpu, output, |wire| {
            wire.stop_stream();
            wire.off().map_err(Failed::NotTaken)?;
            self.start_pipe(gpu, found, mode, output.rate.khz(), surface)?;
            wire.describe(mode, 0);
            let link = train::train(
                wire,
                &Aux(wire),
                caps,
                limits(output, caps),
                mode.clock_khz,
                BITS,
            )
            .map_err(Failed::Link);
            if let Ok(link) = link {
                self.log(format_args!(
                    "display: link {link:?}, commands taken: {}",
                    wire.were_taken()
                ));
            }
            let plays = link.is_ok() && sink.is_some_and(|sink| wire.prepare_sound(sink));
            let sends = link
                .as_ref()
                .is_ok_and(|l| wire.start_stream(mode.clock_khz, *l));
            pipe::show(&w, true, &pause);
            if sends && plays {
                let runs = wire.start_sound();
                self.log(format_args!("display: sound, its clock runs: {runs}"));
            }
            if sends || link.is_err() {
                link
            } else {
                Err(Failed::NoStream)
            }
        })
    }

    /// Has the monitor on `output` play sound again, if its picture is there,
    /// or no more.
    pub(super) fn sound_too(&self, gpu: &Arc<Aperture>, output: Output, sink: Option<&Sink>) {
        self.with_wire(gpu, output, |wire| match sink {
            Some(sink) if wire.is_streaming() && !wire.is_sounding() => {
                if wire.prepare_sound(sink) {
                    wire.start_sound();
                }
            }
            Some(_) => {}
            None => wire.stop_sound(),
        });
    }

    /// Logs each output's sound as it is; not while a mode is set, for the
    /// endpoints are read through an index. Changes nothing.
    pub(crate) fn sound_state(&self) -> Result<(), abi::errno::Errno> {
        let gpu = self.gpu()?;
        if self.modeset_busy.swap(true, Ordering::AcqRel) {
            return Err(abi::errno::Errno::EBUSY);
        }
        for output in self.ports() {
            let state = self.with_wire(&gpu, output, |wire| wire.sound_state());
            crate::amd::log_sound(output.block, &state, &|l| self.log(l));
        }
        self.give_turn();
        Ok(())
    }

    /// Turns an output off; the pipe goes on.
    pub(super) fn output_off(&self, gpu: &Arc<Aperture>, output: Output) {
        let off = self.with_wire(gpu, output, |wire| {
            wire.stop_stream();
            wire.off()
        });
        self.log(format_args!(
            "display: output {} off: {off:?}",
            output.block
        ));
    }

    /// The `DisplayPort` outputs with something plugged in, a bit for each
    /// plug line.
    pub(super) fn plugs(&self, gpu: &Aperture, outputs: &[Output]) -> u8 {
        let w = Bar5(gpu);
        outputs
            .iter()
            .filter(|o| hpd::sensed(w.read32(hpd::int_status(o.pin.into()))))
            .fold(0, |all, o| all | 1 << o.pin)
    }

    /// Whether anything is plugged into the card, whatever the output's kind.
    pub(super) fn is_anything_plugged(&self, gpu: &Aperture) -> bool {
        self.plugs(gpu, &self.outputs()) != 0
    }

    /// Those outputs.
    pub(super) fn ports(&self) -> Vec<Output> {
        let mut all = self.outputs();
        all.retain(|o| o.kind == Kind::DisplayPort);
        all
    }

    /// What is plugged into them and answers.
    pub(super) fn monitors(&self, gpu: &Arc<Aperture>) -> Vec<(Output, Monitor)> {
        let ask = |output: Output| {
            self.with_wire(gpu, output, |wire| {
                wire.plugged().then(|| {
                    wire.set_channel_up();
                    ask(wire)
                })
            })
        };
        let mut found = Vec::new();
        for output in self.ports() {
            match ask(output) {
                None => {}
                Some(Ok(monitor)) => {
                    self.log_monitor(output, &monitor);
                    found.push((output, monitor));
                }
                Some(Err(e)) => self.log(format_args!("display: {output:?}: {e:?}")),
            }
        }
        found
    }

    /// Waits for the turn at the display, which [`Self::give_turn`] gives back.
    pub(super) fn take_turn(&self, s: &sched::Sleepable) -> bool {
        /// Longer than any mode takes to set.
        const WAITS: u32 = 5_000;
        (0..WAITS).any(|_| {
            !self.modeset_busy.swap(true, Ordering::AcqRel) || {
                bus::manager().sleep_ms(s, 1);
                false
            }
        })
    }

    pub(super) fn give_turn(&self) {
        self.modeset_busy.store(false, Ordering::Release);
    }

    /// Powers the first pipe, its clocks on. Whether the microcontroller took
    /// the command for it, and whether the pipe has its power.
    fn power_pipe(&self, gpu: &Arc<Aperture>) -> (bool, bool) {
        let w = Bar5(gpu);
        let told = self.command(gpu, &dmcub::initialise_pipes());
        let powered = kept::power_on(&w, &pause);
        kept::set_clocks_up(&w, &pause);
        (told, powered)
    }

    /// Where the firmware showed nothing, with the microcontroller's firmware
    /// loaded: sets the first pipe up, stopped, and the transmitters. What it
    /// was set up as is for [`Self::display_again`].
    pub(super) fn display_fresh(&self, gpu: &Arc<Aperture>) -> Result<Kept, Failed> {
        let w = Bar5(gpu);
        if !self.dmcub_up.load(Ordering::Acquire) || !dmcub::running(&w) {
            return Err(Failed::NoMicrocontroller);
        }
        // It may count, with no monitor to see it.
        if pipe::is_running(&w) {
            pipe::stop(&w, &pause).map_err(Failed::Pipe)?;
        }
        let (told, powered) = self.power_pipe(gpu);
        self.log(format_args!(
            "display: set up for the first time: command taken {told}, power on {powered}"
        ));
        if !told {
            return Err(Failed::NoMicrocontroller);
        }
        if !powered {
            return Err(Failed::Unpowered);
        }
        let kept = Kept::fresh(&w);
        self.put_back(gpu, &kept);
        self.ready_transmitters(gpu)?;
        Ok(kept)
    }

    /// After a reset of the chip, with the microcontroller's firmware loaded:
    /// has the display as the firmware set it up, `kept`, the pipe stopped.
    pub(super) fn display_again(&self, gpu: &Arc<Aperture>, kept: &Kept) {
        let (told, powered) = self.power_pipe(gpu);
        self.log(format_args!(
            "display: set up again: command taken {told}, power on {powered}"
        ));
        self.put_back(gpu, kept);
    }

    fn put_back(&self, gpu: &Aperture, kept: &Kept) {
        /// So many registers that took nothing are logged.
        const TOLD: usize = 16;
        let mut wrong = 0;
        let all = kept.put_back(&Bar5(gpu), &mut |at, wrote, now| {
            if wrong < TOLD {
                self.log(format_args!(
                    "display: @{at:#07x} is {now:#010x}, not {wrote:#010x}"
                ));
            }
            wrong += 1;
        });
        self.log(format_args!("display: {wrong} of {all} registers differ"));
    }

    /// Off: the monitor the firmware used, the pipe, the clocks.
    pub(crate) fn display_off(&self, gpu: &Arc<Aperture>) -> Result<(), Failed> {
        let (_, output) = self.display_found()?;
        self.turn_off(gpu, output)
    }

    /// Off: the stream on `output`, its wires, the pipe, and the clocks let go.
    pub(super) fn turn_off(&self, gpu: &Arc<Aperture>, output: Output) -> Result<(), Failed> {
        let w = Bar5(gpu);
        pipe::show(&w, false, &pause);
        self.with_wire(gpu, output, |wire| {
            wire.stop_stream();
            wire.off()
        })
        .map_err(Failed::NotTaken)?;
        if pipe::is_running(&w) {
            pipe::stop(&w, &pause).map_err(Failed::Pipe)?;
        }
        clocks::release(&w, &pause).map_err(Failed::Clocks)
    }
}
