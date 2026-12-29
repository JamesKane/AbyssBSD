// SPDX-License-Identifier: BSD-2-Clause
//! Writing back an object with many dirty pages: no allocation may grow
//! with how many there are (the kernel heap needs contiguous pages for a
//! large one, which short memory does not have).

extern crate std;

use crate::object::WINDOW;
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use allocwatch::{Watched, refusing_past, watch};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::{Held, IoBuf, Object, PageIndex, PageOps, Pager, PagerError, reserv};
use crate::Pfn;

#[global_allocator]
static ALLOCATOR: Watched = Watched;

/// Page frames with no memory behind them: only their numbers. With
/// `fixed`, each says it has a place, so write-back lends it uncopied
/// (nothing here reads through the pointer).
struct Frames {
    next: AtomicU64,
    fixed: bool,
    /// Pages whose mappings were removed.
    unmapped: AtomicUsize,
    /// Run once, as mappings are first removed.
    during_unmap: Mutex<Option<During>>,
    /// The first byte of each frame, where a test looks at them.
    first_bytes: Option<Mutex<BTreeMap<u64, u8>>>,
}

impl Frames {
    fn leak(fixed: bool) -> &'static Self {
        Box::leak(Box::new(Self {
            next: AtomicU64::new(1),
            fixed,
            unmapped: AtomicUsize::new(0),
            during_unmap: Mutex::default(),
            first_bytes: None,
        }))
    }

    /// Frames that keep their first byte, and have no fixed place.
    fn leak_with_bytes() -> &'static Self {
        Box::leak(Box::new(Self {
            next: AtomicU64::new(1),
            fixed: false,
            unmapped: AtomicUsize::new(0),
            during_unmap: Mutex::default(),
            first_bytes: Some(Mutex::default()),
        }))
    }

    fn take(&self) -> Option<Pfn> {
        Some(Pfn(self.next.fetch_add(1, Ordering::Relaxed)))
    }
}

// SAFETY: with `fixed` set, `page_ptr` returns an address that is not
// a page's: the tests that set it only count and compare what is lent,
// and none reads or writes through it.
unsafe impl PageOps for Frames {
    fn unmap(&self, _s: &sched::Sleepable, cut: &[crate::object::Evicted]) {
        self.unmapped.fetch_add(cut.len(), Ordering::Relaxed);
        let during = self.during_unmap.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
    }

    fn alloc_zeroed(&self) -> Option<Pfn> {
        self.take()
    }

    fn alloc_copy(&self, _from: Pfn) -> Option<Pfn> {
        self.take()
    }

    fn alloc_filled(&self, _fill: &mut dyn FnMut(&mut [u8])) -> Option<Pfn> {
        self.take()
    }

    fn free(&self, _pfn: Pfn) {}

    fn access(&self, pfn: Pfn, f: &mut dyn FnMut(crate::object::PageBytes<'_>)) {
        let mut page = [0; 4096];
        if let Some(bytes) = &self.first_bytes {
            let mut bytes = bytes.lock().unwrap();
            let first = bytes.entry(pfn.0).or_default();
            page[0] = *first;
            f(crate::object::PageBytes::over(&mut page));
            *first = page[0];
        } else {
            f(crate::object::PageBytes::over(&mut page));
        }
    }

    fn page_ptr(&self, _pfn: Pfn) -> Option<core::ptr::NonNull<u8>> {
        self.fixed.then(core::ptr::NonNull::dangling)
    }
}

/// What a [`Recorder`] was asked to write.
#[derive(Default)]
struct Written {
    /// How often each page was written.
    times: BTreeMap<PageIndex, u32>,
    /// Each transfer's first page and length.
    runs: BTreeMap<PageIndex, usize>,
    /// Their first pages, in the order they went (a list: no large
    /// request of the pager's own).
    order: std::collections::LinkedList<PageIndex>,
}

impl Written {
    fn note(&mut self, first: PageIndex, pages: usize) {
        for i in (first..).take(pages) {
            *self.times.entry(i).or_default() += 1;
        }
        self.runs.insert(first, pages);
        self.order.push_back(first);
    }
}

/// A pager that writes nowhere and remembers what it was asked.
struct Recorder {
    max_run: PageIndex,
    block: PageIndex,
    /// A transfer holding this page fails.
    bad: Option<PageIndex>,
    written: Mutex<Written>,
    /// Run once, during the first transfer.
    during: Mutex<Option<During>>,
}

type During = Box<dyn FnOnce() + Send>;

impl Recorder {
    fn new(max_run: PageIndex, block: PageIndex, bad: Option<PageIndex>) -> Arc<Self> {
        Arc::new(Self {
            max_run,
            block,
            bad,
            written: Mutex::default(),
            during: Mutex::default(),
        })
    }

    fn put(&self, first: PageIndex, pages: usize) -> Result<(), PagerError> {
        let during = self.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
        if self
            .bad
            .is_some_and(|b| (first..first + pages as u64).contains(&b))
        {
            return Err(PagerError);
        }
        self.written.lock().unwrap().note(first, pages);
        Ok(())
    }
}

impl Pager for Recorder {
    fn size(&self) -> PageIndex {
        1 << 30
    }

    fn fill(&self, _index: PageIndex, _page: &mut [u8]) -> Result<(), PagerError> {
        Ok(())
    }

    fn max_run(&self) -> PageIndex {
        self.max_run
    }

    fn block_pages(&self) -> PageIndex {
        self.block
    }

    fn writes_back(&self) -> bool {
        true
    }

    fn write_back(&self, index: PageIndex, _page: &[u8]) -> Result<(), PagerError> {
        self.put(index, 1)
    }

    fn write_back_run(&self, index: PageIndex, buf: &[u8]) -> Result<(), PagerError> {
        self.put(index, buf.len() / 4096)
    }

