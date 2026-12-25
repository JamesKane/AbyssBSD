// SPDX-License-Identifier: BSD-2-Clause
//! A pool's disks (docs/storage/zfs.md §5.2). A vdev is opened by its path under `/dev/`, or, when a
//! loaded pool's disk has moved, by what every disk's labels say. It holds an exclusive claim on
//! its disk (FreeBSD's `r1w1e1`) until it is closed, and is told if the disk is withdrawn.
//!
//! Input and output go through buffers reserved at the open, since the path that frees memory
//! must not allocate (§4.3): each request takes one, and one larger than it is sent a piece at a
//! time. A disk's completion may not sleep and `zio_interrupt` takes locks that do, so it only
//! puts the request on a list, which a thread of the vdev's serves.
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/vdev_geom.c.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_ulong, c_void};

use abi::errno::Errno;
use sched::{Sleepable, WaitQueue};
use storage::{Bio, BioError, BioOp, Completion, Disk, Hold, Named, Rotation, Watcher};
use sync::SpinLock;
use vm::object::IoBuf;

/// The most one request carries.
const CHUNK: usize = 128 * 1024;
/// How many requests a vdev has under way at once.
const SLOTS: u32 = 16;
/// Who claims the disks: two pools may share a spare.
const OWNER: &str = "zfs";

// sys/vdev_impl.h and sys/fs/zfs.h.
const VDEV_LABELS: c_int = 4;
const VDEV_PAD_SIZE: u32 = 8 * 1024;
const SPA_MINDEVSIZE: u64 = 64 << 20;
const SPA_MINBLOCKSHIFT: u64 = 9;

/// C's `vdev_t` and `zio_t`, of which this holds only addresses.
#[repr(C)]
pub(super) struct Vd {
    _opaque: [u8; 0],
}
#[repr(C)]
pub(super) struct Zio {
    _opaque: [u8; 0],
}

// SAFETY: os_layer.c and the porting layer define these with these signatures.
unsafe extern "C" {
    fn zfs_abyss_vdev_path(vd: *const Vd) -> *const c_char;
    fn zfs_abyss_vdev_set_path(vd: *mut Vd, path: *const c_char);
    fn zfs_abyss_vdev_tsd(vd: *const Vd) -> *mut c_void;
    fn zfs_abyss_vdev_set_tsd(vd: *mut Vd, tsd: *mut c_void);
    fn zfs_abyss_vdev_takes_any_label(vd: *const Vd) -> c_int;
    fn zfs_abyss_vdev_reopening(vd: *const Vd) -> c_int;
    fn zfs_abyss_vdev_writes(vd: *const Vd) -> c_int;
    fn zfs_abyss_vdev_open_failed(vd: *mut Vd, bad_label: c_int);
    fn zfs_abyss_vdev_opened(vd: *mut Vd, nonrot: c_int, trim: c_int);
    fn zfs_abyss_vdev_remove(vd: *mut Vd);
    fn zfs_abyss_vdev_resized(vd: *mut Vd);
    fn zfs_abyss_vdev_ids(vd: *const Vd, pool: *mut u64, guid: *mut u64, top: *mut c_int);
    safe fn zfs_abyss_label_offset(psize: u64, label: c_int) -> u64;
    safe fn zfs_abyss_label_size() -> usize;
    fn zfs_abyss_label_ids(
        label: *const u8,
        pool: *mut u64,
        top: *mut u64,
        guid: *mut u64,
    ) -> c_int;
    fn zfs_abyss_zio_read_buf(zio: *mut Zio, buf: *const u8, off: u64, len: u64);
    fn zfs_abyss_zio_write_buf(zio: *mut Zio, buf: *mut u8, off: u64, len: u64);
    fn zfs_abyss_zio_done(zio: *mut Zio, error: c_int);

    safe fn spl_usleep_range(least: c_ulong, most: c_ulong);
    fn spl_thread_create(
        name: *const c_char,
        function: unsafe extern "C" fn(*mut c_void),
        argument: *mut c_void,
        length: usize,
        process: *const c_void,
        priority: c_int,
    ) -> *const c_void;
}

/// The token a call that may sleep wants.
fn sleepable() -> Sleepable {
    // SAFETY: the C opens, closes and gives input and output from threads that may sleep, as
    // FreeBSD's vdev does in the same places.
    unsafe { Sleepable::assume() }
}

