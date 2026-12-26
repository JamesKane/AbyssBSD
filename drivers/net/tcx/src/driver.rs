// SPDX-License-Identifier: BSD-2-Clause
//! `tcxN`: the PCI driver and its interface, one port of the chip.
//!
//! - **The chip's registers:** clocks, resets, SerDes modes and the PHYs' reset
//!   pins of both ports are decoded by the first function's window alone. That
//!   function's `start` lends the window ([`Lent`]) and its `stop` takes it
//!   back; the second finds it by the functions' common address. Starts run in
//!   the bus's order, attaches do not, so **`attach` touches no register**. With
//!   the first port's driver gone the second goes on at the speed it has, and is
//!   without a link once that changes.
//! - `attach` maps the windows and allocates the rings (which must not cross
//!   4 GiB) and a buffer for each descriptor, and takes one MSI.
//! - `start` clocks the port, takes the station address the firmware left (or
//!   makes a local one), sets the port up, and attaches the interface. If the
//!   MAC resets but the PHY does not come up, the tick tries again: a fault of
//!   the first port's PHY does not take the chip's registers from the second.
//! - The interrupt's filter holds the port's interrupt back; its thread takes
//!   received frames, reaps sent ones, and lets it through again. A bus error
//!   reinitializes the port.
//! - A thread ticks once a second: it asks the PHY for the link and follows its
//!   speed, reaps sent frames, counts the transmit watchdog down ([`nicwatch`]),
//!   takes received frames that waited a whole second, retries a port that is
//!   down, and stops touching a chip whose registers read all ones.
//! - The `core` mutex serializes the interrupt thread, the tick, and everything
//!   on the management bus; senders take only the transmit ring's lock.
//! - A frame to send is copied into the buffer of the descriptor it takes, and
//!   received frames are copied out of theirs, so DMA memory holds only device
//!   payload.
//!
//! Not done: transmit checksums and TSO (the stack computes the checksums),
//! more than one queue, jumbo frames, VLAN tag offload, wake on LAN, half
//! duplex.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use abi::net::{ifcap, iff};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::PciId;
use irq::Filter;
use mbuf::{Chain, NoBufs, Packet, PktHdr, csum, flags};
use net::link::{Link, Media, ifm};
use net::netif::{Ether, Port as NetPort};
use net::{Family, Vnet};
use nicwatch::{self as health, RxWatch, TxWatchdog, UpDown};
use pci::bus::{Messages, PciChild};
use regs::Bytes;
use sched::lock::{LockClass, Mutex};
use sched::{IrqCx, Sleepable, Thread, WaitQueue};
use sync::SpinLock;
use vm::dma::{DmaCoherent, DmaConstraints, DmaTag};

use crate::hw::{self, FIRST_SPEED, HwError, LinkState, Port, Regs, Sfr, Speed};
use crate::regs as r;
use crate::ring::{self, DESC_BYTES, DESCS, Frame, MIN_FRAME, RxRing, SLOT, TxRing, WORDS};

/// Slots per DMA chunk (32 KiB each), on either ring.
const SLOTS_PER_CHUNK: usize = 16;
/// Frames taken per pass of the interrupt thread.
const RX_BUDGET: usize = 256;
/// `ETHERMTU`.
const ETHERMTU: u32 = 1500;
/// The tick's period.
const TICK_NS: u64 = 1_000_000_000;
/// The longest wait between attempts to bring up a port that failed to:
/// 2^6 = 64 ticks.
const RETRY_SHIFT: u64 = 6;
/// The chip's DMA window onto the host's memory is 2^36 bytes.
const ADDR_BITS: u8 = 36;
/// How long the PHY is held in reset, and left alone after it.
const PHY_HOLD_MS: u64 = 11;
const PHY_WAKE_MS: u64 = 70;

static CORE_LOCK: LockClass = LockClass::new("tcx core", 500);

/// The memory windows, in the order the function has them: the DMA translation,
/// the chip's own memory (not used), and the registers.
const WINDOW_TAMAP: usize = 0;
const WINDOW_REGS: usize = 2;

