// SPDX-License-Identifier: BSD-2-Clause
//! The engine against a model of it with a clock chip on its bus, and the
//! Radxa Dragon Q8B's own firmware setting and reading that chip through it.

extern crate std;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::vec::Vec;
use std::string::String;
use std::sync::Mutex;

use super::engine::reg;
use super::*;
use bus::i2c::Op;

/// The chip's address.
const CHIP: u32 = 0x68;
const DEPTH: usize = 16;

/// The modelled engine, and a chip with 64 registers and a pointer.
struct State {
    /// The registers that only hold what was written.
    plain: std::collections::BTreeMap<usize, u32>,
    irq: u32,
    enabled: u32,
    tx: VecDeque<u32>,
    rx: VecDeque<u32>,
    /// The command that runs, and the bytes it still has to move.
    active: Option<(u32, usize)>,
    first: bool,
    chip: [u8; 64],
    ptr: usize,
    log: Vec<String>,
    /// The target holds the clock down: nothing moves.
    stuck: bool,
    /// Canceling does nothing; aborting does.
    deaf: bool,
}

struct Model(Mutex<State>);

impl State {
    fn new() -> Self {
        let plain = [
            (reg::FW_REVISION, 0x303),
            (reg::HW_PARAM_0, 0x2010_0864),
            (reg::HW_PARAM_1, 0x2010_0864),
            (reg::SER_M_CLK_CFG, 0x21),
            (reg::SCL_COUNTERS, 0x0050_3018),
        ];
        Self {
            plain: plain.into(),
            irq: 0,
            enabled: 0,
            tx: VecDeque::new(),
            rx: VecDeque::new(),
            active: None,
            first: true,
            chip: [0; 64],
            ptr: 0,
            log: Vec::new(),
            stuck: false,
            deaf: false,
        }
    }

    /// The bus moves on.
    fn run(&mut self) {
        let Some((cmd, mut left)) = self.active else {
            return;
        };
        if self.stuck {
            return;
        }
        if cmd >> 9 & 0x7f != CHIP {
            self.irq |= reg::IRQ_NACK | reg::IRQ_CMD_DONE;
            self.active = None;
            self.tx.clear();
            return;
        }
        if cmd >> 27 == 1 {
            while left > 0 {
                let Some(w) = self.tx.pop_front() else { break };
                for b in w.to_le_bytes().into_iter().take(left) {
                    if core::mem::take(&mut self.first) {
                        self.ptr = usize::from(b);
                    } else {
                        self.chip[self.ptr % 64] = b;
                        self.ptr += 1;
                    }
                    left -= 1;
                }
            }
        } else {
            while left > 0 && self.rx.len() < DEPTH {
                let mut w = [0; 4];
                for b in w.iter_mut().take(left) {
                    *b = self.chip[self.ptr % 64];
                    self.ptr += 1;
                    left -= 1;
                }
                self.rx.push_back(u32::from_le_bytes(w));
            }
            if self.rx.len() >= self.plain[&reg::RX_WATERMARK] as usize {
                self.irq |= reg::IRQ_RX_WATERMARK;
            }
        }
        self.active = Some((cmd, left));
        if left == 0 {
            self.active = None;
            self.irq |= reg::IRQ_CMD_DONE;
        }
    }
}

impl Mmio32 for Model {
    fn read32(&self, at: usize) -> u32 {
        let mut s = self.0.lock().unwrap();
        match at {
            reg::STATUS => u32::from(s.active.is_some()),
            reg::M_IRQ_STATUS => {
                s.run();
                s.irq
            }
            reg::M_IRQ_EN => s.enabled,
            reg::TX_FIFO_STATUS => u32::try_from(s.tx.len()).unwrap(),
            reg::RX_FIFO_STATUS => u32::try_from(s.rx.len()).unwrap(),
            reg::RX_FIFO => s.rx.pop_front().expect("read of an empty FIFO"),
            _ => *s.plain.get(&at).unwrap_or_else(|| panic!("read {at:#x}")),
        }
    }