/// One request under way: a zio, or a piece of one.
struct Slot {
    /// The zio's address, 0 while the slot is free.
    zio: usize,
    op: BioOp,
    /// Where the zio starts on the disk, how much it moves, and how much has been moved.
    offset: u64,
    size: u64,
    done: u64,
    /// The reserved buffer, absent while the disk has it.
    buf: Option<Vec<u8>>,
    result: Result<(), BioError>,
}

struct State {
    slots: Vec<Slot>,
    free: Vec<u32>,
    /// Slots whose request has completed, for the vdev's thread.
    finished: VecDeque<u32>,
    stop: bool,
    /// The vdev's thread has ended.
    ended: bool,
}

/// Whether a request of `op` carries a buffer.
fn holds_data(op: BioOp) -> bool {
    matches!(op, BioOp::Read | BioOp::Write)
}

/// Waits on `q` until `done`, which runs as in `WaitQueue::wait_until`. By the kernel's own
/// wait: that generic one would be compiled into the module, scheduler internals and all.
fn wait(s: &Sleepable, q: &WaitQueue, mut done: impl FnMut() -> bool) {
    let _ = sched::wait_for(s, q, &mut done, None, false);
}

/// What a vdev's requests and its thread share.
struct Queue {
    disk: Arc<Disk>,
    chunk: usize,
    /// The vdev's address.
    vd: usize,
    state: SpinLock<State>,
    /// Signalled when a request completes, or the thread is to end.
    work: WaitQueue,
    /// Signalled when a slot comes free, or the thread has ended.
    room: WaitQueue,
}

impl Completion for Queue {
    fn complete(&self, token: u32, buf: IoBuf, r: Result<(), BioError>) {
        {
            let mut state = self.state.lock();
            let slot = &mut state.slots[token as usize];
            // A flush's or a delete's buffer is empty: the reserved one stayed.
            if holds_data(slot.op) {
                slot.buf = Some(buf.into_vec());
            }
            slot.result = r;
            // Within its capacity: one entry for each slot at most.
            state.finished.push_back(token);
        }
        self.work.wake_all();
    }
}

impl Queue {
    /// Sends the next piece of slot `token`'s zio. The slot is the caller's alone until the
    /// request completes, so its lock is not held over the copy.
    fn send(self: &Arc<Self>, s: &Sleepable, token: u32) {
        let (zio, op, done, size, at, buf) = {
            let mut state = self.state.lock();
            let slot = &mut state.slots[token as usize];
            let buf = holds_data(slot.op).then(|| {
                slot.buf
                    .take()
                    .expect("zfs: a disk request's buffer is here")
            });
            if let BioOp::Delete(_) = slot.op {
                // The disk's most at once, in whole sectors and not 0: it is why ZFS trims it.
                let most = self
                    .disk
                    .delete_max()
                    .max(u64::from(self.disk.sector_size()));
                slot.op = BioOp::Delete((slot.size - slot.done).min(most));
            }
            (
                slot.zio,
                slot.op,
                slot.done,
                slot.size,
                // Past the disk's end if it would overflow, which the disk refuses.
                slot.offset.saturating_add(slot.done),
                buf,
            )
        };
        let buf = buf.map_or_else(Vec::new, |mut buf| {
            let len = usize::try_from(size - done).map_or(self.chunk, |left| left.min(self.chunk));
            // Within its capacity, so nothing is allocated.
            buf.resize(len, 0);
            if op == BioOp::Write {
                let zio = core::ptr::with_exposed_provenance_mut(zio);
                // SAFETY: the zio waits for this request, and `buf` holds `len` bytes.
                unsafe { zfs_abyss_zio_write_buf(zio, buf.as_mut_ptr(), done, len as u64) };
            }
            buf
        });
        let to: Arc<dyn Completion> = Arc::<Queue>::clone(self);
        self.disk
            .strategy(s, Bio::shared(op, at, buf.into(), to, token));
    }

