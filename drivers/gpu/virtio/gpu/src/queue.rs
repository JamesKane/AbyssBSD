// SPDX-License-Identifier: BSD-2-Clause
//! The control queue: commands go in, and what each one held is given back
//! when the device answers. Answers are collected when the next command is
//! sent, and, once the driver has set up the queue's interrupt, when the
//! device raises it ([`Control::poll`]). A command with a fence is answered
//! when its work is done, which finishes the fence.

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use drm::Fence;
use drm::fence::{Completer, Completion, completion};
use sync::SpinLock;
use vfs::event::Wake;
use virtio::Virtqueue;
use vm::dma::{DmaCoherent, DmaTag, Lent};

use crate::display::Host;
use crate::proto::{self, Command};

/// A command's slot: the request, then the short answer.
const SLOT: usize = 192;
const ANSWER_AT: usize = 128;

/// How long to wait for the device, in steps of [`STEP_US`]: a second.
const TRIES: u32 = 10_000;
/// For room in the queue behind work that may take long: a minute.
const WAIT_TRIES: u32 = 600_000;
const STEP_US: u64 = 100;

/// How long the device may answer nothing while a command with a fence
/// waits, in nanoseconds: the fence then fails. As long as a request waits
/// for one (`render3d`'s `WAIT_SECONDS`): the host may draw in software, and
/// a fence failed too early lets a program use what is still being drawn.
pub(crate) const DEADLINE_NS: u64 = 120_000_000_000;
/// How often the watcher looks while someone who does not look themselves
/// waits for a fence.
const WATCH_NS: u64 = 1_000_000_000;
/// How long it sleeps when there is nothing to watch.
const IDLE_NS: u64 = 3_600_000_000_000;

/// The end of a command with a fence: the device's answer to it.
pub(crate) struct Answer {
    end: Arc<Completion>,
    control: Weak<Control>,
}

impl Fence for Answer {
    fn signaled(&self) -> bool {
        if self.end.signaled() {
            return true;
        }
        // Without waiting for the interrupt: whoever looks collects.
        if let Some(c) = self.control.upgrade() {
            c.poll();
        }
        self.end.signaled()
    }

    fn wait(&self, s: &sched::Sleepable, ns: u64) -> bool {
        if self.signaled() {
            return true;
        }
        let Some(c) = self.control.upgrade() else {
            return self.signaled();
        };
        // Asleep until the interrupt collects the answer; a lost interrupt
        // costs the timeout, not the wait.
        let step = ns.min(5_000_000);
        let mut left = ns;
        while left > 0 {
            if bus::manager().wait_timeout(s, &c.answers, &mut || self.end.signaled(), step)
                || self.signaled()
            {
                return true;
            }
            left = left.saturating_sub(step);
        }
        false
    }

    fn outcome(&self) -> Option<Result<(), Errno>> {
        if self.signaled() {
            self.end.outcome()
        } else {
            None
        }
    }

    fn register(&self, w: &Arc<dyn Wake>) {
        self.end.register(w);
        // One who waits to be told does not look for a late answer.
        if !self.end.signaled()
            && let Some(c) = self.control.upgrade()
            && !c.watched.swap(true, Ordering::AcqRel)
        {
            c.watcher.wake_all();
        }
    }
}

/// What a command holds until the device answers it.
pub(crate) struct Pending {
    pub(crate) slot: usize,
    /// The backing entries it carries.
    pub(crate) backing: Option<DmaCoherent<u8>>,
    pub(crate) keep: Option<Arc<dyn Any + Send + Sync>>,
    /// Finished when it is answered, or failed: by an error answer, by the
    /// deadline (what the command holds stays the device's), or by being
    /// dropped with the queue.
    pub(crate) fence: Option<Completer>,
    /// When it was sent.
    pub(crate) sent: u64,
    /// The answer was an error.
    pub(crate) refused: bool,
}

/// Takes the fences out of `pending` that are past their deadline at `now`:
/// sent that long ago, and nothing answered since `answered` either (a queue
/// that moves is only slow).
pub(crate) fn overdue(pending: &mut [Option<Pending>], answered: u64, now: u64) -> Vec<Completer> {
    if now.saturating_sub(answered) < DEADLINE_NS {
        return Vec::new();
    }
    pending
        .iter_mut()
        .flatten()
        .filter(|p| now.saturating_sub(p.sent) >= DEADLINE_NS)
        .filter_map(|p| p.fence.take())
        .collect()
}