    fn start_write_back_run(
        &self,
        index: PageIndex,
        buf: IoBuf,
        _object: Weak<Object>,
    ) -> Result<(), IoBuf> {
        match self.put(index, buf.len() / 4096) {
            Ok(()) => Ok(()),
            Err(PagerError) => Err(buf),
        }
    }
}

const MANY: PageIndex = 100_000;

/// An object of `pager`'s with pages `first..first + n` dirty.
fn dirty(
    frames: &'static Frames,
    pager: &Arc<Recorder>,
    first: PageIndex,
    n: PageIndex,
) -> Arc<Object> {
    let o = Object::with_pager(frames, Arc::clone(pager) as Arc<dyn Pager>);
    for i in first..first + n {
        o.page_for_overwrite(i).unwrap();
        o.mark_dirty(i);
    }
    assert_eq!(o.dirty_pages() as u64, n);
    o
}

fn sleeper() -> sched::Sleepable {
    // SAFETY: a host test thread may sleep.
    unsafe { sched::Sleepable::assume() }
}

/// Most a write-back of many pages may ask for at once. A list of all of
/// them would be 1.6 MB.
const MOST: usize = 64 * 1024;

#[test]
fn sync_of_many_pages_makes_no_large_request() {
    let pager = Recorder::new(8, 1, Some(70_001));
    let o = dirty(Frames::leak(false), &pager, 0, MANY);
    // A shared mapping writes every thousandth page: written, and dirty
    // still.
    for i in (0..MANY).step_by(1000) {
        o.mark_mapped_writable(i);
    }
    let mut result = Ok(());
    let largest = watch(|| result = o.sync(0, u64::MAX));
    assert_eq!(result, Err(PagerError));
    assert!(largest <= MOST, "asked for {largest} bytes");
    let w = pager.written.lock().unwrap();
    // Every page once, but the failed transfer's, which are dirty again.
    let failed = 70_000..70_008;
    for i in 0..MANY {
        let want = u32::from(!failed.contains(&i));
        assert_eq!(w.times.get(&i).copied().unwrap_or(0), want, "page {i}");
        assert_eq!(
            o.is_dirty(i),
            failed.contains(&i) || i % 1000 == 0,
            "page {i}"
        );
    }
}

#[test]
fn start_sync_of_many_pages_makes_no_large_request() {
    let pager = Recorder::new(256, 1, None);
    let o = dirty(Frames::leak(true), &pager, 0, MANY);
    let largest = watch(|| o.start_sync(0, u64::MAX));
    assert!(largest <= MOST, "asked for {largest} bytes");
    assert_eq!(o.dirty_pages(), 0);
    let w = pager.written.lock().unwrap();
    assert_eq!(w.times.len() as u64, MANY);
    assert!(w.times.values().all(|&n| n == 1));
}

/// A caller that waits for the disk is asked before every piece, with the
/// pieces before it started and no more, and its pages not held.
#[test]
fn a_paced_start_asks_before_each_piece() {
    let pager = Recorder::new(256, 1, None);
    let o = dirty(Frames::leak(true), &pager, 0, 1000);
    let mut left = std::vec::Vec::new();
    o.start_sync_paced(0, u64::MAX, &mut |_| left.push(o.dirty_pages()));
    assert_eq!(left, [1000, 744, 488, 232]);
    assert_eq!(o.dirty_pages(), 0);
    o.start_sync_paced(0, u64::MAX, &mut |_| panic!("nothing is dirty"));
}

/// A long dirty run goes in whole transfers, each ending where a block
/// does, wherever the run begins; a cluster of the largest size that
/// begins on a block goes whole.
#[test]
fn pieces_end_on_blocks() {
    for (first, n) in [(0, 1024), (8, 256), (8, 1024), (3, 1000)] {
        let pager = Recorder::new(256, 8, None);
        let o = dirty(Frames::leak(true), &pager, first, n);
        o.start_sync(0, u64::MAX);
        let w = pager.written.lock().unwrap();
        let mut at = first;
        for (&start, &len) in &w.runs {
            assert_eq!(start, at, "from {first}: {:?}", w.runs);
            at += len as u64;
            assert!(at == first + n || at % 8 == 0, "from {first}: {:?}", w.runs);
            assert!(len <= 256);
        }
        assert_eq!(at, first + n);
        assert!(
            w.runs.len() as u64 <= n.div_ceil(256) + 1,
            "from {first}: {:?}",
            w.runs
        );
        if first % 8 == 0 && n == 256 {
            assert_eq!(w.runs.len(), 1);
        }
    }
}

/// With no memory for the copy of a run, its pages go one at a time.
#[test]
fn sync_without_room_for_a_copy_writes_page_by_page() {
    let pager = Recorder::new(256, 1, None);
    let o = dirty(Frames::leak(false), &pager, 0, 1024);
    let mut result = Err(PagerError);
    refusing_past(MOST, || result = o.sync(0, u64::MAX));
    assert_eq!(result, Ok(()));
    assert_eq!(o.dirty_pages(), 0);
    let w = pager.written.lock().unwrap();
    assert_eq!(w.times.len(), 1024);
    assert!(w.times.values().all(|&n| n == 1));
}

/// Cutting an object something else holds gives back the pages past the
/// cut, however many, a batch at a time.
#[test]
fn truncating_a_held_object_makes_no_large_request() {
    let pager = Recorder::new(256, 1, None);
    let frames = Frames::leak(false);
    let o = dirty(frames, &pager, 0, MANY);
    let held = Arc::clone(&o);
    let largest = watch(|| o.truncate(&sleeper(), 100));
    assert!(largest <= MOST, "asked for {largest} bytes");
    assert_eq!(held.resident(), 100);
    assert_eq!(held.dirty_pages(), 100);
}

/// A write-back that arrives while a `sync` walks the object, as the
/// pager's own does when it is out of space, leaves what the walk has yet
/// to reach to it: two taking turns would have their blocks allocated in
/// turns. It does not wait, and what lies outside the walk goes.
#[test]
fn a_second_writer_back_leaves_a_walk_its_pages() {
    let pager = Recorder::new(256, 1, None);
    let o = dirty(Frames::leak(true), &pager, 0, 1024);
    let nested = Arc::clone(&o);
    *pager.during.lock().unwrap() = Some(Box::new(move || {
        // Appended since the walk began: not its to write.
        nested.page_for_overwrite(5000).unwrap();
        nested.mark_dirty(5000);
        nested.sync(0, u64::MAX).unwrap();
        nested.start_sync(0, u64::MAX);
    }));
    o.sync(0, u64::MAX).unwrap();
    assert!(
        pager
            .written
            .lock()
            .unwrap()
            .order
            .iter()
            .eq(&[5000, 0, 256, 512, 768])
    );
    assert_eq!(o.dirty_pages(), 0);
    // The walk is over: its range is anyone's again.
    o.mark_dirty(900);
    o.start_sync(0, u64::MAX);
    assert_eq!(pager.written.lock().unwrap().times[&900], 2);
}

/// The same from another thread, with the walk held in its first transfer.
#[test]
fn another_thread_leaves_a_walk_its_pages() {
    let pager = Recorder::new(256, 1, None);
    let o = dirty(Frames::leak(true), &pager, 0, 1024);
    let (inside, entered) = std::sync::mpsc::channel();
    let (go, held) = std::sync::mpsc::channel::<()>();
    *pager.during.lock().unwrap() = Some(Box::new(move || {
        inside.send(()).unwrap();
        held.recv().unwrap();
    }));
    let walker = Arc::clone(&o);
    let walk = std::thread::spawn(move || walker.sync(0, u64::MAX));
    entered.recv().unwrap();
    o.sync(0, u64::MAX).unwrap();
    o.start_sync(0, u64::MAX);
    assert!(pager.written.lock().unwrap().order.is_empty());
    go.send(()).unwrap();
    walk.join().unwrap().unwrap();
    assert!(
        pager
            .written
            .lock()
            .unwrap()
            .order
            .iter()
            .eq(&[0, 256, 512, 768])
    );
}

/// A walk is under way until its last transfer is done, though its claim
/// has no page left to take: what `fsync` waits for after a `sync` passed
/// over the pages of the walk it overlapped.
#[test]
fn a_walk_is_under_way_until_its_writes_are_done() {
    let pager = Recorder::new(256, 1, None);
    let o = dirty(Frames::leak(true), &pager, 0, 256);
    let (inside, entered) = std::sync::mpsc::channel();
    let (go, held) = std::sync::mpsc::channel::<()>();
    *pager.during.lock().unwrap() = Some(Box::new(move || {
        inside.send(()).unwrap();
        held.recv().unwrap();
    }));
    let walker = Arc::clone(&o);
    let walk = std::thread::spawn(move || walker.sync(0, u64::MAX));
    entered.recv().unwrap();
    // Every page is taken, and the walk is still under way.
    assert_eq!(o.dirty_pages(), 0);
    assert!(o.walking_before(1));
    assert!(!o.walking_before(0));
    go.send(()).unwrap();
    walk.join().unwrap().unwrap();
    assert!(!o.walking_before(1));
}

/// A pager that keeps what was written last, and holds its first write, or its first start of
/// one, until told to go on. It refuses to start any.
#[derive(Default)]
struct Disk {
    bytes: Mutex<std::collections::BTreeMap<PageIndex, u8>>,
    during: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Disk {
    fn wait(&self) {
        let during = self.during.lock().unwrap().take();
        if let Some(during) = during {
            during();
        }
    }

    /// Has the first transfer wait: the ends that tell of it and let it go.
    fn hold(&self) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (inside, entered) = std::sync::mpsc::channel();
        let (go, held) = std::sync::mpsc::channel::<()>();
        *self.during.lock().unwrap() = Some(Box::new(move || {
            inside.send(()).unwrap();
            held.recv().unwrap();
        }));
        (entered, go)
    }
}

impl Pager for Disk {
    fn size(&self) -> PageIndex {
        1 << 30
    }

    fn fill(&self, _index: PageIndex, _page: &mut [u8]) -> Result<(), PagerError> {
        Ok(())
    }

    fn writes_back(&self) -> bool {
        true
    }

    fn write_back(&self, index: PageIndex, page: &[u8]) -> Result<(), PagerError> {
        self.wait();
        self.bytes.lock().unwrap().insert(index, page[0]);
        Ok(())
    }

