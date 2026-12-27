// SPDX-License-Identifier: BSD-2-Clause
//! The virtio block device (`vtblk`), published as `vtbdN`.
//!
//! One request queue. A request is a chain: a 16-byte header the device
//! reads (type, sector), the data, and a status byte the device writes.
//! Headers and status bytes live in one DMA block indexed by the chain's
//! head; data is mapped from the request's own buffer for the transfer.
//! Completions are popped in the interrupt thread, which unmaps the data,
//! completes the requests, and lets the class resubmit what was waiting.
//!
//! Detach withdraws the disk first (no new requests, deferred ones fail),
//! then resets the device and fails what it still held.
//!
//! Behavior reference: sys/dev/virtio/block/virtio_blk.c.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, StartCx, StopCx, StopReason,
};
use devtree::ids::VirtioId;
use irq::Filter;
use sched::lock::{LockClass, Mutex};
use sched::{IrqCx, Sleepable};
use storage::{Bio, BioError, BioOp, Disk, DiskInfo, DiskQueues, Rest};
use sync::SpinLock;
use virtio::{VirtioDevice, Virtqueue, device_type};
use vm::dma::{DmaCoherent, DmaConstraints, DmaError, DmaTag, Mapped, dir};
use vm::object::IoBuf;

/// Feature bits (virtio 1.2 §5.2.3).
const F_SIZE_MAX: u64 = 1 << 1;
const F_SEG_MAX: u64 = 1 << 2;
const F_RO: u64 = 1 << 5;
const F_BLK_SIZE: u64 = 1 << 6;
const F_FLUSH: u64 = 1 << 9;
const F_DISCARD: u64 = 1 << 13;

/// Configuration fields.
const CFG_CAPACITY: u16 = 0;
const CFG_SIZE_MAX: u16 = 8;
const CFG_SEG_MAX: u16 = 12;
const CFG_BLK_SIZE: u16 = 20;
const CFG_MAX_DISCARD_SECTORS: u16 = 36;

/// Request types and status values (§5.2.6).
const T_IN: u32 = 0;
const T_OUT: u32 = 1;
const T_FLUSH: u32 = 4;
const T_DISCARD: u32 = 11;
/// `VIRTIO_BLK_T_GET_ID`: the device's identifier, up to
/// `VIRTIO_BLK_ID_BYTES` (20) bytes.
const T_GET_ID: u32 = 8;
const ID_BYTES: usize = 20;
const S_OK: u8 = 0;

/// Capacity is in 512-byte sectors whatever the block size.
const SECTOR: u64 = 512;
/// Entries wanted in the request queue.
const QUEUE: u16 = 256;
/// Bytes per head in the header block: the header, the status byte, then a discard's range.
const SLOT: usize = 48;
/// Where a discard's range is in a slot, and its length.
const RANGE: usize = 32;
const RANGE_BYTES: u32 = 16;
/// The largest transfer per request.
const MAX_TRANSFER: usize = 128 * 1024;

static QUEUE_LOCK: LockClass = LockClass::new("vtblk queue", 500);

/// A chain's device-readable or device-writable buffers.
type Buffers = Vec<(u64, u32)>;

/// A request's data, mapped for the device.
enum Data {
    None,
    Read(Mapped<IoBuf, dir::FromDevice>),
    Write(Mapped<IoBuf, dir::ToDevice>),
}

/// A request on the device.
struct InFlight {
    bio: Bio,
    data: Data,
}

impl InFlight {
    /// The request without its buffer, which the device may still use.
    fn keep(self) -> Bio {
        match self.data {
            Data::None => {}
            Data::Read(d) => d.keep(),
            Data::Write(d) => d.keep(),
        }
        self.bio
    }

    /// The request, with its buffer back.
    fn finish(self) -> Bio {
        let Self { mut bio, data } = self;
        match data {
            Data::None => {}
            Data::Read(d) => bio.buf = d.unmap(),
            Data::Write(d) => bio.buf = d.unmap(),
        }
        bio
    }
}

struct Queue {
    vq: Virtqueue,
    headers: DmaCoherent<u8>,
    slots: Vec<Option<InFlight>>,
    state: State,
}

