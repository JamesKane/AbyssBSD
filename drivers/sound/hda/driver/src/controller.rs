// SPDX-License-Identifier: BSD-2-Clause
//! `hdac`: a High Definition Audio controller. It resets the link, runs
//! the command and response rings, finds the codecs that came out of reset,
//! and sends their verbs one at a time, polled as FreeBSD's
//! `hdac_send_command` does.
//!
//! Streams, the DMA position buffer, and interrupts (unsolicited responses,
//! the response-count interrupt) wait for the sound engine; with
//! `INTCTL` left at zero the controller raises none.
//!
//! Two attachments share it: `hdac` on PCI, and `hdac` on ACPI for the CIX
//! Sky1's controller (`CIXH6020`, clean-room `sky1-audio` specification 02),
//! which takes only whole 32-bit register accesses, needs the command
//! ring's read-pointer reset handshake, reaches memory through a fixed
//! window, does not snoop the CPU's caches, and runs polled: its response
//! interrupt status cannot be cleared, and nothing here enables it.
//!
//! Behavior reference: sys/dev/sound/pci/hda/hdac.c (15.1); the Sky1
//! attachment after the owner's FreeBSD driver (`hdac_sky1.c`,
//! BSD-2-Clause) and the specification.

use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use bus::provider::{ClockHandle, Micros, ResetHandle};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, Resource, StartCx, StopCx, StopReason,
};
use devtree::ids::AcpiId;
use devtree::ids::PciId;
use hda::reg::{self, Caps};
use hda::stream;
use hda::verb;
use pci::bus::PciChild;
use regs::Bytes;
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use vm::dma::{Coherency, DmaCoherent, DmaConstraints, DmaTag, FixedWindow};

use crate::names;

static RING_LOCK: LockClass = LockClass::new("hdac ring", 500);

/// A command that gets no response within this many 10 us polls timed out
/// (`hdac_send_command`: 100 ms).
const POLLS: u32 = 10_000;

/// The command and response rings, and where each stands.
struct Rings {
    corb: DmaCoherent<u32>,
    rirb: DmaCoherent<u32>,
    corb_size: u16,
    rirb_size: u16,
    corb_wp: u16,
    rirb_rp: u16,
    /// Unsolicited responses that arrived while a command waited. They
    /// are counted and dropped until the sound engine can take them.
    unsolicited: u32,
}

/// Which controller it is, for what differs from the specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flavor {
    /// A PCI controller, as FreeBSD drives it.
    Standard,
    /// The CIX Sky1's (02 §2.2): whole-word accesses only, the read-pointer
    /// reset handshake, and 100 us more in a stream's reset.
    Sky1,
}

/// The registers, accessed as the controller takes them: a byte or a
/// half-word register of a controller that takes only whole words is read
/// from its word and written by a read-modify-write of it
/// ([`reg::merge`]), its neighbours' status bits spared.
struct Regs {
    mmio: bus::MmioGrant<Bytes>,
    words_only: bool,
}

impl Regs {
    fn read32(&self, o: usize) -> u32 {
        self.mmio.read32(o)
    }

    fn write32(&self, o: usize, v: u32) {
        self.mmio.write32(o, v);
    }

    fn narrow_read(&self, o: usize, width: usize) -> u32 {
        let (word, shift, mask) = reg::narrow(o, width);
        (self.mmio.read32(word) & mask) >> shift
    }

    fn narrow_write(&self, o: usize, width: usize, v: u32) {
        let word = reg::narrow(o, width).0;
        let cur = self.mmio.read32(word);
        self.mmio.write32(word, reg::merge(cur, o, width, v));
    }

    fn read16(&self, o: usize) -> u16 {
        if self.words_only {
            u16::try_from(self.narrow_read(o, 2)).unwrap_or(0)
        } else {
            self.mmio.read16(o)
        }
    }

    fn read8(&self, o: usize) -> u8 {
        if self.words_only {
            u8::try_from(self.narrow_read(o, 1)).unwrap_or(0)
        } else {
            self.mmio.read8(o)
        }
    }

    fn write16(&self, o: usize, v: u16) {
        if self.words_only {
            self.narrow_write(o, 2, v.into());
        } else {
            self.mmio.write16(o, v);
        }
    }

