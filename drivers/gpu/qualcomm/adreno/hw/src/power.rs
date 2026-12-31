// SPDX-License-Identifier: BSD-2-Clause
//! Power and clocks for everything of the graphics processor but its 3D core (01 §3): the
//! always-on domain, which holds the management unit, the clock controller's own logic and the
//! graphics SMMU, and the clocks those need. Firmware leaves all of it off.
//!
//! The 3D core's own domain and clock are the management unit's to switch, and neither of the
//! clock controller's PLLs is the host's to program.
//!
//! An access to a block whose domain is off resets the machine, so the order here is the one
//! the specification gives, and a step that fails takes back the steps before it.

/// A register: of the SoC's global clock controller, by its physical address, or of the
/// graphics clock controller, by its offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reg {
    Global(u32),
    Graphics(u32),
}

/// The registers, and time.
pub trait Io {
    fn read(&self, r: Reg) -> u32;
    fn write(&self, r: Reg, v: u32);
    fn delay_us(&self, us: u32);
}

/// The windows of the global clock controller the sequence touches, base and length: the
/// source of the graphics clocks, and the graphics bus clocks.
pub const GLOBAL_WINDOWS: [(u32, u32); 2] = [(0x0015_2000, 4), (0x0017_1000, 0x1000)];

/// The global controller's PLL outputs to the graphics clock controller: bits 15 and 16.
const SOURCES: Reg = Reg::Global(0x0015_2000);
const SOURCES_ON: u32 = 1 << 15 | 1 << 16;
/// The bus clocks that must run before the domain is on.
const CONFIG_BUS: Reg = Reg::Global(0x0017_1004);
const MEMORY_BUS_DDR: Reg = Reg::Global(0x0017_115C);

/// The always-on domain's switch, and where its state is read.
const DOMAIN: Reg = Reg::Graphics(0x106C);
const DOMAIN_STATUS: Reg = Reg::Graphics(0x1540);
const DOMAIN_OFF: u32 = 1 << 0;
const DOMAIN_RETAIN: u32 = 1 << 11;
const DOMAIN_WAITS: u32 = 0xFFF << 12;
const DOMAIN_WAITS_VALUE: u32 = 0x282 << 12;
const DOMAIN_IS_ON: u32 = 1 << 31;

/// A clock generator's command register (its configuration is the next), and the source and
/// divider it is given: 200 MHz each.
const GENERATORS: [(u32, u32); 2] = [(0x1120, 0x602), (0x117C, 0x505)];
const GENERATOR_UPDATE: u32 = 1 << 0;
const GENERATOR_CONFIG: u32 = 0x7FF;

const BRANCH_ON: u32 = 1 << 0;
const BRANCH_IS_OFF: u32 = 1 << 31;

/// The branch clocks, in the order they are enabled, and whether each says when it runs. The
/// first starts only once the domain is on.
const BRANCHES: [(Reg, bool, &str); 8] = [
    (
        Reg::Global(0x0017_1010),
        true,
        "the graphics memory bus clock",
    ),
    (
        Reg::Global(0x0017_1020),
        true,
        "the SMMU's system bus clock",
    ),
    (Reg::Graphics(0x1170), false, ""),
    (Reg::Graphics(0x109C), true, "the crystal clock"),
    (Reg::Graphics(0x1078), true, "the register bus clock"),
    (Reg::Graphics(0x1098), true, "the management unit's clock"),
    (Reg::Graphics(0x1204), true, "the hub clock"),
    (Reg::Graphics(0x5000), false, ""),
];

/// Polls come every 10 µs for 2 ms.
const POLL_US: u32 = 10;
const POLLS: u32 = 200;

/// What the sequence fails with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// This did not come on in time.
    Timeout(&'static str),
    /// The clock controller reads all ones: it is not there.
    Absent,
}

fn poll(io: &impl Io, r: Reg, done: impl Fn(u32) -> bool) -> bool {
    for _ in 0..POLLS {
        if done(io.read(r)) {
            return true;
        }
        io.delay_us(POLL_US);
    }
    done(io.read(r))
}

