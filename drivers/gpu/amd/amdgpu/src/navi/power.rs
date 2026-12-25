// SPDX-License-Identifier: MIT
// Copyright 2019 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! Navi 22's power management firmware (SMU 11.0.11; the reference's
//! `smu_v11_0.c`, `sienna_cichlid_ppt.c` and its interface headers): the
//! mailbox, the board's power table, and the order in which the firmware is
//! given it and told what it may manage.

use alloc::vec::Vec;

use crate::rdna2::psp::Memory;
use crate::rdna2::smu::{Error as MessageError, Mailbox, Slot, exchange};
use crate::regs::Window;
use crate::vbios::Image;

/// The mailbox: `MP1_SMN_C2PMSG_66`, `_82` and `_90`, in the register window.
pub const MESSAGE: usize = 0x5_8a08;
pub const ARGUMENT: usize = 0x5_8a48;
pub const RESPONSE: usize = 0x5_8a68;

/// The messages (`smu_v11_0_7_ppsmc.h`).
pub mod message {
    pub const GET_VERSION: u32 = 0x02;
    pub const GET_INTERFACE_VERSION: u32 = 0x03;
    pub const ALLOWED_FEATURES_LOW: u32 = 0x04;
    pub const ALLOWED_FEATURES_HIGH: u32 = 0x05;
    pub const ENABLE_ALL_FEATURES: u32 = 0x06;
    pub const DISABLE_ALL_FEATURES: u32 = 0x07;
    pub const RUNNING_FEATURES_LOW: u32 = 0x0c;
    pub const RUNNING_FEATURES_HIGH: u32 = 0x0d;
    pub const TABLE_ADDRESS_HIGH: u32 = 0x0e;
    pub const TABLE_ADDRESS_LOW: u32 = 0x0f;
    pub const TABLE_FROM_FIRMWARE: u32 = 0x12;
    pub const TABLE_TO_FIRMWARE: u32 = 0x13;
    pub const SOFT_MIN_CLOCK: u32 = 0x19;
    pub const SOFT_MAX_CLOCK: u32 = 0x1a;
    pub const MIN_CLOCK: u32 = 0x1d;
    pub const MAX_CLOCK: u32 = 0x1e;
    pub const LINK_LEVEL: u32 = 0x20;
    pub const RESET_CHIP: u32 = 0x30;
    pub const CALIBRATE_VOLTAGE: u32 = 0x36;
}

/// The tables exchanged through video memory
/// (`smu11_driver_if_sienna_cichlid.h`).
pub const POWER_TABLE: u32 = 0;
pub const METRICS_TABLE: u32 = 5;

/// What the firmware may manage, by feature bit.
pub mod feature {
    pub const PREFETCHER: u32 = 0;
    pub const GRAPHICS_CLOCK: u32 = 1;
    pub const GRAPHICS_CLOCK_OPTIMISER: u32 = 2;
    pub const MEMORY_CLOCK: u32 = 3;
    pub const FABRIC_CLOCK: u32 = 4;
    pub const SOC_CLOCK: u32 = 5;
    pub const SECURITY_CLOCK: u32 = 6;
    pub const LINK: u32 = 7;
    pub const DISPLAY_CLOCK: u32 = 8;
    pub const MEMORY_INTERFACE_VOLTAGE: u32 = 10;
    pub const MEMORY_VOLTAGE: u32 = 11;
    pub const GRAPHICS_DEEP_SLEEP: u32 = 12;
    pub const SOC_DEEP_SLEEP: u32 = 13;
    pub const FABRIC_DEEP_SLEEP: u32 = 14;
    pub const DISPLAY_DEEP_SLEEP: u32 = 16;
    pub const MEMORY_DEEP_SLEEP: u32 = 17;
    pub const GRAPHICS_ULTRA_LOW_VOLTAGE: u32 = 18;
    pub const FIRMWARE_STATES: u32 = 19;
    pub const BUS_ACTIVE_CHIP_OFF: u32 = 21;
    pub const PACKAGE_POWER: u32 = 24;
    pub const DESIGN_CURRENT: u32 = 25;
    pub const REGULATOR_HOT: u32 = 29;
    pub const CRITICAL_TEMPERATURE: u32 = 31;
    pub const FAN: u32 = 32;
    pub const THERMAL: u32 = 33;
    pub const GRAPHICS_SPREAD_SPECTRUM: u32 = 37;
    pub const OUT_OF_BAND_MONITOR: u32 = 38;
    pub const VOLTAGE_DROOP: u32 = 42;
    pub const REGISTER_NETWORK_GATING: u32 = 44;
    pub const FABRIC_STATES: u32 = 45;
}