    fn write32(&self, at: usize, v: u32) {
        let mut s = self.0.lock().unwrap();
        match at {
            reg::M_IRQ_EN => s.enabled = v,
            reg::M_IRQ_EN_CLEAR => s.enabled &= !v,
            reg::M_IRQ_CLEAR => s.irq &= !v,
            reg::TX_FIFO => {
                assert!(s.tx.len() < DEPTH, "the FIFO overflows");
                s.tx.push_back(v);
            }
            reg::M_CMD0 => {
                assert!(s.active.is_none() && s.tx.is_empty(), "a command runs");
                let (read, at) = match v >> 27 {
                    1 => (false, reg::TX_TRANS_LEN),
                    2 => (true, reg::RX_TRANS_LEN),
                    op => panic!("opcode {op}"),
                };
                let len = s.plain[&at] as usize;
                s.first = !read;
                s.active = Some((v, len));
                let end = if v & reg::CMD_STRETCH != 0 { "Sr" } else { "P" };
                let dir = if read { 'R' } else { 'W' };
                s.log.push(format!("{:#x} {dir}{len} {end}", v >> 9 & 0x7f));
            }
            reg::M_CMD_CTRL => {
                s.log.push(format!("ctrl {v}"));
                if v == reg::CTRL_ABORT || !s.deaf {
                    s.active = None;
                    s.tx.clear();
                }
            }
            reg::FW_REVISION
            | reg::HW_PARAM_0
            | reg::HW_PARAM_1
            | reg::SER_M_CLK_CFG
            | reg::SCL_COUNTERS
            | reg::STATUS
            | reg::M_IRQ_STATUS => panic!("write {at:#x}"),
            _ => {
                s.plain.insert(at, v);
            }
        }
    }
}

/// The interrupt, raised by the test while a transfer waits. A hundred
/// quiet rounds are a timeout.
struct Irq {
    engine: Arc<Engine<Arc<Model>>>,
    slept: Mutex<u64>,
}

impl Wait for Irq {
    fn wait(&self, _: &Sleepable, cond: &mut dyn FnMut() -> bool, _: u64) -> bool {
        (0..100).any(|_| {
            self.engine.intr();
            cond()
        })
    }
    fn wake(&self) {}
    fn sleep_ms(&self, _: &Sleepable, ms: u64) {
        *self.slept.lock().unwrap() += ms;
    }
}

fn s() -> Sleepable {
    // SAFETY: host tests run on a thread that may block.
    unsafe { Sleepable::assume() }
}

fn setup() -> (Arc<Model>, Arc<Irq>, Bus<Arc<Model>>) {
    let m = Arc::new(Model(Mutex::new(State::new())));
    let e = Arc::new(Engine::new(Arc::clone(&m)).unwrap());
    let irq = Arc::new(Irq {
        engine: Arc::clone(&e),
        slept: Mutex::new(0),
    });
    let b = Bus::new(e, Arc::clone(&irq) as Arc<dyn Wait>);
    (m, irq, b)
}