struct Ring {
    vq: Virtqueue,
    slots: DmaCoherent<u8>,
    free: Vec<usize>,
    /// By the head descriptor of its chain.
    pending: Vec<Option<Pending>>,
    /// Answers that were errors.
    errors: u32,
    /// The last fence number given: numbers are given in the order the
    /// commands are queued, as the host retires a ring's fences by number
    /// (a fence queued after a higher one would never be reported).
    fence_seq: u64,
    /// When the device last answered anything.
    answered: u64,
}

impl Ring {
    /// Takes the answered commands out, for the caller to drop once it has
    /// let go of the lock.
    fn collect(&mut self, done: &mut Vec<Pending>) {
        while let Ok(Some(used)) = self.vq.pop() {
            self.answered = sched::now_ns();
            let Some(mut p) = self
                .pending
                .get_mut(usize::from(used.head))
                .and_then(Option::take)
            else {
                continue;
            };
            let kind = self.slots.read_at::<u32>(p.slot * SLOT + ANSWER_AT);
            // An answer with its own buffer left the slot's as it was: 0.
            if kind >= 0x1200 {
                p.refused = true;
                if self.errors < 8 {
                    let sent = self.slots.read_at::<u32>(p.slot * SLOT);
                    bus::manager().log(format_args!(
                        "vtgpu: command {sent:#x} failed with {kind:#x}"
                    ));
                }
                self.errors = self.errors.saturating_add(1);
            }
            self.free.push(p.slot);
            done.push(p);
        }
    }
}

/// The control queue.
pub(crate) struct Control {
    tag: DmaTag,
    ring: SpinLock<Ring>,
    /// Where those waiting for a fence sleep; woken when answers are
    /// collected.
    answers: sched::WaitQueue,
    /// The device is stopped: nothing more is queued. Set with the ring
    /// locked.
    closed: AtomicBool,
    /// Someone waits to be told of a fence: the watcher looks for them.
    watched: AtomicBool,
    /// Where the watcher sleeps.
    watcher: sched::WaitQueue,
    /// Answers given up on, which the device may yet write: they go with
    /// this, once the binding's device has stopped (docs/drivers/model.md §8.4).
    late: SpinLock<Vec<DmaCoherent<u8>>>,
    /// What commands that could not be queued held: the device was not told
    /// to let go of it. Until [`Control::shut`] says that it has.
    unsent: SpinLock<Vec<Arc<dyn Any + Send + Sync>>>,
    /// The device has let go of everything. Set with `unsent` locked.
    let_go: AtomicBool,
}

impl core::fmt::Debug for Control {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Control")
    }
}

impl Control {
    pub(crate) fn new(tag: DmaTag, vq: Virtqueue) -> Option<Self> {
        // A command takes up to three descriptors: request, entries, answer.
        let size = usize::from(vq.ring().size());
        let n = size / 3;
        if n == 0 {
            return None;
        }
        vq.set_interrupts(false);
        let slots = tag.coherent::<u8>(n * SLOT).ok()?;
        Some(Self {
            tag,
            answers: sched::WaitQueue::new(),
            closed: AtomicBool::new(false),
            watched: AtomicBool::new(false),
            watcher: sched::WaitQueue::new(),
            late: SpinLock::new(Vec::new()),
            unsent: SpinLock::new(Vec::new()),
            let_go: AtomicBool::new(false),
            ring: SpinLock::new(Ring {
                vq,
                slots,
                free: (0..n).collect(),
                pending: (0..size).map(|_| None).collect(),
                errors: 0,
                fence_seq: 0,
                answered: 0,
            }),
        })
    }

