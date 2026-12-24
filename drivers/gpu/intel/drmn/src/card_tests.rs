// SPDX-License-Identifier: BSD-2-Clause
//! The card over a model of the display's registers and page table, set up as
//! firmware leaves the `OptiPlex` 3060, with buffers in host memory.

use displayport::dpcd::Rate;
use std::boxed::Box;
use std::collections::BTreeMap;
use std::prelude::rust_2024::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64};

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
    /// Whether PLLs lock.
    locks: AtomicBool,
    said: Mutex<Vec<String>>,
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
            locks: AtomicBool::new(true),
            said: Mutex::default(),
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
        let mut r = self.registers.lock().unwrap();
        r.insert(offset, value);
        let on = value >> 31;
        // The parts that answer: a pipe that runs, a port that is idle, a
        // PLL that locks, and power that comes.
        match offset {
            0x7_0008 => {
                r.insert(offset, value & !(1 << 30) | on << 30);
            }
            0x6_4100 | 0x6_4200 | 0x6_4300 => {
                r.insert(offset, value & !(1 << 7) | (on ^ 1) << 7);
            }
            0x4_5404 => {
                r.insert(offset, value | (value & 0xaaaa_aaaa) >> 1);
            }
            0x4_6014 if self.locks.load(Ordering::Relaxed) => {
                let status = r[&0x6_c060] & !(1 << 8) | on << 8;
                r.insert(0x6_c060, status);
            }
            // The mailbox's answer: refused.
            0x13_8124 => {
                r.insert(offset, 1);
            }
            _ => {}
        }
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
    fn log(&self, args: core::fmt::Arguments<'_>) {
        self.said.lock().unwrap().push(std::format!("{args}"));
    }
    fn notify_hotplug(&self, data: &str) {
        self.said.lock().unwrap().push(data.into());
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
    link: Link,
    scratch: u64,
}

/// The machine's port with a monitor.
const OUTPUTS: [Output; 1] = [Output {
    port: Port::B,
    hdmi: true,
    display_port: false,
    internal: false,
    ddc_pin: Some(1),
    aux: None,
    hdmi_level: Some(8),
    hdmi_boost: None,
    dp_boost: None,
    dp_rate: Rate::Hbr3,
}];

fn rig() -> Rig {
    let model = Arc::new(Model::new());
    let io = Io(model.clone());
    let state = display::read(&io).unwrap();
    let fw = firmware(&state).unwrap();
    let plan = gtt::handover(state.active[0].planes.iter(), STOLEN, |n| model.entry(n)).unwrap();
    let global = Arc::new(Global::take_over(io.clone(), ENTRIES, &plan).unwrap());
    let irq = Arc::new(Irq::new(io.clone(), true));
    let latency = [2, 19, 28, 32, 63, 77, 83, 99];
    let monitors = Arc::default();
    let card = create(io, global, irq, &fw, latency, &OUTPUTS, &monitors).unwrap();
    let head = Arc::clone(&card.head);
    Rig {
        pages: Box::leak(Box::default()),
        primary: Primary(Arc::clone(&head)),
        cursor: CursorPlane(Arc::clone(&head)),
        crtc: Crtc(Arc::clone(&head)),
        link: Link {
            connector: DRM_MODE_CONNECTOR_HDMIA,
            port: card.ways.first().cloned(),
            head,
        },
        scratch: plan.scratch,
        model,
        card,
    }
}

impl Rig {
    /// A client's turn, in firmware's mode.
    fn client(&self) {
        let mode = self.card.head.console.running.mode;
        self.link.enable(&sleepable(), 0, &mode);
    }

    fn size(&self) -> Option<(u32, u32)> {
        let state = display::read(&Io(self.model.clone())).unwrap();
        let a = state.active.first()?;
        Some((a.horizontal.active, a.vertical.active))
    }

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
    assert!(r.card.head.console.running.setup.is_some());
    // The whole display buffer: the plane's part, then the cursor's.
    assert_eq!(r.model.get(0x7_027c), 859 << 16);
    assert_eq!(r.model.get(0x7_017c), 891 << 16 | 860);
}