    fn start_write_back_run(
        &self,
        _index: PageIndex,
        buf: IoBuf,
        _object: Weak<Object>,
    ) -> Result<(), IoBuf> {
        self.wait();
        Err(buf)
    }
}

/// Stores `byte` in page `index`, as a write does.
fn store(o: &Object, frames: &'static Frames, index: PageIndex, byte: u8) {
    let pfn = o.page_for_overwrite(index).unwrap();
    frames.access(pfn, &mut |p| p.sub(0, 1).write(&[byte]));
    o.mark_dirty(index);
}

/// A page written again while a walk writes its older copy out: the copy never lands on the
/// newer bytes, and an `fsync` returns with those on the disk.
#[test]
fn an_older_copy_does_not_overtake_a_page_written_again() {
    for waits in [false, true] {
        let pager = Arc::new(Disk::default());
        let frames = Frames::leak_with_bytes();
        let o = Object::with_pager(frames, Arc::clone(&pager) as Arc<dyn Pager>);
        store(&o, frames, 7, 1);
        let (entered, go) = pager.hold();
        let walker = Arc::clone(&o);
        let walk = std::thread::spawn(move || walker.sync(0, u64::MAX));
        entered.recv().unwrap();
        // The walk has its copy; the page is written again.
        store(&o, frames, 7, 2);
        if waits {
            let other = Arc::clone(&o);
            let fsync = std::thread::spawn(move || other.sync_waiting(&sleeper(), 0, u64::MAX));
            go.send(()).unwrap();
            fsync.join().unwrap().unwrap();
        } else {
            o.start_sync(0, u64::MAX);
            assert!(o.is_dirty(7));
            // Left to the walk, which this does not wait for.
            o.sync(0, u64::MAX).unwrap();
            assert!(pager.bytes.lock().unwrap().is_empty());
            go.send(()).unwrap();
        }
        walk.join().unwrap().unwrap();
        assert_eq!(pager.bytes.lock().unwrap()[&7], 2);
        assert_eq!(o.dirty_pages(), 0);
    }
}

/// A page is clean while the start of its write is tried. A `sync` meanwhile does not take it
/// for written: refused, the page is this one's to write.
#[test]
fn a_sync_waits_for_a_start_that_may_be_refused() {
    let pager = Arc::new(Disk::default());
    let frames = Frames::leak_with_bytes();
    let o = Object::with_pager(frames, Arc::clone(&pager) as Arc<dyn Pager>);
    store(&o, frames, 7, 1);
    let (entered, go) = pager.hold();
    let starter = Arc::clone(&o);
    let start = std::thread::spawn(move || starter.start_sync(0, u64::MAX));
    entered.recv().unwrap();
    assert_eq!(o.dirty_pages(), 0);
    let other = Arc::clone(&o);
    let sync = std::thread::spawn(move || other.sync(0, u64::MAX));
    // Time for it to return early, if it would.
    std::thread::sleep(std::time::Duration::from_millis(20));
    go.send(()).unwrap();
    start.join().unwrap();
    sync.join().unwrap().unwrap();
    assert_eq!(pager.bytes.lock().unwrap().get(&7), Some(&1));
    assert_eq!(o.dirty_pages(), 0);
}

/// The clean pages of a file that a map entry holds can be taken out for
/// the page daemon; written ones, and a file nothing maps, cannot.
#[test]
fn clean_pages_of_a_mapped_file_can_be_taken() {
    let pager = Recorder::new(8, 1, None);
    let o = dirty(Frames::leak(false), &pager, 0, 8);
    // Four are written back, four stay dirty.
    o.sync(0, 4).unwrap();
    assert_eq!(o.dirty_pages(), 4);
    let mine = |out: &[super::Evicted]| {
        out.iter()
            .filter(|e| Arc::ptr_eq(&e.object, &o))
            .map(|e| e.index)
            .collect::<std::vec::Vec<_>>()
    };
    // The page daemon's own reference, as `take_mapped_clean`'s upgrade.
    let daemon = Arc::clone(&o);
    // Nothing maps it: not its case.
    let mut out = std::vec::Vec::new();
    daemon.take_clean_mapped(64, &mut out, super::Pick::Take);
    assert!(mine(&out).is_empty());
    // A map entry holds it too.
    let entry = super::Held::new(Arc::clone(&o));
    let mut out = std::vec::Vec::new();
    daemon.take_clean_mapped(2, &mut out, super::Pick::Take);
    assert_eq!(mine(&out), [0, 1]);
    // The next pass goes on from there, and never takes a written page.
    let mut more = std::vec::Vec::new();
    daemon.take_clean_mapped(64, &mut more, super::Pick::Take);
    assert_eq!(mine(&more), [2, 3]);
    assert_eq!(o.dirty_pages(), 4);
    assert!(o.resident_page(0).is_none() && o.resident_page(5).is_some());
    // A transfer under way keeps its pages.
    o.sync(4, 8).unwrap();
    let io = o.io();
    let mut none = std::vec::Vec::new();
    daemon.take_clean_mapped(64, &mut none, super::Pick::Take);
    assert!(none.is_empty());
    drop(io);
    drop(entry);
}

type Slots = BTreeMap<u64, std::boxed::Box<[u8; 4096]>>;

/// Frames that keep their bytes, and a swap space in memory, for pages that
/// leave an anonymous object and come back.
struct Memory {
    pages: Mutex<BTreeMap<u64, std::boxed::Box<[u8; 4096]>>>,
    next: AtomicU64,
    swap: Mutex<(Slots, u64)>,
    /// Each run read back: its first slot and pages.
    reads: Mutex<std::vec::Vec<(u64, usize)>>,
    reserved: Mutex<std::collections::BTreeSet<u64>>,
    /// Hands out blocks for reservations.
    blocks: std::sync::atomic::AtomicBool,
    least: AtomicU64,
    table: std::sync::OnceLock<reserv::Table>,
    spare: Mutex<std::vec::Vec<u64>>,
    /// Blocks handed out and neither split nor released.
    whole: Mutex<std::collections::BTreeSet<u64>>,
}

impl Memory {
    fn leak() -> &'static Self {
        Box::leak(Box::new(Self {
            pages: Mutex::default(),
            next: AtomicU64::new(1),
            swap: Mutex::default(),
            reads: Mutex::default(),
            reserved: Mutex::default(),
            blocks: std::sync::atomic::AtomicBool::new(false),
            least: AtomicU64::new(reserv::PAGES),
            table: std::sync::OnceLock::new(),
            spare: Mutex::default(),
            whole: Mutex::default(),
        }))
    }

    /// Unused reserved frames.
    fn reserved(&self) -> usize {
        self.reserved.lock().unwrap().len()
    }

    fn make(&self, f: impl FnOnce(&mut [u8; 4096])) -> Option<Pfn> {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let mut page = std::boxed::Box::new([0u8; 4096]);
        f(&mut page);
        self.pages.lock().unwrap().insert(n, page);
        Some(Pfn(n))
    }

    fn live(&self) -> usize {
        self.pages.lock().unwrap().len()
    }
}

// SAFETY: `page_ptr` lends the address of the page's box, which stays
// where it is until the page is freed.
unsafe impl PageOps for Memory {
    fn unmap(&self, _s: &sched::Sleepable, _cut: &[crate::object::Evicted]) {}

    fn least_run(&self) -> u64 {
        self.least.load(Ordering::Relaxed)
    }

    fn alloc_zeroed(&self) -> Option<Pfn> {
        self.make(|_| {})
    }

    fn alloc_copy(&self, from: Pfn) -> Option<Pfn> {
        let src = **self.pages.lock().unwrap().get(&from.0).unwrap();
        self.make(|p| *p = src)
    }

    fn alloc_filled(&self, fill: &mut dyn FnMut(&mut [u8])) -> Option<Pfn> {
        self.make(|p| fill(p))
    }

    fn reservations(&self) -> Option<&reserv::Table> {
        self.table.get()
    }

    fn reserve_block(&self) -> Option<Pfn> {
        if !self.blocks.load(Ordering::Relaxed) {
            return None;
        }
        // The last block given back whole first, as a buddy allocator may;
        // else numbers apart from `make`'s, aligned as a block's frames are.
        let n = self.spare.lock().unwrap().pop().unwrap_or_else(|| {
            self.next.fetch_add(1, Ordering::Relaxed) * super::reserv::PAGES + (1 << 40)
        });
        self.reserved
            .lock()
            .unwrap()
            .extend(n..n + super::reserv::PAGES);
        self.whole.lock().unwrap().insert(n);
        Some(Pfn(n))
    }

    unsafe fn claim(&self, pfn: Pfn, from: Option<Pfn>) {
        assert!(
            self.reserved.lock().unwrap().remove(&pfn.0),
            "claimed twice"
        );
        let page = from.map_or([0; 4096], |f| {
            **self.pages.lock().unwrap().get(&f.0).unwrap()
        });
        let was = self
            .pages
            .lock()
            .unwrap()
            .insert(pfn.0, std::boxed::Box::new(page));
        assert!(was.is_none(), "a frame in two places");
    }

    unsafe fn release_block(&self, first: Pfn) {
        assert!(self.whole.lock().unwrap().remove(&first.0), "not whole");
        let mut reserved = self.reserved.lock().unwrap();
        for n in first.0..first.0 + reserv::PAGES {
            assert!(reserved.remove(&n), "released with a frame claimed");
        }
        self.spare.lock().unwrap().push(first.0);
    }

    unsafe fn split_block(&self, first: Pfn) {
        assert!(self.whole.lock().unwrap().remove(&first.0), "not whole");
    }