    /// Queues `cmd` with its entries; the answer goes to `answer`, or to the
    /// command's slot. The head of its chain.
    fn submit(
        &self,
        cmd: Command,
        backing: &[u8],
        mut keep: Option<Arc<dyn Any + Send + Sync>>,
        answer: Option<&DmaCoherent<u8>>,
        mut fence: Option<Completer>,
        tries: u32,
    ) -> Option<u16> {
        let mut request = cmd.encode();
        let mut backing = if backing.is_empty() {
            None
        } else {
            let b = self.tag.coherent::<u8>(backing.len()).ok()?;
            b.copy_from_slice(0, backing);
            Some(b)
        };
        for _ in 0..tries {
            let mut done = Vec::new();
            let head = {
                let mut r = self.ring.lock();
                if self.closed.load(Ordering::Acquire) {
                    drop(r);
                    self.not_sent(keep);
                    return None;
                }
                r.collect(&mut done);
                r.free.pop().and_then(|slot| {
                    let at = slot * SLOT;
                    if fence.is_some() {
                        r.fence_seq += 1;
                        request[8..16].copy_from_slice(&r.fence_seq.to_le_bytes());
                    }
                    r.slots.copy_from_slice(at, &request);
                    r.slots.write_at::<u32>(at + ANSWER_AT, 0);
                    let base = r.slots.bus_addr() + u64::try_from(at).ok()?;
                    let mut out = [(base, u32::try_from(request.len()).ok()?), (0, 0)];
                    let mut n = 1;
                    if let Some(b) = &backing {
                        out[1] = (b.bus_addr(), u32::try_from(b.len()).ok()?);
                        n = 2;
                    }
                    let inp = answer.map_or(
                        (base + ANSWER_AT as u64, u32::try_from(proto::HEADER).ok()?),
                        |a| (a.bus_addr(), u32::try_from(a.len()).unwrap_or(0)),
                    );
                    let Ok(head) = r.vq.push(&out[..n], &[inp]) else {
                        r.free.push(slot);
                        return None;
                    };
                    if let Some(p) = r.pending.get_mut(usize::from(head)) {
                        *p = Some(Pending {
                            slot,
                            backing: backing.take(),
                            keep: keep.take(),
                            fence: fence.take(),
                            sent: sched::now_ns(),
                            refused: false,
                        });
                    }
                    r.vq.kick();
                    Some(head)
                })
            };
            // Freeing memory is not for a spin lock's holder.
            self.finish(done);
            if head.is_some() {
                return head;
            }
            bus::manager().delay_us(STEP_US);
        }
        self.not_sent(keep);
        None
    }

    /// A command that held `keep` was not queued.
    fn not_sent(&self, keep: Option<Arc<dyn Any + Send + Sync>>) {
        let Some(keep) = keep else {
            return;
        };
        let mut unsent = self.unsent.lock();
        if self.let_go.load(Ordering::Acquire) {
            // Dropped outside the lock.
            drop(unsent);
        } else {
            // One tried again and again is held once.
            if !unsent.iter().any(|k| Arc::ptr_eq(k, &keep)) {
                unsent.push(keep);
            }
        }
    }

    /// Sends `cmd` and waits for its answer, `len` bytes or fewer: for the
    /// few questions asked at attach.
    pub(crate) fn ask(&self, cmd: Command) -> Option<Vec<u8>> {
        self.ask_len(cmd, &[], cmd.answer_len())
    }

    /// As [`Control::ask`], for a command with `payload` after it and an
    /// answer of `len` bytes.
    pub(crate) fn ask_len(&self, cmd: Command, payload: &[u8], len: usize) -> Option<Vec<u8>> {
        let answer = self.tag.coherent::<u8>(len).ok()?;
        answer.write_at::<u32>(0, 0);
        let head = self.submit(cmd, payload, None, Some(&answer), None, TRIES)?;
        for _ in 0..TRIES {
            let mut done = Vec::new();
            let waiting = {
                let mut r = self.ring.lock();
                r.collect(&mut done);
                r.pending
                    .get(usize::from(head))
                    .is_some_and(Option::is_some)
            };
            // Other commands' answers may have come with it: their fences
            // are finished here, or no one would.
            self.finish(done);
            if !waiting {
                // Taken out by `shut`, not answered.
                if self.closed.load(Ordering::Acquire) {
                    return None;
                }
                let mut out = alloc::vec![0; answer.len()];
                answer.copy_to_slice(0, &mut out);
                return Some(out);
            }
            bus::manager().delay_us(STEP_US);
        }
        // The device may still write the answer: its memory stays its, until
        // it is reset.
        self.late.lock().push(answer);
        None
    }
}