    fn write8(&self, o: usize, v: u8) {
        if self.words_only {
            self.narrow_write(o, 1, v.into());
        } else {
            self.mmio.write8(o, v);
        }
    }
}

impl Regs {
    /// Resets the link (`hdac_reset`): stops the DMA engines of the first
    /// `streams` streams and the rings, puts the controller in reset for at
    /// least 100 us, and, if `wakeup`, takes it out again and waits for the
    /// codecs' own reset (521 us at least).
    fn reset(&self, streams: usize, wakeup: bool) -> Result<(), &'static str> {
        for i in 0..streams {
            self.write32(reg::SD_BASE + i * reg::SD_STEP, 0);
        }
        self.write8(reg::CORBCTL, 0);
        self.write8(reg::RIRBCTL, 0);
        self.write32(reg::DPLBASE, 0);
        self.write32(reg::DPUBASE, 0);
        self.write32(reg::GCTL, self.read32(reg::GCTL) & !reg::GCTL_CRST);
        if !self.wait_crst(false) {
            return Err("unable to put the controller in reset");
        }
        if !wakeup {
            return Ok(());
        }
        delay_us(100);
        self.write32(reg::GCTL, self.read32(reg::GCTL) | reg::GCTL_CRST);
        if !self.wait_crst(true) {
            return Err("the controller is stuck in reset");
        }
        delay_us(1000);
        Ok(())
    }

    fn wait_crst(&self, want: bool) -> bool {
        for _ in 0..POLLS {
            if (self.read32(reg::GCTL) & reg::GCTL_CRST != 0) == want {
                return true;
            }
            delay_us(10);
        }
        false
    }

    /// Brings the link up and reads what the controller can do. In this
    /// order (`hdac_attach`): one that firmware left in reset need not say.
    fn capabilities(&self) -> Result<Caps, &'static str> {
        self.reset(Caps::of(self.read16(reg::GCAP)).streams(), true)?;
        Ok(Caps::of(self.read16(reg::GCAP)))
    }
}

/// One controller: its registers and rings. The codecs' drivers reach it
/// through [`Link`]s that hold it weakly, so detaching the controller
/// never waits on them.
/// A stream's descriptor list and data.
type Buffer = (Arc<DmaCoherent<u32>>, Arc<DmaCoherent<u8>>);

pub(crate) struct Controller {
    mmio: Regs,
    flavor: Flavor,
    caps: Caps,
    rings: Mutex<Rings>,
    /// For the stream buffers.
    tag: DmaTag,
    /// Which stream descriptors are in use, a bit each.
    busy: core::sync::atomic::AtomicU64,
    /// Buffers of streams that did not stop. They go with this, once the
    /// controller has stopped, or never (docs/drivers/model.md §8.4).
    stuck: sync::SpinLock<Vec<Buffer>>,
}

impl core::fmt::Debug for Controller {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Controller")
            .field("caps", &self.caps)
            .finish_non_exhaustive()
    }
}

/// The low 32 bits of an address (a ring's base register takes it in halves).
fn low(a: u64) -> u32 {
    u32::try_from(a & 0xffff_ffff).unwrap_or_default()
}

fn delay_us(us: u64) {
    bus::manager().delay_us(us);
}

