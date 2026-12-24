// SPDX-License-Identifier: BSD-2-Clause
//! The card over a model of the display's registers and page table, set up as
//! firmware leaves the `OptiPlex` 3060, with buffers in host memory.

use std::boxed::Box;
use std::collections::BTreeMap;
use std::prelude::rust_2024::*;
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;

use drm::kms::{CrtcSt, PlaneSt};
use drm_fourcc::{MOD_LINEAR, format};
use i915::gtt;
use kms_check::{DstRect, ObjId, SrcRect, Visible};

use super::*;
use crate::machine::Machine;

const FRAMES: u32 = 0x7_0040;
const SURFACE: u32 = 0x7_019c;
const CURSOR_BASE: u32 = 0x7_0084;
const STOLEN: core::ops::Range<u64> = 0xbd80_0000..0xbf80_0000;
/// Few entries, so that a test is quick: 256 MiB.
const ENTRIES: u32 = 1 << 16;

struct Model {
    registers: Mutex<BTreeMap<u32, u32>>,
    entries: Mutex<Vec<u64>>,
    cleaned: AtomicU64,
}

impl Model {
    fn new() -> Self {
        let capture =
            include_str!("../../../../../tests/corpus/opt3060/abyssbsd/i915-registers.txt");
        let hex = |s: &str| u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap();
        let registers = capture
            .lines()
            .map(|l| l.split_once(' ').unwrap())
            .map(|(o, v)| (hex(o), hex(v)))
            .collect();
        // Firmware's 32 MiB in order, then what memory held at power-on.
        let entries = (0..u64::from(ENTRIES))
            .map(|n| {
                if n < 8192 {
                    gtt::entry(STOLEN.start + n * gtt::PAGE).unwrap()
                } else {
                    n.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1
                }
            })
            .collect();
        Self {
            registers: Mutex::new(registers),
            entries: Mutex::new(entries),
            cleaned: AtomicU64::new(0),
        }
    }

    fn get(&self, offset: u32) -> u32 {
        self.registers.lock().unwrap()[&offset]
    }

    /// A frame begins.
    fn tick(&self) {
        *self.registers.lock().unwrap().entry(FRAMES).or_default() += 1;
    }

    /// What the display reads at `address`.
    fn physical(&self, address: u32) -> u64 {
        self.entries.lock().unwrap()[address as usize / 4096] & !1
    }
}

impl Machine for Model {
    fn read(&self, offset: u32) -> Option<u32> {
        Some(
            self.registers
                .lock()
                .unwrap()
                .get(&offset)
                .copied()
                .unwrap_or(0),
        )
    }
    fn write(&self, offset: u32, value: u32) {
        self.registers.lock().unwrap().insert(offset, value);
    }
    fn entry(&self, n: u32) -> Option<u64> {
        self.entries.lock().unwrap().get(n as usize).copied()
    }
    fn set_entry(&self, n: u32, entry: u64) {
        self.entries.lock().unwrap()[n as usize] = entry;
    }
    fn clean_page(&self, _: u64) {
        self.cleaned.fetch_add(1, Ordering::Relaxed);
    }
    fn delay_us(&self, _: u32) {}
    fn sleep_ms(&self, _: &Sleepable, _: u32) {
        self.tick();
    }
    fn now_ns(&self) -> u64 {
        0
    }
}

#[derive(Default)]
struct HeapPages {
    pages: Mutex<BTreeMap<u64, Box<[u8; 4096]>>>,
    next: AtomicU64,
}

impl HeapPages {
    fn add(&self, page: Box<[u8; 4096]>) -> Option<vm::Pfn> {
        let n = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.pages.lock().unwrap().insert(n, page);
        Some(vm::Pfn(n))
    }
}

