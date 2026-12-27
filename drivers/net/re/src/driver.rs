// SPDX-License-Identifier: BSD-2-Clause
//! `reN`: the PCI driver and its interface.
//!
//! - attach maps the registers (BAR 2), identifies the chip (the 8168H
//!   only), takes one MSI-X message or else MSI, turns link power
//!   management off, resets the chip, wakes its PHY, reads the station
//!   address, and allocates the rings (below 4 GiB) and a slot for every
//!   descriptor.
//! - start installs the interrupt and runs [`Chip::init`], then negotiates
//!   the link. The chip runs while the driver is attached, as `rge`'s does,
//!   except while its interface is down ([`nicwatch::UpDown`]).
//! - The interrupt's filter masks the chip; its thread does
//!   `re_intr_msi`'s work: it acknowledges what is pending, takes received
//!   frames with the chip's timer holding off the next receive interrupt
//!   ([`Moderation`]), reaps sent ones, follows a link change, and unmasks.
//!   "These controllers do not re-assert the MSI for a status bit that is
//!   already set", so it looks at the status once more after unmasking and
//!   goes around again for anything in it.
//! - A doorbell rung while the chip sends can be lost, so whatever reaps
//!   rings it again if frames remain (`re_txeof`).
//! - A thread ticks once a second (`re_tick`): the link (FreeBSD polls it
//!   too), another negotiation after 17 seconds without one, sent frames,
//!   the transmit watchdog, received frames that had no interrupt, and a
//!   chip gone from the bus.
//! - The `core` mutex serializes the interrupt thread, the tick, and
//!   reinitialization; senders take only the transmit ring's lock.
//! - Frames are copied into and out of the slots. The chip computes and
//!   checks IPv4, TCP and UDP checksums, and inserts and removes VLAN tags.
//!
//! Behavior reference: sys/dev/re/if_re.c.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use abi::errno::Errno;
use abi::net::{ifcap, iff};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::PciId;
use irq::Filter as IrqFilter;
use mbuf::{Chain, NoBufs, Packet, PktHdr, csum, flags};
use net::link::{Link, Media, ifm};
use net::netif::{Ether, Port};
use net::{Family, Vnet};
use nicwatch::{RxWatch, TxWatchdog, UpDown};
use pci::bar::BarKind;
use pci::bus::{Messages, PciChild};
use regs::Bytes;
use sched::lock::{LockClass, Mutex};
use sched::{IrqCx, Sleepable, Thread, WaitQueue};
use sync::SpinLock;
use vm::dma::{DmaCoherent, DmaConstraints};

use crate::hw::{Chip, Filter, Moderation, Regs, ResetTimeout};
use crate::phy::{Phy, Retry, Speed, Status};
use crate::regs::{self as r, isr};
use crate::ring::{self, DESCS, RxInfo, RxRing, SLOT, TxRing, WORDS};

/// Slots per DMA chunk (32 KiB).
const SLOTS_PER_CHUNK: usize = 16;
/// Frames taken before the stack gets them: at most a quarter of the ring.
const RX_BUDGET: usize = 64;
/// `ETHERMTU`.
const ETHERMTU: u32 = 1500;
/// The longest frame sent: a VLAN-tagged one without its CRC.
const MAX_FRAME: usize = 1518;
/// The tick's period.
const TICK_NS: u64 = 1_000_000_000;
/// The longest wait between attempts to reinitialize a chip that failed
/// to: 2^6 = 64 ticks.
const RETRY_SHIFT: u64 = 6;

static CORE_LOCK: LockClass = LockClass::new("re core", 500);

/// Whether the chip runs (`IFF_DRV_RUNNING`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State {
    Running = 0,
    /// Being reinitialized, or failed to be: the tick tries again.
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

/// The registers, and configuration space.
pub struct Bar {
    mmio: MmioGrant<Bytes>,
    child: Arc<PciChild>,
}

impl core::fmt::Debug for Bar {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Bar").finish_non_exhaustive()
    }
}