impl Controller {
    fn reset(&self, wakeup: bool) -> Result<(), &'static str> {
        self.mmio.reset(self.caps.streams(), wakeup)
    }

    /// Sends `verb` to codec `cad` and waits for its response (`None` if
    /// none came in 100 ms).
    pub(crate) fn command(&self, s: &Sleepable, cad: u8, verb: u32) -> Option<u32> {
        if usize::from(cad) >= reg::CODEC_MAX {
            return None;
        }
        let mut r = self.rings.lock(s);
        let m = &self.mmio;
        let verb = verb & 0x0fff_ffff | u32::from(cad) << 28;
        r.corb_wp = (r.corb_wp + 1) % r.corb_size;
        let wp = r.corb_wp;
        r.corb.write(usize::from(wp), verb.to_le());
        m.write16(reg::CORBWP, wp);
        for _ in 0..POLLS {
            // Before the responses are taken, as `hdac_intr_handler` does: a
            // controller may send no more until it is (QEMU's does not). The
            // Sky1's cannot be cleared.
            if self.flavor == Flavor::Standard && m.read8(reg::RIRBSTS) & reg::RIRBSTS_RINTFL != 0 {
                m.write8(reg::RIRBSTS, reg::RIRBSTS_RINTFL);
            }
            // The write pointer is eight bits; a ring has at most 256
            // entries.
            let rirbwp = u16::from(m.read8(reg::RIRBWP));
            let mut got = None;
            while r.rirb_rp != rirbwp % r.rirb_size {
                r.rirb_rp = (r.rirb_rp + 1) % r.rirb_size;
                let at = usize::from(r.rirb_rp) * 2;
                let resp = u32::from_le(r.rirb.read(at));
                let ex = u32::from_le(r.rirb.read(at + 1));
                if ex & 0x10 != 0 {
                    r.unsolicited = r.unsolicited.wrapping_add(1);
                } else if ex & 0xf == u32::from(cad) {
                    got = Some(resp);
                }
            }
            if got.is_some() {
                return got;
            }
            delay_us(10);
        }
        None
    }
}

/// Which way a stream moves samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dir {
    /// Memory to the codec.
    Out,
    /// The codec to memory.
    In,
}

/// A stream: its buffer and descriptor list in DMA memory, and which descriptor and stream number
/// it runs on. Dropping it stops the stream.
pub(crate) struct Stream {
    ctlr: Arc<Controller>,
    /// Which stream descriptor it is, and that one's byte offset.
    index: usize,
    sd: usize,
    /// The stream number the converters listen for.
    pub(crate) tag: u8,
    /// The buffer's length in bytes.
    pub(crate) bytes: usize,
    /// Counted so that `drop` can leave both behind if the engine did not
    /// stop; nothing else shares them.
    bdl: Arc<DmaCoherent<u32>>,
    data: Arc<DmaCoherent<u8>>,
}

impl Stream {
    /// The link position: bytes the DMA engine has moved through the buffer.
    pub(crate) fn position(&self) -> u32 {
        self.ctlr.mmio.read32(self.sd + stream::SD_LPIB)
    }

    /// The stream's status register.
    pub(crate) fn status(&self) -> u8 {
        self.ctlr.mmio.read8(self.sd + stream::SD_STS)
    }

    /// The stream's control register (low byte).
    pub(crate) fn control(&self) -> u8 {
        self.ctlr.mmio.read8(self.sd + stream::SD_CTL0)
    }

    /// Starts the DMA engine.
    pub(crate) fn start(&self) {
        let m = &self.ctlr.mmio;
        m.write8(
            self.sd + stream::SD_STS,
            stream::STS_DESE | stream::STS_FIFOE | stream::STS_BCIS,
        );
        m.write8(
            self.sd + stream::SD_CTL0,
            m.read8(self.sd + stream::SD_CTL0) | stream::CTL_RUN,
        );
    }

    /// Stops the DMA engine, and returns whether it says it has: `RUN` reads
    /// as set until the engine is idle.
    fn stop(&self) -> bool {
        let m = &self.ctlr.mmio;
        let ctl = m.read8(self.sd + stream::SD_CTL0);
        m.write8(
            self.sd + stream::SD_CTL0,
            ctl & !(stream::CTL_RUN | stream::CTL_IOCE),
        );
        for _ in 0..1000 {
            if m.read8(self.sd + stream::SD_CTL0) & stream::CTL_RUN == 0 {
                return true;
            }
            delay_us(10);
        }
        false
    }

    /// Copies `data` into the buffer at `offset` (which wraps: the caller splits at the end).
    pub(crate) fn write(&self, offset: usize, data: &[u8]) {
        self.data.copy_from_slice(offset, data);
    }

    /// Copies from the buffer at `offset` into `out`.
    pub(crate) fn read(&self, offset: usize, out: &mut [u8]) {
        self.data.copy_to_slice(offset, out);
    }