    /// Takes a free slot for a zio, waiting for one.
    fn take(&self, s: &Sleepable, zio: usize, op: BioOp, offset: u64, size: u64) -> u32 {
        let mut found = None;
        wait(s, &self.room, || {
            let mut state = self.state.lock();
            found = state.free.pop();
            if let Some(i) = found {
                let slot = &mut state.slots[i as usize];
                slot.zio = zio;
                slot.op = op;
                slot.offset = offset;
                slot.size = size;
                slot.done = 0;
                slot.result = Ok(());
            }
            found.is_some()
        });
        found.expect("zfs: a slot was waited for")
    }

    /// A completed request: the data goes to the zio, and then its next piece is sent or it is
    /// done.
    fn finish(self: &Arc<Self>, s: &Sleepable, token: u32) {
        let (zio, op, mut done, size, result, buf) = {
            let mut state = self.state.lock();
            let slot = &mut state.slots[token as usize];
            // A flush or a delete left the reserved buffer where it was.
            let buf = holds_data(slot.op).then(|| {
                slot.buf
                    .take()
                    .expect("zfs: a finished request's buffer is back")
            });
            (slot.zio, slot.op, slot.done, slot.size, slot.result, buf)
        };
        let zio: *mut Zio = core::ptr::with_exposed_provenance_mut(zio);
        if let Some(buf) = buf {
            if result.is_ok() {
                if op == BioOp::Read {
                    // SAFETY: the zio waits for this request, and `buf` holds what was read.
                    unsafe { zfs_abyss_zio_read_buf(zio, buf.as_ptr(), done, buf.len() as u64) };
                }
                done += buf.len() as u64;
            }
            let mut state = self.state.lock();
            let slot = &mut state.slots[token as usize];
            slot.done = done;
            slot.buf = Some(buf);
        }
        if let BioOp::Delete(piece) = op
            && result.is_ok()
        {
            done += piece;
            self.state.lock().slots[token as usize].done = done;
        }
        // A flush moves nothing.
        let more = result.is_ok() && done < size;
        if more {
            self.send(s, token);
            return;
        }
        {
            let mut state = self.state.lock();
            state.slots[token as usize].zio = 0;
            state.free.push(token);
        }
        self.room.wake_all();
        if result == Err(BioError::Gone) {
            // SAFETY: a close joins this thread before the vdev goes (`Queue::stop`).
            unsafe { zfs_abyss_vdev_remove(core::ptr::with_exposed_provenance_mut(self.vd)) };
        }
        let error = result.map_or_else(BioError::errno, |()| 0);
        // SAFETY: the zio's only request is done, and nothing here uses it again.
        unsafe { zfs_abyss_zio_done(zio, error) };
    }

    fn run(self: &Arc<Self>, s: &Sleepable) {
        loop {
            let mut next = None;
            let mut stop = false;
            wait(s, &self.work, || {
                let mut state = self.state.lock();
                next = state.finished.pop_front();
                stop = state.stop;
                next.is_some() || stop
            });
            match next {
                Some(token) => self.finish(s, token),
                None => break,
            }
        }
    }

    /// Ends the thread, once every request is done.
    fn stop(&self, s: &Sleepable) {
        wait(s, &self.room, || {
            self.state.lock().free.len() == SLOTS as usize
        });
        self.state.lock().stop = true;
        self.work.wake_all();
        wait(s, &self.room, || self.state.lock().ended);
    }
}

/// # Safety
/// `queue` is an `Arc<Queue>` made into an address for this thread.
unsafe extern "C" fn serve(queue: *mut c_void) {
    // SAFETY: the caller's contract.
    let queue = unsafe { Arc::from_raw(queue.cast::<Queue>()) };
    queue.run(&sleepable());
    queue.state.lock().ended = true;
    queue.room.wake_all();
}

/// The vdev's watch on its disk: told that it was withdrawn or resized.
struct DiskWatch {
    vd: usize,
}

impl Watcher for DiskWatch {
    fn withdrawn(&self, _s: &Sleepable) {
        // SAFETY: the vdev outlives its claim's watcher: `detach` (the close's, or the vdev's
        // freeing) releases the claim first, which waits for this call.
        unsafe { zfs_abyss_vdev_remove(core::ptr::with_exposed_provenance_mut(self.vd)) };
    }

    fn resized(&self, _s: &Sleepable) {
        // SAFETY: as in `withdrawn`.
        unsafe { zfs_abyss_vdev_resized(core::ptr::with_exposed_provenance_mut(self.vd)) };
    }
}

