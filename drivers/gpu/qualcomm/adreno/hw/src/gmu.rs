// SPDX-License-Identifier: BSD-2-Clause
//! The management unit's life (02 §2.2, §4, §5): the one-time programming of the blocks through
//! which it votes for power, its start from a firmware image, the requests made of it by
//! interrupt bits, the exchange of a message, and its stop, orderly or forced.
//!
//! Every start is a cold one: the firmware is loaded again. Inter-frame power collapse is never
//! enabled, so while the unit runs and holds the core's power for the host, no write to the core
//! is dropped.
//!
//! Every wait is bounded. A start that fails is taken back and not tried again here.

use alloc::vec::Vec;

use crate::gmu_fw::{self, Buffer, Target, Version};
use crate::hfi::{self, BusResources, Level, Reply, Sequence, Shared};

/// A register, by its byte offset in its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reg {
    /// The management unit's own (at `0x03D6_A000`).
    Unit(u32),
    /// The block that sequences its power requests (the device's memory resource 7).
    Sequencer(u32),
    /// The power domain controller's part for the graphics processor (resource 4).
    Domains(u32),
    /// The graphics core's.
    Core(u32),
}

/// The registers, and time.
pub trait Io {
    fn read(&self, r: Reg) -> u32;
    fn write(&self, r: Reg, v: u32);
    /// Orders the writes before it ahead of what follows.
    fn barrier(&self);
    fn delay_us(&self, us: u32);
}

/// The buffers of host memory the firmware's blocks are copied into.
pub trait Buffers {
    /// Copies `data` to byte `at` of `which`. The range is inside the buffer.
    fn copy(&self, which: Buffer, at: u32, data: &[u8]);
}

/// The byte span of the unit's registers a driver maps, from `0x03D6_A000`.
pub const UNIT_SPAN: u32 = 0x2_8000;
/// The unit's registers begin this far into the device's memory resource 3.
pub const UNIT_AT: u32 = 0xA000;
/// The spans of the other two blocks.
pub const SEQUENCER_SPAN: u32 = 0x1_0000;
pub const DOMAINS_SPAN: u32 = 0x1_0000;