    /// Fills the whole buffer with `byte`.
    pub(crate) fn fill(&self, byte: u8) {
        let zeros = alloc::vec![byte; self.bytes];
        self.data.copy_from_slice(0, &zeros);
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if !self.stop() && !self.ctlr.stream_reset(self.sd) {
            // The engine may still use its memory, which stays the
            // controller's, and the stream stays in use.
            self.ctlr
                .stuck
                .lock()
                .push((Arc::clone(&self.bdl), Arc::clone(&self.data)));
            bus::manager().log(format_args!(
                "hdac: a stream did not stop: its buffer is kept while the driver is attached"
            ));
            return;
        }
        self.ctlr.release(self.index);
    }
}

impl Controller {
    /// Resets stream descriptor `sd` (`hdac_stream_reset`).
    fn stream_reset(&self, sd: usize) -> bool {
        let m = &self.mmio;
        let at = sd + stream::SD_CTL0;
        m.write8(at, m.read8(at) | stream::CTL_SRST);
        let mut ok = false;
        for _ in 0..1000 {
            if m.read8(at) & stream::CTL_SRST != 0 {
                ok = true;
                break;
            }
            delay_us(10);
        }
        if !ok {
            return false;
        }
        // The Sky1's stream needs 100 us in reset before it leaves it.
        if self.flavor == Flavor::Sky1 {
            delay_us(100);
        }
        m.write8(at, m.read8(at) & !stream::CTL_SRST);
        for _ in 0..1000 {
            if m.read8(at) & stream::CTL_SRST == 0 {
                return true;
            }
            delay_us(10);
        }
        false
    }

    /// Stream descriptor `index` is free again.
    fn release(&self, index: usize) {
        self.busy
            .fetch_and(!(1 << index), core::sync::atomic::Ordering::Release);
    }

    /// Opens a free stream of direction `dir`: a buffer of `bytes` (a multiple of `fragments`
    /// 128-byte units) round and round, in `fragments` equal descriptors, carrying `format`. The
    /// stream is stopped; no interrupt is enabled.
    pub(crate) fn open_stream(
        self: &Arc<Self>,
        dir: Dir,
        bytes: usize,
        fragments: usize,
        format: u16,
    ) -> Result<Stream, &'static str> {
        use core::sync::atomic::Ordering;
        if bytes == 0 || fragments == 0 || fragments > 256 || !bytes.is_multiple_of(fragments * 128)
        {
            return Err("the buffer is not a whole number of 128-byte units per fragment");
        }
        // The tag is the stream number, which the converters listen for.
        let mut found = None;
        let _ = self
            .busy
            .try_update(Ordering::AcqRel, Ordering::Acquire, |busy| {
                found = stream::allocate(self.caps, dir == Dir::Out, busy);
                found.map(|(i, _)| busy | 1 << i)
            });
        let (index, tag) = found.ok_or("every stream is in use")?;
        let built = (|| {
            let bdl = self
                .tag
                .coherent::<u32>(fragments * 4)
                .map_err(|_| "no memory for the buffer descriptor list")?;
            let buf = self
                .tag
                .coherent::<u8>(bytes)
                .map_err(|_| "no memory for the buffer")?;
            Ok::<_, &'static str>((bdl, buf))
        })();
        let (bdl, buf) = match built {
            Ok(b) => b,
            Err(e) => {
                self.release(index);
                return Err(e);
            }
        };
        let sd = stream::descriptor(index);
        let frag = bytes / fragments;
        let at = buf.bus_addr();
        for i in 0..fragments {
            let e = stream::bdle(
                at + (i * frag) as u64,
                u32::try_from(frag).unwrap_or(0),
                false,
            );
            for (k, w) in e.into_iter().enumerate() {
                bdl.write(i * 4 + k, w.to_le());
            }
        }
        if !self.stream_reset(sd) {
            self.release(index);
            return Err("the stream will not reset");
        }
        let m = &self.mmio;
        m.write32(sd + stream::SD_CBL, u32::try_from(bytes).unwrap_or(0));
        m.write16(
            sd + stream::SD_LVI,
            u16::try_from(fragments - 1).unwrap_or(0),
        );
        let b = bdl.bus_addr();
        m.write32(sd + stream::SD_BDPL, low(b));
        m.write32(sd + stream::SD_BDPU, low(b >> 32));
        // The stream number, the direction (which only a bidirectional stream heeds), no striping.
        let output = if dir == Dir::Out { stream::CTL2_DIR } else { 0 };
        m.write8(
            sd + stream::SD_CTL2,
            tag << stream::CTL2_STREAM_SHIFT | output,
        );
        m.write16(sd + stream::SD_FMT, format);
        Ok(Stream {
            ctlr: Arc::clone(self),
            index,
            sd,
            tag,
            bytes,
            bdl: Arc::new(bdl),
            data: Arc::new(buf),
        })
    }

    /// Starts output stream 0 playing `data` (linear PCM in format `format`) round and round, in
    /// two halves, polled. `data` is a whole number of 256-byte units.
    pub(crate) fn play(self: &Arc<Self>, data: &[u8], format: u16) -> Result<Stream, &'static str> {
        if data.is_empty() || !data.len().is_multiple_of(256) {
            return Err("the buffer is not a whole number of 256-byte units");
        }
        let s = self.open_stream(Dir::Out, data.len(), 2, format)?;
        s.write(0, data);
        s.start();
        Ok(s)
    }
}