#[allow(unsafe_code)]
// SAFETY: no `page_ptr` of its own: the default lends no address.
unsafe impl vm::object::PageOps for HeapPages {
    fn unmap(&self, _: &Sleepable, _: &[vm::object::Evicted]) {}
    fn alloc_zeroed(&self) -> Option<vm::Pfn> {
        self.add(Box::new([0; 4096]))
    }
    fn alloc_copy(&self, from: vm::Pfn) -> Option<vm::Pfn> {
        let page = self.pages.lock().unwrap()[&from.0].clone();
        self.add(page)
    }
    fn alloc_filled(&self, fill: &mut dyn FnMut(&mut [u8])) -> Option<vm::Pfn> {
        let mut p = Box::new([0; 4096]);
        fill(&mut p[..]);
        self.add(p)
    }
    fn free(&self, pfn: vm::Pfn) {
        self.pages.lock().unwrap().remove(&pfn.0);
    }
    fn access(&self, pfn: vm::Pfn, f: &mut dyn FnMut(vm::object::PageBytes<'_>)) {
        f(vm::object::PageBytes::over(
            &mut self.pages.lock().unwrap().get_mut(&pfn.0).unwrap()[..],
        ));
    }
}

#[allow(unsafe_code)]
fn sleepable() -> Sleepable {
    // SAFETY: a host test's thread holds no kernel lock and may block.
    unsafe { Sleepable::assume() }
}

struct Rig {
    model: Arc<Model>,
    pages: &'static HeapPages,
    card: Arc<Card>,
    primary: Primary,
    cursor: CursorPlane,
    crtc: Crtc,
    scratch: u64,
}

fn rig() -> Rig {
    let model = Arc::new(Model::new());
    let io = Io(model.clone());
    let state = display::read(&io).unwrap();
    let fw = firmware(&state).unwrap();
    let plan = gtt::handover(state.active[0].planes.iter(), STOLEN, |n| model.entry(n)).unwrap();
    let global = Arc::new(Global::take_over(io.clone(), ENTRIES, &plan).unwrap());
    let irq = Arc::new(Irq::new(io.clone(), true));
    let latency = [2, 19, 28, 32, 63, 77, 83, 99];
    let card = create(io, global, irq, &fw, latency).unwrap();
    let head = Arc::clone(&card.head);
    Rig {
        pages: Box::leak(Box::default()),
        primary: Primary {
            head: Arc::clone(&head),
            shown: Arc::clone(&card.shown[0]),
        },
        cursor: CursorPlane {
            head: Arc::clone(&head),
            shown: Arc::clone(&card.shown[1]),
        },
        crtc: Crtc(head),
        scratch: plan.scratch,
        model,
        card,
    }
}

impl Rig {
    fn fb(&self, format: Fourcc, width: u32, height: u32, pitch: u32) -> Arc<Fb> {
        let size = u64::from(pitch) * u64::from(height);
        let gem = Gem::new(self.pages, size, 0x10_0000, Placement::SYSTEM_NONCOHERENT).unwrap();
        Arc::new(Fb {
            id: ObjId(100),
            width,
            height,
            format,
            modifier: MOD_LINEAR,
            flags: 0,
            gems: [Some(gem), None, None, None],
            pitches: [pitch, 0, 0, 0],
            offsets: [0; 4],
            owner: 1,
        })
    }

    fn full_hd(&self) -> Arc<Fb> {
        self.fb(format::XRGB8888, 1920, 1080, 7680)
    }

    fn live_pages(&self) -> usize {
        self.pages.pages.lock().unwrap().len()
    }