/// The features the driver allows: the reference's default for this chip
/// without the ones that take a block's power away (the graphics block's
/// "off", the hubs' and the video engines'), without the link's deep sleep,
/// which needs the bridge's power states, and without the one that is for
/// boards that signal battery power.
pub const FEATURES: u64 = {
    use feature as f;
    let all = [
        f::PREFETCHER,
        f::GRAPHICS_CLOCK,
        f::GRAPHICS_CLOCK_OPTIMISER,
        f::MEMORY_CLOCK,
        f::FABRIC_CLOCK,
        f::SOC_CLOCK,
        f::SECURITY_CLOCK,
        f::LINK,
        f::DISPLAY_CLOCK,
        f::MEMORY_INTERFACE_VOLTAGE,
        f::MEMORY_VOLTAGE,
        f::GRAPHICS_DEEP_SLEEP,
        f::SOC_DEEP_SLEEP,
        f::FABRIC_DEEP_SLEEP,
        f::DISPLAY_DEEP_SLEEP,
        f::MEMORY_DEEP_SLEEP,
        f::GRAPHICS_ULTRA_LOW_VOLTAGE,
        f::FIRMWARE_STATES,
        f::BUS_ACTIVE_CHIP_OFF,
        f::PACKAGE_POWER,
        f::DESIGN_CURRENT,
        f::REGULATOR_HOT,
        f::CRITICAL_TEMPERATURE,
        f::FAN,
        f::THERMAL,
        f::GRAPHICS_SPREAD_SPECTRUM,
        f::OUT_OF_BAND_MONITOR,
        f::VOLTAGE_DROOP,
        f::REGISTER_NETWORK_GATING,
        f::FABRIC_STATES,
    ];
    let mut mask = 0;
    let mut i = 0;
    while i < all.len() {
        mask |= 1 << all[i];
        i += 1;
    }
    mask
};

/// The power table's size (`PPTable_t`), and where in it are the graphics
/// clock's levels, the link's levels, and the board's part, which goes on to
/// the end of `BoardReserved`.
pub const TABLE_BYTES: usize = 1668;
const TABLE_LINK_SPEED: usize = 0x3d4;
const TABLE_LINK_WIDTH: usize = 0x3d6;
const TABLE_BOARD: core::ops::Range<usize> = 0x540..0x664;

/// The video BIOS's data tables: the board's part of the power table
/// (`smc_dpm_info`, format 4.9) and the power table itself (`powerplayinfo`,
/// whose own header is before the table). The latter's format number is not a
/// measure: AMD's header says 15, a Radeon RX 6700 XT has 16, and the reference
/// does not look. Its size and the revision after the number say the layout.
const BOARD_INDEX: usize = 2;
const BOARD_FORMAT: (u8, u8) = (4, 9);
const BOARD_AT: usize = 4;
const POWER_INDEX: usize = 15;
const POWER_FORMATS: core::ops::RangeInclusive<u8> = 15..=16;
const POWER_REVISION: u8 = 2;
const POWER_AT: usize = 0x322;

/// The lowest and highest of the graphics clock and of the memory's, in MHz.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clocks {
    pub graphics: (u16, u16),
    pub memory: (u16, u16),
}

/// Where the clocks' levels are in the power table: two of the graphics
/// clock (a range), four of the memory's.
const TABLE_GRAPHICS: usize = 0x20c;
const TABLE_MEMORY: usize = 0x25c;

/// The clocks a power table has.
#[must_use]
pub fn clocks(table: &[u8]) -> Clocks {
    let at = |at: usize| {
        table
            .get(at..)
            .and_then(|b| b.first_chunk::<2>())
            .map_or(0, |b| u16::from_le_bytes(*b))
    };
    Clocks {
        graphics: (at(TABLE_GRAPHICS), at(TABLE_GRAPHICS + 2)),
        memory: (at(TABLE_MEMORY), at(TABLE_MEMORY + 6)),
    }
}