    unsafe fn release_reserved(&self, first: Pfn, count: u64) {
        let block = first.0 - first.0 % reserv::PAGES;
        assert!(!self.whole.lock().unwrap().contains(&block), "not split");
        let mut reserved = self.reserved.lock().unwrap();
        for n in first.0..first.0 + count {
            assert!(reserved.remove(&n), "released twice");
        }
    }

    fn free(&self, pfn: Pfn) {
        assert!(self.pages.lock().unwrap().remove(&pfn.0).is_some());
        // SAFETY: a page being freed, just taken out of the pages.
        match self.table.get().map(|t| unsafe { t.unclaim(pfn) }) {
            None | Some(reserv::Unclaimed::Ordinary) => {}
            Some(reserv::Unclaimed::Kept) => assert!(self.reserved.lock().unwrap().insert(pfn.0)),
            Some(reserv::Unclaimed::Emptied(first)) => {
                assert!(self.reserved.lock().unwrap().insert(pfn.0));
                // SAFETY: the reservation is forgotten with none claimed.
                unsafe { self.release_block(first) };
            }
        }
    }

    fn access(&self, pfn: Pfn, f: &mut dyn FnMut(crate::object::PageBytes<'_>)) {
        f(crate::object::PageBytes::over(
            &mut self.pages.lock().unwrap().get_mut(&pfn.0).unwrap()[..],
        ));
    }

    fn page_ptr(&self, pfn: Pfn) -> Option<core::ptr::NonNull<u8>> {
        let mut pages = self.pages.lock().unwrap();
        core::ptr::NonNull::new(pages.get_mut(&pfn.0)?.as_mut_ptr())
    }
}

impl super::SwapSpace for Memory {
    fn alloc(&self) -> Option<u64> {
        let mut s = self.swap.lock().unwrap();
        s.1 += 1;
        let n = s.1;
        s.0.insert(n, std::boxed::Box::new([0; 4096]));
        Some(n)
    }

    fn free(&self, slot: u64) {
        assert!(
            self.swap.lock().unwrap().0.remove(&slot).is_some(),
            "slot freed twice"
        );
    }

    fn write(&self, slot: u64, page: &[u8]) -> Result<(), PagerError> {
        self.swap
            .lock()
            .unwrap()
            .0
            .get_mut(&slot)
            .unwrap()
            .copy_from_slice(page);
        Ok(())
    }

    fn read(&self, slot: u64, page: &mut [u8]) -> Result<(), PagerError> {
        page.copy_from_slice(&**self.swap.lock().unwrap().0.get(&slot).unwrap());
        Ok(())
    }

