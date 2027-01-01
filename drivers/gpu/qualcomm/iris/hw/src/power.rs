// SPDX-License-Identifier: BSD-2-Clause
//! Power for the codec (01 §3, §6.1 steps 2 and 3, §6.3): the two domains of the video clock
//! controller, its PLL, and the three clocks the codec runs from.

/// A register by its offset: one of the video block's in the global clock controller, one of
/// the video clock controller's, or one of the codec's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reg {
    Global(u32),
    Clock(u32),
    Video(u32),
}

/// The registers, and time.
pub trait Io {
    fn read(&self, r: Reg) -> u32;
    fn write(&self, r: Reg, v: u32);
    fn delay_us(&self, us: u32);
    /// Has every write so far reach the hardware before the next access.
    fn barrier(&self);
}

/// Where the [`Reg::Global`] registers are: base and length.
pub const GLOBAL_WINDOW: (u64, u64) = (0x0012_8000, 0x2C);
/// The window ACPI gives the codec, two megabytes at `0x0AA0_0000`: the codec's registers in
/// its first megabyte, and the video clock controller in its last 64 KiB.
pub const WINDOW: usize = 0x20_0000;
pub const CLOCKS_AT: usize = 0x1F_0000;
pub const CLOCKS_LEN: usize = 0x1_0000;
pub const VIDEO_LEN: usize = 0x10_0000;

/// The levels the rails must be at for the clock [`up`] sets, 533 MHz at the codec's core:
/// the memories' rail at nominal and the multimedia rail at turbo.
pub const MEMORY_RAIL: u16 = 256;
pub const MULTIMEDIA_RAIL: u16 = 384;

/// The version every SC8280XP's codec wrapper reads.
pub const SC8280XP_VERSION: u32 = 0x6010_0608;

// The global clock controller's clocks for the video block: the two its register bus needs,
// which are set once and stay, and the codec's bus clock.
const REGISTER_BUS_CLOCK: Reg = Reg::Global(0x04);
const BUS_CLOCK: Reg = Reg::Global(0x10);
const REGISTER_REFERENCE_CLOCK: Reg = Reg::Global(0x28);

// The video clock controller.
const PLL: u32 = 0x42C;
const PLL_MODE: Reg = Reg::Clock(PLL);
const PLL_L: Reg = Reg::Clock(PLL + 0x04);
const PLL_CALIBRATION_L: Reg = Reg::Clock(PLL + 0x08);
const PLL_USER: Reg = Reg::Clock(PLL + 0x0C);
const PLL_USER_U: Reg = Reg::Clock(PLL + 0x10);
const PLL_USER_U1: Reg = Reg::Clock(PLL + 0x14);
const PLL_CONFIG: Reg = Reg::Clock(PLL + 0x18);
const PLL_CONFIG_U: Reg = Reg::Clock(PLL + 0x1C);
const PLL_CONFIG_U1: Reg = Reg::Clock(PLL + 0x20);
const PLL_TEST: Reg = Reg::Clock(PLL + 0x24);
const PLL_TEST_U: Reg = Reg::Clock(PLL + 0x28);
const PLL_TEST_U1: Reg = Reg::Clock(PLL + 0x2C);
const PLL_RUN: Reg = Reg::Clock(PLL + 0x38);
const PLL_ALPHA: Reg = Reg::Clock(PLL + 0x40);
const SOURCE_COMMAND: Reg = Reg::Clock(0xB94);
const SOURCE_CONFIG: Reg = Reg::Clock(0xB98);
const CONTROLLER_DOMAIN: u32 = 0xBF8;
const CONTROLLER_CLOCK: Reg = Reg::Clock(0xC34);
const CONTROLLER_DIVIDER: Reg = Reg::Clock(0xC54);
const CORE_DOMAIN: u32 = 0xD18;
const CORE_CLOCK: Reg = Reg::Clock(0xD34);
const CORE_DIVIDER: Reg = Reg::Clock(0xD54);
const BUS_CLOCK_OF_CONTROLLER: Reg = Reg::Clock(0xE58);
const REFERENCE_CLOCK: Reg = Reg::Clock(0xF34);