/// Whether requests go to the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Running,
    /// Suspending or suspended: they wait with the disk class.
    Held,
    /// It did not come back from a suspend: they fail.
    Dead,
}

/// How long a suspend waits for the requests on the device.
const QUIET_MS: u32 = 10_000;

/// The queue state the disk calls into.
pub struct Shared {
    queue: Mutex<Queue>,
    tag: DmaTag,
    flush: bool,
    /// Segments one request's data may use.
    seg_max: usize,
    disk: SpinLock<Option<Arc<Disk>>>,
}

impl core::fmt::Debug for Shared {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Shared").finish_non_exhaustive()
    }
}

impl Shared {
    /// Maps `bio`'s data, or gives the bio back if it cannot be mapped.
    fn map(&self, bio: &mut Bio) -> Result<Data, DmaError> {
        storage::fault::mapping(bio)?;
        match bio.op {
            BioOp::Flush | BioOp::Delete(_) => Ok(Data::None),
            BioOp::Read => self
                .tag
                .map(core::mem::take(&mut bio.buf))
                .map(Data::Read)
                .map_err(|(buf, e)| {
                    bio.buf = buf;
                    e
                }),
            BioOp::Write => self
                .tag
                .map(core::mem::take(&mut bio.buf))
                .map(Data::Write)
                .map_err(|(buf, e)| {
                    bio.buf = buf;
                    e
                }),
        }
    }

    /// Pops completions; returns the finished requests and their status.
    fn reap(&self, s: &Sleepable) -> Vec<(Bio, Result<(), BioError>)> {
        let mut out = Vec::new();
        let mut q = self.queue.lock(s);
        // No interrupts while draining (the filter has already turned them
        // off, unless the drain did not come from an interrupt).
        q.vq.set_interrupts(false);
        loop {
            let used = match q.vq.pop() {
                Ok(Some(u)) => u,
                Ok(None) if q.vq.rearm() => break,
                Ok(None) => {
                    q.vq.set_interrupts(false);
                    continue;
                }
                Err(e) => {
                    // The device broke the ring's rules; what it still
                    // holds is failed when the instance stops.
                    bus::manager()
                        .log(format_args!("vtblk: bad completion from the device: {e:?}"));
                    q.vq.set_interrupts(true);
                    break;
                }
            };
            let head = usize::from(used.head);
            let status = q.headers.read(head * SLOT + 16);
            if let Some(f) = q.slots.get_mut(head).and_then(Option::take) {
                let r = if status == S_OK {
                    Ok(())
                } else {
                    Err(BioError::Io)
                };
                out.push((f.finish(), r));
            }
        }
        out
    }
}