    fn read_pages(
        &self,
        slot: u64,
        pages: &Arc<super::FreshPages>,
    ) -> Option<Result<(), PagerError>> {
        let n = pages.len() / 4096;
        self.reads.lock().unwrap().push((slot, n));
        for k in 0..n {
            let bytes = **self.swap.lock().unwrap().0.get(&(slot + k as u64)).unwrap();
            pages.slice(k * 4096, 4096).copy_from(&bytes);
        }
        Some(Ok(()))
    }
}

/// Installs `mem` as the swap space for one test. The swap space is one for
/// the whole program, so the tests that use it run one at a time: the guard
/// is held to the test's end. (Two at once sent slots to each other's space.)
fn swap_space_for_test(mem: &'static Memory) -> std::sync::MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let guard = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    super::set_swap_space(mem);
    guard
}

/// Swaps out what `pick_anon` lists for `o`, as the page daemon does.
fn swap_out(mem: &'static Memory, o: &Arc<Object>) -> usize {
    use super::{Pick, swap_out_done};
    // This object alone (the global list holds other tests' too).
    let mut fresh = std::vec::Vec::new();
    o.pick_anon_here(64, &mut fresh, Pick::Fresh);
    let mut aged = std::vec::Vec::new();
    o.pick_anon_here(64, &mut aged, Pick::Aged);
    let mut n = 0;
    for e in &aged {
        if super::swap_out_clean(e) {
            n += 1;
            continue;
        }
        let slot = super::swap_slot().unwrap();
        let mut bytes = [0u8; 4096];
        super::read_for_swap(e, &mut bytes);
        super::swap_write(slot, &bytes).unwrap();
        n += usize::from(swap_out_done(e, Some(slot)));
    }
    let _ = (mem, fresh);
    n
}

#[test]
fn anonymous_pages_swap_out_and_come_back() {
    let mem = Memory::leak();
    let _one = swap_space_for_test(mem);
    let o = Object::process_anonymous(mem);
    // Pages of clusters apart, so each comes back alone.
    for i in 0..4 {
        let pfn = o.page_for_write(i * 16).unwrap();
        o.access(pfn, &mut |p| p.fill(0x10 + u8::try_from(i).unwrap()));
    }
    assert_eq!(o.resident(), 4);
    // Two looks: the first ages, the second takes.
    assert_eq!(swap_out(mem, &o), 4);
    assert_eq!(o.resident(), 0);
    assert_eq!(mem.live(), 0, "frames freed");
    assert_eq!(mem.swap.lock().unwrap().0.len(), 4);
    // A lookup says the page is to be had by a fill; the fill reads it.
    let found = o.lookup(32, false, false).unwrap();
    assert!(matches!(found, super::Found::Fill(..)));
    drop(found);
    let pfn = o.fill(32).unwrap();
    o.access(pfn, &mut |p| {
        assert!((0..p.len()).all(|i| p.byte(i) == 0x12))
    });
    assert_eq!(mem.swap.lock().unwrap().0.len(), 3, "its slot is back");
    // A write to a swapped page reads it first, so the rest is kept.
    let pfn = o.page_for_write(16).unwrap();
    o.access(pfn, &mut |p| {
        assert_eq!(p.byte(100), 0x11);
        p.write(&[7]);
    });
    // Cutting the object gives the slots of what went past back.
    o.truncate(&sleeper(), 1);
    assert_eq!(mem.swap.lock().unwrap().0.len(), 1, "page 0 is still out");
    drop(o);
    assert_eq!(mem.swap.lock().unwrap().0.len(), 0);
}

/// A fault on a swapped page brings its neighbors in with it where their
/// slots follow one another: the aligned cluster of one out of order, and
/// further and further ahead of faults in order.
#[test]
fn swapped_pages_come_back_in_clusters() {
    let mem = Memory::leak();
    let _one = swap_space_for_test(mem);
    let o = Object::process_anonymous(mem);
    for i in 0..64 {
        let pfn = o.page_for_write(i).unwrap();
        o.access(pfn, &mut |p| p.fill(u8::try_from(i).unwrap()));
    }
    assert_eq!(swap_out(mem, &o), 64);
    let read = || std::mem::take(&mut *mem.reads.lock().unwrap());
    let check = |i: u64| {
        let pfn = o.resident_page(i).expect("read in");
        o.access(pfn, &mut |p| assert_eq!(u64::from(p.byte(9)), i));
    };
    // Out of order: pages 32 to 47, whose slots are the 33rd on.
    o.fill_for_fault(37).unwrap();
    assert_eq!(read(), [(33, 16)]);
    (32..48).for_each(check);
    assert_eq!(o.resident(), 16);
    assert_eq!(
        mem.swap.lock().unwrap().0.len(),
        64,
        "they hold their slots"
    );
    // In order after it: 7 ahead, then 15; short at the end of what is out.
    o.fill_for_fault(48).unwrap();
    assert_eq!(read(), [(49, 8)]);
    o.fill_for_fault(56).unwrap();
    assert_eq!(read(), [(57, 8)]);
    (32..64).for_each(check);
    // A cluster stops where a page is here already (5: written anew, never
    // read), on both sides of it.
    o.page_for_overwrite(5).unwrap();
    assert_eq!(read(), []);
    o.fill_for_fault(2).unwrap();
    assert_eq!(read(), [(1, 5)]);
    o.fill_for_fault(8).unwrap();
    assert_eq!(read(), [(7, 10)]);
    // And where the slots do not follow one another.
    let apart = Object::process_anonymous(mem);
    apart.page_for_write(0).unwrap();
    assert_eq!(swap_out(mem, &apart), 1);
    let gap = super::swap_slot().unwrap();
    apart.page_for_write(1).unwrap();
    assert_eq!(swap_out(mem, &apart), 1);
    apart.fill_for_fault(0).unwrap();
    assert_eq!(read(), [(gap - 1, 1)]);
    super::swap_free(gap);
}

/// A page read back for a fault holds its slot until it may be written,
/// and leaves again without a write meanwhile.
#[test]
fn a_page_read_back_holds_its_slot_until_written() {
    let mem = Memory::leak();
    let _one = swap_space_for_test(mem);
    let o = Object::process_anonymous(mem);
    for i in 0..4 {
        let pfn = o.page_for_write(i).unwrap();
        o.access(pfn, &mut |p| p.fill(1 + u8::try_from(i).unwrap()));
    }
    assert_eq!(swap_out(mem, &o), 4);
    let slots = || -> std::vec::Vec<u64> {
        let mut s: std::vec::Vec<u64> = mem.swap.lock().unwrap().0.keys().copied().collect();
        s.sort_unstable();
        s
    };
    let first = slots();
    o.fill_for_fault(0).unwrap();
    assert_eq!(o.resident(), 4);
    assert!((0..4).all(|i| o.keeps_copy(i, false)));
    assert_eq!(slots(), first);
    // Unwritten, they leave to the same slots.
    assert_eq!(swap_out(mem, &o), 4);
    assert_eq!((o.resident(), mem.live()), (0, 0));
    assert_eq!(slots(), first);
    // A fault that writes gives the slot back, and so does everyone who is
    // handed the page.
    o.fill_for_fault(0).unwrap();
    assert!(!o.keeps_copy(0, true));
    assert!(!o.keeps_copy(0, false));
    assert_eq!(slots().len(), 3);
    o.page_for_write(1).unwrap();
    assert_eq!(slots().len(), 2);
    o.page_here(2).unwrap();
    assert_eq!(slots().len(), 1);
    o.pages_for_overwrite(3, &mut [None]);
    assert_eq!(slots().len(), 0);
    // A written page is written out anew.
    let pfn = o.page_for_write(1).unwrap();
    o.access(pfn, &mut |p| p.fill(9));
    assert_eq!(swap_out(mem, &o), 4);
    assert_eq!(slots().len(), 4);
    let pfn = o.fill(1).unwrap();
    o.access(pfn, &mut |p| assert_eq!(p.byte(7), 9));
    // Slots wanted, or their device going, or their pages cut off: given
    // back, the pages staying.
    assert_eq!((o.resident(), slots().len()), (4, 3));
    super::swap_forget_copies();
    assert_eq!((o.resident(), slots().len()), (4, 0));
    assert_eq!(swap_out(mem, &o), 4);
    o.fill_for_fault(0).unwrap();
    super::swap_in_range(0, u64::MAX).unwrap();
    assert_eq!((o.resident(), slots().len()), (4, 0));
    assert_eq!(swap_out(mem, &o), 4);
    o.fill_for_fault(0).unwrap();
    o.truncate(&sleeper(), 2);
    assert_eq!(slots().len(), 2);
    drop(o);
    assert_eq!(slots().len(), 0);
}

/// Bytes a write brings to a page that came back from swap meanwhile are a
/// write to it: its slot, with the old ones, is given back.
#[test]
fn a_filled_page_that_lost_the_race_gives_up_the_copy() {
    let mem = Memory::leak();
    let _one = swap_space_for_test(mem);
    let o = Object::process_anonymous(mem);
    o.page_for_write(0).unwrap();
    assert_eq!(swap_out(mem, &o), 1);
    let new = o.alloc_filled(&mut |p| p.fill(5)).unwrap();
    o.fill_for_fault(0).unwrap();
    assert!(o.keeps_copy(0, false));
    o.insert_filled_run(&[(0, new)]);
    assert!(!o.keeps_copy(0, false));
    assert_eq!(mem.swap.lock().unwrap().0.len(), 0);
    assert_eq!(swap_out(mem, &o), 1);
    let pfn = o.fill(0).unwrap();
    o.access(pfn, &mut |p| assert_eq!(p.byte(9), 5));
}

/// A shadow's copy out on the swap device still hides the page below it
/// when the two fold into one.
#[test]
fn a_swapped_copy_survives_a_collapse() {
    let mem = Memory::leak();
    let _one = swap_space_for_test(mem);
    let below = Object::process_anonymous(mem);
    below.page_for_write(0).unwrap();
    let shadow = Object::shadow(Arc::clone(&below), 0);
    let copy = shadow.page_for_write(0).unwrap();
    shadow.access(copy, &mut |p| p.fill(7));
    assert_eq!(swap_out(mem, &shadow), 1);
    drop(below);
    shadow.collapse();
    assert_eq!(mem.live(), 0, "the older page went");
    let pfn = shadow.fill_for_fault(0).unwrap();
    shadow.access(pfn, &mut |p| assert_eq!(p.byte(9), 7));
    // A page that holds its slot takes it along as it moves up.
    let top = Object::shadow(shadow, 0);
    top.collapse();
    assert!(top.keeps_copy(0, false));
    assert_eq!(mem.swap.lock().unwrap().0.len(), 1);
    drop(top);
    assert_eq!(mem.swap.lock().unwrap().0.len(), 0);
}

/// The pages of a window are those looked up one by one, whichever object of
/// the chain has them.
#[test]
fn a_window_finds_what_single_lookups_do() {
    let mem = Memory::leak();
    let _one = swap_space_for_test(mem);
    let bottom = Object::process_anonymous(mem);
    for i in [0, 3, 4, 8, 9, 70, 600, 700] {
        bottom.page_for_write(i).unwrap();
    }
    let middle = Object::shadow(Arc::clone(&bottom), 3);
    for i in [1, 2, 66, 530] {
        middle.page_for_write(i).unwrap();
    }
    let top = Object::shadow(Arc::clone(&middle), 1);
    top.page_for_write(4).unwrap();
    let same = |o: &Object, first: u64, n: usize| {
        let one_by_one: Vec<_> = (first..first + n.min(WINDOW) as u64)
            .filter_map(|i| Some((i, o.resident_page(i)?)))
            .collect();
        let window: Vec<_> = o
            .resident_window(first, n)
            .iter()
            .map(|p| (p.index, p.pfn))
            .collect();
        assert_eq!(window, one_by_one, "{n} from {first}");
        window.len()
    };
    let all = |o: &Object| {
        for (first, n) in [
            (0, 0),
            (0, 1),
            (0, 8),
            (1, 66),
            (2, 64),
            (90, 512),
            (500, 900),
        ] {
            same(o, first, n);
        }
        same(o, 0, WINDOW)
    };
    assert_eq!((all(&top), all(&middle), all(&bottom)), (6, 7, 6));
    // A copy on the swap device hides the page below it.
    assert!(swap_out(mem, &middle) > 0);
    all(&top);
    assert!(top.resident_window(0, 2).is_empty());
}

/// A shadow's own copy of a page, out on the swap device, still hides the
/// page below it: nothing may map the older one meanwhile (a prefault used
/// to, and programs saw their unrelocated pointers).
#[test]
fn a_swapped_copy_hides_the_page_below() {
    let mem = Memory::leak();
    let _one = swap_space_for_test(mem);
    let below = Object::process_anonymous(mem);
    below.page_for_write(0).unwrap();
    let shadow = Object::shadow(Arc::clone(&below), 0);
    let copy = shadow.page_for_write(0).unwrap();
    shadow.access(copy, &mut |p| p.sub(5, 1).write(&[9]));
    assert!(shadow.resident_page(0).is_some());
    assert_eq!(swap_out(mem, &shadow), 1);
    assert_eq!(shadow.resident(), 0);
    assert!(below.resident_page(0).is_some());
    assert!(
        shadow.resident_page(0).is_none(),
        "the older page must not show"
    );
    assert!(shadow.code_page(0).is_none());
    // And the copy reads back with what was written to it.
    let pfn = shadow.fill(0).unwrap();
    shadow.access(pfn, &mut |p| assert_eq!(p.byte(5), 9));
}

/// What a process has on swap is counted through its shadows (the out-of-memory kill's size).
#[test]
fn swapped_pages_are_counted_through_the_chain() {
    let mem = Memory::leak();
    let _one = swap_space_for_test(mem);
    let below = Object::process_anonymous(mem);
    for i in 0..4 {
        below.page_for_write(i).unwrap();
    }
    assert_eq!(swap_out(mem, &below), 4);
    let shadow = Object::shadow(Arc::clone(&below), 0);
    shadow.page_for_write(1).unwrap();
    assert_eq!(shadow.swapped_pages(0, 4), 4);
    assert_eq!(shadow.swapped_pages(2, 2), 2);
    assert_eq!(shadow.swapped_pages(4, 4), 0);
    assert_eq!(below.swapped_pages(0, 2), 2);
}

#[test]
fn page_bytes_copy_by_address() {
    use crate::object::PageBytes;
    let mut page = [0u8; 64];
    let p = PageBytes::over(&mut page);
    assert_eq!((p.len(), p.is_empty()), (64, false));
    p.fill(0x11);
    p.sub(8, 4).write(b"abcd");
    p.from(60).fill(0);
    let mut out = [0u8; 6];
    p.sub(7, 6).read(&mut out);
    assert_eq!(&out, b"\x11abcd\x11");
    assert_eq!((p.byte(8), p.byte(59), p.byte(63)), (b'a', 0x11, 0));
    // Past the end: nothing, not a panic.
    assert!(p.from(100).is_empty());
    let mut v = std::vec![9u8];
    v.reserve(4);
    p.sub(8, 4).append_to(&mut v);
    assert_eq!(v, b"\x09abcd");
    let mut other = [0u8; 8];
    crate::object::PageBytes::over(&mut other).write_from(p.sub(8, 4));
    assert_eq!(&other, b"abcd\0\0\0\0");
    assert_eq!(&page[8..12], b"abcd");
}

#[test]
#[should_panic(expected = "of 64")]
fn page_bytes_do_not_reach_past_their_end() {
    let mut page = [0u8; 64];
    let _ = crate::object::PageBytes::over(&mut page).sub(60, 5);
}

#[test]
fn a_lent_page_alone_is_held() {
    let pager = Recorder::new(8, 1, None);
    let o = Object::with_pager(Frames::leak(true), pager as Arc<dyn Pager>);
    for i in 0..8 {
        o.page_for_overwrite(i).unwrap();
    }
    let run = o.lend_page(3).unwrap().expect("pages with fixed places");
    let part = run.slice(100, 200);
    // The page daemon takes every other clean page of it.
    assert_eq!(o.drop_clean(100), 7);
    assert!(o.page_here(3).is_some() && o.page_here(2).is_none());
    drop(run);
    assert_eq!(o.drop_clean(100), 0, "a part of the loan still holds it");
    // A writer short of memory leaves it too, and so does freeing a range.
    o.page_for_overwrite(1).unwrap();
    let io = o.io();
    assert_eq!(o.drop_clean_behind(&io, 8, 100), 1);
    drop(io);
    o.free_range(0, 8);
    assert!(o.page_here(3).is_some());
    drop(part);
    assert_eq!(o.drop_clean(100), 1);
    assert!(o.page_here(3).is_none());
}

/// A pager whose started writes last until the test lets go of them.
#[derive(Default)]
struct Slow(Mutex<std::vec::Vec<IoBuf>>);

impl Pager for Slow {
    fn size(&self) -> PageIndex {
        1 << 30
    }