impl Control {
    /// The device's address of each page of `gem`, and what keeps them
    /// valid: the buffer, and behind a translating unit the mapping made
    /// for it.
    pub(crate) fn backing(
        &self,
        gem: &Arc<drm::gem::Gem>,
    ) -> Option<(Vec<u64>, Arc<dyn Any + Send + Sync>)> {
        let pages_held = gem.held_pages();
        let Some(domain) = self.tag.domain() else {
            return Some((gem.phys_pages().ok()?, pages_held));
        };
        let frames = gem.frames().ok()?;
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for f in &frames {
            let pa = f.addr().get();
            match runs.last_mut() {
                Some((start, len)) if *start + *len == pa => *len += 4096,
                _ => runs.push((pa, 4096)),
            }
        }
        // The pages, not the buffer: a buffer may carry the thing that holds
        // this.
        let lent = Lent::new(domain, &runs, false, self.tag.constraints(), pages_held).ok()?;
        let pages = (0..frames.len() as u64)
            .map(|i| lent.addr() + i * 4096)
            .collect();
        Some((pages, Arc::new(lent)))
    }

    /// Memory for `n` pixels, zeroed, that the device may read.
    pub(crate) fn pixels(&self, n: usize) -> Option<DmaCoherent<u32>> {
        self.tag.coherent::<u32>(n).ok()
    }

    /// For a panic: copies and shows `rect` of `resource` if nothing holds
    /// the ring, without waiting for the device or freeing anything.
    pub(crate) fn try_copy(&self, resource: u32, rect: proto::Rect) {
        let Some(mut r) = self.ring.try_lock() else {
            return;
        };
        for cmd in [
            Command::TransferToHost {
                resource,
                rect,
                offset: 0,
            },
            Command::Flush { resource, rect },
        ] {
            let request = cmd.encode();
            let Some(slot) = r.free.pop() else {
                return;
            };
            let at = slot * SLOT;
            r.slots.copy_from_slice(at, &request);
            r.slots.write_at::<u32>(at + ANSWER_AT, 0);
            let base = r.slots.bus_addr() + at as u64;
            let (Ok(len), Ok(alen)) = (u32::try_from(request.len()), u32::try_from(proto::HEADER))
            else {
                return;
            };
            if let Ok(head) =
                r.vq.push(&[(base, len)], &[(base + ANSWER_AT as u64, alen)])
            {
                if let Some(p) = r.pending.get_mut(usize::from(head)) {
                    *p = Some(Pending {
                        slot,
                        backing: None,
                        keep: None,
                        fence: None,
                        sent: 0,
                        refused: false,
                    });
                }
                r.vq.kick();
            } else {
                r.free.push(slot);
                return;
            }
        }
    }
}

impl Control {
    /// Sends `cmd` with `payload` after it, answered when its work is done:
    /// the fence it gives finishes then. The caller may be made to wait for
    /// room in the queue, as long as the work in it takes.
    pub(crate) fn send_fenced(
        self: &Arc<Self>,
        cmd: Command,
        payload: &[u8],
        keep: Option<Arc<dyn Any + Send + Sync>>,
    ) -> Option<Arc<Answer>> {
        let (completer, end) = completion();
        self.submit(cmd, payload, keep, None, Some(completer), WAIT_TRIES)?;
        Some(Arc::new(Answer {
            end,
            control: Arc::downgrade(self),
        }))
    }

    /// Sends `cmd` with `payload` and waits as long as the device takes to
    /// answer: the error of its answer is `false`.
    pub(crate) fn run(&self, cmd: Command, payload: &[u8]) -> bool {
        self.code(cmd, payload).is_some_and(|c| c < 0x1200)
    }

    /// As [`Control::run`], with the answer's type (`None` if there was
    /// none).
    pub(crate) fn code(&self, cmd: Command, payload: &[u8]) -> Option<u32> {
        self.ask_len(cmd, payload, proto::HEADER)
            .map(|a| proto::answer_type(&a))
    }