/// The PLL's mode: its output, out of reset, the new multiplier taken and the asking for
/// that, the multiplier not taken at once, and locked.
const PLL_OUTPUT: u32 = 1 << 0;
const PLL_OUT_OF_RESET: u32 = 1 << 2;
const PLL_TAKEN: u32 = 1 << 13;
const PLL_TAKE: u32 = 1 << 14;
const PLL_UPDATE_BYPASS: u32 = 1 << 23;
const PLL_LOCKED: u32 = 1 << 31;
/// The main output, in the user register.
const PLL_MAIN_OUTPUT: u32 = 1 << 0;

/// 1599 MHz from the 19.2 MHz reference: 83 and 18432/65536. The core's clock is a third.
const L: u32 = 0x53;
const ALPHA: u32 = 0x4800;

/// A clock's register: enabled, under reset, and not running.
const CLOCK_ENABLE: u32 = 1 << 0;
const CLOCK_RESET: u32 = 1 << 2;
const CLOCK_OFF: u32 = 1 << 31;

/// A domain's register: collapsed, under the hardware's control, its state kept, and on. On
/// the Radxa Dragon Q8B a domain that is on reads `0xf8226800` and one that is off
/// `0x00226801`; the register after it reads `0x70000` while on, so its bit 16 does not say
/// "off" as the specification has it.
const DOMAIN_COLLAPSE: u32 = 1 << 0;
const DOMAIN_BY_HARDWARE: u32 = 1 << 1;
const DOMAIN_RETAIN: u32 = 1 << 11;
const DOMAIN_ON: u32 = 1 << 31;
/// A domain's three wait counts, and the values 2, 8 and 2 in them.
const DOMAIN_WAITS: u32 = 0x00FF_F000;
const DOMAIN_WAITS_SET: u32 = 0x0028_2000;

/// The source of the codec's clocks: the PLL, undivided, or the crystal, which always runs;
/// and the asking that it be taken.
const SOURCE_PLL: u32 = 1 << 8 | 1;
const SOURCE_CRYSTAL: u32 = 0;
const SOURCE_UPDATE: u32 = 1 << 0;

/// The codec wrapper's version.
const VERSION: Reg = Reg::Video(0xB_0000);

/// How long each thing is waited for, in microseconds: twice what the specification allows.
const DOMAIN_US: u32 = 3000;
const CLOCK_US: u32 = 1000;
const LOCK_US: u32 = 3000;
const TAKE_US: u32 = 1000;
const SOURCE_US: u32 = 1000;
/// How long a reset is held.
const RESET_US: u32 = 400;

/// What did not come: the hardware is left as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stuck(pub &'static str);

/// Reads `r` until its bits in `mask` are `want`, a microsecond apart.
fn wait(
    io: &dyn Io,
    r: Reg,
    mask: u32,
    want: u32,
    us: u32,
    what: &'static str,
) -> Result<(), Stuck> {
    for _ in 0..us {
        if io.read(r) & mask == want {
            return Ok(());
        }
        io.delay_us(1);
    }
    Err(Stuck(what))
}

fn set(io: &dyn Io, r: Reg, bits: u32) {
    io.write(r, io.read(r) | bits);
}

fn clear(io: &dyn Io, r: Reg, bits: u32) {
    io.write(r, io.read(r) & !bits);
}

fn domain_on(io: &dyn Io, at: u32, what: &'static str) -> Result<(), Stuck> {
    let r = Reg::Clock(at);
    // The waits of the switch, in the counts Linux sets at its controller start.
    io.write(r, io.read(r) & !DOMAIN_WAITS | DOMAIN_WAITS_SET);
    clear(io, r, DOMAIN_COLLAPSE | DOMAIN_BY_HARDWARE);
    wait(io, r, DOMAIN_ON, DOMAIN_ON, DOMAIN_US, what)?;
    set(io, r, DOMAIN_RETAIN);
    Ok(())
}

fn domain_off(io: &dyn Io, at: u32, what: &'static str) -> Result<(), Stuck> {
    let r = Reg::Clock(at);
    set(io, r, DOMAIN_COLLAPSE);
    wait(io, r, DOMAIN_ON, 0, DOMAIN_US, what)
}

/// Has the codec's clocks come from `source`, which must run.
fn source(io: &dyn Io, source: u32, what: &'static str) -> Result<(), Stuck> {
    io.write(SOURCE_CONFIG, source);
    set(io, SOURCE_COMMAND, SOURCE_UPDATE);
    wait(io, SOURCE_COMMAND, SOURCE_UPDATE, 0, SOURCE_US, what)
}