/// An open disk vdev, which `vdev_tsd` holds.
struct Open {
    queue: Arc<Queue>,
    claim: Hold,
    writes: bool,
}

/// Which of a disk's labels say it is the vdev (`vdev_attach_ok`): more is better.
fn matches(s: &Sleepable, vd: *const Vd, disk: &Arc<Disk>) -> u32 {
    if !usable(disk) {
        return 0;
    }
    let ss = disk.sector_size() as usize;
    let size = zfs_abyss_label_size().next_multiple_of(ss);
    let mut labels = 0;
    let mut found = None;
    for l in 0..VDEV_LABELS {
        let at = zfs_abyss_label_offset(disk.bytes(), l);
        let Ok(label) = disk.read(s, at, size) else {
            continue;
        };
        let (mut pool, mut top, mut guid) = (0, 0, 0);
        // SAFETY: `label` holds a whole label, and the three are writable.
        if unsafe {
            zfs_abyss_label_ids(label.as_ptr(), &raw mut pool, &raw mut top, &raw mut guid)
        } != 0
        {
            labels += 1;
            found = Some((pool, top, guid));
        }
    }
    let Some((pool, top, guid)) = found else {
        return 0;
    };
    let (mut spa, mut wanted, mut is_top) = (0, 0, 0);
    // SAFETY: the caller's vdev, and the three are writable.
    unsafe { zfs_abyss_vdev_ids(vd, &raw mut spa, &raw mut wanted, &raw mut is_top) };
    // An inactive spare's or cache's label has no pool.
    if pool != 0 && pool != spa {
        0
    } else if guid == wanted {
        1 + labels
    } else if top == wanted && is_top != 0 {
        1
    } else {
        0
    }
}

/// The best match there is: all four labels.
const FULL_MATCH: u32 = 5;

/// Whether a disk can be a vdev at all.
fn usable(disk: &Arc<Disk>) -> bool {
    let ss = disk.sector_size();
    ss <= VDEV_PAD_SIZE && ss.is_power_of_two() && disk.bytes() >= SPA_MINDEVSIZE
}

/// The disk `vd` is to use: the one its path names, or, for a loaded pool whose disk is not
/// there, the one whose labels match best. A disk found elsewhere gives the vdev its path.
fn choose(s: &Sleepable, vd: *mut Vd, path: &str, name: &str) -> Option<Named> {
    let named = storage::find_named(name);
    // SAFETY: the caller's vdev.
    if unsafe { zfs_abyss_vdev_takes_any_label(vd) } != 0 {
        return named;
    }
    if let Some(d) = &named
        && matches(s, vd, d) == FULL_MATCH
    {
        return named;
    }
    let mut best: Option<(u32, Arc<Disk>)> = None;
    for disk in storage::disk::all() {
        let m = matches(s, vd, &disk);
        let prefer = match &best {
            None => m > 0,
            Some((b, _)) => m > *b || (m == *b && disk.name() == name),
        };
        if prefer {
            best = Some((m, disk));
        }
        if m == FULL_MATCH {
            break;
        }
    }
    let (_, disk) = best?;
    let found = format!("/dev/{}\0", disk.name());
    if found.trim_end_matches('\0') != path {
        // SAFETY: the caller's vdev, and a string that ends with its zero.
        unsafe { zfs_abyss_vdev_set_path(vd, found.as_ptr().cast()) };
    }
    Some(disk.into())
}