const ITCM: u32 = 0x0_3000;
const DTCM: u32 = 0x0_7000;
const FW_VERSION: Reg = Reg::Unit(0x0_AFE0);
const ICACHE_CONFIG: Reg = Reg::Unit(0x1_3000);
const DCACHE_CONFIG: Reg = Reg::Unit(0x1_3004);
const SYS_BUS_CONFIG: Reg = Reg::Unit(0x1_303C);
const SYSRESET: Reg = Reg::Unit(0x1_4000);
const BOOT_CONFIG: Reg = Reg::Unit(0x1_4004);
const FW_INIT_RESULT: Reg = Reg::Unit(0x1_4070);
const CM3_CFG: Reg = Reg::Unit(0x1_40B4);
const POWER_COUNTER_ENABLE: Reg = Reg::Unit(0x1_4100);
const INTER_FRAME_CTRL: Reg = Reg::Unit(0x1_4300);
const KEEPALIVE: Reg = Reg::Unit(0x1_430C);
const RPMH_CTRL: Reg = Reg::Unit(0x1_43A0);
const RPMH_CTRL_VOTES: u32 = 0x0F11;
const POWER_STATE: Reg = Reg::Unit(0x1_43B0);
const POWER_STATE_ACTIVE: u32 = 0;
const POWER_STATE_SLUMBER: u32 = 0xF;
const FAL_INTF: Reg = Reg::Unit(0x1_43C0);
const FALNEXT_INTF: Reg = Reg::Unit(0x1_43C4);
const LOG_BUFFER: Reg = Reg::Unit(0x1_4400);
const LOG_INDEX: Reg = Reg::Unit(0x1_4404);
const HFI_CTRL_STATUS: Reg = Reg::Unit(0x1_4600);
const HFI_SFR_ADDR: Reg = Reg::Unit(0x1_4608);
const HFI_QTBL_INFO: Reg = Reg::Unit(0x1_4610);
const HFI_QTBL_ADDR: Reg = Reg::Unit(0x1_4614);
const HFI_CTRL_INIT: Reg = Reg::Unit(0x1_4618);
const TO_HOST_CLEAR: Reg = Reg::Unit(0x1_4644);
const TO_HOST: Reg = Reg::Unit(0x1_4648);
const TO_HOST_MASK: Reg = Reg::Unit(0x1_464C);
/// A message waits in the response queue.
const TO_HOST_MESSAGE: u32 = 1 << 0;
/// The unit's processor took a fault.
pub const TO_HOST_FAULT: u32 = 1 << 23;
const TO_UNIT_SET: Reg = Reg::Unit(0x1_4650);
const TO_UNIT_DOORBELL: u32 = 1 << 0;
const GENERAL_7: Reg = Reg::Unit(0x1_4730);
const AO_CLEAR: Reg = Reg::Unit(0x2_4C10);
const AO_STATUS: Reg = Reg::Unit(0x2_4C14);
const AO_MASK: Reg = Reg::Unit(0x2_4C18);
/// The unit's watchdog expired; a fenced write; a bus error on a host access.
pub const AO_WATCHDOG: u32 = 1 << 0;
pub const AO_FENCE: u32 = 1 << 3;
pub const AO_BUS_ERROR: u32 = 1 << 5;
const SEQUENCER_REQUEST: Reg = Reg::Unit(0x2_4C1C);
const SEQUENCER_SLEEP: u32 = 1;
const SEQUENCER_WAKE: u32 = 2;
const SEQUENCER_ACK: Reg = Reg::Unit(0x2_4C20);
const CX_BUSY: Reg = Reg::Unit(0x2_4C30);
const CX_BUSY_IGNORING_BUS: u32 = 1 << 23;
const FENCE_CTRL: Reg = Reg::Unit(0x2_4C40);
const FENCE_RANGE_0: Reg = Reg::Unit(0x2_4C44);
const FENCE_STATUS_CLEAR: Reg = Reg::Unit(0x2_4C50);

const SEQUENCER_STATE: Reg = Reg::Sequencer(0x0010);
const SEQUENCER_ASLEEP: u32 = 1 << 16;
const SEQUENCER_BUSY: Reg = Reg::Sequencer(0x0404);
/// "Command set idle", bit 0 of each; the last is given a tenth of the others' time.
const COMMAND_SETS: [u32; 4] = [0x0D18, 0x0FB8, 0x1258, 0x14F8];

/// The core's bus interface, and its reset.
const CORE_BUS_HALT: Reg = Reg::Core(0x3C45 * 4);
const CORE_BUS_HALT_ACK: Reg = Reg::Core(0x3C46 * 4);
const CORE_OWN_BUS_HALT: Reg = Reg::Core(0x0016 * 4);
const CORE_OWN_BUS_HALT_ACK: Reg = Reg::Core(0x0017 * 4);
const CORE_RESET: Reg = Reg::Core(0x0043 * 4);

/// The one-time programming, in its order (02 §2.2).
const SETUP: [(Reg, u32); 19] = [
    (Reg::Sequencer(0x0010), 0x0100_0000),
    (Reg::Sequencer(0x002C), 1),
    (Reg::Sequencer(0x0038), 0),
    (Reg::Sequencer(0x0034), 0),
    (Reg::Sequencer(0x0040), 0),
    (Reg::Sequencer(0x003C), 0),
    (Reg::Sequencer(0x0048), 0x8000_0000),
    (Reg::Sequencer(0x0044), 0),
    (Reg::Sequencer(0x0400), 0),
    (Reg::Sequencer(0x0020), 0x4520),
    (Reg::Sequencer(0x0024), 0x4510),
    (Reg::Sequencer(0x0028), 0x4514),
    (Reg::Sequencer(0x0600), 0xEAAA_E5A0),
    (Reg::Sequencer(0x0604), 0xE1A1_EBAB),
    (Reg::Sequencer(0x0608), 0xA2E0_A581),
    (Reg::Sequencer(0x060C), 0xECAC_82E2),
    (Reg::Sequencer(0x0610), 0x0020_EDAD),
    (Reg::Domains(0x001C), 0),
    (Reg::Domains(0x0000), 0x8000_0001),
];