fn msg(op: Op<'_>) -> Msg<'_> {
    Msg {
        address: 0x68,
        ten_bit: false,
        op,
    }
}

#[test]
fn an_engine_for_something_else_is_left_alone() {
    let refused = |at: usize, v: u32| {
        let mut st = State::new();
        st.plain.insert(at, v);
        let before = st.plain.clone();
        let m = Arc::new(Model(Mutex::new(st)));
        assert!(Engine::new(Arc::clone(&m)).is_err());
        assert_eq!(m.0.lock().unwrap().plain, before, "nothing written");
    };
    // A UART, none loaded, and nothing there.
    refused(reg::FW_REVISION, 0x203);
    refused(reg::FW_REVISION, 0);
    refused(reg::FW_REVISION, u32::MAX);
    refused(reg::HW_PARAM_0, 0);
    refused(reg::HW_PARAM_1, 0);
    // The Dragon's bus clock, as its firmware set it.
    assert_eq!(setup().2.speed(), 400_000);
}

#[test]
fn a_register_read_is_a_write_and_a_repeated_start() {
    let (m, _, b) = setup();
    for (i, r) in (0u8..).zip(&mut m.0.lock().unwrap().chip) {
        *r = 0x80 | i;
    }
    let mut t = [0u8; 7];
    b.transfer(&s(), &mut [msg(Op::Write(&[3])), msg(Op::Read(&mut t))])
        .unwrap();
    assert_eq!(t, [0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89]);
    let st = m.0.lock().unwrap();
    assert_eq!(st.log, ["0x68 W1 Sr", "0x68 R7 P"]);
    assert_eq!(st.enabled, 0, "no interrupt stays on");
}

#[test]
fn messages_longer_than_the_fifos() {
    let (m, irq, b) = setup();
    // The register, then 200 bytes, which wrap round the chip's 64.
    let mut data = Vec::from([0u8]);
    data.extend(0..200u8);
    b.transfer(&s(), &mut [msg(Op::Write(&data))]).unwrap();
    assert!(*irq.slept.lock().unwrap() > 0);
    let mut back = [0u8; 200];
    b.transfer(&s(), &mut [msg(Op::Write(&[0])), msg(Op::Read(&mut back))])
        .unwrap();
    let chip = m.0.lock().unwrap().chip;
    for (i, v) in back.iter().enumerate() {
        assert_eq!(*v, chip[i % 64]);
    }
    assert_eq!(chip[..8], [192, 193, 194, 195, 196, 197, 198, 199]);
}

#[test]
fn nobody_answers() {
    let (m, _, b) = setup();
    fn other(op: Op<'_>) -> Msg<'_> {
        Msg {
            address: 0x50,
            ..msg(op)
        }
    }
    let mut buf = [0u8; 2];
    let r = b.transfer(
        &s(),
        &mut [other(Op::Write(&[0])), other(Op::Read(&mut buf))],
    );
    assert_eq!(r, Err(ProviderError::NoAck));
    // The read after it was not run.
    assert_eq!(m.0.lock().unwrap().log, ["0x50 W1 Sr"]);
    let r = b.transfer(&s(), &mut [other(Op::Read(&mut buf))]);
    assert_eq!(r, Err(ProviderError::NoAck));
    let r = b.transfer(&s(), &mut [other(Op::Write(&[0; 100]))]);
    assert_eq!(r, Err(ProviderError::NoAck));
    // The bus still works.
    b.transfer(&s(), &mut [msg(Op::Write(&[0, 9]))]).unwrap();
    assert_eq!(m.0.lock().unwrap().chip[0], 9);
}

#[test]
fn a_bus_held_down_times_out_and_recovers() {
    for deaf in [false, true] {
        let (m, _, b) = setup();
        m.0.lock().unwrap().stuck = true;
        m.0.lock().unwrap().deaf = deaf;
        let r = b.transfer(&s(), &mut [msg(Op::Write(&[0, 1, 2]))]);
        assert_eq!(r, Err(ProviderError::Timeout));
        let r = b.transfer(&s(), &mut [msg(Op::Write(&[0; 100]))]);
        assert_eq!(r, Err(ProviderError::Timeout));
        let mut buf = [0u8; 2];
        let r = b.transfer(&s(), &mut [msg(Op::Read(&mut buf))]);
        assert_eq!(r, Err(ProviderError::Timeout));
        {
            let mut st = m.0.lock().unwrap();
            let aborted = st.log.iter().any(|l| l == "ctrl 2");
            assert_eq!(aborted, deaf, "aborted only when canceling fails");
            assert_eq!((st.enabled, st.tx.len()), (0, 0));
            st.stuck = false;
        }
        b.transfer(&s(), &mut [msg(Op::Write(&[5, 7]))]).unwrap();
        let chip = m.0.lock().unwrap().chip;
        assert_eq!((chip[0], chip[5]), (0, 7), "nothing stale was sent");
    }
}

#[test]
fn what_it_cannot_do_is_refused() {
    let (m, _, b) = setup();
    let refused = |m: Msg<'_>| {
        assert_eq!(b.transfer(&s(), &mut [m]), Err(ProviderError::Unsupported));
    };
    refused(msg(Op::Write(&[])));
    refused(msg(Op::Read(&mut [])));
    refused(Msg {
        address: 0x68,
        ten_bit: true,
        op: Op::Write(&[0]),
    });
    refused(Msg {
        address: 0x168,
        ten_bit: false,
        op: Op::Write(&[0]),
    });
    assert!(m.0.lock().unwrap().log.is_empty());
}

/// The Dragon's namespace, whose fields on the bus `IC13` reach the modelled
/// engine as the kernel's do.
struct Board {
    machine: acpi_corpus::Machine,
    bus: iicbus::acpi_space::SpaceHandler,
}

impl aml::Host for Board {
    fn read(&mut self, a: &aml::RegionAccess) -> Result<u64, aml::HostError> {
        self.machine.read(a)
    }
    fn write(&mut self, a: &aml::RegionAccess, v: u64) -> Result<(), aml::HostError> {
        self.machine.write(a, v)
    }
    fn transfer(&mut self, r: &aml::BufferTransfer<'_>) -> Result<Vec<u8>, aml::HostError> {
        acpi::opregion::RegionHandler::transfer(&self.bus, &s(), r)
    }
}

/// The firmware's own methods set and read the chip, through `acpi_tad`, the
/// region handler and this driver.
#[test]
fn the_dragons_firmware_reads_and_sets_its_clock() {
    use abi::errno::Errno;
    let (mut i, machine) = acpi_corpus::load("radxa-q8b");
    let (m, _, b) = setup();
    let mut h = Board {
        machine,
        bus: iicbus::acpi_space::SpaceHandler::new(bus::i2c::I2cSource::new(Arc::new(b))),
    };
    let node = |i: &aml::Interpreter, p: &str| i.lookup(&aml::AmlPath::parse(p).unwrap()).unwrap();
    let (tad, ctl) = (node(&i, "\\_SB.IRTC"), node(&i, "\\_SB.IC13"));
    assert!(acpi_tad::has_time(&mut i, &mut h, tad));
    let t = clock::DateTime {
        year: 2026,
        month: 12,
        day: 26,
        hour: 21,
        minute: 34,
        second: 56,
        nanosecond: 0,
    };
    // Before the bus is there, firmware has no time and sets none.
    assert_eq!(acpi_tad::get(&mut i, &mut h, tad), Err(Errno::EINVAL));
    assert_eq!(acpi_tad::set(&mut i, &mut h, tad, &t), Err(Errno::EIO));
    assert!(m.0.lock().unwrap().log.is_empty());
    let (ran, failed) = i.install_handler(ctl, aml::RegionSpace::GenericSerialBus, &mut h);
    assert_eq!((ran, failed.len()), (1, 0));

    acpi_tad::set(&mut i, &mut h, tad, &t).unwrap();
    {
        let st = m.0.lock().unwrap();
        // A Saturday, the seventh day.
        assert_eq!(st.chip[..8], [0x56, 0x34, 0x21, 7, 0x26, 0x12, 0x26, 0]);
        assert_eq!(st.log, ["0x68 W8 P"]);
    }
    assert_eq!(acpi_tad::get(&mut i, &mut h, tad), Ok(t));
    assert_eq!(m.0.lock().unwrap().log[1..], ["0x68 W1 Sr", "0x68 R7 P"]);
    // 1970 is not a year the chip can have.
    let old = clock::DateTime { year: 1970, ..t };
    assert_eq!(acpi_tad::set(&mut i, &mut h, tad, &old), Err(Errno::EIO));
    assert_eq!(acpi_tad::get(&mut i, &mut h, tad), Ok(t));
    // A clock that stopped, and registers that hold no time.
    for (at, v) in [(0, 0xd6), (1, 0x6a), (2, 0x24), (4, 0), (5, 0x13)] {
        let was = m.0.lock().unwrap().chip[at];
        m.0.lock().unwrap().chip[at] = v;
        let r = acpi_tad::get(&mut i, &mut h, tad);
        assert_eq!(r, Err(Errno::EINVAL), "register {at} = {v:#x}");
        m.0.lock().unwrap().chip[at] = was;
    }
    // A chip that does not answer, and then does.
    m.0.lock().unwrap().stuck = true;
    assert_eq!(acpi_tad::get(&mut i, &mut h, tad), Err(Errno::EINVAL));
    assert_eq!(acpi_tad::set(&mut i, &mut h, tad, &t), Err(Errno::EIO));
    m.0.lock().unwrap().stuck = false;
    assert_eq!(acpi_tad::get(&mut i, &mut h, tad), Ok(t));
}