/// Why the power firmware was not started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The video BIOS has no such data table.
    NoTable(usize),
    /// The table's format is another, or it is too short for it.
    Format(usize, u8, u8),
    /// The firmware refused a message.
    Message(u32, MessageError),
}

/// The type code by which the security processor knows the power firmware.
pub const FIRMWARE_KIND: u32 = 18;

/// The firmware's image in its file.
///
/// # Errors
///
/// The file is not such a container.
pub fn firmware(file: &[u8]) -> Result<&[u8], crate::gcfw::Error> {
    let h = crate::gcfw::header(file, true)?;
    if h.major != 2 {
        return Err(crate::gcfw::Error::Version);
    }
    Ok(h.payload)
}

/// The power table for the firmware, from the video BIOS.
///
/// # Errors
///
/// [`Error::NoTable`] or [`Error::Format`].
pub fn table(image: &Image) -> Result<Vec<u8>, Error> {
    // A data table: its size, its format's two numbers, and what it holds.
    let find = |index: usize| {
        let b = image
            .data_table(index)
            .and_then(|at| image.bytes.get(at..))
            .ok_or(Error::NoTable(index))?;
        let [s0, s1, major, minor, ..] = *b else {
            return Err(Error::NoTable(index));
        };
        let size = usize::from(u16::from_le_bytes([s0, s1]));
        let whole = b.get(..size).ok_or(Error::Format(index, major, minor))?;
        Ok((whole, major, minor))
    };
    let (power, major, minor) = find(POWER_INDEX)?;
    let bad = Error::Format(POWER_INDEX, major, minor);
    if !POWER_FORMATS.contains(&major)
        || power.len() != POWER_AT + TABLE_BYTES
        || power.get(4) != Some(&POWER_REVISION)
    {
        return Err(bad);
    }
    let mut table = power
        .get(POWER_AT..POWER_AT + TABLE_BYTES)
        .ok_or(bad)?
        .to_vec();
    let (board, major, minor) = find(BOARD_INDEX)?;
    let bad = Error::Format(BOARD_INDEX, major, minor);
    if (major, minor) != BOARD_FORMAT {
        return Err(bad);
    }
    let board = board
        .get(BOARD_AT..BOARD_AT + TABLE_BOARD.len())
        .ok_or(bad)?;
    table[TABLE_BOARD].copy_from_slice(board);
    Ok(table)
}

/// The PCI Express link's limits as the firmware counts them: the
/// generation less one, and the width's code (1 lane is 1, 2 is 2, 4 is 3,
/// 8 is 4, 12 is 5, 16 is 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub generation: u8,
    pub width: u8,
}

impl Link {
    /// From the speed and lane numbers of the link capabilities registers
    /// (the lower of the two ends').
    #[must_use]
    pub const fn new(speed: u8, lanes: u8) -> Self {
        Self {
            generation: speed.saturating_sub(1),
            width: match lanes {
                16.. => 6,
                12.. => 5,
                8.. => 4,
                4.. => 3,
                2.. => 2,
                _ => 1,
            },
        }
    }

    /// The arguments for the link's two levels: the table's own, no higher
    /// than the link goes.
    fn levels(self, table: &[u8]) -> [u32; 2] {
        let at = |o: usize| table.get(o).copied().unwrap_or(0);
        [0, 1].map(|i| {
            let speed = at(TABLE_LINK_SPEED + i).min(self.generation);
            let width = at(TABLE_LINK_WIDTH + i).max(1).min(self.width);
            u32::from(i == 1) << 16 | u32::from(speed) << 8 | u32::from(width)
        })
    }
}

/// The mailbox over the register window.
#[derive(Debug)]
struct Direct<'a, W: Window + ?Sized>(&'a W);

impl<W: Window + ?Sized> Direct<'_, W> {
    const fn at(slot: Slot) -> usize {
        match slot {
            Slot::Message => MESSAGE,
            Slot::Argument => ARGUMENT,
            Slot::Response => RESPONSE,
        }
    }
}

impl<W: Window + ?Sized> Mailbox for Direct<'_, W> {
    fn get(&self, slot: Slot) -> u32 {
        self.0.read32(Self::at(slot))
    }
    fn set(&self, slot: Slot, value: u32) {
        self.0.write32(Self::at(slot), value);
    }
}

/// How often the reference looks for an answer, a microsecond apart.
pub const POLLS: u32 = 2_000_000;