/// How a codec's driver reaches its controller, and who the codec is.
#[derive(Debug)]
pub(crate) struct Link {
    ctlr: Weak<Controller>,
    /// The codec's address.
    pub(crate) cad: u8,
    /// Vendor ID.
    pub(crate) vendor: u16,
    /// Device ID.
    pub(crate) device: u16,
    /// Revision and stepping.
    pub(crate) revision: (u8, u8),
}

impl Link {
    /// Sends `verb` to this codec.
    pub(crate) fn command(&self, s: &Sleepable, verb: u32) -> Option<u32> {
        self.ctlr.upgrade()?.command(s, self.cad, verb)
    }

    /// The controller, if it is still there.
    pub(crate) fn controller(&self) -> Option<Arc<Controller>> {
        self.ctlr.upgrade()
    }
}

/// `hdacN`.
pub(crate) struct Hdac {
    ctlr: Arc<Controller>,
    /// Codec addresses that came out of reset, from `STATESTS`.
    present: u16,
}

impl core::fmt::Debug for Hdac {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Hdac")
            .field("present", &self.present)
            .finish_non_exhaustive()
    }
}

impl Hdac {
    /// Resets the link, starts the command and response rings, and reads
    /// which codecs came out of reset: what both attachments share.
    fn bring_up(
        cx: &mut AttachCx<'_>,
        mmio: Regs,
        caps: Caps,
        flavor: Flavor,
        tag: DmaTag,
        was_reset: impl FnOnce(),
    ) -> Result<Self, AttachError> {
        let corb_size = reg::ring_entries(mmio.read8(reg::CORBSIZE)).unwrap_or(256);
        let rirb_size = reg::ring_entries(mmio.read8(reg::RIRBSIZE)).unwrap_or(256);
        let corb = tag
            .coherent::<u32>(usize::from(corb_size))
            .map_err(|_| AttachError::NoMemory)?;
        let rirb = tag
            .coherent::<u32>(usize::from(rirb_size) * 2)
            .map_err(|_| AttachError::NoMemory)?;
        let ctlr = Controller {
            mmio,
            flavor,
            caps,
            tag,
            busy: core::sync::atomic::AtomicU64::new(0),
            stuck: sync::SpinLock::new(Vec::new()),
            rings: Mutex::new(
                &RING_LOCK,
                Rings {
                    corb,
                    rirb,
                    corb_size,
                    rirb_size,
                    corb_wp: 0,
                    rirb_rp: 0,
                    unsolicited: 0,
                },
            ),
        };
        if bus::bootverbose() {
            bus::manager().log(format_args!(
                "hdac{}: Caps: OSS {}, ISS {}, BSS {}, NSDO {}{}, CORB {corb_size}, RIRB {rirb_size}",
                cx.unit(),
                caps.output_streams,
                caps.input_streams,
                caps.bidirectional_streams,
                1 << caps.serial_data_out,
                if caps.addr64 { ", 64bit" } else { "" },
            ));
        }
        // Again, as FreeBSD does, with the rings allocated.
        ctlr.reset(true).map_err(AttachError::Device)?;
        // Only now may a PCI function master the bus: until its reset it
        // may have a former driver's addresses.
        was_reset();
        let m = &ctlr.mmio;
        let s = cx.sleepable();
        let r = ctlr.rings.lock(s);
        // The command ring.
        m.write8(reg::CORBSIZE, reg::ring_size_select(corb_size));
        let corb_pa = r.corb.bus_addr();
        m.write32(reg::CORBLBASE, low(corb_pa));
        m.write32(reg::CORBUBASE, low(corb_pa >> 32));
        m.write16(reg::CORBWP, 0);
        m.write16(reg::CORBRP, reg::CORBRP_RST);
        if flavor == Flavor::Sky1 {
            // The specification's handshake: the reset bit reads back set,
            // is cleared, and reads back clear. The Sky1's ring does not
            // start without it (the owner's FreeBSD driver); bounded, as
            // some controllers never read it back set.
            ctlr.wait_corbrp_rst(true);
            m.write16(reg::CORBRP, 0);
            ctlr.wait_corbrp_rst(false);
        } else {
            m.write16(reg::CORBRP, 0);
        }
        // The response ring. It says when `RINTCNT` responses have come
        // (`command` clears that); no interrupt follows, as `INTCTL` is
        // zero. Not on the Sky1, whose status cannot be cleared.
        m.write8(reg::RIRBSIZE, reg::ring_size_select(rirb_size));
        let rirb_pa = r.rirb.bus_addr();
        m.write32(reg::RIRBLBASE, low(rirb_pa));
        m.write32(reg::RIRBUBASE, low(rirb_pa >> 32));
        m.write16(reg::RIRBWP, reg::RIRBWP_RST);
        m.write16(reg::RINTCNT, rirb_size / 2);
        m.write8(reg::RIRBCTL, 0);
        drop(r);
        // Start both engines, take no wake events, and read which codecs
        // came out of reset.
        m.write8(reg::CORBCTL, m.read8(reg::CORBCTL) | reg::CORBCTL_RUN);
        let says = match flavor {
            Flavor::Standard => reg::RIRBCTL_RINTCTL,
            Flavor::Sky1 => 0,
        };
        m.write8(
            reg::RIRBCTL,
            m.read8(reg::RIRBCTL) | reg::RIRBCTL_DMAEN | says,
        );
        m.write16(reg::WAKEEN, 0);
        let present = m.read16(reg::STATESTS);
        m.write16(reg::STATESTS, present);
        m.write32(reg::GCTL, m.read32(reg::GCTL) | reg::GCTL_UNSOL);
        delay_us(1000);
        Ok(Self {
            ctlr: Arc::new(ctlr),
            present,
        })
    }