/// Whether the port runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State {
    /// Frames flow.
    Running = 0,
    /// Being initialized, or failed to be: the tick tries again.
    Down = 1,
    /// Gone from the bus: nothing touches it again.
    Gone = 2,
    /// Detaching.
    Stopped = 3,
    /// Stopped, the interface being down: [`Shared::follow`] starts it.
    Off = 4,
}

impl State {
    const fn of(v: u8) -> Self {
        match v {
            0 => Self::Running,
            1 => Self::Down,
            2 => Self::Gone,
            4 => Self::Off,
            _ => Self::Stopped,
        }
    }
}

/// A register window.
#[derive(Clone, Debug)]
pub struct Bar(Arc<MmioGrant<Bytes>>);

impl Regs for Bar {
    fn read32(&self, off: usize) -> u32 {
        self.0.read32(off)
    }
    fn write32(&self, off: usize, v: u32) {
        self.0.write32(off, v);
    }
    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }
}

/// Where a chip is: what its functions' addresses have in common.
type ChipAt = (u32, u8, u8);

/// A chip's first window, while the driver of its first function lends it. The
/// lock makes a change whole with respect to the other port.
#[derive(Debug)]
pub struct Lent(SpinLock<Option<Bar>>);

/// The chips seen. An entry outlives its driver: the second port's holds it
/// still when the first port's comes back.
static CHIPS: SpinLock<Vec<(ChipAt, Arc<Lent>)>> = SpinLock::new(Vec::new());

fn chip_at(at: ChipAt) -> Arc<Lent> {
    let new = Arc::new(Lent(SpinLock::new(None)));
    let mut chips = CHIPS.lock();
    if let Some((_, c)) = chips.iter().find(|(a, _)| *a == at) {
        return Arc::clone(c);
    }
    chips.push((at, Arc::clone(&new)));
    new
}

impl Sfr for Arc<Lent> {
    fn read(&self, off: usize) -> Option<u32> {
        let g = self.0.lock();
        Some(g.as_ref()?.read32(off))
    }

    fn update(&self, off: usize, mask: u32, v: u32) -> Option<()> {
        let g = self.0.lock();
        let bar = g.as_ref()?;
        bar.write32(off, bar.read32(off) & !mask | v & mask);
        // The other function's window is not ordered after this one's: the
        // write is at the device once it reads back, and what this port does
        // next waits for that.
        let _ = bar.read32(off);
        hal::dma::read_barrier();
        Some(())
    }
}

/// A ring's descriptors in DMA memory.
struct Descs(DmaCoherent<u32>);

impl ring::Words for Descs {
    fn get(&self, d: usize, w: usize) -> u32 {
        u32::from_le(self.0.read(d * WORDS + w))
    }
    fn set(&self, d: usize, w: usize, v: u32) {
        self.0.write(d * WORDS + w, v.to_le());
    }
}

/// Slot `slot`'s bus address.
fn slot_bus(chunks: &[DmaCoherent<u8>], slot: usize) -> u64 {
    chunks[slot / SLOTS_PER_CHUNK].bus_addr() + ((slot % SLOTS_PER_CHUNK) * SLOT) as u64
}

struct Rx {
    ring: RxRing,
    descs: Descs,
    slots: Vec<DmaCoherent<u8>>,
    /// Descriptors taken so far, for the stall check.
    taken: u64,
}

impl Rx {
    /// Posts the buffers afresh, the controller stopped; the tail to write.
    fn reset(&mut self) -> usize {
        let Self {
            ring, descs, slots, ..
        } = self;
        ring.fill(descs, |s| slot_bus(slots, s))
    }

    /// The next returned descriptor's frame, copied into `buf`, its buffer
    /// posted again: what it was, and the tail to write.
    fn take(&mut self, buf: &mut [u8; SLOT]) -> Option<(Frame, usize)> {
        let Self {
            ring,
            descs,
            slots,
            taken,
        } = self;
        let (i, frame) = ring.take(descs)?;
        *taken += 1;
        if let Frame::Good { len, .. } = frame {
            slots[i / SLOTS_PER_CHUNK].copy_to_slice((i % SLOTS_PER_CHUNK) * SLOT, &mut buf[..len]);
        }
        Some((frame, ring.refill(descs, |s| slot_bus(slots, s))))
    }
}