impl Regs for Bar {
    fn read8(&self, off: usize) -> u8 {
        self.mmio.read8(off)
    }
    fn read16(&self, off: usize) -> u16 {
        self.mmio.read16(off)
    }
    fn read32(&self, off: usize) -> u32 {
        self.mmio.read32(off)
    }
    fn write8(&self, off: usize, v: u8) {
        self.mmio.write8(off, v);
    }
    fn write16(&self, off: usize, v: u16) {
        self.mmio.write16(off, v);
    }
    fn write32(&self, off: usize, v: u32) {
        self.mmio.write32(off, v);
    }
    fn cfg_read16(&self, off: u16) -> u16 {
        self.child.read16(off)
    }
    fn cfg_write16(&self, off: u16, v: u16) {
        if self.child.write16(off, v).is_err() {
            bus::manager().log(format_args!(
                "re: write to configuration register {off:#x} refused"
            ));
        }
    }
    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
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

/// The kernel's barriers.
struct Hal;

impl ring::Barriers for Hal {
    fn write(&self) {
        hal::dma::write_barrier();
    }
    fn read(&self) {
        hal::dma::read_barrier();
    }
}

/// A slot for every descriptor of a ring.
struct Slots(Vec<DmaCoherent<u8>>);

impl Slots {
    fn bus(&self, slot: usize) -> u64 {
        let (chunk, at) = self.of(slot);
        chunk.bus_addr() + at as u64
    }

    /// The slot's chunk, and where in it the slot begins.
    fn of(&self, slot: usize) -> (&DmaCoherent<u8>, usize) {
        (
            &self.0[slot / SLOTS_PER_CHUNK],
            (slot % SLOTS_PER_CHUNK) * SLOT,
        )
    }
}

struct Rx {
    ring: RxRing,
    descs: Descs,
    slots: Slots,
    /// Descriptors taken so far, for the stall check.
    taken: u64,
}

struct Tx {
    ring: TxRing,
    descs: Descs,
    slots: Slots,
    wd: TxWatchdog,
}

/// What the `core` mutex holds.
struct Core {
    link: Status,
    retry: Retry,
    moderation: Moderation,
    rx: RxWatch,
    /// Reinitializations failed in a row, and ticks until the next try.
    failures: u64,
    retry_in: u64,
}

/// What the interface and the interrupt share.
pub struct Shared {
    chip: Chip<Bar>,
    phy: Phy,
    rx: SpinLock<Rx>,
    tx: SpinLock<Tx>,
    rx_bus: u64,
    tx_bus: u64,
    port: Arc<Port>,
    /// The interface's flags and multicast groups, for the filter.
    filter: SpinLock<(u32, Vec<[u8; 6]>)>,
    unit: u32,
    lladdr: [u8; 6],
    /// The interface went down or up.
    updown: UpDown,
    /// A [`State`]; changed under the transmit ring's lock.
    state: AtomicU8,
    /// The link as the `core` lock's holder last saw it, for senders and
    /// media queries, which do not take that lock.
    link: SpinLock<Status>,
    /// `IFCAP_RXCSUM` is on: the stack is told what the chip checked.
    rxcsum: AtomicBool,
    core: Mutex<Core>,
    wake: WaitQueue,
}

impl core::fmt::Debug for Shared {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Shared").finish_non_exhaustive()
    }
}

/// A received frame's packet header.
fn rx_hdr(c: &RxInfo, checked: bool) -> PktHdr {
    let mut hdr = PktHdr::default();
    if checked && c.ip_checked {
        hdr.csum_flags |= csum::IP_CHECKED;
    }
    if checked && c.ip_valid {
        hdr.csum_flags |= csum::IP_VALID;
    }
    if checked && c.l4_valid {
        hdr.csum_flags |= csum::DATA_VALID | csum::PSEUDO_HDR;
        hdr.csum_data = 0xffff;
    }
    if let Some(t) = c.vlan {
        hdr.vlan_tag = t;
        hdr.flags |= flags::VLANTAG;
    }
    hdr
}

/// The receive filter for an interface's flags and multicast groups.
fn wanted((fl, groups): &(u32, Vec<[u8; 6]>)) -> Filter {
    Filter::of(fl & iff::PROMISC != 0, fl & iff::ALLMULTI != 0, groups)
}