    /// Finds the codecs that answer and adds a child for each.
    fn add_codecs<D: Driver>(&self, cx: &mut StartCx<'_, D>) {
        let s = cx.sleepable();
        let unit = cx.unit();
        if self.present == 0 {
            bus::manager().log(format_args!("hdac{unit}: no codec came out of reset"));
            self.ctlr.report(unit, s);
        }
        let mut codecs: Vec<Link> = Vec::new();
        for cad in 0..15u8 {
            if !reg::codec_present(self.present, cad) {
                continue;
            }
            let vendor =
                self.ctlr
                    .command(s, cad, verb::get_parameter(0, 0, verb::PARAM_VENDOR_ID));
            let revision =
                self.ctlr
                    .command(s, cad, verb::get_parameter(0, 0, verb::PARAM_REVISION_ID));
            let (Some(v), Some(r)) = (vendor, revision) else {
                bus::manager().log(format_args!("hdac{unit}: codec {cad} does not answer"));
                self.ctlr.report(unit, s);
                continue;
            };
            if v == verb::INVALID && r == verb::INVALID {
                continue;
            }
            codecs.push(Link {
                ctlr: Arc::downgrade(&self.ctlr),
                cad,
                vendor: verb::vendor_of(v),
                device: verb::device_of(v),
                revision: verb::revision_of(r),
            });
        }
        for link in codecs {
            let ident = Ident::Codec {
                class: "hdacc",
                cad: link.cad,
                vendor: link.vendor,
                device: link.device,
                revision: link.revision,
            };
            cx.add_child(ident, Some(Arc::new(link) as _), Vec::<Resource>::new());
        }
    }
}