    fn fill(&self, _index: PageIndex, _page: &mut [u8]) -> Result<(), PagerError> {
        Ok(())
    }

    fn writes_back(&self) -> bool {
        true
    }

    fn write_back(&self, _index: PageIndex, _page: &[u8]) -> Result<(), PagerError> {
        Ok(())
    }

    fn start_write_back_run(
        &self,
        _index: PageIndex,
        buf: IoBuf,
        _object: Weak<Object>,
    ) -> Result<(), IoBuf> {
        self.0.lock().unwrap().push(buf);
        Ok(())
    }
}

#[test]
fn a_write_under_way_holds_its_own_pages_alone() {
    let pager = Arc::new(Slow::default());
    let o = Object::with_pager(Frames::leak(true), Arc::clone(&pager) as Arc<dyn Pager>);
    for i in 0..32 {
        o.page_for_overwrite(i).unwrap();
    }
    // Two writes, the later one of earlier pages.
    for i in [20, 21, 22, 4, 5] {
        o.mark_dirty(i);
    }
    o.start_sync(16, 32);
    o.start_sync(0, 16);
    assert_eq!(pager.0.lock().unwrap().len(), 2);
    // The page daemon takes every other page.
    assert_eq!(o.drop_clean(100), 27);
    for i in 0..32 {
        assert_eq!(o.page_here(i).is_some(), [4, 5, 20, 21, 22].contains(&i));
    }
    // A range is not freed under a write.
    o.free_range(0, 32);
    assert_eq!(o.resident(), 5);
    // One is over but for a part of it, which holds all its pages.
    let part = {
        let mut writes = pager.0.lock().unwrap();
        let first = writes.remove(0);
        first.slice(0, 4096)
    };
    assert_eq!(o.drop_clean(100), 0);
    drop(part);
    assert_eq!(o.drop_clean(100), 3);
    assert!(o.page_here(4).is_some() && o.page_here(5).is_some());
    pager.0.lock().unwrap().clear();
    o.free_range(0, 32);
    assert_eq!(o.resident(), 0);
}

#[test]
fn a_writer_waiting_for_memory_holds_the_pages_it_needs_alone() {
    let pager = Recorder::new(8, 1, None);
    let o = Object::with_pager(Frames::leak(true), pager as Arc<dyn Pager>);
    for i in 0..32 {
        o.page_for_overwrite(i).unwrap();
    }
    o.mark_dirty(3);
    let io = o.io();
    // At work: the daemon leaves it all, and is told what it left.
    let r = o.drop_clean_counted(100);
    assert_eq!((r.freed, r.scanned, r.busy), (0, 0, 31));
    io.while_holding(10..12, || {
        let r = o.drop_clean_counted(100);
        assert_eq!((r.freed, r.busy), (29, 0));
        // Nor is a page freed that it may be using.
        o.free_range(0, 32);
        assert_eq!(o.resident(), 3);
    });
    assert!([3, 10, 11].iter().all(|&i| o.page_here(i).is_some()));
    assert_eq!(o.drop_clean(100), 0, "the guard holds it all again");
    drop(io);
    assert_eq!(o.drop_clean(100), 2);
}

/// Where [`Memory`]'s blocks are numbered from.
const BLOCKS: u64 = 1 << 40;

/// A memory that hands out blocks, reservations on (for the whole process:
/// no other memory here hands out blocks).
fn reserving() -> &'static Memory {
    reserv::set_enabled(true);
    let mem = Memory::leak();
    mem.blocks.store(true, Ordering::Relaxed);
    mem.table
        .set(reserv::Table::new([
            Pfn(BLOCKS)..Pfn(BLOCKS + 64 * reserv::PAGES)
        ]))
        .unwrap();
    mem
}

/// A fault on page `index` of `o`, mapped so that index 0 is at `zero`, in an
/// entry of `pages` pages from there.
fn fault_at(o: &Arc<Object>, zero: u64, pages: u64, index: u64, below: Option<Pfn>) -> Pfn {
    let page = crate::VirtAddr::new(zero + index * 4096);
    let entry = crate::VirtAddr::new(zero)..crate::VirtAddr::new(zero + pages * 4096);
    let block = o.reservation_at(page, index, entry);
    o.insert_reserved(index, below, block).unwrap()
}

const BLOCK: u64 = reserv::PAGES * 4096;

#[test]
fn a_block_of_memory_serves_a_block_of_addresses() {
    let mem = reserving();
    let o = Object::process_anonymous(mem);
    // An entry that starts 3 pages short of a 2 MiB boundary: the colour is
    // taken from the addresses, so the blocks are at indices 3, 515, ...
    let zero = 7 * BLOCK - 3 * 4096;
    let a = fault_at(&o, zero, 2000, 3, None);
    assert_eq!(a.0 % reserv::PAGES, 0, "the block's first frame");
    assert_eq!(fault_at(&o, zero, 2000, 514, None).0, a.0 + 511);
    assert_eq!(fault_at(&o, zero, 2000, 10, None).0, a.0 + 7);
    assert_eq!(mem.reserved(), 509);
    assert_eq!(mem.live(), 3);
    // Before the first whole block, and one that runs past the entry.
    let b = fault_at(&o, zero, 2000, 1, None);
    assert!(b.0 < 1 << 40);
    assert!(fault_at(&o, zero, 2000, 1999, None).0 < 1 << 40);
    assert_eq!(mem.reserved(), 509);
    // A mapping that does not line up with the colour takes none.
    assert!(fault_at(&o, zero + 4096, 2000, 600, None).0 < 1 << 40);
    drop(o);
    assert_eq!((mem.live(), mem.reserved()), (0, 0));
}