    /// Whether the display reads `fb` at `address`, page by page.
    fn shows(&self, address: u32, fb: &Fb) -> bool {
        let pages = fb.gems[0].as_ref().unwrap().phys_pages().unwrap();
        (address..)
            .step_by(4096)
            .zip(pages)
            .all(|(at, pa)| self.model.physical(at) == pa)
    }
}

/// Runs `f` with an update that puts `fb` at `x`, `y`.
fn with<R>(fb: Option<&Arc<Fb>>, (x, y): (i32, i32), f: impl FnOnce(&PlaneUpdate<'_>) -> R) -> R {
    let (w, h) = fb.map_or((1, 1), |f| (f.width, f.height));
    let src = SrcRect {
        x: 0,
        y: 0,
        w: w << 16,
        h: h << 16,
    };
    let dst = DstRect { x, y, w, h };
    let new = PlaneSt {
        src,
        dst,
        ..PlaneSt::default()
    };
    f(&PlaneUpdate {
        index: 0,
        crtc: fb.map(|_| 0),
        fb,
        visible: Visible {
            shown: fb.is_some(),
            src,
            dst,
        },
        old: &PlaneSt::default(),
        new: &new,
    })
}

fn flip(p: &dyn PlaneHw, fb: Option<&Arc<Fb>>) {
    with(fb, (0, 0), |u| p.commit(u));
}

#[test]
fn the_console_stays_and_the_garbage_goes() {
    let r = rig();
    assert_eq!(r.model.get(SURFACE), 0);
    let e = r.model.entries.lock().unwrap();
    let scratch = gtt::entry(r.scratch).unwrap();
    for (n, e) in e.iter().enumerate() {
        let firmwares = gtt::entry(STOLEN.start + n as u64 * gtt::PAGE).unwrap();
        assert_eq!(*e, if n < 2025 { firmwares } else { scratch }, "{n}");
    }
    drop(e);
    let m = r.card.kms().unwrap();
    assert_eq!(m.connector_ids().len(), 1);
    // The whole display buffer: the plane's part, then the cursor's.
    assert_eq!(r.model.get(0x7_027c), 859 << 16);
    assert_eq!(r.model.get(0x7_017c), 891 << 16 | 860);
}

#[test]
fn a_replaced_buffer_stays_until_the_display_has_left_it() {
    let r = rig();
    let (a, b) = (r.full_hd(), r.full_hd());
    flip(&r.primary, Some(&a));
    let at_a = r.model.get(SURFACE);
    assert!(at_a != 0 && r.shows(at_a, &a));
    flip(&r.primary, Some(&b));
    let at_b = r.model.get(SURFACE);
    assert!(at_a != at_b && r.shows(at_a, &a) && r.shows(at_b, &b));
    // Back again: no new mapping.
    flip(&r.primary, Some(&a));
    assert_eq!(r.model.get(SURFACE), at_a);
    assert_eq!(r.card.shown[0].0.lock().len(), 2);
    // Any number of flips within a frame lets nothing go; the pages of a
    // framebuffer its client dropped stay too.
    let live = r.live_pages();
    drop(b);
    for _ in 0..5 {
        flip(&r.primary, Some(&a));
    }
    assert_eq!(r.live_pages(), live);
    r.model.tick();
    r.model.tick();
    flip(&r.primary, Some(&a));
    assert_eq!(r.live_pages(), live - 2025);
    assert_eq!(r.model.physical(at_b), r.scratch);
    assert!(r.shows(at_a, &a));
}

#[test]
fn a_commit_is_taken_by_the_next_frame() {
    let r = rig();
    let fb = r.full_hd();
    flip(&r.primary, Some(&fb));
    let st = CrtcSt::default();
    let u = CrtcUpdate {
        index: 0,
        old: &st,
        new: &st,
        modeset: false,
        s: None,
    };
    r.crtc.commit(&u);
    assert!(!r.crtc.taken());
    r.model.tick();
    assert!(r.crtc.taken());
}

#[test]
fn closing_and_leaving_bring_the_console_back() {
    let r = rig();
    let fb = r.full_hd();
    let live = r.live_pages();
    flip(&r.primary, Some(&fb));
    let cursor = r.fb(format::ARGB8888, 64, 64, 256);
    flip(&r.cursor, Some(&cursor));
    assert_ne!(r.model.get(CURSOR_BASE), 0);
    r.card.last_close();
    assert_eq!((r.model.get(SURFACE), r.model.get(CURSOR_BASE)), (0, 0));
    assert_eq!(r.model.get(0x7_0188), 7680 / 64);
    // Still held: the frame that reads it may not be over.
    assert_eq!(r.card.shown[0].0.lock().len(), 1);
    drop((fb, cursor));
    assert!(r.live_pages() > live);

    let fb = r.full_hd();
    flip(&r.primary, Some(&fb));
    assert!(r.card.release_display(&sleepable()));
    r.primary.release();
    r.cursor.release();
    drop(fb);
    assert_eq!(r.live_pages(), 0);
}

#[test]
fn a_panic_shows_the_console_at_once() {
    let r = rig();
    let fb = r.full_hd();
    flip(&r.primary, Some(&fb));
    r.card.panic_restore();
    assert_eq!(r.model.get(SURFACE), 0);
    assert_eq!(r.model.get(0x7_0180), 0x8400_2000);
}

#[test]
fn what_the_planes_refuse() {
    let r = rig();
    let primary = |fb: &Arc<Fb>| with(Some(fb), (0, 0), |u| r.primary.check(u));
    assert_eq!(primary(&r.full_hd()), Ok(()));
    let bad = Err(Errno::EINVAL);
    assert_eq!(primary(&r.fb(format::XRGB8888, 1920, 8, 7700)), bad);
    assert_eq!(primary(&r.fb(format::RGB565, 100, 8, 16448)), bad);
    assert_eq!(primary(&r.fb(format::XRGB8888, 6000, 8, 24000)), bad);

    let cursor = |fb: &Arc<Fb>, at| with(Some(fb), at, |u| r.cursor.check(u));
    let argb = |w, h, pitch| r.fb(format::ARGB8888, w, h, pitch);
    assert_eq!(cursor(&argb(64, 64, 256), (-10, 5)), Ok(()));
    assert_eq!(cursor(&argb(256, 256, 1024), (0, 0)), Ok(()));
    assert_eq!(cursor(&argb(64, 32, 256), (0, 0)), Ok(()));
    assert_eq!(cursor(&argb(64, 128, 256), (0, 0)), bad);
    assert_eq!(cursor(&argb(100, 100, 448), (0, 0)), bad);
    assert_eq!(cursor(&argb(64, 64, 512), (0, 0)), bad);

    let mode = |f: &dyn Fn(&mut Mode)| {
        let mut m = r.card.head.mode;
        f(&mut m);
        let st = |active| CrtcSt {
            active,
            mode: Some(m),
            ..CrtcSt::default()
        };
        r.crtc.check(&CrtcUpdate {
            index: 0,
            old: &st(false),
            new: &st(true),
            modeset: true,
            s: None,
        })
    };
    assert_eq!(mode(&|m| m.kind = 0), Ok(()));
    assert_eq!(mode(&|m| m.clock_khz = 148_352), Ok(()));
    assert_eq!(mode(&|m| m.clock_khz = 74_250), bad);
    assert_eq!(mode(&|m| m.vtotal = 1126), bad);
}

#[test]
fn a_display_that_is_not_plain_stays_firmwares() {
    let model = Model::new();
    let io = |m: Model| Io(Arc::new(m));
    model.write(0x7_0180, 0x8400_0400);
    let look = |m: Model| firmware(&display::read(&io(m)).unwrap()).unwrap_err();
    assert_eq!(look(model), Refused::NotPlain);
    let model = Model::new();
    model.write(0x7_0008, 0);
    assert_eq!(look(model), Refused::NotOnePicture);
    let model = Model::new();
    model.write(0x7_0190, 767 << 16 | 1023);
    assert_eq!(look(model), Refused::NotPlain);
}