impl Controller {
    /// Logs the link's and the command engines' state, for a controller
    /// whose codecs are missing or silent (as FreeBSD's port does).
    fn report(&self, unit: u32, s: &Sleepable) {
        let m = &self.mmio;
        let log = |a: core::fmt::Arguments<'_>| bus::manager().log(a);
        log(format_args!(
            "hdac{unit}: GCAP/VMIN/VMAJ {:#x} GCTL {:#x} STATESTS/WAKEEN {:#x} INTCTL {:#x} INTSTS {:#x}",
            m.read32(0x00),
            m.read32(reg::GCTL),
            m.read32(0x0c),
            m.read32(0x20),
            m.read32(0x24),
        ));
        log(format_args!(
            "hdac{unit}: CORB base {:#x}:{:#x} WP/RP {:#x} CTL/STS/SIZE {:#x}; RIRB base {:#x}:{:#x} WP/RINTCNT {:#x} CTL/STS/SIZE {:#x}",
            m.read32(reg::CORBUBASE),
            m.read32(reg::CORBLBASE),
            m.read32(0x48),
            m.read32(0x4c),
            m.read32(reg::RIRBUBASE),
            m.read32(reg::RIRBLBASE),
            m.read32(0x58),
            m.read32(0x5c),
        ));
        let r = self.rings.lock(s);
        log(format_args!(
            "hdac{unit}: CORB pa {:#x} bus {:#x}, RIRB pa {:#x} bus {:#x}, first response {:#x}:{:#x}",
            r.corb.phys_addr(),
            r.corb.bus_addr(),
            r.rirb.phys_addr(),
            r.rirb.bus_addr(),
            r.rirb.read(0),
            r.rirb.read(1),
        ));
    }

    /// Waits up to 1 ms for `CORBRP`'s reset bit to read `set`.
    fn wait_corbrp_rst(&self, set: bool) {
        for _ in 0..1000 {
            if (self.mmio.read16(reg::CORBRP) & reg::CORBRP_RST != 0) == set {
                return;
            }
            delay_us(1);
        }
    }
}

impl Driver for Hdac {
    const NAME: &'static str = "hdac";
    // Multimedia, HD audio.
    const IDS: Ids = Ids::Pci(&[PciId::subclass(0x04, 0x03)]);

    fn describe(ident: &Ident) -> String {
        match ident {
            Ident::Pci(i, _, _) => {
                alloc::format!("{} HDA Controller", names::controller(i.vendor, i.device))
            }
            _ => "HDA Controller".into(),
        }
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let child = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        let mmio = cx.mmio_bytes(0)?;
        child.enable_memory();
        let regs = Regs {
            mmio,
            words_only: false,
        };
        let caps = regs.capabilities().map_err(AttachError::Device)?;
        let tag = cx.dma_tag(DmaConstraints {
            addr_bits: if caps.addr64 { 64 } else { 32 },
            // The rings are 128-byte aligned (`HDA_DMA_ALIGNMENT`).
            align: 128,
            // On x86 FreeBSD maps the rings and the buffers uncacheable
            // (`HDAC_F_DMA_NOCACHE`), because the controller may mark its
            // DMA no-snoop and the snoop bits are vendor-specific. This has
            // the same memory (`nocache` below).
            coherency: if cfg!(target_arch = "x86_64") {
                Coherency::NonCoherent
            } else {
                Coherency::Coherent
            },
            ..DmaConstraints::UNLIMITED
        })?;
        let tag = if cfg!(target_arch = "x86_64") {
            tag.nocache()
        } else {
            tag
        };
        Self::bring_up(cx, regs, caps, Flavor::Standard, tag, || {
            child.set_bus_master(true)
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        self.add_codecs(cx);
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        // Leave the link in reset (`hdac_detach`'s `hdac_reset(sc, false)`).
        if let Err(why) = self.ctlr.reset(false) {
            cx.still_running(why);
        }
    }
}

/// Where the Sky1's controller sees memory: CPU `0x9000_0000` at its 0
/// (02 §2.3). The specification gives the window as 2 GiB, from the
/// vendor devicetree's `dma-ranges`; on the Orange Pi 6 Plus, rings at
/// bus `0x7F00_0000` were fetched (the command ring's read pointer moved)
/// but no response ever reached the response ring, while rings below bus
/// `0x4000_0000` work. Every address the vendor's software is seen to use
/// is below that too (its HDA pool is at bus `0x40C0_0000`), so the
/// window is taken as its first gigabyte.
pub(crate) const SKY1_WINDOW: FixedWindow = match FixedWindow::new(0x9000_0000, 0, 0x4000_0000) {
    Some(w) => w,
    None => panic!("the window fits the address space"),
};

/// `hdac` on ACPI: the CIX Sky1's controller (`CIXH6020`).
pub(crate) struct HdacSky1 {
    hdac: Hdac,
    /// The board's codec settings, sent before the codecs are probed.
    verbs: &'static [u32],
    /// Its system and link clocks, kept running.
    _clocks: Vec<ClockHandle>,
    _reset: ResetHandle,
}

impl core::fmt::Debug for HdacSky1 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.hdac.fmt(f)
    }
}