#[test]
fn where_a_mapping_covers_less_that_much_is_worth_a_block() {
    let mem = reserving();
    mem.least.store(16, Ordering::Relaxed);
    let o = Object::process_anonymous(mem);
    // 40 pages from 3 before a multiple of 16, far into a 2 MiB.
    let zero = 7 * BLOCK + (160 - 3) * 4096;
    // From its first page on, which is in no whole 16: its frame must not
    // keep the others from theirs.
    let a = fault_at(&o, zero, 40, 0, None);
    assert_eq!(a.0 % reserv::PAGES, 157, "at its place in the block");
    for i in 1..40 {
        assert_eq!(fault_at(&o, zero, 40, i, None).0, a.0 + i);
    }
    assert_eq!((mem.live(), mem.reserved()), (40, 472));
    // One that goes comes back.
    o.free_range(20, 21);
    assert_eq!(fault_at(&o, zero, 40, 20, None).0, a.0 + 20);
    // The entry grown over the boundary: a second block, whole indices.
    let far = fault_at(&o, zero, 600, 400, None);
    assert_eq!(far.0 % reserv::PAGES, (157 + 400) % 512);
    assert_eq!(mem.table.get().unwrap().stats().made, 2);
    // Too small for one, and large enough but with no whole 16 in it.
    for (zero, pages) in [(7 * BLOCK, 15), (7 * BLOCK + 4096, 30)] {
        let small = Object::process_anonymous(mem);
        assert!(fault_at(&small, zero, pages, 14, None).0 < BLOCKS);
    }
    drop(o);
    assert_eq!((mem.live(), mem.reserved()), (0, 0));
}

#[test]
fn reclaiming_takes_only_unused_frames() {
    let mem = reserving();
    let o = Object::process_anonymous(mem);
    let a = fault_at(&o, BLOCK, 1024, 5, None);
    assert_eq!(mem.table.get().unwrap().stats().made, 1);
    assert_eq!(reserv::reclaim(mem, u64::MAX), 511);
    assert_eq!((mem.live(), mem.reserved()), (1, 0));
    assert_eq!(o.page_here(5), Some(a));
    // Pages are there: no second reservation over them.
    assert!(fault_at(&o, BLOCK, 1024, 6, None).0 < BLOCKS);
    assert_eq!(mem.reserved(), 0);
    drop(o);
    assert_eq!(mem.live(), 0);
}

#[test]
fn a_freed_page_goes_back_to_its_block_and_an_empty_block_goes_whole() {
    let mem = reserving();
    let table = mem.table.get().unwrap();
    let o = Object::process_anonymous(mem);
    let first = fault_at(&o, BLOCK, 1536, 0, None);
    for i in 1..512 {
        assert_eq!(fault_at(&o, BLOCK, 1536, i, None).0, first.0 + i);
    }
    assert_eq!((mem.live(), mem.reserved()), (512, 0));
    fault_at(&o, BLOCK, 1536, 700, None);
    fault_at(&o, BLOCK, 1536, 1100, None);
    assert_eq!((mem.live(), mem.reserved()), (514, 1022));
    // A page freed from a full block, and the same again: the same frame.
    o.free_range(7, 8);
    assert_eq!((mem.live(), mem.reserved()), (513, 1023));
    assert_eq!(fault_at(&o, BLOCK, 1536, 7, None).0, first.0 + 7);
    // Part of one block, the whole of the next: both are empty then.
    o.free_range(600, 1536);
    assert_eq!((mem.live(), mem.reserved()), (512, 0));
    assert_eq!(table.stats().freed, 2);
    // A new block serves the range again.
    assert!(fault_at(&o, BLOCK, 1536, 700, None).0 >= BLOCKS);
    assert_eq!(mem.reserved(), 511);
    drop(o);
    assert_eq!((mem.live(), mem.reserved()), (0, 0));
    assert_eq!(table.stats().freed, 4);
    assert_eq!(table.stats().broken, 0);
}

#[test]
fn an_object_that_goes_breaks_what_its_pages_left() {
    let mem = reserving();
    let table = mem.table.get().unwrap();
    // A page that moves into the shadow above, as a collapse does it.
    let below = Object::process_anonymous(mem);
    let a = fault_at(&below, BLOCK, 512, 9, None);
    let top = Object::shadow(below, 0);
    top.collapse();
    assert_eq!(top.page_here(9), Some(a), "moved");
    assert_eq!(table.stats().broken, 1);
    assert_eq!((mem.live(), mem.reserved()), (1, 0));
    drop(top);
    assert_eq!((mem.live(), mem.reserved()), (0, 0));
}

#[test]
fn a_shadow_copies_into_its_own_block() {
    let mem = reserving();
    let below = Object::process_anonymous(mem);
    let from = fault_at(&below, BLOCK, 512, 9, None);
    below.access(from, &mut |p| p.fill(0x5a));
    let top = Object::shadow(Arc::clone(&below), 0);
    let copy = fault_at(&top, BLOCK, 512, 9, Some(from));
    assert_ne!(copy, from);
    assert_eq!(copy.0 % reserv::PAGES, 9);
    top.access(copy, &mut |p| {
        assert!((0..p.len()).all(|i| p.byte(i) == 0x5a))
    });
    assert_eq!(mem.reserved(), 1022);
    drop(top);
    drop(below);
    assert_eq!((mem.live(), mem.reserved()), (0, 0));
}

#[test]
fn a_block_that_comes_back_serves_one_range_only() {
    let mem = reserving();
    let table = mem.table.get().unwrap();
    let o = Object::process_anonymous(mem);
    let first = fault_at(&o, BLOCK, 1024, 0, None);
    o.free_range(0, 1);
    assert_eq!(table.stats().freed, 1);
    // The same block, now for the second range: the first's old note of it
    // claims nothing there.
    assert_eq!(fault_at(&o, BLOCK, 1024, 512, None), first);
    let other = fault_at(&o, BLOCK, 1024, 3, None);
    assert_ne!(other.0 / reserv::PAGES, first.0 / reserv::PAGES);
    assert_eq!(fault_at(&o, BLOCK, 1024, 515, None).0, first.0 + 3);
    drop(o);
    assert_eq!((mem.live(), mem.reserved()), (0, 0));
}

#[test]
fn reclaiming_passes_full_reservations_by() {
    let mem = reserving();
    let table = mem.table.get().unwrap();
    let o = Object::process_anonymous(mem);
    let first = fault_at(&o, BLOCK, 1024, 0, None);
    assert!(!table.full(first));
    for i in 1..512 {
        fault_at(&o, BLOCK, 1024, i, None);
    }
    assert!(table.full(first));
    fault_at(&o, BLOCK, 1024, 700, None);
    assert_eq!(reserv::reclaim(mem, 1), 511);
    assert_eq!(table.stats().reclaimed, 1, "the full one stays");
    assert_eq!(table.stats().filled, 1);
    assert_eq!(reserv::reclaim(mem, 1), 0);
    // A page freed from it makes it one to take from again.
    o.free_range(5, 6);
    assert!(!table.full(first));
    assert_eq!(reserv::reclaim(mem, 1), 1);
    drop(o);
    assert_eq!((mem.live(), mem.reserved()), (0, 0));
}

/// What laundering an object takes from its mappings, and what stays dirty.
#[test]
fn a_page_stays_dirty_until_no_mapping_can_store_to_it() {
    let pager = Recorder::new(8, 1, None);
    let frames = Frames::leak(false);
    let o = dirty(frames, &pager, 0, 10);
    let mapped = Held::new(Arc::clone(&o));
    for i in 0..10 {
        o.mark_mapped_writable(i);
    }
    // While the translations go, a write-back does not call the pages clean, and a fault maps
    // page 3 writable again.
    let again = Arc::clone(&o);
    *frames.during_unmap.lock().unwrap() = Some(Box::new(move || {
        again.sync(0, u64::MAX).unwrap();
        assert_eq!(again.dirty_pages(), 10);
        again.mark_mapped_writable(3);
    }));
    let s = sleeper();
    o.remove_write_in(&s, 0, 8);
    assert_eq!(frames.unmapped.load(Ordering::Relaxed), 8);
    o.sync(0, u64::MAX).unwrap();
    // Page 3's new mapping, and the two beyond the range, hold theirs.
    let held: std::vec::Vec<_> = (0..10).filter(|&i| o.is_dirty(i)).collect();
    assert_eq!(held, [3, 8, 9]);
    o.remove_write(&s);
    o.sync(0, u64::MAX).unwrap();
    assert_eq!(o.dirty_pages(), 0);
    drop(mapped);
}