const STEP_US: u32 = 100;
const LIMIT_US: u32 = 10_000;
/// How long the unit may take to answer a message, and to leave a level of idleness.
const ANSWER_US: u32 = 1_000_000;

/// Why something of the unit's failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// This did not happen in its time.
    Timeout(&'static str),
    /// The firmware image is not one.
    Image(gmu_fw::Error),
    /// The message queues.
    Queue(hfi::Error),
    /// The unit refused the message of this number, with this code.
    Refused(u32, u32),
    /// The unit's registers read as all ones: it has no power.
    Absent,
}

fn poll(
    io: &dyn Io,
    r: Reg,
    limit_us: u32,
    what: &'static str,
    done: impl Fn(u32) -> bool,
) -> Result<u32, Error> {
    let mut waited = 0;
    loop {
        let v = io.read(r);
        if done(v) {
            return Ok(v);
        }
        if waited >= limit_us {
            return Err(Error::Timeout(what));
        }
        io.delay_us(STEP_US);
        waited += STEP_US;
    }
}

/// Has the sequencer sleep: after the one-time programming, and the last step of every stop.
///
/// # Errors
///
/// [`Error::Timeout`]; the request is withdrawn all the same.
pub fn sleep(io: &dyn Io) -> Result<(), Error> {
    io.write(SEQUENCER_REQUEST, SEQUENCER_SLEEP);
    let r = poll(
        io,
        SEQUENCER_STATE,
        LIMIT_US,
        "the sequencer's sleep",
        |v| v != u32::MAX && v & SEQUENCER_ASLEEP != 0,
    );
    io.write(SEQUENCER_REQUEST, 0);
    r.map(|_| ())
}

/// Programs the blocks through which the unit votes for power: once, with the always-on domain
/// up and the unit not started.
///
/// # Errors
///
/// As [`sleep`].
pub fn setup(io: &dyn Io) -> Result<(), Error> {
    for (r, v) in SETUP {
        io.write(r, v);
    }
    io.barrier();
    sleep(io)
}

/// What a start needs.
#[derive(Clone, Copy, Debug)]
pub struct Start<'a> {
    /// The firmware image ([`gmu_fw::NAME`]).
    pub image: &'a [u8],
    /// The unit's addresses of the message buffer and of the log buffer.
    pub queues_at: u32,
    pub log_at: u32,
    /// The levels of the core and of the unit itself ([`crate::votes::levels`]).
    pub core_levels: &'a [Level],
    pub unit_levels: &'a [Level],
    pub bus: BusResources,
}

/// A running unit's messages.
#[derive(Debug, Default)]
pub struct Messages {
    seq: Sequence,
    scratch: Vec<u32>,
    /// Errors the firmware reported by itself.
    pub faults: u32,
    /// Answers to commands no longer waited for.
    pub stale: u32,
}

impl Messages {
    /// Sends the message `build` makes for a sequence number, and waits for its answer
    /// (02 §6.2).
    ///
    /// # Errors
    ///
    /// [`Error::Queue`], [`Error::Timeout`], or [`Error::Refused`].
    pub fn exchange(
        &mut self,
        io: &dyn Io,
        m: &impl Shared,
        build: impl FnOnce(u32) -> Vec<u32>,
    ) -> Result<(), Error> {
        let seq = self.seq.take();
        let message = build(seq);
        let id = hfi::Header(message.first().copied().unwrap_or(0)).id();
        hfi::send(m, &message).map_err(Error::Queue)?;
        io.write(TO_UNIT_SET, TO_UNIT_DOORBELL);
        poll(io, TO_HOST, ANSWER_US, "an answer", |v| {
            v != u32::MAX && v & TO_HOST_MESSAGE != 0
        })?;
        io.write(TO_HOST_CLEAR, TO_HOST_MESSAGE);
        // Bounded by the ring: each round takes at least four words out of it.
        for _ in 0..256 {
            if !hfi::receive(m, &mut self.scratch).map_err(Error::Queue)? {
                break;
            }
            match hfi::reply(&self.scratch) {
                Some(Reply::Ack { seq: s, error }) if s == seq => {
                    return if error == 0 {
                        Ok(())
                    } else {
                        Err(Error::Refused(id, error))
                    };
                }
                Some(Reply::Ack { .. }) | None => self.stale += 1,
                Some(Reply::Fault { .. }) => self.faults += 1,
            }
        }
        Err(Error::Timeout("the answer itself"))
    }
}