fn set(io: &impl Io, r: Reg, bits: u32) {
    io.write(r, io.read(r) | bits);
}

fn clear(io: &impl Io, r: Reg, bits: u32) {
    io.write(r, io.read(r) & !bits);
}

/// How far a start got, for taking it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reached {
    bus: bool,
    domain: bool,
    branches: usize,
}

/// Brings the always-on domain and its clocks up from the state firmware leaves (01 §3.5).
/// After it the management unit's registers, the clock controller's and the graphics SMMU's
/// answer. On an error everything is as before.
pub fn up(io: &impl Io) -> Result<(), Error> {
    let mut at = Reached {
        bus: false,
        domain: false,
        branches: 0,
    };
    let r = bring_up(io, &mut at);
    if r.is_err() {
        take_down(io, at);
    }
    r
}

fn bring_up(io: &impl Io, at: &mut Reached) -> Result<(), Error> {
    set(io, SOURCES, SOURCES_ON);
    set(io, CONFIG_BUS, BRANCH_ON);
    at.bus = true;
    if !poll(io, CONFIG_BUS, |v| v & BRANCH_IS_OFF == 0) {
        return Err(Error::Timeout("the graphics configuration bus clock"));
    }
    set(io, MEMORY_BUS_DDR, BRANCH_ON);

    // The clock controller answers from here on.
    let switch = io.read(DOMAIN);
    if switch == u32::MAX {
        return Err(Error::Absent);
    }
    let switch = (switch & !DOMAIN_WAITS) | DOMAIN_WAITS_VALUE;
    io.write(DOMAIN, switch);
    io.write(DOMAIN, switch & !DOMAIN_OFF);
    at.domain = true;
    io.delay_us(1);
    if !poll(io, DOMAIN_STATUS, |v| v & DOMAIN_IS_ON != 0) {
        return Err(Error::Timeout("the always-on power domain"));
    }
    // No clock before the domain has settled.
    io.delay_us(1);
    set(io, DOMAIN, DOMAIN_RETAIN);

    for (command, config) in GENERATORS {
        let (command, configuration) = (Reg::Graphics(command), Reg::Graphics(command + 4));
        let old = io.read(configuration);
        io.write(configuration, (old & !GENERATOR_CONFIG) | config);
        set(io, command, GENERATOR_UPDATE);
        if !poll(io, command, |v| v & GENERATOR_UPDATE == 0) {
            return Err(Error::Timeout("a clock generator"));
        }
    }

    for (reg, reports, name) in BRANCHES {
        set(io, reg, BRANCH_ON);
        at.branches += 1;
        if reports && !poll(io, reg, |v| v & BRANCH_IS_OFF == 0) {
            return Err(Error::Timeout(name));
        }
    }
    Ok(())
}

fn take_down(io: &impl Io, at: Reached) {
    for (reg, _, _) in BRANCHES[..at.branches].iter().rev() {
        clear(io, *reg, BRANCH_ON);
    }
    if at.domain {
        let switch = io.read(DOMAIN);
        io.write(DOMAIN, (switch & !DOMAIN_RETAIN) | DOMAIN_OFF);
        // Others may hold the domain on: there is nothing to wait for but time.
        io.delay_us(500);
    }
    if at.bus {
        clear(io, MEMORY_BUS_DDR, BRANCH_ON);
        clear(io, CONFIG_BUS, BRANCH_ON);
    }
    clear(io, SOURCES, SOURCES_ON);
}

/// Takes down what [`up`] brought up, in the reverse order. Nothing of the management unit,
/// the SMMU or the core may run or be touched after.
pub fn down(io: &impl Io) {
    take_down(
        io,
        Reached {
            bus: true,
            domain: true,
            branches: BRANCHES.len(),
        },
    );
}

/// Whether the always-on domain is on. Only the global bus clock must run for the question.
pub fn is_up(io: &impl Io) -> bool {
    let v = io.read(DOMAIN_STATUS);
    v != u32::MAX && v & DOMAIN_IS_ON != 0
}