impl Shared {
    /// `vtblk_ident`: the device's identifier (`VIRTIO_BLK_T_GET_ID`),
    /// asked once before the disk is published, with nothing else in
    /// flight, and polled (the queue's interrupts off meanwhile). Empty if
    /// the device has none or fails the request.
    fn ident(&self, s: &Sleepable) -> String {
        let Ok(buf) = self.tag.coherent::<u8>(SLOT + ID_BYTES) else {
            return String::new();
        };
        let mut q = self.queue.lock(s);
        q.vq.set_interrupts(false);
        buf.write_at::<u32>(0, T_GET_ID);
        buf.write_at::<u32>(4, 1);
        buf.write_at::<u64>(8, 0);
        buf.write(16, 0xff);
        let base = buf.bus_addr();
        let id = (base + SLOT as u64, u32::try_from(ID_BYTES).unwrap_or(0));
        let pushed = q.vq.push(&[(base, 16)], &[id, (base + 16, 1)]);
        let mut got = false;
        if pushed.is_ok() {
            q.vq.kick();
            for _ in 0..1000 {
                match q.vq.pop() {
                    Ok(Some(_)) => {
                        got = true;
                        break;
                    }
                    Ok(None) => bus::manager().sleep_ms(s, 1),
                    Err(_) => break,
                }
            }
        }
        let _ = q.vq.rearm();
        q.vq.set_interrupts(true);
        drop(q);
        if !got || buf.read(16) != S_OK {
            return String::new();
        }
        // NUL-terminated if shorter than the field (`d_ident` is read as
        // a C string).
        let bytes: Vec<u8> = (0..ID_BYTES)
            .map(|i| buf.read(SLOT + i))
            .take_while(|&b| b != 0)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl Shared {
    /// Has the class send again what waited.
    fn go_on(&self, s: &Sleepable, state: State) {
        self.queue.lock(s).state = state;
        let disk = self.disk.lock().clone();
        if let Some(disk) = disk {
            disk.resume(s, 0);
        }
    }

    /// Sets the device's queue up again.
    fn restart(&self, s: &Sleepable, dev: &VirtioDevice, features: u64) -> Result<(), Errno> {
        let mut q = self.queue.lock(s);
        dev.resume(features).map_err(|_| Errno::EIO)?;
        q.vq.restart().map_err(|_| Errno::EIO)?;
        dev.ready();
        q.vq.wake();
        Ok(())
    }
}

impl DiskQueues for Shared {
    fn queues(&self) -> usize {
        1
    }

    fn submit(&self, s: &Sleepable, _: usize, bios: &mut VecDeque<Bio>) -> Rest {
        let mut q = self.queue.lock(s);
        match q.state {
            State::Running => {}
            State::Held => return Rest::Resumed,
            State::Dead => {
                for bio in bios.drain(..) {
                    bio.complete(Err(BioError::Gone));
                }
                return Rest::Resumed;
            }
        }
        let mut rest = Rest::Resumed;
        let mut started = 0;
        // The first that does not fit goes back, and those behind it wait with it.
        while let Some(mut bio) = bios.pop_front() {
            if bio.op == BioOp::Flush && !self.flush {
                // Nothing to make durable that a cacheless device holds.
                bio.complete(Ok(()));
                continue;
            }
            let data = match self.map(&mut bio) {
                Ok(data) => data,
                Err(DmaError::NoMemory) => {
                    bios.push_front(bio);
                    rest = Rest::NoMemory;
                    break;
                }
                // It never can be.
                Err(_) => {
                    bio.complete(Err(BioError::Invalid));
                    continue;
                }
            };
            let segs: &[vm::dma::Segment] = match &data {
                Data::None => &[],
                Data::Read(d) => d.segments(),
                Data::Write(d) => d.segments(),
            };
            if segs.len() > self.seg_max {
                let bio = InFlight { bio, data }.finish();
                bio.complete(Err(BioError::Invalid));
                continue;
            }
            let Some(head) = q.vq.ring().next_head() else {
                bios.push_front(InFlight { bio, data }.finish());
                break;
            };
            // Besides the data: the header, the status byte, and a discard's range.
            let others = if matches!(bio.op, BioOp::Delete(_)) {
                3
            } else {
                2
            };
            if usize::from(q.vq.ring().free()) < segs.len() + others {
                bios.push_front(InFlight { bio, data }.finish());
                break;
            }
            let at = usize::from(head) * SLOT;
            let kind = match bio.op {
                BioOp::Read => T_IN,
                BioOp::Write => T_OUT,
                BioOp::Flush => T_FLUSH,
                BioOp::Delete(_) => T_DISCARD,
            };
            q.headers.write_at::<u32>(at, kind);
            q.headers.write_at::<u32>(at + 4, 0);
            // A discard names its sectors in its range.
            let sector = if kind == T_DISCARD {
                0
            } else {
                bio.offset / SECTOR
            };
            q.headers.write_at::<u64>(at + 8, sector);
            q.headers.write(at + 16, 0xff);
            let header = (q.headers.bus_addr() + at as u64, 16u32);
            let status = (q.headers.bus_addr() + at as u64 + 16, 1u32);
            // Segments are at most the transfer size, far below 4 GiB.
            let data_segs = segs
                .iter()
                .map(|g| (g.bus, u32::try_from(g.len).unwrap_or(u32::MAX)));
            let (out, inp): (Buffers, Buffers) = match bio.op {
                BioOp::Delete(len) => {
                    // `virtio_blk_discard_write_zeroes`: sector, sectors, flags (none).
                    let sectors = u32::try_from(len / SECTOR).unwrap_or(u32::MAX);
                    q.headers.write_at::<u64>(at + RANGE, bio.offset / SECTOR);
                    q.headers.write_at::<u32>(at + RANGE + 8, sectors);
                    q.headers.write_at::<u32>(at + RANGE + 12, 0);
                    let range = (q.headers.bus_addr() + (at + RANGE) as u64, RANGE_BYTES);
                    (alloc::vec![header, range], alloc::vec![status])
                }
                BioOp::Write => (
                    core::iter::once(header).chain(data_segs).collect(),
                    alloc::vec![status],
                ),
                _ => (
                    alloc::vec![header],
                    data_segs.chain(core::iter::once(status)).collect(),
                ),
            };
            match q.vq.push(&out, &inp) {
                Ok(h) => {
                    q.slots[usize::from(h)] = Some(InFlight { bio, data });
                    started += 1;
                }
                Err(_) => {
                    bios.push_front(InFlight { bio, data }.finish());
                    break;
                }
            }
        }
        if started > 0 {
            q.vq.kick();
        }
        rest
    }
}

/// A `vtblkN` instance.
#[derive(Debug)]
pub struct VtBlk {
    dev: Arc<VirtioDevice>,
    features: u64,
    shared: Arc<Shared>,
    info: DiskInfo,
    line: SpinLock<Option<IrqLine>>,
    /// The request queue's interrupts, for the filter.
    intr: virtio::InterruptMask,
}

fn filter(d: &VtBlk, _: usize, _: &IrqCx) -> Filter {
    if d.dev.shared_line() && d.dev.isr() == 0 {
        return Filter::Stray;
    }
    // Off until the drain catches up (as Linux's virtio callbacks do):
    // under load the device would interrupt for each completion it posts
    // before the drain runs.
    d.intr.suppress();
    Filter::Schedule
}

fn completions(d: &VtBlk, _: usize, s: &Sleepable) {
    for (bio, r) in d.shared.reap(s) {
        bio.complete(r);
    }
    let disk = d.shared.disk.lock().clone();
    if let Some(disk) = disk {
        disk.resume(s, 0);
    }
}

impl Driver for VtBlk {
    const NAME: &'static str = "vtblk";
    const IDS: Ids = Ids::Virtio(&[VirtioId::new(device_type::BLOCK)]);
    const CONCURRENCY: bus::Concurrency = bus::Concurrency::Concurrent;

    fn describe(_: &Ident) -> String {
        "VirtIO Block Adapter".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let dev = cx
            .bus_data_arc::<VirtioDevice>()
            .ok_or(AttachError::Decline)?;
        let features = dev
            .negotiate(
                F_SIZE_MAX
                    | F_SEG_MAX
                    | F_RO
                    | F_BLK_SIZE
                    | F_FLUSH
                    | F_DISCARD
                    // Notifications and interrupts only when the other side
                    // asks (as FreeBSD's vtblk does): far fewer VM exits.
                    | virtio::feature::RING_EVENT_IDX,
            )
            .map_err(|_| AttachError::Device("feature negotiation failed"))?;
        let built = (|| {
            let sectors = dev.config64(CFG_CAPACITY);
            let block = if features & F_BLK_SIZE != 0 {
                dev.config32(CFG_BLK_SIZE)
            } else {
                512
            };
            if !block.is_power_of_two() || !(512..=65536).contains(&block) {
                return Err(AttachError::Device("bad block size"));
            }
            let size_max = if features & F_SIZE_MAX != 0 {
                u64::from(dev.config32(CFG_SIZE_MAX)).max(4096)
            } else {
                u64::MAX
            };
            let tag = dev.dma_tag(
                cx,
                DmaConstraints {
                    max_segment: size_max,
                    ..DmaConstraints::UNLIMITED
                },
            )?;
            let vq = dev
                .queue(&tag, 0, QUEUE)
                .map_err(|_| AttachError::Device("request queue"))?;
            let size = usize::from(vq.ring().size());
            let intr = vq.interrupt_mask();
            // Without SEG_MAX the device takes chains as long as the ring.
            let seg_max = if features & F_SEG_MAX != 0 {
                (dev.config32(CFG_SEG_MAX) as usize).clamp(1, size.saturating_sub(2).max(1))
            } else {
                size.saturating_sub(2).max(1)
            };
            let headers = tag
                .coherent::<u8>(size * SLOT)
                .map_err(|_| AttachError::NoMemory)?;
            let line = dev.queue_irq(0).map(|i| cx.irq(i)).transpose()?;
            let info = DiskInfo {
                name: "vtbd",
                unit: cx.unit(),
                sector_size: block,
                sectors: sectors * SECTOR / u64::from(block),
                max_transfer: MAX_TRANSFER,
                read_only: features & F_RO != 0,
                // `vtblk`: what one discard may cover, if the device discards at all.
                delete_max: if features & F_DISCARD != 0 {
                    u64::from(dev.config32(CFG_MAX_DISCARD_SECTORS)) * SECTOR
                } else {
                    0
                },
                can_flush: true,
            };
            let shared = Shared {
                queue: Mutex::new(
                    &QUEUE_LOCK,
                    Queue {
                        vq,
                        headers,
                        slots: (0..size).map(|_| None).collect(),
                        state: State::Running,
                    },
                ),
                tag,
                flush: features & F_FLUSH != 0,
                seg_max,
                disk: SpinLock::new(None),
            };
            Ok((shared, info, line, intr))
        })();
        let (shared, info, line, intr) = built.inspect_err(|_| dev.reset())?;
        if line.is_none() {
            dev.reset();
            return Err(AttachError::Device("no interrupt"));
        }
        Ok(Self {
            dev,
            features,
            shared: Arc::new(shared),
            info,
            line: SpinLock::new(line),
            intr,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // Taken in its own statement: installing may sleep.
        let line = self.line.lock().take();
        if let Some(line) = line {
            cx.interrupt(line, Some(filter), Some(completions), 0)?;
        }
        self.dev.ready();
        let ident = self.shared.ident(cx.sleepable());
        let disk = storage::publish(cx.sleepable(), self.info, Arc::clone(&self.shared) as _);
        // What `vtblk` gives GEOM: its identifier alone (no description,
        // no rotation rate), and `geom_disk`'s devstat entry.
        disk.describe(storage::Description {
            ident,
            ..storage::Description::default()
        });
        *self.shared.disk.lock() = Some(disk);
        Ok(())
    }

    /// `vtblk_suspend`: requests wait, and those on the device finish.
    fn suspend(&self, s: &Sleepable) -> Result<(), Errno> {
        self.shared.queue.lock(s).state = State::Held;
        for _ in 0..QUIET_MS {
            let mut q = self.shared.queue.lock(s);
            if q.slots.iter().all(Option::is_none) {
                q.vq.suspend();
                drop(q);
                self.dev.suspend();
                return Ok(());
            }
            drop(q);
            bus::manager().sleep_ms(s, 1);
        }
        self.shared.go_on(s, State::Running);
        Err(Errno::EAGAIN)
    }

    fn resume(&self, s: &Sleepable) -> Result<(), Errno> {
        let r = self.shared.restart(s, &self.dev, self.features);
        let state = if r.is_ok() {
            State::Running
        } else {
            State::Dead
        };
        self.shared.go_on(s, state);
        r
    }

    fn lost(&self, s: &Sleepable) {
        self.shared.go_on(s, State::Dead);
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let s = cx.sleepable();
        // Taken in its own statement: no spinlock held while withdrawing.
        let disk = self.shared.disk.lock().take();
        if let Some(disk) = disk {
            storage::withdraw(s, &disk);
        }
        self.dev.reset();
        let stopped = cx.has_stopped(self.dev.has_reset(), "its reset did not finish");
        let s = cx.sleepable();
        // Fail what it held.
        let held: Vec<InFlight> = self
            .shared
            .queue
            .lock(s)
            .slots
            .iter_mut()
            .filter_map(Option::take)
            .collect();
        for f in held {
            let bio = if stopped { f.finish() } else { f.keep() };
            bio.complete(Err(BioError::Gone));
        }
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<VtBlk>();