struct Tx {
    ring: TxRing,
    descs: Descs,
    /// Each descriptor's buffer.
    slots: Vec<DmaCoherent<u8>>,
    wd: TxWatchdog,
}

impl Tx {
    /// Frees what the controller has sent, and rearms or disarms the
    /// watchdog.
    fn reap(&mut self) {
        let progress = self.ring.reap(&self.descs) > 0;
        self.wd.reaped(progress, self.ring.in_flight() > 0);
    }

    /// Empties the ring, the controller stopped.
    fn reset(&mut self) {
        self.ring.init(&self.descs);
        self.wd.clear();
    }
}

/// What the `core` mutex holds: the tick's memory.
struct Core {
    rx: RxWatch,
    /// Initializations failed in a row, and ticks until the next try.
    failures: u64,
    retry_in: u64,
    /// Failures to run at the PHY's speed, or to ask it.
    link_failures: u64,
}

/// What the interface and the interrupt share.
pub struct Shared {
    hw: Port<Bar, Arc<Lent>>,
    rx: SpinLock<Rx>,
    tx: SpinLock<Tx>,
    port: Arc<NetPort>,
    /// The interface's flags and multicast groups, for the filter.
    filter: SpinLock<(u32, Vec<[u8; 6]>)>,
    unit: u32,
    lladdr: SpinLock<[u8; 6]>,
    rx_bus: u64,
    tx_bus: u64,
    /// The interface went down or up.
    updown: UpDown,
    /// A [`State`]; changed under the transmit ring's lock.
    state: AtomicU8,
    /// The link as the port runs it ([`link_code`]): asking the PHY takes the
    /// `core` lock, which those who want to know may not sleep on.
    link: AtomicU8,
    /// Serializes the interrupt thread, the tick, initialization, and the
    /// management bus.
    core: Mutex<Core>,
    /// Wakes the tick thread.
    wake: WaitQueue,
}

impl core::fmt::Debug for Shared {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Shared")
            .field("unit", &self.unit)
            .finish_non_exhaustive()
    }
}

const fn link_code(l: LinkState) -> u8 {
    match l {
        None => 0,
        Some(Speed::M10) => 1,
        Some(Speed::M100) => 2,
        Some(Speed::M1000) => 3,
        Some(Speed::M2500) => 4,
    }
}

const fn link_from(code: u8) -> LinkState {
    match code {
        1 => Some(Speed::M10),
        2 => Some(Speed::M100),
        3 => Some(Speed::M1000),
        4 => Some(Speed::M2500),
        _ => None,
    }
}

impl Shared {
    fn state(&self) -> State {
        State::of(self.state.load(Ordering::Acquire))
    }

    /// Sets the state, the transmit ring's lock held (`_tx`), so no sender
    /// is between its check and the doorbell; the old state.
    fn set_state(&self, _tx: &mut Tx, s: State) -> State {
        State::of(self.state.swap(s as u8, Ordering::AcqRel))
    }