fn clock_on(io: &dyn Io, r: Reg, what: &'static str) -> Result<(), Stuck> {
    set(io, r, CLOCK_ENABLE);
    wait(io, r, CLOCK_OFF, 0, CLOCK_US, what)
}

/// Has the PLL put out 1599 MHz.
fn pll_on(io: &dyn Io) -> Result<(), Stuck> {
    let mode = io.read(PLL_MODE);
    let set_before = mode & PLL_OUT_OF_RESET != 0;
    if !(set_before && io.read(PLL_L) == L && io.read(PLL_ALPHA) == ALPHA) {
        io.write(PLL_CALIBRATION_L, 0x44);
        io.write(PLL_CONFIG, 0x2048_5699);
        io.write(PLL_CONFIG_U, 0x0000_2261);
        io.write(PLL_CONFIG_U1, 0x2A9A_699C);
        io.write(PLL_TEST, 0);
        io.write(PLL_TEST_U, 0);
        io.write(PLL_TEST_U1, 0x0180_0000);
        io.write(PLL_USER, 0);
        io.write(PLL_USER_U, 0x0000_0805);
        io.write(PLL_USER_U1, 0);
        io.write(PLL_L, L);
        io.write(PLL_ALPHA, ALPHA);
        io.write(PLL_MODE, (mode | PLL_UPDATE_BYPASS) & !PLL_OUTPUT);
        io.write(PLL_RUN, 0);
        set(io, PLL_MODE, PLL_OUT_OF_RESET);
        if set_before {
            // A PLL out of reset takes a new multiplier only when told.
            set(io, PLL_MODE, PLL_TAKE);
            wait(
                io,
                PLL_MODE,
                PLL_TAKEN,
                PLL_TAKEN,
                TAKE_US,
                "the PLL's new multiplier",
            )?;
            clear(io, PLL_MODE, PLL_TAKE);
        }
    }
    set(io, PLL_USER, PLL_MAIN_OUTPUT);
    io.write(
        PLL_MODE,
        (io.read(PLL_MODE) | PLL_OUT_OF_RESET) & !PLL_OUTPUT,
    );
    io.write(PLL_RUN, 1);
    wait(
        io,
        PLL_MODE,
        PLL_LOCKED,
        PLL_LOCKED,
        LOCK_US,
        "the PLL's lock",
    )?;
    set(io, PLL_MODE, PLL_OUTPUT);
    io.barrier();
    Ok(())
}

/// The two clocks of the video block's register bus, as they are: readable at any time, as
/// the global clock controller always has power.
pub fn register_clocks(io: &dyn Io) -> (u32, u32) {
    (
        io.read(REGISTER_BUS_CLOCK),
        io.read(REGISTER_REFERENCE_CLOCK),
    )
}