/// A file mapped writable is written once for each time it is stored to, not at every sync:
/// both ways a file is written take write access from its mappings first.
#[test]
fn a_mapped_file_is_written_again_only_after_another_store() {
    let pager = Recorder::new(8, 1, None);
    let o = dirty(Frames::leak(false), &pager, 0, 600);
    let mapped = Held::new(Arc::clone(&o));
    let times = |i: u64| {
        let written = pager.written.lock().unwrap();
        written.times.get(&i).copied().unwrap_or(0)
    };
    let s = sleeper();
    for i in 0..600 {
        o.mark_mapped_writable(i);
    }
    o.sync_waiting(&s, 0, u64::MAX).unwrap();
    assert_eq!((o.dirty_pages(), times(0), times(599)), (0, 1, 1));
    o.sync_waiting(&s, 0, u64::MAX).unwrap();
    assert_eq!((times(0), times(599)), (1, 1), "nothing was stored to");
    o.mark_mapped_writable(7);
    o.mark_mapped_writable(500);
    let mut waits = 0;
    o.start_sync_all(&s, &mut || waits += 1);
    assert_eq!(
        o.sync(0, u64::MAX),
        Ok(()),
        "what this pager does not start"
    );
    assert_eq!((o.dirty_pages(), waits > 0), (0, true));
    assert_eq!((times(7), times(8), times(500)), (2, 1, 2));
    // Only the range asked for: the rest keeps its mappings, and stays dirty.
    o.mark_mapped_writable(7);
    o.mark_mapped_writable(500);
    o.sync_waiting(&s, 0, 100).unwrap();
    assert_eq!((o.is_dirty(7), o.is_dirty(500)), (false, true));
    drop(mapped);
}

/// The laundry goes round the object, writes about what it is asked and frees what it wrote;
/// what cannot be written stays, and does not keep it.
#[test]
fn laundering_goes_round_and_passes_what_fails() {
    let pager = Waiting(Recorder::new(8, 1, Some(5)));
    let recorder = Arc::clone(&pager.0);
    let o = Object::with_pager(Frames::leak(false), Arc::new(pager) as Arc<dyn Pager>);
    let mapped = Held::new(Arc::clone(&o));
    for i in 0..1000 {
        o.page_for_overwrite(i).unwrap();
        o.mark_dirty(i);
    }
    let s = sleeper();
    let (mut wrote, mut freed) = (0, 0);
    let mut launder = |want| {
        o.launder_some(&s, want, &mut |n, f| {
            wrote += n;
            freed += f;
        });
        (wrote, freed, o.dirty_pages())
    };
    // The first piece holds the transfer that fails: the rest of it is written and freed.
    assert_eq!(launder(1), (248, 248, 752));
    assert_eq!(launder(10_000), (992, 992, 8));
    // Once round, not for ever.
    assert_eq!(launder(10_000), (992, 992, 8));
    assert!(o.is_dirty(5));
    assert_eq!(recorder.written.lock().unwrap().times.get(&999), Some(&1));
    drop(mapped);
}

/// The laundry frees what it wrote, not the clean pages beside it, which may be in use; and a
/// fault that looked a page up before it went is told so, and maps nothing.
#[test]
fn laundering_leaves_clean_pages_and_a_fault_sees_one_gone() {
    let pager = Waiting(Recorder::new(8, 1, None));
    let o = Object::with_pager(Frames::leak(false), Arc::new(pager) as Arc<dyn Pager>);
    let mapped = Held::new(Arc::clone(&o));
    for i in 0..8 {
        o.page_for_overwrite(i).unwrap();
    }
    o.mark_dirty(3);
    let looked_up = o.resident_page(3);
    assert!(looked_up.is_some());
    let mut freed = 0;
    assert_eq!(o.launder_some(&sleeper(), 100, &mut |_, f| freed += f), 0);
    assert_eq!(freed, 1);
    assert_eq!(o.mark_mapped_writable(3), None);
    assert!(!o.is_dirty(3));
    assert!(o.resident_page(4).is_some());
    assert_eq!(o.mark_mapped_writable(4), o.resident_page(4));
    assert!(o.is_dirty(4));
    drop(mapped);
}

/// A pager that starts no writes, so the laundry waits for them.
struct Waiting(Arc<Recorder>);

impl Pager for Waiting {
    fn size(&self) -> PageIndex {
        self.0.size()
    }
    fn fill(&self, index: PageIndex, page: &mut [u8]) -> Result<(), PagerError> {
        self.0.fill(index, page)
    }
    fn max_run(&self) -> PageIndex {
        self.0.max_run()
    }
    fn writes_back(&self) -> bool {
        true
    }
    fn write_back(&self, index: PageIndex, page: &[u8]) -> Result<(), PagerError> {
        self.0.write_back(index, page)
    }
    fn write_back_run(&self, index: PageIndex, buf: &[u8]) -> Result<(), PagerError> {
        self.0.write_back_run(index, buf)
    }
}

/// While a file's dirty pages are written back, the ones written already can be freed, and the
/// ones being written cannot.
#[test]
fn a_walk_holds_only_the_pages_it_is_writing() {
    let pager = Arc::new(FreesMeanwhile::default());
    let o = Object::with_pager(Frames::leak(false), Arc::clone(&pager) as Arc<dyn Pager>);
    *pager.object.lock().unwrap() = Arc::downgrade(&o);
    for i in 0..3 * super::PIECE {
        o.page_for_overwrite(i).unwrap();
        o.mark_dirty(i);
    }
    o.sync(0, PageIndex::MAX).unwrap();
    let piece = usize::try_from(super::PIECE).unwrap();
    let freed = pager.freed.lock().unwrap();
    assert_eq!(freed.iter().sum::<usize>(), 2 * piece);
    assert_eq!(o.drop_clean(usize::MAX), piece);
}

/// A pager under whose writes the page daemon frees what it can.
#[derive(Default)]
struct FreesMeanwhile {
    object: std::sync::Mutex<std::sync::Weak<Object>>,
    freed: std::sync::Mutex<std::vec::Vec<usize>>,
}

impl Pager for FreesMeanwhile {
    fn size(&self) -> PageIndex {
        3 * super::PIECE
    }
    fn fill(&self, _: PageIndex, _: &mut [u8]) -> Result<(), PagerError> {
        Ok(())
    }
    fn max_run(&self) -> PageIndex {
        super::PIECE
    }
    fn writes_back(&self) -> bool {
        true
    }
    fn write_back(&self, _: PageIndex, _: &[u8]) -> Result<(), PagerError> {
        Err(PagerError)
    }
    fn write_back_run(&self, index: PageIndex, buf: &[u8]) -> Result<(), PagerError> {
        let o = self.object.lock().unwrap().upgrade().unwrap();
        self.freed.lock().unwrap().push(o.drop_clean(usize::MAX));
        let pages = PageIndex::try_from(buf.len() / super::PAGE_BYTES).unwrap();
        assert!((index..index + pages).all(|i| o.resident_page(i).is_some()));
        Ok(())
    }
}

/// A thread that has the page set aside for writing back without memory asks
/// for it again: it gets nothing, and still has the page.
#[test]
fn asking_twice_for_the_spare_page_keeps_it() {
    // SAFETY: a host test thread may sleep.
    let s = unsafe { sched::Sleepable::assume() };
    let page = super::SparePage::take(&s).expect("free");
    assert!(super::SparePage::take(&s).is_none());
    assert!(
        super::SPARE_HOLDER.lock().is_some(),
        "given back while in use"
    );
    drop(page);
    assert!(super::SPARE_HOLDER.lock().is_none());
}

/// A page read beside the one asked for goes in only where there is none, and only while the
/// pager's data is what it was.
#[test]
fn an_offered_page_yields_to_what_is_newer() {
    struct Moving(AtomicU64);
    impl Pager for Moving {
        fn size(&self) -> PageIndex {
            4
        }
        fn fill(&self, _: PageIndex, page: &mut [u8]) -> Result<(), PagerError> {
            page.fill(1);
            Ok(())
        }
        fn stamp(&self) -> u64 {
            self.0.load(Ordering::Relaxed)
        }
    }
    let pager = Arc::new(Moving(AtomicU64::new(7)));
    let o = Object::with_pager(Frames::leak(false), Arc::clone(&pager) as Arc<dyn Pager>);
    let page = || o.alloc_filled(&mut |p| p.fill(2)).unwrap();
    let first = page();
    o.offer(0, first, 7);
    assert_eq!(o.resident_page(0), Some(first));
    o.offer(0, page(), 7);
    assert_eq!(o.resident_page(0), Some(first), "the one there stays");
    pager.0.store(8, Ordering::Relaxed);
    o.offer(1, page(), 7);
    assert_eq!(o.resident_page(1), None, "what was read is old");
    o.offer(4, page(), 8);
    assert_eq!(o.resident_page(4), None, "past the end");
}