    fn log(&self, msg: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("tcx{}: {msg}", self.unit));
    }

    /// Programs the receive filter from the interface's state.
    fn apply_filter(&self) {
        let f = self.filter.lock();
        if self.state() == State::Running {
            self.program_filter(&f);
        }
    }

    fn program_filter(&self, (fl, groups): &(u32, Vec<[u8; 6]>)) {
        self.hw
            .set_filter(fl & iff::PROMISC != 0, fl & iff::ALLMULTI != 0, groups);
    }

    fn link(&self) -> LinkState {
        match self.state() {
            State::Running => link_from(self.link.load(Ordering::Acquire)),
            _ => None,
        }
    }

    fn set_link(&self, l: LinkState) {
        self.link.store(link_code(l), Ordering::Release);
    }

    /// The controller left the bus: says so once, and nothing touches it
    /// again.
    fn gone(&self) {
        let was = {
            let mut tx = self.tx.lock();
            let was = self.state();
            if matches!(was, State::Running | State::Down | State::Off) {
                self.set_state(&mut tx, State::Gone);
            }
            was
        };
        if matches!(was, State::Running | State::Down | State::Off) {
            self.log(format_args!("{}", health::MSG_GONE));
        }
    }

    /// Brings the port up from reset, with fresh rings and the PHY
    /// negotiating anew. The SerDes comes first: the MAC's reset needs its
    /// clocks, and the PHY's management bus is the MAC's.
    fn bring_up(&self, s: &Sleepable) -> Result<(), HwError> {
        self.set_link(None);
        self.hw.clocks_on()?;
        self.hw.phy_reset(true)?;
        self.hw.set_serdes(FIRST_SPEED)?;
        self.hw.reset(*self.lladdr.lock())?;
        bus::manager().sleep_ms(s, PHY_HOLD_MS);
        self.hw.phy_reset(false)?;
        bus::manager().sleep_ms(s, PHY_WAKE_MS);
        self.hw.phy_init()?;
        self.tx.lock().reset();
        let tail = self.rx.lock().reset();
        self.hw.start(self.tx_bus, self.rx_bus, tail);
        Ok(())
    }

    /// Initializes the port, the `core` lock held: the interrupt thread and
    /// the tick wait, senders see it down and send nothing.
    fn reinit(&self, core: &mut Core, s: &Sleepable) {
        {
            let mut tx = self.tx.lock();
            if !matches!(self.state(), State::Running | State::Down) {
                return;
            }
            self.set_state(&mut tx, State::Down);
            tx.wd.clear();
        }
        core.rx.clear();
        if !self.hw.responding() {
            self.gone();
            return;
        }
        if let Err(e) = self.bring_up(s) {
            if !self.hw.responding() {
                self.gone();
                return;
            }
            core.failures += 1;
            core.retry_in = 1u64 << core.failures.min(RETRY_SHIFT);
            if health::report(core.failures) {
                self.log(format_args!(
                    "{}: {e:?} ({} in a row)",
                    health::MSG_INIT_FAILED,
                    core.failures
                ));
            }
            return;
        }
        core.failures = 0;
        self.program_filter(&self.filter.lock());
        {
            // Unless detach began meanwhile.
            let mut tx = self.tx.lock();
            if self.state() == State::Down {
                self.set_state(&mut tx, State::Running);
            }
        }
        self.hw.unmask();
        self.apply_filter();
    }

    /// Asks the PHY for the link and runs the port at its speed, the `core`
    /// lock held. A link that went and came back since the last tick is a new
    /// one: the PHY's buffers want their reset all the same.
    fn follow_link(&self, core: &mut Core) {
        let was = link_from(self.link.load(Ordering::Acquire));
        let done = self.hw.link().and_then(|(now, held)| {
            if now == was && (held || now.is_none()) {
                return Ok(now);
            }
            self.set_link(None);
            if was.is_some() {
                self.hw.link_down()?;
            }
            if let Some(speed) = now {
                self.hw.link_up(speed)?;
            }
            Ok(now)
        });
        match done {
            Ok(now) => {
                core.link_failures = 0;
                self.set_link(now);
            }
            Err(e) => {
                self.set_link(None);
                core.link_failures += 1;
                if health::report(core.link_failures) {
                    let n = core.link_failures;
                    self.log(format_args!("[ERR] link: {e:?} ({n} in a row)"));
                }
            }
        }
    }

    /// The interrupt thread's work: reads what is pending, takes received
    /// frames (delivered with the `core` lock let go), reaps sent ones, and
    /// lets the interrupt through again once nothing is: what comes after the
    /// last look is still pending then, and interrupts. A port that stopped
    /// running stays masked. With `look` it looks for frames whatever is
    /// pending: they have waited without an interrupt.
    fn service(&self, s: &Sleepable, mut look: bool) {
        let mut g = self.core.lock(s);
        while self.state() == State::Running {
            let st = self.hw.ack();
            if !health::responding(st) {
                self.gone();
                drop(g);
                self.port.link_state(false);
                return;
            }
            if st & r::CH_INT_ON & !r::CH_SUMMARY == 0 && !look {
                self.hw.unmask();
                return;
            }
            if st & r::CH_FBE != 0 {
                self.log(format_args!("{}", health::MSG_SYSTEM_ERR));
                self.reinit(&mut g, s);
                drop(g);
                self.port.link_state(self.link().is_some());
                return;
            }
            look = false;
            self.tx.lock().reap();
            loop {
                let (frames, more) = self.rx_take();
                drop(g);
                self.deliver(frames);
                if more {
                    sched::yield_now();
                }
                g = self.core.lock(s);
                if !more || self.state() != State::Running {
                    break;
                }
            }
        }
    }

    /// Stops the port for a down interface, the `core` lock held: senders
    /// and the interrupt thread see it off, and the tick leaves it alone. The
    /// PHY is powered down, so the other end sees the link go.
    fn halt(&self, core: &mut Core) {
        {
            let mut tx = self.tx.lock();
            if !matches!(self.state(), State::Running | State::Down) {
                return;
            }
            self.set_state(&mut tx, State::Off);
            tx.wd.clear();
        }
        core.rx.clear();
        core.failures = 0;
        core.retry_in = 0;
        self.set_link(None);
        if !self.hw.responding() {
            self.gone();
            return;
        }
        // The rings are filled afresh, after a reset that finished, before
        // anything uses them again.
        let _ = self.hw.stop(*self.lladdr.lock());
        self.hw.phy_off();
    }

    /// The interface went down, or is up again (`SIOCSIFFLAGS`), done in the
    /// tick thread: stops the port, or starts it afresh, its link negotiated
    /// anew.
    fn follow(&self, s: &Sleepable) {
        let mut g = self.core.lock(s);
        if self.updown.take_stop() {
            self.halt(&mut g);
        }
        if self.updown.start(self.state() == State::Off) {
            {
                // Unless detach began meanwhile.
                let mut tx = self.tx.lock();
                if self.state() != State::Off {
                    return;
                }
                self.set_state(&mut tx, State::Down);
            }
            self.reinit(&mut g, s);
            drop(g);
            self.port.link_state(false);
        }
    }

    /// The once-a-second tick (see the module's text).
    fn tick(&self, s: &Sleepable) {
        let mut g = self.core.lock(s);
        match self.state() {
            State::Running => {}
            State::Down => {
                if g.retry_in > 1 {
                    g.retry_in -= 1;
                } else {
                    self.reinit(&mut g, s);
                }
                return;
            }
            State::Off | State::Gone | State::Stopped => return,
        }
        if !self.hw.responding() {
            self.gone();
            drop(g);
            self.port.link_state(false);
            return;
        }
        let fire = {
            let mut tx = self.tx.lock();
            tx.reap();
            tx.wd.tick()
        };
        let (waiting, taken) = {
            let rx = self.rx.lock();
            (rx.ring.ready(&rx.descs), rx.taken)
        };
        let stall = g.rx.check(waiting, taken);
        if fire {
            self.log(format_args!("{}", health::MSG_TX_TIMEOUT));
            self.port.stats.oerrors.add(1);
            self.reinit(&mut g, s);
        } else {
            self.follow_link(&mut g);
        }
        drop(g);
        self.port.link_state(self.link().is_some());
        if let Some(n) = stall
            && !fire
        {
            if health::report(n) {
                self.log(format_args!("{} ({n} so far)", health::MSG_RX_STALL));
            }
            self.hw.mask();
            self.service(s, true);
        }
    }

    /// Takes up to a budget of received frames; whether more may be
    /// waiting.
    fn rx_take(&self) -> (Vec<Packet>, bool) {
        let mut frames: Vec<Packet> = Vec::new();
        let mut buf = [0u8; SLOT];
        let mut rx = self.rx.lock();
        for _ in 0..RX_BUDGET {
            let Some((frame, tail)) = rx.take(&mut buf) else {
                return (frames, false);
            };
            self.hw.rx_tail(self.rx_bus, tail);
            let (len, sums) = match frame {
                Frame::Nothing => continue,
                Frame::Bad => {
                    self.port.stats.ierrors.add(1);
                    continue;
                }
                Frame::Good { len, csum } => (len, csum),
            };
            let Ok(data) = Chain::from_slice(&buf[..len]) else {
                self.port.stats.iqdrops.add(1);
                continue;
            };
            let mut hdr = PktHdr::default();
            if sums.ip {
                hdr.csum_flags |= csum::IP_CHECKED | csum::IP_VALID;
            }
            if sums.l4 && !ring::is_fragment(&buf[..len]) {
                hdr.csum_flags |= csum::DATA_VALID | csum::PSEUDO_HDR;
                hdr.csum_data = 0xffff;
            }
            frames.push(Packet { hdr, data });
        }
        (frames, true)
    }

    /// Hands received frames to the stack (`if_input`).
    fn deliver(&self, frames: Vec<Packet>) {
        if frames.is_empty() {
            return;
        }
        let batch = net::defer::begin();
        for m in frames {
            self.port.stats.ipackets.add(1);
            self.port.stats.ibytes.add(m.len() as u64);
            self.port.input(m);
        }
        drop(batch);
    }

    /// Sends frame `m`, copied into the buffer of the descriptor it takes.
    fn send(&self, m: Packet) -> Result<(), NoBufs> {
        let len = m.len();
        if len == 0 || len > ring::MAX_FRAME {
            return Err(NoBufs);
        }
        let mcast = m.hdr.flags & (flags::BCAST | flags::MCAST) != 0;
        self.port.tap.ether_mtap(&m, net::bpf::Way::Out);
        let mut tx = self.tx.lock();
        // Nothing reaches a chip that is not running.
        if self.state() != State::Running {
            return Err(NoBufs);
        }
        if tx.ring.next().is_none() {
            tx.reap();
        }
        // The descriptor is free, and so is its buffer.
        let d = tx.ring.next().ok_or(NoBufs)?;
        let chunk = &tx.slots[d / SLOTS_PER_CHUNK];
        let mut at = (d % SLOTS_PER_CHUNK) * SLOT;
        for seg in m.data.segments() {
            seg.copy_to_dma(chunk, at);
            at += seg.len();
        }
        let sent = len.max(MIN_FRAME);
        chunk.copy_from_slice(at, &[0u8; MIN_FRAME][..sent - len]);
        let bus = slot_bus(&tx.slots, d);
        let tail = {
            let Tx { ring, descs, .. } = &mut *tx;
            ring.push(descs, bus, u32::try_from(sent).unwrap_or(0))
        };
        tx.wd.queued();
        self.hw.tx_tail(self.tx_bus, tail);
        drop(tx);
        let st = &self.port.stats;
        st.opackets.add(1);
        st.obytes.add(len as u64);
        if mcast {
            st.omcasts.add(1);
        }
        Ok(())
    }

    /// The media words `SIOCGIFMEDIA` reports.
    fn media(&self) -> Media {
        let l = self.link();
        let active = match l {
            None => ifm::NONE,
            Some(Speed::M10) => ifm::FDX | ifm::T10,
            Some(Speed::M100) => ifm::FDX | ifm::TX100,
            Some(Speed::M1000) => ifm::FDX | ifm::T1000,
            Some(Speed::M2500) => ifm::FDX | ifm::T2500,
        };
        Media {
            current: ifm::ETHER | ifm::AUTO,
            active: ifm::ETHER | active,
            status: ifm::AVALID | if l.is_some() { ifm::ACTIVE } else { 0 },
            supported: ifm::ETHER | ifm::AUTO,
        }
    }
}