/// The registers that say how far the power is, with what each is: for a caller that has the
/// rails up and the register bus clocks set, as after any [`up`].
pub fn state(io: &dyn Io) -> [(&'static str, u32); 10] {
    [
        ("register bus clock", io.read(REGISTER_BUS_CLOCK)),
        (
            "register reference clock",
            io.read(REGISTER_REFERENCE_CLOCK),
        ),
        ("bus clock", io.read(BUS_CLOCK)),
        ("PLL mode", io.read(PLL_MODE)),
        ("controller domain", io.read(Reg::Clock(CONTROLLER_DOMAIN))),
        (
            "controller domain state",
            io.read(Reg::Clock(CONTROLLER_DOMAIN + 4)),
        ),
        ("controller clock", io.read(CONTROLLER_CLOCK)),
        ("core domain", io.read(Reg::Clock(CORE_DOMAIN))),
        ("core domain state", io.read(Reg::Clock(CORE_DOMAIN + 4))),
        ("core clock", io.read(CORE_CLOCK)),
    ]
}

/// Sets a reset bit for [`RESET_US`] and clears it.
fn pulse(io: &dyn Io, r: Reg) {
    set(io, r, CLOCK_RESET);
    io.delay_us(RESET_US);
    clear(io, r, CLOCK_RESET);
}

/// Gives the codec power and its clocks, and returns its wrapper's version: the first of
/// its own registers read, and only once everything before it came.
///
/// The caller has the rails at [`MEMORY_RAIL`] and [`MULTIMEDIA_RAIL`] or above.
pub fn up(io: &dyn Io) -> Result<u32, Stuck> {
    // The register bus of the whole video block: without these two the first access to the
    // video clock controller resets the machine, rails or no rails. They stay set for good,
    // and the hardware says nothing to wait for.
    set(io, REGISTER_BUS_CLOCK, CLOCK_ENABLE);
    set(io, REGISTER_REFERENCE_CLOCK, CLOCK_ENABLE);
    io.barrier();
    // The controller's own clocks, which nothing ever stops.
    set(io, BUS_CLOCK_OF_CONTROLLER, CLOCK_ENABLE);
    set(io, REFERENCE_CLOCK, CLOCK_ENABLE);
    domain_on(io, CONTROLLER_DOMAIN, "the controller's domain")?;
    pulse(io, BUS_CLOCK);
    pulse(io, CONTROLLER_CLOCK);
    // Not waited for: this clock does not say that it runs.
    set(io, BUS_CLOCK, CLOCK_ENABLE);
    pll_on(io)?;
    source(io, SOURCE_PLL, "the clocks' source")?;
    // The controller's clock is half the PLL's, the core's a third.
    io.write(CONTROLLER_DIVIDER, 1);
    io.write(CORE_DIVIDER, 2);
    clock_on(io, CONTROLLER_CLOCK, "the controller's clock")?;
    domain_on(io, CORE_DOMAIN, "the core's domain")?;
    clock_on(io, CORE_CLOCK, "the core's clock")?;
    Ok(io.read(VERSION))
}

/// Takes the clocks and the power from a codec whose firmware does not run, in the reverse
/// order, and goes on past what does not come: each step stands for itself. Returns the first
/// thing that did not come.
///
/// The clocks' source goes back to the crystal before the PLL stops: a domain comes on only
/// with a source that runs, and one left at the stopped PLL stays half on at the next [`up`]
/// (seen on the Radxa Dragon Q8B: `0x68226800`).
pub fn down(io: &dyn Io) -> Result<(), Stuck> {
    let core = core_off(io);
    let controller = controller_off(io);
    core.and(controller)
}

/// The first half of [`down`]: the core's clock and domain.
///
/// # Errors
/// The domain did not go off.
pub fn core_off(io: &dyn Io) -> Result<(), Stuck> {
    clear(io, CORE_CLOCK, CLOCK_ENABLE);
    domain_off(io, CORE_DOMAIN, "the core's domain going off")
}

/// The second half of [`down`]: the source back to the crystal, the resets, the controller's
/// clocks, the PLL and the controller's domain.
///
/// # Errors
/// The first thing that did not come.
pub fn controller_off(io: &dyn Io) -> Result<(), Stuck> {
    let parked = source(
        io,
        SOURCE_CRYSTAL,
        "the clocks' source going back to the crystal",
    );
    // The bus and the controller are reset before their clocks stop.
    pulse(io, BUS_CLOCK);
    pulse(io, CONTROLLER_CLOCK);
    clear(io, CONTROLLER_CLOCK, CLOCK_ENABLE);
    clear(io, BUS_CLOCK, CLOCK_ENABLE);
    clear(io, PLL_MODE, PLL_OUTPUT);
    io.write(PLL_RUN, 0);
    let controller = domain_off(io, CONTROLLER_DOMAIN, "the controller's domain going off");
    parked.and(controller)
}

/// Gives the core's domain to the firmware, which then switches it as it has work, or takes
/// it back.
pub fn core_by_hardware(io: &dyn Io, yes: bool) {
    let r = Reg::Clock(CORE_DOMAIN);
    if yes {
        set(io, r, DOMAIN_BY_HARDWARE);
    } else {
        clear(io, r, DOMAIN_BY_HARDWARE);
    }
}

/// Waits for the core's domain to be on, after it was taken back from the firmware.
///
/// # Errors
/// It did not come on.
pub fn core_domain_on(io: &dyn Io) -> Result<(), Stuck> {
    let r = Reg::Clock(CORE_DOMAIN);
    wait(io, r, DOMAIN_ON, DOMAIN_ON, DOMAIN_US, "the core's domain")
}