/// Sends `msg` with `arg` and returns the answer's argument.
///
/// # Errors
///
/// [`Error::Message`].
pub fn send<W: Window + ?Sized>(
    w: &W,
    msg: u32,
    arg: u32,
    polls: u32,
    pause_us: &dyn Fn(u32),
) -> Result<u32, Error> {
    exchange(&Direct(w), msg, arg, polls, pause_us).map_err(|e| Error::Message(msg, e))
}

/// The features that run now.
///
/// # Errors
///
/// [`Error::Message`].
pub fn running_features<W: Window + ?Sized>(
    w: &W,
    polls: u32,
    pause_us: &dyn Fn(u32),
) -> Result<u64, Error> {
    let low = send(w, message::RUNNING_FEATURES_LOW, 0, polls, pause_us)?;
    let high = send(w, message::RUNNING_FEATURES_HIGH, 0, polls, pause_us)?;
    Ok(u64::from(high) << 32 | u64::from(low))
}

/// What the start needs.
#[derive(Clone, Copy, Debug)]
pub struct Setup<'a> {
    /// The buffer for tables in video memory, by GPU address, page aligned.
    pub buffer: u64,
    /// The power table ([`table`]).
    pub table: &'a [u8],
    /// The features allowed.
    pub features: u64,
    pub link: Link,
}

/// Gives the running firmware its power table and lets it manage the clocks
/// and voltages, in the reference's order (`smu_smc_hw_setup`). Returns the
/// features that run after.
///
/// # Errors
///
/// [`Error::Message`] with the message that failed; the firmware goes on
/// with what it had been given before.
pub fn start<W: Window + ?Sized, M: Memory + ?Sized>(
    w: &W,
    m: &M,
    s: &Setup<'_>,
    polls: u32,
    pause_us: &dyn Fn(u32),
) -> Result<u64, Error> {
    let half = |v: u64, high: bool| {
        u32::try_from(if high { v >> 32 } else { v & 0xffff_ffff }).unwrap_or(0)
    };
    m.write(s.buffer, s.table);
    m.flush();
    for (msg, arg) in [
        (message::TABLE_ADDRESS_HIGH, half(s.buffer, true)),
        (message::TABLE_ADDRESS_LOW, half(s.buffer, false)),
        (message::TABLE_TO_FIRMWARE, POWER_TABLE),
        (message::CALIBRATE_VOLTAGE, 0),
        (message::ALLOWED_FEATURES_HIGH, half(s.features, true)),
        (message::ALLOWED_FEATURES_LOW, half(s.features, false)),
        (message::ENABLE_ALL_FEATURES, 0),
    ] {
        send(w, msg, arg, polls, pause_us)?;
    }
    let running = running_features(w, polls, pause_us)?;
    for level in s.link.levels(s.table) {
        send(w, message::LINK_LEVEL, level, polls, pause_us)?;
    }
    Ok(running)
}

/// What the firmware measures (`SmuMetrics_V2_t`, which it answers with from
/// version 65.45 on; the one FreeBSD's packages have is 65.63).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    pub graphics_mhz: u16,
    pub soc_mhz: u16,
    pub memory_mhz: u16,
    /// In percent.
    pub graphics_activity: u16,
    pub power_w: u16,
    /// In degrees Celsius.
    pub edge: u16,
    pub hot_spot: u16,
    pub fan_rpm: u16,
    /// How much the limit most at work holds the clocks back, in percent.
    pub throttled: u8,
}

/// The size of the metrics table with its padding (`SmuMetricsExternal_t`).
pub const METRICS_BYTES: usize = 200;