/// Claims the disk and starts the vdev's thread.
fn attach(s: &Sleepable, vd: *mut Vd, disk: Named) -> Result<Open, Errno> {
    // SAFETY: the caller's vdev.
    let writes = unsafe { zfs_abyss_vdev_writes(vd) } != 0;
    let watcher: Arc<dyn Watcher> = Arc::new(DiskWatch {
        vd: vd.expose_provenance(),
    });
    // As FreeBSD's vdev does, a few times over: another may be about to let the disk go.
    let mut claim = disk.claim(s, OWNER, writes, Some(Arc::clone(&watcher)));
    for _ in 0..5 {
        if claim.as_ref().err() != Some(&Errno::EPERM) {
            break;
        }
        spl_usleep_range(500_000, 500_000);
        claim = disk.claim(s, OWNER, writes, Some(Arc::clone(&watcher)));
    }
    // A disk another holds is one that did not open (`vdev_geom_attach` fails).
    let claim = claim.map_err(|e| match e {
        Errno::EPERM | Errno::ENXIO => Errno::ENOENT,
        e => e,
    })?;
    let ss = disk.sector_size() as usize;
    let chunk = disk.max_transfer().min(CHUNK) / ss * ss;
    let slots = (0..SLOTS)
        .map(|_| Slot {
            zio: 0,
            op: BioOp::Read,
            offset: 0,
            size: 0,
            done: 0,
            buf: Some(vec![0; chunk]),
            result: Ok(()),
        })
        .collect();
    // The requests of this vdev never make the disk's lists allocate.
    disk.reserve_room(s, SLOTS as usize);
    let queue = Arc::new(Queue {
        disk: disk.into_disk(),
        chunk,
        vd: vd.expose_provenance(),
        state: SpinLock::new(State {
            slots,
            free: (0..SLOTS).collect(),
            finished: VecDeque::with_capacity(SLOTS as usize),
            stop: false,
            ended: false,
        }),
        work: WaitQueue::new(),
        room: WaitQueue::new(),
    });
    let thread = Arc::into_raw(Arc::clone(&queue)).cast_mut();
    // SAFETY: `serve` takes the reference just made.
    unsafe {
        spl_thread_create(
            c"vdev_disk".as_ptr(),
            serve,
            thread.cast(),
            0,
            core::ptr::null(),
            0,
        );
    }
    Ok(Open {
        queue,
        claim,
        writes,
    })
}

/// # Safety
/// `vd` is a disk vdev being opened, and the four are writable.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_disk_open(
    vd: *mut Vd,
    psize: *mut u64,
    max_psize: *mut u64,
    logical_ashift: *mut u64,
    physical_ashift: *mut u64,
    _cr: *mut c_void,
) -> c_int {
    let s = sleepable();
    // SAFETY: the caller's vdev; its path is a string or null.
    let path = unsafe {
        let p = zfs_abyss_vdev_path(vd);
        (!p.is_null()).then(|| CStr::from_ptr(p))
    };
    // Copied: a disk found elsewhere replaces the vdev's string.
    let path = path
        .and_then(|p| p.to_str().ok())
        .map(alloc::string::String::from);
    let Some((path, name)) = path
        .as_deref()
        .and_then(|p| Some((p, p.strip_prefix("/dev/")?)))
    else {
        // SAFETY: the caller's vdev.
        unsafe { zfs_abyss_vdev_open_failed(vd, 1) };
        return Errno::EINVAL.get();
    };
    // SAFETY: the caller's vdev.
    let tsd = unsafe { zfs_abyss_vdev_tsd(vd) };
    let disk = if tsd.is_null() {
        let opened = choose(&s, vd, path, name)
            .ok_or(Errno::ENOENT)
            .and_then(|disk| {
                let ss = disk.sector_size();
                if ss > VDEV_PAD_SIZE || !ss.is_power_of_two() {
                    return Err(Errno::EINVAL);
                }
                attach(&s, vd, disk)
            });
        match opened {
            Ok(open) => {
                let disk = Arc::clone(&open.queue.disk);
                // SAFETY: the caller's vdev; the box is taken back by the close.
                unsafe {
                    zfs_abyss_vdev_set_tsd(vd, alloc::boxed::Box::into_raw(open.into()).cast());
                }
                disk
            }
            Err(e) => {
                // SAFETY: the caller's vdev.
                unsafe { zfs_abyss_vdev_open_failed(vd, 0) };
                return e.get();
            }
        }
    } else {
        // Reopened while open: only the size is asked for again.
        // SAFETY: the box the first open left there.
        Arc::clone(&unsafe { &*tsd.cast::<Open>() }.queue.disk)
    };
    let ss = u64::from(disk.sector_size());
    let logical = u64::from(ss.trailing_zeros()).max(SPA_MINBLOCKSHIFT);
    // A partition's stripes are its disk's, counted from where it starts.
    let (mut whole, mut start) = (Arc::clone(&disk), 0);
    while let Some((parent, entry)) = whole.partition() {
        start += entry.first_lba * u64::from(parent.sector_size());
        let parent = Arc::clone(parent);
        whole = parent;
    }
    let d = whole.description();
    let stripe = d.stripesize;
    let aligned = stripe != 0 && (d.stripeoffset + start) % stripe == 0;
    let physical = if stripe > 1 << logical && stripe.is_power_of_two() && aligned {
        u64::from(stripe.trailing_zeros())
    } else {
        0
    };
    // Read once: a disk that grows or shrinks meanwhile must not leave `max_psize` below
    // `psize`.
    let bytes = disk.bytes();
    // SAFETY: the caller's vdev and four words.
    unsafe {
        psize.write(bytes);
        max_psize.write(bytes);
        logical_ashift.write(logical);
        physical_ashift.write(physical);
        zfs_abyss_vdev_opened(
            vd,
            c_int::from(d.rotation == Rotation::NonRotating),
            c_int::from(disk.delete_max() != 0),
        );
    }
    0
}