    /// Collects the answers there are, finishing their fences, and fails
    /// those past their deadline: what the queue's interrupt does, and what
    /// waiting for a fence does.
    pub(crate) fn poll(&self) {
        let mut done = Vec::new();
        let mut late = Vec::new();
        if let Some(mut r) = self.ring.try_lock() {
            r.collect(&mut done);
            let answered = r.answered;
            late = overdue(&mut r.pending, answered, sched::now_ns());
        }
        self.finish(done);
        if !late.is_empty() {
            bus::manager().log(format_args!(
                "vtgpu: no answer for {} s; {} fences fail",
                DEADLINE_NS / 1_000_000_000,
                late.len()
            ));
            for f in late {
                f.fail(Errno::ETIMEDOUT);
            }
            self.answers.wake_all();
        }
    }

    /// Starts the thread that looks after fences whose waiters only wait to
    /// be told: a lost interrupt or a dead device would leave them asleep.
    pub(crate) fn watch(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let spawned = sched::spawn("vtgpu-fence", sched::Priority::KERNEL, move |s| {
            loop {
                let watched = me.watched.load(Ordering::Acquire);
                let _ = bus::manager().wait_timeout(
                    s,
                    &me.watcher,
                    &mut || {
                        me.closed.load(Ordering::Acquire)
                            || (!watched && me.watched.load(Ordering::Acquire))
                    },
                    if watched { WATCH_NS } else { IDLE_NS },
                );
                if me.closed.load(Ordering::Acquire) {
                    return;
                }
                // Cleared before the look: a fence that comes after it sets
                // it again.
                me.watched.store(false, Ordering::Release);
                me.poll();
                if me.has_fences() {
                    me.watched.store(true, Ordering::Release);
                }
            }
        });
        if spawned.is_err() {
            bus::manager().log(format_args!("vtgpu: the fence thread did not start"));
        }
    }

    /// Whether a command's fence is still to be finished.
    fn has_fences(&self) -> bool {
        self.ring
            .lock()
            .pending
            .iter()
            .flatten()
            .any(|p| p.fence.is_some())
    }

    /// Nothing more is queued, and the fences of what the device has not
    /// answered fail. If it has been reset (`stopped`), what it held is given
    /// back; otherwise that stays here, as the device may still use it.
    pub(crate) fn shut(&self, stopped: bool) {
        let (left, fences): (Vec<Pending>, Vec<Completer>) = {
            let mut r = self.ring.lock();
            self.closed.store(true, Ordering::Release);
            if stopped {
                (
                    r.pending.iter_mut().filter_map(Option::take).collect(),
                    Vec::new(),
                )
            } else {
                let fences = r.pending.iter_mut().flatten();
                (Vec::new(), fences.filter_map(|p| p.fence.take()).collect())
            }
        };
        let unsent = {
            let mut u = self.unsent.lock();
            if stopped {
                self.let_go.store(true, Ordering::Release);
                core::mem::take(&mut *u)
            } else {
                Vec::new()
            }
        };
        // Dropped outside the locks: a buffer let go of sends commands.
        drop((left, fences, unsent));
        self.answers.wake_all();
        self.watcher.wake_all();
    }

    /// Finishes the fences of answered commands, wakes whoever sleeps for
    /// them, and lets go of what the commands held.
    fn finish(&self, done: Vec<Pending>) {
        if done.is_empty() {
            return;
        }
        for p in done {
            if let Some(f) = p.fence {
                if p.refused {
                    f.fail(Errno::EIO);
                } else {
                    f.complete();
                }
            }
            drop((p.backing, p.keep));
        }
        self.answers.wake_all();
    }

    /// Lets the device interrupt for the answers it puts back.
    pub(crate) fn enable_interrupts(&self) {
        self.ring.lock().vq.set_interrupts(true);
    }
}

impl Host for Control {
    fn send(
        &self,
        cmd: Command,
        backing: Vec<u8>,
        keep: Option<Arc<dyn Any + Send + Sync>>,
    ) -> bool {
        let ok = self
            .submit(cmd, &backing, keep, None, None, TRIES)
            .is_some();
        if !ok && !self.closed.load(Ordering::Acquire) {
            bus::manager().log(format_args!("vtgpu: the device is not answering"));
        }
        ok
    }
}