#[test]
fn a_replaced_buffer_stays_until_the_display_has_left_it() {
    let r = rig();
    r.client();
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
    assert_eq!(r.card.head.shown[0].len(), 2);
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
    r.client();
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
    r.client();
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
    assert_eq!(r.card.head.shown[0].len(), 1);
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
    r.client();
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
        let mut m = r.card.head.console.running.mode;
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
    assert_eq!(mode(&|m| m.clock_khz = 74_250), Ok(()));
    assert_eq!(mode(&|m| m.clock_khz = 675_001), bad);
    let over_hdmi = |khz| {
        r.link.check(&Mode {
            clock_khz: khz,
            ..HD
        })
    };
    assert_eq!((over_hdmi(74_250), over_hdmi(24_000)), (Ok(()), bad));
    assert_eq!(over_hdmi(594_000), bad);
    assert_eq!(r.link.check(&Mode { vtotal: 724, ..HD }), bad);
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

const HD: Mode = Mode {
    clock_khz: 74_250,
    hdisplay: 1280,
    hsync_start: 1390,
    hsync_end: 1430,
    htotal: 1650,
    hskew: 0,
    vdisplay: 720,
    vsync_start: 725,
    vsync_end: 730,
    vtotal: 750,
    vscan: 0,
    flags: DRM_MODE_FLAG_PHSYNC | DRM_MODE_FLAG_PVSYNC,
    kind: 0,
};

#[test]
fn a_clients_mode_and_the_consoles_after_it() {
    let r = rig();
    let s = sleepable();
    // As the core does it: the planes first, then the encoder.
    let fb = r.fb(format::XRGB8888, 1280, 720, 5120);
    flip(&r.primary, Some(&fb));
    assert_eq!((r.size(), r.model.get(SURFACE)), (Some((1920, 1080)), 0));
    r.link.enable(&s, 0, &HD);
    assert_eq!(r.size(), Some((1280, 720)));
    assert!(r.shows(r.model.get(SURFACE), &fb));
    assert_eq!(r.model.get(0x7_0190), 719 << 16 | 1279);

    // Asleep, and awake with the same picture.
    r.link.disable(&s);
    assert_eq!((r.size(), r.model.get(0x7_0180)), (None, 0));
    assert!(r.crtc.taken());
    let next = r.fb(format::XRGB8888, 1280, 720, 5120);
    flip(&r.primary, Some(&next));
    assert_eq!(r.model.get(0x7_0180), 0);
    r.link.enable(&s, 0, &HD);
    assert!(r.shows(r.model.get(SURFACE), &next));

    // The client goes: the worker sets the console's mode.
    r.card.last_close();
    assert_eq!(r.size(), Some((1280, 720)));
    r.card.round(&s, &mut []);
    assert_eq!((r.size(), r.model.get(SURFACE)), (Some((1920, 1080)), 0));
    assert_eq!(r.model.get(0x7_0190), 1079 << 16 | 1919);
    // The core still has the client's mode: a flip sets it anew.
    flip(&r.primary, Some(&fb));
    assert_eq!(r.model.get(SURFACE), 0);
    let st = CrtcSt {
        active: true,
        mode: Some(HD),
        ..CrtcSt::default()
    };
    r.crtc.commit(&CrtcUpdate {
        index: 0,
        old: &st,
        new: &st,
        modeset: false,
        s: Some(&s),
    });
    assert_eq!(r.size(), Some((1280, 720)));
    assert!(r.shows(r.model.get(SURFACE), &fb));
    assert_eq!(*r.model.said.lock().unwrap(), Vec::<String>::new());
}

#[test]
fn a_panic_in_another_mode_sets_the_consoles() {
    let r = rig();
    r.link.enable(&sleepable(), 0, &HD);
    r.card.panic_restore();
    assert_eq!((r.size(), r.model.get(SURFACE)), (Some((1920, 1080)), 0));
    // The same timings at half the clock are another mode.
    let half = Mode {
        clock_khz: 74_250,
        ..r.card.head.console.running.mode
    };
    let r = rig();
    r.link.enable(&sleepable(), 0, &half);
    let clock = || {
        display::read(&Io(r.model.clone())).unwrap().active[0]
            .clock_khz
            .unwrap()
    };
    assert!(clock().abs_diff(74_250) < 10);
    r.card.panic_restore();
    assert!(clock().abs_diff(148_500) < 10);
}

#[test]
fn a_mode_that_fails_leaves_no_one_waiting() {
    let r = rig();
    let s = sleepable();
    r.model.locks.store(false, Ordering::Relaxed);
    r.model.write(0x6_c060, 1);
    r.link.enable(&s, 0, &HD);
    assert_eq!(r.size(), None);
    assert_eq!(r.model.said.lock().unwrap().len(), 1);
    // No frame will come: the worker makes one up.
    r.crtc.vblank_enable(true);
    assert!(r.crtc.taken() && r.card.head.take_starved());
    // The console's fails too, and is tried again for the next client only.
    r.card.last_close();
    r.card.round(&s, &mut []);
    r.card.round(&s, &mut []);
    assert_eq!(r.model.said.lock().unwrap().len(), 2);
    r.model.locks.store(true, Ordering::Relaxed);
    r.client();
    assert_eq!(r.size(), Some((1920, 1080)));
}

#[test]
fn a_line_that_goes_down_and_up() {
    let r = rig();
    let s = sleepable();
    assert_eq!(r.link.detect(), Connection::Connected);
    // The model has no I2C: nobody answers, so firmware's mode it is.
    assert_eq!(r.link.modes().len(), 1);
    let mut watch = r.card.watch();
    let lines = r.model.get(0xc_4000);
    r.model.write(0xc_4000, lines & !(1 << 21));
    r.card.round(&s, &mut watch);
    assert_eq!(r.link.detect(), Connection::Disconnected);
    assert!(!watch[0].line);
    r.model.write(0xc_4000, lines);
    for _ in 0..20 {
        r.card.round(&s, &mut watch);
    }
    assert_eq!((watch[0].line, watch[0].tries), (true, 0));
}

#[test]
fn a_link_that_is_not_ours_keeps_its_mode() {
    // DisplayPort, on a port the table says is HDMI's only.
    let model = Arc::new(Model::new());
    model.write(0x6_0400, 0x9203_0000);
    model.write(0x6_0040, 0x8_0000);
    model.write(0x6_0044, 0x8_0000);
    let io = Io(model.clone());
    let state = display::read(&io).unwrap();
    let fw = firmware(&state).unwrap();
    assert_eq!(fw.port, Some((Port::B, Wires::DisplayPort, false)));
    let plan = gtt::handover(state.active[0].planes.iter(), STOLEN, |n| model.entry(n)).unwrap();
    let global = Arc::new(Global::take_over(io.clone(), ENTRIES, &plan).unwrap());
    let irq = Arc::new(Irq::new(io.clone(), true));
    let latency = [2, 19, 28, 32, 63, 77, 83, 99];
    let card = create(io, global, irq, &fw, latency, &OUTPUTS, &Arc::default()).unwrap();
    let link = Link {
        head: Arc::clone(&card.head),
        connector: fw.connector,
        port: None,
    };
    assert_eq!(link.detect(), Connection::Connected);
    let mode = link.modes()[0];
    let s = sleepable();
    let on = || model.get(0x7_0008) >> 31 != 0;
    link.enable(&s, 0, &mode);
    link.disable(&s);
    assert!(on());
    link.enable(&s, 0, &mode);
    card.last_close();
    card.panic_restore();
    assert!(on());
    let st = |mode| CrtcSt {
        active: true,
        mode: Some(mode),
        ..CrtcSt::default()
    };
    let check = |m| {
        Crtc(Arc::clone(&card.head)).check(&CrtcUpdate {
            index: 0,
            old: &CrtcSt::default(),
            new: &st(m),
            modeset: true,
            s: None,
        })
    };
    assert_eq!((check(mode), check(HD)), (Ok(()), Err(Errno::EINVAL)));
}