/// Closes an open vdev: gives its disk up and ends its thread.
///
/// # Safety
/// `vd` is a disk vdev with no input or output to come, and `tsd` its open's.
unsafe fn detach(vd: *mut Vd, tsd: *mut c_void) {
    let s = sleepable();
    // SAFETY: the caller's vdev.
    unsafe { zfs_abyss_vdev_set_tsd(vd, core::ptr::null_mut()) };
    // SAFETY: the box the open left there, which the vdev no longer names.
    let open = unsafe { alloc::boxed::Box::from_raw(tsd.cast::<Open>()) };
    let Open {
        queue,
        claim,
        writes,
    } = *open;
    // First, so that the vdev is told of nothing from here on.
    claim.release(&s);
    queue.stop(&s);
    queue.disk.unreserve_room(SLOTS as usize);
    // A completion still returning holds the queue, and runs this module's code.
    while Arc::strong_count(&queue) > 1 {
        spl_usleep_range(1000, 1000);
    }
    // The last writer's close has the disk tasted again, and a partition's names with it.
    if writes {
        storage::disk::retaste(&s, &queue.disk);
        if queue.disk.partition_index().is_some() {
            storage::disk::relabel(&s, &queue.disk);
        }
    }
}

/// # Safety
/// `vd` is a disk vdev with no input or output to come.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_disk_close(vd: *mut Vd) {
    // SAFETY: the caller's vdev.
    let tsd = unsafe { zfs_abyss_vdev_tsd(vd) };
    if tsd.is_null() {
        return;
    }
    {
        // SAFETY: the box the open left there.
        let open = unsafe { &*tsd.cast::<Open>() };
        // A reopen keeps a disk that is still there.
        // SAFETY: the caller's vdev.
        if unsafe { zfs_abyss_vdev_reopening(vd) } != 0 && !open.queue.disk.is_gone() {
            return;
        }
    }
    // SAFETY: the caller's contract.
    unsafe { detach(vd, tsd) };
}

/// The vdev is being freed. A reopen whose open never reached the disk (a faulted vdev's)
/// leaves it kept, and the close that follows keeps it too.
///
/// # Safety
/// As [`zfs_abyss_disk_close`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_disk_fini(vd: *mut Vd) {
    // SAFETY: the caller's vdev.
    let tsd = unsafe { zfs_abyss_vdev_tsd(vd) };
    if !tsd.is_null() {
        // SAFETY: the caller's contract.
        unsafe { detach(vd, tsd) };
    }
}

/// A zio's input or output: `op` 0 reads, 1 writes, 2 flushes, 3 trims.
///
/// # Safety
/// `tsd` is an open vdev's, and `zio` waits for [`zfs_abyss_zio_done`].
#[unsafe(no_mangle)]
unsafe extern "C" fn zfs_abyss_disk_io(
    tsd: *mut c_void,
    zio: *mut Zio,
    op: c_int,
    offset: u64,
    size: u64,
) {
    let s = sleepable();
    // SAFETY: the box the open left there, which the close takes only once no input or output
    // is to come.
    let queue = &unsafe { &*tsd.cast::<Open>() }.queue;
    let op = match op {
        0 => BioOp::Read,
        1 => BioOp::Write,
        3 => BioOp::Delete(size),
        _ => BioOp::Flush,
    };
    let token = queue.take(&s, zio.expose_provenance(), op, offset, size);
    queue.send(&s, token);
}