impl Metrics {
    /// Decodes the table's bytes.
    #[must_use]
    pub fn decode(b: &[u8]) -> Option<Self> {
        let half = |at: usize| Some(u16::from_le_bytes(*b.get(at..)?.first_chunk::<2>()?));
        let word = |at: usize| Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?));
        // The current clocks: an array of words by clock.
        let clock = |id: usize| Some(u16::try_from(word(4 * id)?).unwrap_or(u16::MAX));
        Some(Self {
            graphics_mhz: clock(0)?,
            soc_mhz: clock(1)?,
            memory_mhz: clock(2)?,
            graphics_activity: half(0x40)?,
            power_w: half(0x48)?,
            edge: half(0x4a)?,
            hot_spot: half(0x4c)?,
            fan_rpm: half(0x7a)?,
            throttled: *b.get(0x64..0x78)?.iter().max()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use core::cell::RefCell;

    const BUFFER: u64 = 0x80_0a20_0000;

    /// The firmware: it answers every message, takes the table and says its
    /// features run once enabled.
    #[derive(Default)]
    struct Model {
        argument: RefCell<u32>,
        response: RefCell<u32>,
        sent: RefCell<Vec<(u32, u32)>>,
        refuses: u32,
        table: RefCell<Vec<u8>>,
        flushed: RefCell<bool>,
    }

    impl Window for Model {
        fn read32(&self, o: usize) -> u32 {
            match o {
                RESPONSE => *self.response.borrow(),
                ARGUMENT => *self.argument.borrow(),
                _ => panic!("read of {o:#x}"),
            }
        }
        fn write32(&self, o: usize, v: u32) {
            match o {
                RESPONSE => *self.response.borrow_mut() = v,
                ARGUMENT => *self.argument.borrow_mut() = v,
                MESSAGE => {
                    assert_eq!(*self.response.borrow(), 0);
                    let arg = *self.argument.borrow();
                    self.sent.borrow_mut().push((v, arg));
                    *self.argument.borrow_mut() = match v {
                        message::TABLE_TO_FIRMWARE => {
                            assert!(*self.flushed.borrow());
                            0
                        }
                        message::RUNNING_FEATURES_LOW => 0x8000_0003,
                        message::RUNNING_FEATURES_HIGH => 0x41,
                        _ => arg,
                    };
                    *self.response.borrow_mut() = if v == self.refuses { 0xff } else { 1 };
                }
                _ => panic!("write of {o:#x}"),
            }
        }
    }

    impl Memory for Model {
        fn write(&self, gpu: u64, data: &[u8]) {
            assert_eq!(gpu, BUFFER);
            *self.table.borrow_mut() = data.to_vec();
        }
        fn read32(&self, _: u64) -> u32 {
            0
        }
        fn flush(&self) {
            *self.flushed.borrow_mut() = true;
        }
        fn invalidate(&self) {}
    }

    fn model(refuses: u32) -> Model {
        Model {
            response: RefCell::new(1),
            refuses,
            ..Model::default()
        }
    }

    fn setup(table: &[u8]) -> Setup<'_> {
        Setup {
            buffer: BUFFER,
            table,
            features: 0x12_3456_789a,
            link: Link::new(4, 16),
        }
    }

    #[test]
    fn the_firmware_is_the_containers_payload_and_only_of_its_version() {
        let mut f = vec![0u8; 0x110];
        f[0..4].copy_from_slice(&0x110u32.to_le_bytes());
        f[4..8].copy_from_slice(&0x2cu32.to_le_bytes());
        f[8] = 2;
        f[0x14..0x18].copy_from_slice(&8u32.to_le_bytes());
        f[0x18..0x1c].copy_from_slice(&0x100u32.to_le_bytes());
        f[0x100..0x108].fill(7);
        assert_eq!(firmware(&f), Ok(&[7u8; 8][..]));
        f[8] = 1;
        assert!(firmware(&f).is_err());
        assert!(firmware(&f[..0x40]).is_err());
    }

    #[test]
    fn the_firmware_is_started_in_the_references_order() {
        let mut table = vec![7; TABLE_BYTES];
        table[TABLE_LINK_SPEED..TABLE_LINK_SPEED + 4].copy_from_slice(&[0, 3, 6, 6]);
        let m = model(0);
        let running = start(&m, &m, &setup(&table), 5, &|_| {});
        assert_eq!(running, Ok(0x41_8000_0003));
        assert_eq!(*m.table.borrow(), table);
        assert_eq!(
            *m.sent.borrow(),
            [
                (0x0e, 0x80),
                (0x0f, 0x0a20_0000),
                (0x13, 0),
                (0x36, 0),
                (0x05, 0x12),
                (0x04, 0x3456_789a),
                (0x06, 0),
                (0x0c, 0),
                (0x0d, 0),
                (0x20, 0x0006),
                (0x20, 0x1_0306),
            ]
        );
    }

    #[test]
    fn a_refused_message_stops_the_start() {
        let table = vec![0; TABLE_BYTES];
        let m = model(message::TABLE_TO_FIRMWARE);
        assert_eq!(
            start(&m, &m, &setup(&table), 5, &|_| {}),
            Err(Error::Message(0x13, MessageError::Failed))
        );
        assert_eq!(m.sent.borrow().len(), 3);
    }

    #[test]
    fn the_link_goes_no_further_than_both_ends() {
        let mut table = vec![0; TABLE_BYTES];
        table[TABLE_LINK_SPEED..TABLE_LINK_SPEED + 4].copy_from_slice(&[0, 3, 1, 6]);
        assert_eq!(Link::new(3, 8).levels(&table), [0x0001, 0x1_0204]);
        assert_eq!(Link::new(0, 0).levels(&table), [0x0001, 0x1_0001]);
        // A short table gives the lowest level, not a panic.
        assert_eq!(Link::new(4, 16).levels(&[]), [0x0001, 0x1_0001]);
    }

    #[test]
    fn the_features_left_to_the_firmware_are_the_ones_named() {
        // Not the graphics block's off, the video engines', the hubs', the
        // link's deep sleep or the battery signal.
        for off in [15, 20, 22, 28, 40, 41] {
            assert_eq!(FEATURES >> off & 1, 0, "feature {off}");
        }
        assert_eq!(FEATURES.count_ones(), 30);
    }

    /// An image with a power table and a board table of the given formats.
    fn image(power: u8, board: (u8, u8), board_bytes: usize) -> Image {
        let mut b = vec![0u8; 0x1000];
        let put = |b: &mut Vec<u8>, at: usize, v: usize| {
            b[at..at + 2].copy_from_slice(&u16::try_from(v).unwrap().to_le_bytes());
        };
        b[0] = 0x55;
        b[1] = 0xaa;
        put(&mut b, 0x48, 0x60);
        b[0x64..0x68].copy_from_slice(b"ATOM");
        put(&mut b, 0x60 + 0x1e, 0x100);
        put(&mut b, 0x60 + 0x20, 0x110);
        put(&mut b, 0x100, 4);
        put(&mut b, 0x110, 4 + 2 * 16);
        put(&mut b, 0x114 + 2 * BOARD_INDEX, 0x200);
        put(&mut b, 0x114 + 2 * POWER_INDEX, 0x400);
        put(&mut b, 0x200, board_bytes);
        b[0x202] = board.0;
        b[0x203] = board.1;
        b[0x204..0x200 + 296].fill(0xbb);
        put(&mut b, 0x400, 2470);
        b[0x402] = power;
        b[0x404] = POWER_REVISION;
        b[0x400 + POWER_AT..0x400 + POWER_AT + TABLE_BYTES].fill(0xaa);
        Image::parse(b).unwrap()
    }

    #[test]
    fn the_power_table_is_the_bioss_with_the_boards_part_in_it() {
        let t = table(&image(16, (4, 9), 296)).unwrap();
        assert_eq!(table(&image(15, (4, 9), 296)).as_ref(), Ok(&t));
        assert_eq!(t.len(), TABLE_BYTES);
        for (i, b) in t.iter().enumerate() {
            let want = if TABLE_BOARD.contains(&i) { 0xbb } else { 0xaa };
            assert_eq!(*b, want, "{i:#x}");
        }
        assert_eq!(
            table(&image(12, (4, 9), 296)),
            Err(Error::Format(15, 12, 0))
        );
        assert_eq!(table(&image(15, (4, 7), 296)), Err(Error::Format(2, 4, 7)));
        assert_eq!(table(&image(15, (4, 9), 200)), Err(Error::Format(2, 4, 9)));
    }

    #[test]
    fn the_metrics_decode() {
        let mut b = vec![0u8; METRICS_BYTES];
        b[0..4].copy_from_slice(&2500u32.to_le_bytes());
        b[8..12].copy_from_slice(&1000u32.to_le_bytes());
        b[0x48] = 186;
        b[0x4c] = 74;
        b[0x66] = 40;
        b[0x7a..0x7c].copy_from_slice(&1450u16.to_le_bytes());
        let m = Metrics::decode(&b).unwrap();
        assert_eq!((m.graphics_mhz, m.memory_mhz, m.power_w), (2500, 1000, 186));
        assert_eq!((m.hot_spot, m.throttled, m.fan_rpm), (74, 40, 1450));
        assert_eq!(Metrics::decode(&b[..0x60]), None);
    }
}