/// The interface's device.
struct Iface(Arc<Shared>);

impl Link for Iface {
    fn transmit(
        &self,
        _vnet: &Arc<Vnet>,
        _index: u16,
        _family: Option<Family>,
        m: Packet,
    ) -> Result<(), NoBufs> {
        self.0
            .send(m)
            .inspect_err(|_| self.0.port.stats.oerrors.add(1))
    }

    fn media(&self) -> Option<Media> {
        Some(self.0.media())
    }

    fn moved(&self, vnet: &Arc<Vnet>, index: u16) {
        self.0.port.moved(vnet, index);
    }

    fn runs_while_up(&self) -> bool {
        true
    }

    fn link_status(&self) -> Option<bool> {
        // About to restart, its link is not what it was.
        let off = self.0.state() == State::Off;
        Some(!self.0.updown.pending(off) && self.0.link().is_some())
    }

    fn flags_changed(&self, fl: u32) {
        self.0.filter.lock().0 = fl;
        self.0.apply_filter();
        if self.0.updown.set(fl & iff::UP != 0) {
            self.0.wake.wake_all();
        }
    }

    fn multicast_changed(&self, groups: &[[u8; 6]]) {
        self.0.filter.lock().1 = groups.to_vec();
        self.0.apply_filter();
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A `tcxN` instance.
pub struct Tcx {
    shared: Arc<Shared>,
    child: Arc<PciChild>,
    /// The window of the DMA translation.
    tamap: Bar,
    /// The chip's registers, and on its first function what it lends.
    chip: Arc<Lent>,
    lends: Option<Bar>,
    /// The port has clocks: before that no register of it may be touched.
    clocked: AtomicBool,
    line: SpinLock<Option<IrqLine>>,
    /// The tick thread.
    ticker: SpinLock<Option<Arc<Thread>>>,
    _messages: Messages,
}

impl core::fmt::Debug for Tcx {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Tcx").finish_non_exhaustive()
    }
}

fn filter(d: &Tcx, _: usize, _: &IrqCx) -> Filter {
    if d.shared.state() == State::Gone {
        return Filter::Handled;
    }
    d.shared.hw.mask();
    Filter::Schedule
}

fn handler(d: &Tcx, _: usize, s: &Sleepable) {
    d.shared.service(s, false);
}

/// A valid unicast station address, or a local one from the unit.
pub(crate) fn station(a: [u8; 6], unit: u32) -> [u8; 6] {
    if a != [0; 6] && a[0] & 1 == 0 {
        return a;
    }
    let u = unit.to_be_bytes();
    net::link::random_addr([0x58, 0x9c, u[0], u[1], u[2], u[3]])
}

const DESCRIPTION: &str = "Toshiba TC956x 2.5G Ethernet";

impl Driver for Tcx {
    const NAME: &'static str = "tcx";
    const IDS: Ids = Ids::Pci(&[PciId::device(0x1179, 0x0220)]);
    const CONCURRENCY: bus::Concurrency = bus::Concurrency::Concurrent;