const fn is_up(s: &Status) -> bool {
    matches!(s, Status::Up { .. })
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
        bus::manager().log(format_args!("re{}: {msg}", self.unit));
    }

    /// Programs the receive filter from the interface's state, the chip
    /// running.
    fn apply_filter(&self) {
        let f = self.filter.lock();
        if self.state() == State::Running {
            self.chip.set_filter(wanted(&f));
        }
    }

    fn set_link(&self, core: &mut Core, st: Status) {
        core.link = st;
        *self.link.lock() = st;
    }

    /// The controller left the bus: says so once, and nothing touches it
    /// again. The caller then reports the link down, the `core` lock let
    /// go.
    fn gone(&self, core: &mut Core) {
        let was = {
            let mut tx = self.tx.lock();
            let was = self.state();
            if matches!(was, State::Running | State::Down | State::Off) {
                self.set_state(&mut tx, State::Gone);
            }
            was
        };
        self.set_link(core, Status::Down);
        if matches!(was, State::Running | State::Down | State::Off) {
            self.log(format_args!("{}", nicwatch::MSG_GONE));
        }
    }

    /// Starts the chip afresh, the `core` lock held, with the link to be
    /// negotiated (`re_init_locked`).
    fn init(&self, core: &mut Core) -> Result<(), ResetTimeout> {
        core.moderation = Moderation::default();
        core.rx.clear();
        core.retry = Retry::default();
        self.set_link(core, Status::Down);
        let filter = wanted(&self.filter.lock());
        let undrained = self
            .chip
            .init(self.lladdr, self.rx_bus, self.tx_bus, filter, || {
                {
                    let mut rx = self.rx.lock();
                    let Rx {
                        ring, descs, slots, ..
                    } = &mut *rx;
                    ring.fill(descs, &Hal, |s| slots.bus(s));
                }
                self.reset_tx();
            })?;
        if undrained.queue {
            self.log(format_args!("stopping TXQ timed out!"));
        }
        if undrained.fifo {
            self.log(format_args!("TX/RX FIFO drain timed out!"));
        }
        if self.phy.autonegotiate(&self.chip).is_err() {
            self.log(format_args!("PHY did not answer"));
        }
        {
            // Unless detach began meanwhile.
            let mut tx = self.tx.lock();
            if self.state() == State::Down {
                self.set_state(&mut tx, State::Running);
            }
        }
        // Again, for a change made while the chip was down.
        self.apply_filter();
        Ok(())
    }

    /// Forgets every frame to send, the chip stopped.
    fn reset_tx(&self) {
        let mut tx = self.tx.lock();
        let Tx {
            ring, descs, wd, ..
        } = &mut *tx;
        ring.init(descs);
        wd.clear();
    }

    /// [`Shared::init`] for a chip that ran or failed to.
    fn reinit(&self, core: &mut Core) {
        {
            let mut tx = self.tx.lock();
            if !matches!(self.state(), State::Running | State::Down) {
                return;
            }
            self.set_state(&mut tx, State::Down);
            tx.wd.clear();
        }
        if !self.chip.responding() {
            self.gone(core);
            return;
        }
        // "firmware or a power transition may have re-armed them."
        self.chip.disable_aspm();
        if self.init(core).is_ok() {
            core.failures = 0;
            return;
        }
        if !self.chip.responding() {
            self.gone(core);
            return;
        }
        core.failures += 1;
        core.retry_in = 1u64 << core.failures.min(RETRY_SHIFT);
        if nicwatch::report(core.failures) {
            self.log(format_args!(
                "{}: reset never completed! ({} in a row)",
                nicwatch::MSG_INIT_FAILED,
                core.failures
            ));
        }
    }

    /// Reads the link; what it changed to, if it did.
    fn link_update(&self, core: &mut Core) -> Option<bool> {
        let st = self.phy.status(&self.chip, self.chip.media()).ok()?;
        if st == core.link {
            return None;
        }
        let was = is_up(&core.link);
        self.set_link(core, st);
        (was != is_up(&st)).then_some(is_up(&st))
    }

    /// The interrupt thread's work (`re_intr_msi`). The tick runs it with
    /// `stalled` for frames that had no interrupt, as if the moderation
    /// timer had run out. A chip that stopped running stays masked.
    fn service(&self, s: &Sleepable, stalled: bool) {
        let mut g = self.core.lock(s);
        let mut link = None;
        let mut force = if stalled { isr::TIMEOUT } else { 0 };
        while self.state() == State::Running {
            let st = self.chip.regs.read16(r::ISR);
            if st == u16::MAX && !self.chip.responding() {
                self.gone(&mut g);
                link = Some(false);
                break;
            }
            self.chip.regs.write16(r::ISR, st);
            let st = st | core::mem::take(&mut force);
            let work = g.moderation.begin(st);
            if work.take {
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
                if self.state() != State::Running {
                    break;
                }
            }
            if st & isr::TX != 0 {
                self.reap();
            }
            if st & isr::SYSTEM_ERR != 0 {
                self.log(format_args!("{}", nicwatch::MSG_SYSTEM_ERR));
                self.reinit(&mut g);
                link = Some(false);
                // The chip, if it runs, interrupts for what comes now.
                break;
            }
            if st & isr::LINKCHG != 0 {
                link = self.link_update(&mut g).or(link);
            }
            let (timer, mask) = g.moderation.end(work);
            if timer {
                self.chip.regs.write32(r::TIMERCNT, 1);
            }
            self.chip.regs.write16(r::IMR, mask);
            // This also flushes the write.
            if self.chip.regs.read16(r::ISR) & mask == 0 {
                break;
            }
            self.chip.regs.write16(r::IMR, 0);
        }
        drop(g);
        if let Some(up) = link {
            self.port.link_state(up);
        }
    }

    /// Takes back sent frames (`re_txeof`).
    fn reap(&self) {
        self.reap_locked(&mut self.tx.lock());
    }

    fn reap_locked(&self, tx: &mut Tx) {
        let Tx {
            ring, descs, wd, ..
        } = tx;
        let mut progress = false;
        while let Some(ok) = ring.reap(descs) {
            progress = true;
            if !ok {
                self.port.stats.oerrors.add(1);
            }
        }
        let pending = ring.in_flight() > 0;
        wd.reaped(progress, pending);
        if pending && self.state() == State::Running {
            self.chip.kick_tx();
        }
    }

    /// Takes up to a budget of received frames (`re_rxeof`); whether more
    /// may be waiting.
    fn rx_take(&self) -> (Vec<Packet>, bool) {
        let checked = self.rxcsum.load(Ordering::Relaxed);
        let mut frames = Vec::new();
        let mut rx = self.rx.lock();
        let Rx {
            ring,
            descs,
            slots,
            taken,
        } = &mut *rx;
        for _ in 0..RX_BUDGET {
            let Some(got) = ring.take(descs, &Hal) else {
                return (frames, false);
            };
            *taken += 1;
            if let Some((len, info)) = got.frame {
                let (chunk, at) = slots.of(got.slot);
                match Chain::fill(len, |b, off| {
                    chunk.copy_to_slice(at + off, b);
                    Ok::<usize, NoBufs>(b.len())
                }) {
                    Ok(data) => frames.push(Packet {
                        hdr: rx_hdr(&info, checked),
                        data,
                    }),
                    Err(_) => self.port.stats.iqdrops.add(1),
                }
            } else {
                self.port.stats.ierrors.add(1);
            }
            RxRing::post(descs, &Hal, got.slot, slots.bus(got.slot));
        }
        (frames, true)
    }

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

    /// Stops the chip for a down interface (`re_stop`), the `core` lock
    /// held.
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
        self.set_link(core, Status::Down);
        if !self.chip.responding() {
            self.gone(core);
            return;
        }
        if self.chip.stop().is_err() {
            self.log(format_args!("reset never completed!"));
        }
        self.reset_tx();
    }

    /// The interface went down, or is up again (`SIOCSIFFLAGS`), done in
    /// the tick thread: stops the chip, or starts it afresh, its link
    /// negotiated anew.
    fn follow(&self, s: &Sleepable) {
        let mut g = self.core.lock(s);
        if self.updown.take_stop() {
            self.halt(&mut g);
        }
        let start = self.updown.start(self.state() == State::Off);
        if start {
            {
                // Unless detach began meanwhile.
                let mut tx = self.tx.lock();
                if self.state() != State::Off {
                    return;
                }
                self.set_state(&mut tx, State::Down);
            }
            self.reinit(&mut g);
        }
        drop(g);
        if start {
            // The PHY was reset: the link is down until it has negotiated,
            // however soon that is.
            self.port.link_state(false);
        }
    }

    /// Stops the chip for its power to go (`re_suspend`); it stays off
    /// until [`Self::wake_up`], and nothing touches it meanwhile.
    fn sleep(&self, s: &Sleepable) {
        let mut g = self.core.lock(s);
        self.updown.sleep();
        self.halt(&mut g);
        // Whoever sets the filter looks at the state under this lock.
        drop(self.filter.lock());
    }

    /// Starts the chip afresh if the interface is up (`re_resume`).
    fn wake_up(&self, s: &Sleepable) -> Result<(), Errno> {
        if self.state() == State::Off {
            // `re_resume`: out of its sleep mode, as at attach.
            let _core = self.core.lock(s);
            let _ = self.chip.wake();
        }
        self.updown.wake();
        self.follow(s);
        if self.state() == State::Gone {
            return Err(Errno::EIO);
        }
        Ok(())
    }

    /// The once-a-second tick (`re_tick`, `re_watchdog`).
    fn tick(&self, s: &Sleepable) {
        let mut g = self.core.lock(s);
        match self.state() {
            State::Running => {}
            State::Down => {
                if g.retry_in > 1 {
                    g.retry_in -= 1;
                } else {
                    self.reinit(&mut g);
                }
                return;
            }
            State::Off | State::Gone | State::Stopped => return,
        }
        if !self.chip.responding() {
            self.gone(&mut g);
            drop(g);
            self.port.link_state(false);
            return;
        }
        let mut link = self.link_update(&mut g);
        let there = self.chip.media() & r::media::LINK != 0;
        if g.retry.tick(there) && self.phy.autonegotiate(&self.chip).is_err() {
            self.log(format_args!("PHY did not answer"));
        }
        let fire = {
            let mut tx = self.tx.lock();
            self.reap_locked(&mut tx);
            tx.wd.tick()
        };
        let (waiting, taken) = {
            let rx = self.rx.lock();
            (rx.ring.ready(&rx.descs), rx.taken)
        };
        let stall = g.rx.check(waiting, taken);
        if fire {
            self.log(format_args!(
                "{} (ISR {:#06x} IMR {:#06x} TXCFG {:#010x})",
                nicwatch::MSG_TX_TIMEOUT,
                self.chip.regs.read16(r::ISR),
                self.chip.regs.read16(r::IMR),
                self.chip.regs.read32(r::TXCFG)
            ));
            self.port.stats.oerrors.add(1);
            self.reinit(&mut g);
            link = Some(false);
        }
        drop(g);
        if let Some(up) = link {
            self.port.link_state(up);
        }
        if let Some(n) = stall
            && !fire
        {
            if nicwatch::report(n) {
                self.log(format_args!("{} ({n} so far)", nicwatch::MSG_RX_STALL));
            }
            self.service(s, true);
        }
    }

    /// Sends `m` (`re_encap`, with the frame copied into its descriptor's
    /// slot). Nothing is sent without a link.
    fn send(&self, m: &Packet) -> Result<(), NoBufs> {
        let len = m.len();
        if len > MAX_FRAME {
            return Err(NoBufs);
        }
        self.port.tap.ether_mtap(m, net::bpf::Way::Out);
        let vlan = (m.hdr.flags & flags::VLANTAG != 0).then_some(m.hdr.vlan_tag);
        let ctl = ring::tx_ctl(m.hdr.csum_flags, vlan);
        {
            let mut tx = self.tx.lock();
            if self.state() != State::Running || !is_up(&self.link.lock()) {
                return Err(NoBufs);
            }
            if tx.ring.next().is_none() {
                self.reap_locked(&mut tx);
            }
            let Tx {
                ring,
                descs,
                slots,
                wd,
            } = &mut *tx;
            let d = ring.next().ok_or(NoBufs)?;
            let (chunk, mut at) = slots.of(d);
            for seg in m.data.segments() {
                seg.copy_to_dma(chunk, at);
                at += seg.len();
            }
            let len = u16::try_from(len).map_err(|_| NoBufs)?;
            ring.push(descs, &Hal, d, (slots.bus(d), len), ctl);
            wd.queued();
            self.chip.kick_tx();
        }
        let st = &self.port.stats;
        st.opackets.add(1);
        st.obytes.add(len as u64);
        if m.hdr.flags & (flags::BCAST | flags::MCAST) != 0 {
            st.omcasts.add(1);
        }
        Ok(())
    }

    fn media(&self) -> Media {
        let st = *self.link.lock();
        let mut active = ifm::ETHER;
        if let Status::Up {
            speed, full_duplex, ..
        } = st
        {
            active |= if full_duplex { ifm::FDX } else { ifm::HDX };
            active |= match speed {
                Speed::Ten => ifm::T10,
                Speed::Hundred => ifm::TX100,
                Speed::Thousand => ifm::T1000,
            };
        } else {
            active |= ifm::NONE;
        }
        Media {
            current: ifm::ETHER | ifm::AUTO,
            active,
            status: ifm::AVALID | if is_up(&st) { ifm::ACTIVE } else { 0 },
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
            .send(&m)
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
        // About to restart, its link is not what was last seen.
        let off = self.0.state() == State::Off;
        Some(!self.0.updown.pending(off) && is_up(&self.0.link.lock()))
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

    fn caps_changed(&self, capenable: u32) {
        self.0
            .rxcsum
            .store(capenable & ifcap::RXCSUM != 0, Ordering::Relaxed);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// An `reN` instance.
pub struct Re {
    shared: Arc<Shared>,
    line: SpinLock<Option<IrqLine>>,
    ticker: SpinLock<Option<Arc<Thread>>>,
    _messages: Messages,
    info: Ether,
}

impl core::fmt::Debug for Re {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Re").finish_non_exhaustive()
    }
}

fn filter(d: &Re, _: usize, _: &IrqCx) -> IrqFilter {
    if d.shared.state() == State::Gone {
        return IrqFilter::Handled;
    }
    d.shared.chip.regs.write16(r::IMR, 0);
    IrqFilter::Schedule
}

fn handler(d: &Re, _: usize, s: &Sleepable) {
    d.shared.service(s, false);
}

impl Driver for Re {
    const NAME: &'static str = "re";
    const IDS: Ids = Ids::Pci(&[PciId::device(0x10ec, 0x8168)]);
    const CONCURRENCY: bus::Concurrency = bus::Concurrency::Concurrent;

    fn describe(_: &Ident) -> String {
        "RealTek 8168/8111 B/C/CP/D/DP/E/F/G PCIe Gigabit Ethernet".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let child = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        // The registers are BAR 2; resources list memory BARs in order.
        let index = child
            .function
            .bars
            .iter()
            .filter(|b| b.kind != BarKind::Io)
            .position(|b| b.index == 2)
            .ok_or(AttachError::Device("no register window"))?;
        let mmio = cx.mmio_bytes(index)?;
        child.enable_memory();
        let expcap = pci::caps::find(&child.function.caps, pci::caps::id::PCIE)
            .map(|c| u16::from(c.offset))
            .ok_or(AttachError::Device("not PCI Express"))?;
        let unit = cx.unit();
        let log = |a: core::fmt::Arguments<'_>| bus::manager().log(a);
        let chip = Chip::new(
            Bar {
                mmio,
                child: Arc::clone(&child),
            },
            expcap,
        );
        let rev = chip.revision();
        log(format_args!("re{unit}: Chip rev. {:#010x}", rev.chip()));
        log(format_args!("re{unit}: MAC rev. {:#010x}", rev.mac()));
        if !rev.supported() {
            return Err(AttachError::Device("chip revision not supported"));
        }
        // "Prefer MSI-X to MSI."
        let (line, messages, msi) = match pci::bus::msix_lines(cx, 1) {
            Ok((mut l, m)) if !l.is_empty() => (l.remove(0), m, false),
            _ => {
                let (l, m) = pci::bus::msi_line(cx).map_err(|_| AttachError::Device("no MSI"))?;
                (l, m, true)
            }
        };
        log(format_args!(
            "re{unit}: Using 1 {} message",
            if msi { "MSI" } else { "MSI-X" }
        ));
        chip.set_msi(msi);
        if chip.disable_aspm() {
            log(format_args!("re{unit}: ASPM disabled"));
        }
        let mut lladdr = chip
            .wake()
            .map_err(|_| AttachError::Device("reset never completed"))?;
        // Only now: until its reset it may have a former driver's addresses.
        child.set_bus_master(true);
        if lladdr == [0; 6] {
            // `ether_gen_addr`.
            let u = unit.to_be_bytes();
            lladdr = net::link::random_addr([0x58, 0x9c, u[0], u[1], u[2], u[3]]);
        }
        let phy = Phy::attach(&chip).map_err(|_| AttachError::Device("attaching PHYs failed"))?;
        log(format_args!(
            "re{unit}: PHY OUI {:#08x} model {:#x} rev {}",
            phy.id.oui, phy.id.model, phy.id.rev
        ));
        // Descriptor rings below 4 GiB, 256-byte aligned; buffers anywhere.
        let ring_tag = cx.dma_tag(DmaConstraints {
            addr_bits: 32,
            align: 256,
            ..DmaConstraints::UNLIMITED
        })?;
        let tag = cx.dma_tag(DmaConstraints::UNLIMITED)?;
        let nomem = |_| AttachError::NoMemory;
        let descs = || {
            ring_tag
                .coherent::<u32>(DESCS * WORDS)
                .map(Descs)
                .map_err(nomem)
        };
        let slots = || {
            (0..DESCS / SLOTS_PER_CHUNK)
                .map(|_| tag.coherent::<u8>(SLOT * SLOTS_PER_CHUNK))
                .collect::<Result<Vec<_>, _>>()
                .map(Slots)
                .map_err(nomem)
        };
        let (rx_descs, tx_descs) = (descs()?, descs()?);
        let (rx_bus, tx_bus) = (rx_descs.0.bus_addr(), tx_descs.0.bus_addr());
        let caps = ifcap::RXCSUM
            | ifcap::TXCSUM
            | ifcap::VLAN_MTU
            | ifcap::VLAN_HWTAGGING
            | ifcap::VLAN_HWCSUM
            | ifcap::LINKSTATE;
        let info = Ether {
            dname: "re",
            unit: i32::try_from(unit).unwrap_or(0),
            lladdr,
            mtu: ETHERMTU,
            capabilities: caps,
            capenable: caps,
            // `RE_CSUM_FEATURES`.
            hwassist: csum::IP | csum::IP_TCP | csum::IP_UDP,
            baudrate: 1_000_000_000,
        };
        Ok(Self {
            shared: Arc::new(Shared {
                chip,
                phy,
                rx: SpinLock::new(Rx {
                    ring: RxRing::default(),
                    descs: rx_descs,
                    slots: slots()?,
                    taken: 0,
                }),
                tx: SpinLock::new(Tx {
                    ring: TxRing::default(),
                    descs: tx_descs,
                    slots: slots()?,
                    wd: TxWatchdog::default(),
                }),
                rx_bus,
                tx_bus,
                port: Port::new(),
                filter: SpinLock::new((0, Vec::new())),
                unit,
                lladdr,
                updown: UpDown::new(),
                state: AtomicU8::new(State::Down as u8),
                link: SpinLock::new(Status::Down),
                rxcsum: AtomicBool::new(true),
                core: Mutex::new(
                    &CORE_LOCK,
                    Core {
                        link: Status::Down,
                        retry: Retry::default(),
                        moderation: Moderation::default(),
                        rx: RxWatch::default(),
                        failures: 0,
                        retry_in: 0,
                    },
                ),
                wake: WaitQueue::new(),
            }),
            line: SpinLock::new(Some(line)),
            ticker: SpinLock::new(None),
            _messages: messages,
            info,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        if let Some(line) = self.line.lock().take() {
            cx.interrupt(line, Some(filter), Some(handler), 0)?;
        }
        let sh = &self.shared;
        {
            let mut g = sh.core.lock(cx.sleepable());
            sh.init(&mut g)
                .map_err(|_| AttachError::Device("reset never completed"))?;
        }
        let name = net::netif::attach_ether(&self.info, &sh.port, Arc::new(Iface(Arc::clone(sh))));
        let m = self.info.lladdr;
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

    fn suspend(&self, s: &Sleepable) -> Result<(), Errno> {
        self.shared.sleep(s);
        Ok(())
    }

    fn resume(&self, s: &Sleepable) -> Result<(), Errno> {
        self.shared.wake_up(s)
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let s = cx.sleepable();
        let sh = &self.shared;
        let was = {
            let mut tx = sh.tx.lock();
            sh.set_state(&mut tx, State::Stopped)
        };
        sh.wake.wake_all();
        if let Some(t) = self.ticker.lock().take() {
            t.join(s);
        }
        net::netif::detach(&sh.port);
        // The interrupt thread done with the chip.
        let _core = sh.core.lock(s);
        if was != State::Gone {
            let _ = sh.chip.stop();
        }
        sh.reset_tx();
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Re>();