fn load(io: &dyn Io, buffers: &dyn Buffers, image: &[u8]) -> Result<(), Error> {
    for block in gmu_fw::blocks(image) {
        let block = block.map_err(Error::Image)?;
        let window = match block.target {
            Target::Itcm(off) => Some(ITCM + off),
            Target::Dtcm(off) => Some(DTCM + off),
            Target::Memory(addr) => {
                // A block for anywhere else is left out.
                let len = u32::try_from(block.data.len()).unwrap_or(u32::MAX);
                if let Some((which, at)) = gmu_fw::fixed_buffer(addr, len) {
                    buffers.copy(which, at, block.data);
                }
                None
            }
        };
        if let Some(mut at) = window {
            // Whole words: the image parser saw to it.
            let (words, _) = block.data.as_chunks::<4>();
            for w in words {
                io.write(Reg::Unit(at), u32::from_le_bytes(*w));
                at += 4;
            }
        }
    }
    io.barrier();
    Ok(())
}

/// Starts the unit (02 §4.1, steps 1 to 18): loads its firmware, lets it run, starts the
/// message queues, which must be initialised ([`hfi::init`]), and sends the start messages.
/// The caller then unmasks the unit's interrupts ([`unmask`]) and asks for a level
/// ([`set_level`]).
///
/// # Errors
///
/// [`Error`]; the unit is then asleep again, as after [`setup`].
pub fn start(
    io: &dyn Io,
    buffers: &dyn Buffers,
    m: &impl Shared,
    s: &Start<'_>,
) -> Result<(Messages, Version), Error> {
    let r = start_steps(io, buffers, m, s);
    if r.is_err() {
        // Nothing of it may interrupt, and its processor does not run on.
        io.write(AO_MASK, u32::MAX);
        io.write(TO_HOST_MASK, u32::MAX);
        io.write(SYSRESET, 1);
        let _ = sleep(io);
    }
    r
}

fn start_steps(
    io: &dyn Io,
    buffers: &dyn Buffers,
    m: &impl Shared,
    s: &Start<'_>,
) -> Result<(Messages, Version), Error> {
    io.write(AO_CLEAR, u32::MAX);
    io.write(AO_MASK, !(AO_WATCHDOG | AO_FENCE | AO_BUS_ERROR));
    io.write(FALNEXT_INTF, 1);
    io.write(FAL_INTF, 1);
    io.write(GENERAL_7, 1);
    // The sequencer is woken on every start.
    io.write(SEQUENCER_REQUEST, SEQUENCER_WAKE);
    let woke = poll(io, SEQUENCER_ACK, LIMIT_US, "the sequencer's wake", |v| {
        v != u32::MAX && v & SEQUENCER_WAKE != 0
    })
    .and_then(|_| {
        poll(io, SEQUENCER_BUSY, LIMIT_US, "the sequencer's rest", |v| {
            v == 0
        })
    });
    io.write(SEQUENCER_REQUEST, 0);
    woke?;

    load(io, buffers, s.image)?;
    io.write(FW_INIT_RESULT, 0);
    io.write(BOOT_CONFIG, 2);
    io.write(HFI_QTBL_ADDR, s.queues_at);
    io.write(HFI_QTBL_INFO, 1);
    io.write(FENCE_RANGE_0, 0x8028_00A0);
    io.write(CM3_CFG, 0x4052);
    io.write(HFI_SFR_ADDR, crate::gmu_chip_id(crate::A690));
    io.write(
        LOG_BUFFER,
        s.log_at & !0xFFF | (gmu_fw::LOG_LEN / 0x1000 - 1),
    );
    io.write(SYS_BUS_CONFIG, 1);
    io.write(ICACHE_CONFIG, 1);
    io.write(DCACHE_CONFIG, 1);
    // Nothing else is written for idle power states.
    io.write(INTER_FRAME_CTRL, 0x09C4_0400);
    io.write(RPMH_CTRL, io.read(RPMH_CTRL) | RPMH_CTRL_VOTES);
    let version = Version(io.read(FW_VERSION));
    if version.0 == u32::MAX {
        return Err(Error::Absent);
    }
    let (mask, value) = version.started();

    io.write(SYSRESET, 1);
    io.write(LOG_INDEX, 0);
    io.write(SYSRESET, 0);
    poll(io, FW_INIT_RESULT, LIMIT_US, "the firmware's start", |v| {
        v != u32::MAX && v & mask == value
    })?;
    io.write(HFI_CTRL_INIT, 1);
    poll(io, HFI_CTRL_STATUS, LIMIT_US, "the message queues", |v| {
        v != u32::MAX && v & 1 != 0
    })?;

    let mut messages = Messages::default();
    messages.exchange(io, m, |seq| {
        hfi::perf_table(seq, s.core_levels, s.unit_levels)
    })?;
    messages.exchange(io, m, |seq| hfi::bw_table(seq, &s.bus))?;
    messages.exchange(io, m, hfi::core_fw_start)?;
    messages.exchange(io, m, hfi::start)?;
    Ok((messages, version))
}