    fn describe(_: &Ident) -> String {
        DESCRIPTION.into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let child = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        let at = child.function.addr;
        if at.function > 1 {
            return Err(AttachError::Decline);
        }
        let tamap = Bar(Arc::new(cx.mmio_bytes(WINDOW_TAMAP)?));
        let bar = Bar(Arc::new(cx.mmio_bytes(WINDOW_REGS)?));
        child.enable_memory();
        let ring_bytes = DESCS * DESC_BYTES;
        let ring_tag = cx.dma_tag(DmaConstraints {
            addr_bits: ADDR_BITS,
            align: ring_bytes as u64,
            ..DmaConstraints::UNLIMITED
        })?;
        let tag: DmaTag = cx.dma_tag(DmaConstraints {
            addr_bits: ADDR_BITS,
            ..DmaConstraints::UNLIMITED
        })?;
        let nomem = |_| AttachError::NoMemory;
        let descs = || {
            let d = ring_tag.coherent::<u32>(DESCS * WORDS).map_err(nomem)?;
            Ok::<_, AttachError>(Descs(d))
        };
        let slots = || {
            (0..DESCS / SLOTS_PER_CHUNK)
                .map(|_| tag.coherent::<u8>(SLOT * SLOTS_PER_CHUNK))
                .collect::<Result<Vec<_>, _>>()
                .map_err(nomem)
        };
        let rx = Rx {
            ring: RxRing::default(),
            descs: descs()?,
            slots: slots()?,
            taken: 0,
        };
        let tx = Tx {
            ring: TxRing::default(),
            descs: descs()?,
            slots: slots()?,
            wd: TxWatchdog::default(),
        };
        let (rx_bus, tx_bus) = (rx.descs.0.bus_addr(), tx.descs.0.bus_addr());
        let (line, messages) = pci::bus::msi_line(cx).map_err(|_| AttachError::Device("no MSI"))?;
        let chip = chip_at((at.domain, at.bus, at.slot));
        let shared = Arc::new(Shared {
            hw: Port::new(bar.clone(), Arc::clone(&chip), at.function),
            rx: SpinLock::new(rx),
            tx: SpinLock::new(tx),
            port: NetPort::new(),
            filter: SpinLock::new((0, Vec::new())),
            unit: cx.unit(),
            lladdr: SpinLock::new([0; 6]),
            rx_bus,
            tx_bus,
            updown: UpDown::new(),
            state: AtomicU8::new(State::Down as u8),
            link: AtomicU8::new(link_code(None)),
            core: Mutex::new(
                &CORE_LOCK,
                Core {
                    rx: RxWatch::default(),
                    failures: 0,
                    retry_in: 0,
                    link_failures: 0,
                },
            ),
            wake: WaitQueue::new(),
        });
        Ok(Self {
            shared,
            child,
            tamap,
            chip,
            lends: (at.function == 0).then_some(bar),
            clocked: AtomicBool::new(false),
            line: SpinLock::new(Some(line)),
            ticker: SpinLock::new(None),
            _messages: messages,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let sh = &self.shared;
        if let Some(bar) = &self.lends {
            *self.chip.0.lock() = Some(bar.clone());
        }
        sh.hw
            .clocks_on()
            .map_err(|_| AttachError::Device("the chip's first function has no driver"))?;
        self.clocked.store(true, Ordering::Release);
        if !sh.hw.responding() {
            return Err(AttachError::Device("controller does not respond"));
        }
        let lladdr = station(sh.hw.mac_address(), sh.unit);
        *sh.lladdr.lock() = lladdr;
        hw::map_host(&self.tamap);
        if let Some(line) = self.line.lock().take() {
            cx.interrupt(line, Some(filter), Some(handler), 0)?;
        }
        let s = cx.sleepable();
        // Until its reset the MAC may have the firmware's addresses.
        sh.hw
            .set_serdes(FIRST_SPEED)
            .and_then(|()| sh.hw.reset(lladdr))
            .map_err(|_| AttachError::Device("the controller did not reset"))?;
        self.child.set_bus_master(true);
        sh.reinit(&mut sh.core.lock(s), s);
        let caps = ifcap::RXCSUM | ifcap::VLAN_MTU | ifcap::LINKSTATE;
        let info = Ether {
            dname: "tcx",
            unit: i32::try_from(sh.unit).unwrap_or(0),
            lladdr,
            mtu: ETHERMTU,
            capabilities: caps,
            capenable: caps,
            hwassist: 0,
            baudrate: 2_500_000_000,
        };
        let name = net::netif::attach_ether(&info, &sh.port, Arc::new(Iface(Arc::clone(sh))));
        let m = lladdr;
        bus::manager().log(format_args!(
            "{name}: Ethernet address: {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            m[0], m[1], m[2], m[3], m[4], m[5]
        ));
        let tick = Arc::clone(sh);
        let t = sched::Builder::new(&alloc::format!("{name} tick"))
            .priority(sched::Priority::KERNEL)
            .spawn(move |s| {
                let stopped = || tick.state() == State::Stopped;
                loop {
                    let asked = || tick.updown.pending(tick.state() == State::Off);
                    let mut done = || stopped() || asked();
                    bus::manager().wait_timeout(s, &tick.wake, &mut done, TICK_NS);
                    if stopped() {
                        break;
                    }
                    if asked() {
                        // The link gets a tick's time before it is read.
                        tick.follow(s);
                        continue;
                    }
                    tick.tick(s);
                }
            })
            .map_err(|_| AttachError::NoMemory)?;
        *self.ticker.lock() = Some(t);
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let s = cx.sleepable();
        let sh = &self.shared;
        let was = {
            let mut tx = sh.tx.lock();
            sh.set_state(&mut tx, State::Stopped)
        };
        sh.wake.wake_all();
        let t = self.ticker.lock().take();
        if let Some(t) = t {
            t.join(s);
        }
        net::netif::detach(&sh.port);
        // The interrupt thread done with the chip.
        let core = sh.core.lock(s);
        let quiet = if !self.clocked.load(Ordering::Acquire) {
            // It never had the bus.
            true
        } else if was == State::Gone {
            false
        } else {
            let reset = sh.hw.stop(*sh.lladdr.lock()).is_ok();
            sh.hw.phy_off();
            reset
        };
        drop(core);
        if self.lends.is_some() {
            *self.chip.0.lock() = None;
        }
        cx.has_stopped(quiet, "the controller did not reset");
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Tcx>();