fn provider(_: bus::provider::ProviderError) -> AttachError {
    AttachError::Device("its clocks or its reset failed")
}

impl Driver for HdacSky1 {
    const NAME: &'static str = "hdac";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("CIXH6020")]);

    fn describe(_: &Ident) -> String {
        "CIX Sky1 HDA Controller".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let s = cx.sleepable();
        // Its clocks (one gate in the audio subsystem's unit), then a pulse
        // of its block reset with them running (01 §1.4; 20 us as the
        // vendor driver), before any register.
        let mut clocks = Vec::new();
        for name in ["sysclk", "clk48m"] {
            let mut c = cx.clock(Some(name))?;
            c.enable(s).map_err(provider)?;
            if bus::bootverbose() {
                let hz = c.rate(s).map_or(0, |h| h.0);
                bus::manager().log(format_args!("hdac{}: {name}: {hz} Hz", cx.unit()));
            }
            clocks.push(c);
        }
        let mut reset = cx.reset(Some("hda"))?;
        reset.pulse(s, Micros(20)).map_err(provider)?;
        let mmio = cx.mmio_bytes(0)?;
        // 32-bit DMA through the window, not snooped (`_CCA` 0).
        let base = cx.dma_tag(DmaConstraints {
            addr_bits: 32,
            align: 128,
            coherency: Coherency::NonCoherent,
            ..DmaConstraints::UNLIMITED
        })?;
        let tag = base.through(Arc::new(SKY1_WINDOW));
        let model = acpi::properties::string(cx, "cix,model");
        let verbs = model
            .as_deref()
            .and_then(crate::sky1::verbs)
            .unwrap_or_default();
        if verbs.is_empty() {
            bus::manager().log(format_args!(
                "hdac{}: no codec configuration for {}",
                cx.unit(),
                model.as_deref().unwrap_or("this board")
            ));
        }
        let regs = Regs {
            mmio,
            words_only: true,
        };
        let caps = regs.capabilities().map_err(AttachError::Device)?;
        Ok(Self {
            hdac: Hdac::bring_up(cx, regs, caps, Flavor::Sky1, tag, || ())?,
            verbs,
            _clocks: clocks,
            _reset: reset,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // The board's codec settings go to codec 0 before it is probed.
        if reg::codec_present(self.hdac.present, 0) {
            let s = cx.sleepable();
            for &v in self.verbs {
                let _ = self.hdac.ctlr.command(s, 0, v);
            }
        }
        self.hdac.add_codecs(cx);
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        if let Err(why) = self.hdac.ctlr.reset(false) {
            cx.still_running(why);
        }
    }
}

/// The declaration for the build's driver table.
pub const HDAC: DriverDecl = DriverDecl::of::<Hdac>();
/// The Sky1 attachment's declaration.
pub const HDAC_SKY1: DriverDecl = DriverDecl::of::<HdacSky1>();