/// Lets the unit interrupt for a fault of its processor: after a start, with the handler
/// installed. Answers and acknowledgements stay masked; they are polled.
pub fn unmask(io: &dyn Io) {
    io.write(TO_HOST_CLEAR, u32::MAX);
    io.write(TO_HOST_MASK, !TO_HOST_FAULT);
}

/// Asks for the core's level `index` (1 upward, into the table the start sent); the unit
/// retunes the core's clock and moves the votes itself (02 §7.3).
///
/// # Errors
///
/// As [`Messages::exchange`]; the old level then stays.
pub fn set_level(
    io: &dyn Io,
    m: &impl Shared,
    messages: &mut Messages,
    index: u32,
) -> Result<(), Error> {
    messages.exchange(io, m, |seq| hfi::perf_vote(seq, index))
}

/// What is asked of the unit by interrupt bits: request, acknowledgement, release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// The core's power, while the host starts the core.
    Core,
    /// The core's power, while the host reads one of its counters.
    Counter,
}

impl Hold {
    const fn bits(self) -> (u32, u32, u32) {
        match self {
            Self::Core => (1 << 30, 1 << 31, 1 << 31),
            Self::Counter => (1 << 28, 1 << 30, 1 << 29),
        }
    }
}

/// The always-on counter, which runs at 19.2 MHz while the unit has power: read until the upper
/// half is the same before and after the lower.
pub fn always_on_counter(io: &dyn Io) -> u64 {
    const LOW: Reg = Reg::Unit(0x1_4220);
    const HIGH: Reg = Reg::Unit(0x1_4224);
    let mut high = io.read(HIGH);
    for _ in 0..4 {
        let low = io.read(LOW);
        let again = io.read(HIGH);
        if again == high {
            return u64::from(high) << 32 | u64::from(low);
        }
        high = again;
    }
    u64::from(high) << 32
}

/// Makes a request (02 §5).
///
/// # Errors
///
/// [`Error::Timeout`].
pub fn hold(io: &dyn Io, what: Hold) -> Result<(), Error> {
    let (request, ack, _) = what.bits();
    io.write(TO_UNIT_SET, request);
    poll(io, TO_HOST, LIMIT_US, "the unit's acknowledgement", |v| {
        v != u32::MAX && v & ack != 0
    })?;
    io.write(TO_HOST_CLEAR, ack);
    Ok(())
}

/// Ends a request. Nothing is waited for.
pub fn release(io: &dyn Io, what: Hold) {
    io.write(TO_UNIT_SET, what.bits().2);
}

/// The unit's faults as its always-on interrupt reports them, acknowledged: [`AO_WATCHDOG`]
/// means it is dead.
pub fn take_alarms(io: &dyn Io) -> u32 {
    let v = io.read(AO_STATUS);
    if v == u32::MAX {
        return 0;
    }
    io.write(AO_CLEAR, v);
    v
}

/// What the unit's message interrupt reports, acknowledged: [`TO_HOST_FAULT`] means it is dead.
pub fn take_events(io: &dyn Io) -> u32 {
    let v = io.read(TO_HOST);
    if v == u32::MAX {
        return 0;
    }
    io.write(TO_HOST_CLEAR, v);
    v
}

fn halt_core_bus(io: &dyn Io, core_hung: bool) -> Result<(), Error> {
    let wait = |r, bit: u32| {
        poll(io, r, LIMIT_US, "the core's bus to stop", |v| {
            v != u32::MAX && v & bit != 0
        })
    };
    if core_hung {
        io.write(CORE_OWN_BUS_HALT, 1);
        wait(CORE_OWN_BUS_HALT_ACK, 1)?;
    }
    io.write(CORE_BUS_HALT, 1);
    wait(CORE_BUS_HALT_ACK, 1)?;
    io.write(CORE_BUS_HALT, 2);
    wait(CORE_BUS_HALT_ACK, 2)?;
    io.write(CORE_BUS_HALT, 0);
    Ok(())
}

fn quiet(io: &dyn Io, m: &impl Shared) {
    hfi::rewind(m);
    io.write(AO_MASK, u32::MAX);
    io.write(TO_HOST_MASK, u32::MAX);
}

/// What the host did with the core since the unit's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Core {
    /// Nothing: none of its registers is touched, as it may be without power.
    Untouched,
    Started,
    /// Started, and it stopped answering.
    Hung,
}

/// Stops a unit that answers (02 §4.3). The always-on domain and its clocks stay on.
///
/// # Errors
///
/// [`Error`] if it did not go along; [`force_off`] is then the way.
pub fn stop(
    io: &dyn Io,
    m: &impl Shared,
    messages: &mut Messages,
    core: Core,
) -> Result<(), Error> {
    let state = io.read(POWER_STATE);
    if state == u32::MAX {
        return Err(Error::Absent);
    }
    if state != POWER_STATE_SLUMBER {
        poll(io, POWER_STATE, ANSWER_US, "the unit to be active", |v| {
            v == POWER_STATE_ACTIVE
        })?;
        if core != Core::Untouched {
            halt_core_bus(io, core == Core::Hung)?;
        }
        io.write(POWER_COUNTER_ENABLE, 0);
        messages.exchange(io, m, hfi::prepare_slumber)?;
        io.write(FENCE_CTRL, 0);
        // Only worth a note: the unit sleeps all the same.
        let _ = poll(io, CX_BUSY, LIMIT_US, "the core to rest", |v| {
            v & CX_BUSY_IGNORING_BUS == 0
        });
    }
    quiet(io, m);
    sleep(io)
}

/// Takes a unit that is hung, or did not go along with [`stop`], out of the way (02 §4.4): its
/// processor is held in reset and the core reset with it. Waits that run out are passed over.
pub fn force_off(io: &dyn Io, m: &impl Shared, core: Core) {
    io.write(KEEPALIVE, 0);
    quiet(io, m);
    for (i, at) in COMMAND_SETS.into_iter().enumerate() {
        let limit = if i == 3 { LIMIT_US / 10 } else { LIMIT_US };
        let _ = poll(io, Reg::Sequencer(at), limit, "a command set", |v| {
            v & 1 != 0
        });
    }
    io.write(FENCE_STATUS_CLEAR, 7);
    io.write(FENCE_CTRL, 0);
    io.barrier();
    io.write(SYSRESET, 1);
    if core == Core::Untouched {
        return;
    }
    let _ = halt_core_bus(io, core == Core::Hung);
    io.write(CORE_RESET, 1);
    let _ = io.read(CORE_RESET);
    io.delay_us(1);
    io.delay_us(100);
}
