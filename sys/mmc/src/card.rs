// SPDX-License-Identifier: BSD-2-Clause
//! A card: finding out what is in the slot, and moving its data.
//!
//! - [`discover`] powers the bus up, brings the card from idle to transfer
//!   state, and raises the clock and bus width to what card and controller
//!   both have (FreeBSD's `mmc_go_discovery`, `mmc_discover_cards`, and
//!   `mmc_calculate_clock`, for one SD memory card). The card stays
//!   selected.
//! - [`Card::transfer`] reads or writes. One that fails leaves the card in
//!   the middle of it, where it takes no other command: it is stopped,
//!   waited for, and tried again.
//! - [`Card::erase`] erases whole erase sectors; [`Eraser`] turns a run of
//!   deletes into them.
//!
//! Behavior reference: sys/dev/mmc/mmc.c, mmc_subr.c, mmcsd.c.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use core::fmt::Arguments;

use sched::Sleepable;
use vm::object::IoBuf;

use crate::host::{Direction, Host, Ios, MmcError, Request, Response};
use crate::proto::{Cid, Csd, SECTOR, Scr, acmd, allocation_unit, cmd, ocr, r1};

/// Tries after the first (`CMD_RETRIES`).
const RETRIES: u32 = 3;
/// The clock while a card is identified (`SD_MMC_CARD_ID_FREQUENCY`).
const ID_CLOCK: u32 = 400_000;
/// The high-speed timing's clock (`SD_HS_MAX`).
const HIGH_SPEED: u32 = 50_000_000;
/// The switch command's class.
const CLASS_SWITCH: u32 = 1 << 10;
/// How long a card may take to come back from a transfer that failed, ms:
/// the longest busy time the standard allows a write.
const RECOVERY_MS: u32 = 500;

/// A card in transfer state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// Its relative address.
    pub rca: u16,
    pub cid: Cid,
    /// Addressed in sectors rather than bytes.
    pub high_capacity: bool,
    pub sectors: u64,
    /// The erase sector, in sectors.
    pub erase_sectors: u32,
    pub read_only: bool,
    /// The bus it is driven with.
    pub ios: Ios,
}

/// Messages about the bus, in FreeBSD's words.
type Log<'a> = &'a dyn Fn(Arguments<'_>);

struct Bus<'a> {
    host: &'a dyn Host,
    s: &'a Sleepable,
    log: Log<'a>,
    /// Errors are expected.
    quiet: bool,
}

impl Bus<'_> {
    /// `mmc_wait_for_cmd`.
    fn command(&self, req: &mut Request, retries: u32) -> Result<u32, MmcError> {
        let len = req.buf.len();
        let mut tries = 0;
        loop {
            match self.host.request(self.s, req) {
                Ok(()) => return Ok(req.answer[0]),
                Err(e) if tries < retries && e != MmcError::Gone && req.buf.len() == len => {
                    tries += 1;
                }
                Err(e) => {
                    if !self.quiet {
                        (self.log)(format_args!(
                            "CMD{} failed, RESULT: {}",
                            req.opcode,
                            e.code()
                        ));
                    }
                    return Err(e);
                }
            }
        }
    }

    fn send(&self, opcode: u8, arg: u32, response: Response) -> Result<u32, MmcError> {
        self.command(&mut Request::new(opcode, arg, response), RETRIES)
    }

    /// `mmc_wait_for_app_cmd`: `req` as an application command of the card
    /// at `rca`.
    fn app(&self, rca: u16, req: &mut Request) -> Result<u32, MmcError> {
        let len = req.buf.len();
        let mut tries = 0;
        loop {
            let mut app = Request::new(cmd::APP_CMD, u32::from(rca) << 16, Response::Short);
            let r = match self.host.request(self.s, &mut app) {
                Ok(()) if app.answer[0] & r1::APP_CMD == 0 => Err(MmcError::Failed),
                Ok(()) => self.host.request(self.s, req),
                Err(e) => Err(e),
            };
            match r {
                Ok(()) => return Ok(req.answer[0]),
                Err(e) if tries < RETRIES && e != MmcError::Gone && req.buf.len() == len => {
                    tries += 1;
                }
                Err(e) => {
                    if !self.quiet {
                        (self.log)(format_args!(
                            "ACMD{} failed, RESULT: {}",
                            req.opcode,
                            e.code()
                        ));
                    }
                    return Err(e);
                }
            }
        }
    }

    /// `N` bytes the card answers `req` with.
    fn read<const N: usize>(
        &self,
        app: Option<u16>,
        opcode: u8,
        arg: u32,
    ) -> Result<[u8; N], MmcError> {
        let mut req = Request::new(opcode, arg, Response::Short)
            .data(Direction::Read, IoBuf::from(vec![0; N]));
        match app {
            Some(rca) => self.app(rca, &mut req)?,
            None => self.command(&mut req, RETRIES)?,
        };
        req.buf.to_vec().try_into().map_err(|_| MmcError::Failed)
    }

    /// `mmc_idle_cards`.
    fn idle(&self) {
        self.host.sleep_ms(self.s, 1);
        let _ = self.send(cmd::GO_IDLE_STATE, 0, Response::None);
        self.host.sleep_ms(self.s, 1);
    }

    /// Whether the card knows version 2's interface condition, and works
    /// at 2.7 to 3.6 V (`mmc_send_if_cond`).
    fn if_cond(&self) -> bool {
        self.send(cmd::SEND_IF_COND, 1 << 8 | 0xaa, Response::Short)
            .is_ok_and(|r| r & 0xfff == 1 << 8 | 0xaa)
    }

    /// `mmc_send_app_op_cond`: the card's operating conditions, asked
    /// until it has powered up if `want` offers it a voltage.
    fn op_cond(&self, want: u32) -> Result<u32, MmcError> {
        for _ in 0..1000 {
            let mut req = Request::new(acmd::SD_SEND_OP_COND, want, Response::Unchecked);
            let r = self.app(0, &mut req)?;
            if r & ocr::READY != 0 || want & ocr::VOLTAGE == 0 {
                return Ok(r);
            }
            self.host.sleep_ms(self.s, 10);
        }
        Err(MmcError::Timeout)
    }

    /// `mmc_select_card`; 0 deselects.
    fn select(&self, rca: u16) -> Result<(), MmcError> {
        let response = if rca == 0 {
            Response::None
        } else {
            Response::Busy
        };
        self.send(cmd::SELECT_CARD, u32::from(rca) << 16, response)
            .map(|_| ())
    }

    /// `mmc_sd_switch` for the access mode: function `value`, checked or
    /// set.
    fn switch(&self, set: bool, value: u32) -> Result<[u8; 64], MmcError> {
        let arg = u32::from(set) << 31 | 0x00ff_fff0 | value;
        self.read::<64>(None, cmd::SWITCH_FUNC, arg)
    }
}

/// Finds out what is in the slot, and readies it. The bus is powered down
/// if there is nothing in it that this drives; `log` has been told.
pub fn discover(host: &dyn Host, s: &Sleepable, log: Log<'_>) -> Option<Card> {
    let card = identify(host, s, log);
    if card.is_none() {
        host.set_ios(s, &Ios::OFF);
    }
    card
}

fn identify(host: &dyn Host, s: &Sleepable, log: Log<'_>) -> Option<Card> {
    let caps = host.caps();
    let mut bus = Bus {
        host,
        s,
        log,
        quiet: !bus::bootverbose(),
    };
    // `mmc_power_up`: at the highest voltage, first without a clock.
    let Some(vdd) = caps.voltages.checked_ilog2() else {
        log(format_args!("No compatible cards found on bus"));
        return None;
    };
    let mut ios = Ios {
        vdd: Some(vdd),
        clock: 0,
        four_bit: false,
    };
    host.set_ios(s, &ios);
    host.sleep_ms(s, 1);
    ios.clock = ID_CLOCK.min(caps.max_clock);
    host.set_ios(s, &ios);
    host.sleep_ms(s, 2);

    bus.idle();
    bus.if_cond();
    let asked = bus.op_cond(0).unwrap_or(0);
    let window = asked & ocr::VOLTAGE;
    if window == 0 {
        log(format_args!("No compatible cards found on bus"));
        return None;
    }
    bus.idle();
    let high = if bus.if_cond() { ocr::CCS } else { 0 };
    // Its answer is not needed: a card that did not power up does not
    // answer the next command.
    let up = bus.op_cond(high | window);
    if !bus.quiet {
        log(format_args!(
            "Operating conditions 0x{asked:08x}, offered 0x{:08x}: {up:08x?}",
            high | window
        ));
    }

    let mut req = Request::new(cmd::ALL_SEND_CID, 0, Response::Long);
    if let Err(e) = bus.command(&mut req, RETRIES) {
        // FreeBSD says nothing of a timeout, after which the slot looks
        // empty with a card in it.
        log(format_args!("Error reading CID {}", e.code()));
        return None;
    }
    let cid = Cid::parse(&req.answer);
    bus.quiet = false;
    let failed = |what: &str, e: MmcError| log(format_args!("Error {what} {}", e.code()));
    let rca = bus
        .send(cmd::SEND_RELATIVE_ADDR, 0, Response::Short)
        .map_err(|e| failed("getting RCA", e))
        .ok()?;
    let rca = u16::try_from(rca >> 16).unwrap_or(0);
    let addressed = u32::from(rca) << 16;

    let mut req = Request::new(cmd::SEND_CSD, addressed, Response::Long);
    bus.command(&mut req, RETRIES)
        .map_err(|e| failed("getting CSD", e))
        .ok()?;
    let Some(csd) = Csd::parse(&req.answer) else {
        log(format_args!("Error decoding CSD"));
        return None;
    };
    let status = bus
        .send(cmd::SEND_STATUS, addressed, Response::Short)
        .map_err(|e| failed("reading card status", e))
        .ok()?;
    if status & r1::CARD_IS_LOCKED != 0 {
        log(format_args!("Card is password protected, skipping"));
        return None;
    }

    bus.select(rca)
        .map_err(|e| failed("selecting card", e))
        .ok()?;
    let scr = bus
        .read::<8>(Some(rca), acmd::SEND_SCR, 0)
        .map_err(|e| failed("reading SCR", e))
        .ok()?;
    let scr = Scr::parse(&scr);
    let fast = caps.high_speed
        && scr.version >= 1
        && csd.classes & CLASS_SWITCH != 0
        && bus.switch(false, 0xf).is_ok_and(|r| r[13] & 1 << 1 != 0);
    // Some cards lose their selection over the last two, and others answer
    // nothing if selected twice.
    let _ = bus.select(0);
    let _ = bus.select(rca);
    let unit = bus
        .read::<64>(Some(rca), acmd::SD_STATUS, 0)
        .ok()
        .and_then(|r| allocation_unit(&r));
    // Some cards of 2 GB and more start with a longer block.
    if csd.read_block != 512 || csd.write_block != 512 {
        let _ = bus.send(cmd::SET_BLOCKLEN, 512, Response::Short);
    }

    // `mmc_calculate_clock`: the fastest timing both have. The card
    // switches first, then the clock is raised.
    let mut clock = csd.tran_speed;
    if fast {
        match bus.switch(true, 1) {
            Ok(r) if r[16] & 0xf == 1 => clock = HIGH_SPEED,
            // It stays as it was.
            _ => log(format_args!(
                "Card at relative address {rca} failed to set high speed timing"
            )),
        }
    }
    ios.clock = clock.max(ID_CLOCK).min(caps.max_clock);
    host.set_ios(s, &ios);

    // `mmc_set_card_bus_width`: the card's pull-up on the fourth data line
    // goes first.
    if caps.four_bit && scr.widths & Scr::WIDTH_4 != 0 {
        let mut detect = Request::new(acmd::SET_CLR_CARD_DETECT, 0, Response::Short);
        let mut width = Request::new(acmd::SET_BUS_WIDTH, 2, Response::Short);
        if bus.app(rca, &mut detect).is_ok() && bus.app(rca, &mut width).is_ok() {
            ios.four_bit = true;
            host.set_ios(s, &ios);
        } else {
            log(format_args!(
                "Card at relative address {rca} failed to set bus width"
            ));
        }
    }
    Some(Card {
        rca,
        cid,
        high_capacity: csd.high_capacity,
        sectors: csd.capacity / SECTOR as u64,
        erase_sectors: unit.unwrap_or(csd.erase_sectors),
        read_only: host.read_only(),
        ios,
    })
}

impl Card {
    /// The card as `mmcsd` names it.
    #[must_use]
    pub fn describe(&self) -> String {
        self.cid.describe(self.high_capacity)
    }

    /// The bus as `mmcsd` prints it: `50.0MHz/4bit`.
    #[must_use]
    pub fn bus(&self) -> String {
        format!(
            "{}.{}MHz/{}bit",
            self.ios.clock / 1_000_000,
            self.ios.clock / 100_000 % 10,
            if self.ios.four_bit { 4 } else { 1 }
        )
    }

    /// `sector` as a command's argument.
    fn address(&self, sector: u64) -> Result<u32, MmcError> {
        let at = if self.high_capacity {
            sector
        } else {
            sector * SECTOR as u64
        };
        u32::try_from(at).map_err(|_| MmcError::Invalid)
    }

    /// Reads or writes `buf` from `sector`. The buffer comes back, empty
    /// if the controller would not let go of it.
    pub fn transfer(
        &self,
        host: &dyn Host,
        s: &Sleepable,
        direction: Direction,
        sector: u64,
        buf: IoBuf,
    ) -> (IoBuf, Result<(), MmcError>) {
        let len = buf.len();
        let blocks = (len / SECTOR) as u64;
        let fits = blocks != 0
            && len.is_multiple_of(SECTOR)
            && blocks <= u64::from(host.caps().max_blocks)
            && sector
                .checked_add(blocks)
                .is_some_and(|e| e <= self.sectors);
        let arg = match self.address(sector) {
            Ok(a) if fits => a,
            _ => return (buf, Err(MmcError::Invalid)),
        };
        let opcode = match (direction, blocks > 1) {
            (Direction::Read, false) => cmd::READ_SINGLE_BLOCK,
            (Direction::Read, true) => cmd::READ_MULTIPLE_BLOCK,
            (Direction::Write, false) => cmd::WRITE_BLOCK,
            (Direction::Write, true) => cmd::WRITE_MULTIPLE_BLOCK,
        };
        let mut req = Request::new(opcode, arg, Response::Short).data(direction, buf);
        let mut tries = 0;
        loop {
            let r = host.request(s, &mut req).and_then(|()| {
                // A card reading ahead of its last sector may say that it
                // ran out of range when it is stopped.
                let bad = (req.answer[0] | req.stopped & !r1::OUT_OF_RANGE) & r1::TRANSFER_ERRORS;
                if bad == 0 {
                    Ok(())
                } else {
                    Err(MmcError::Failed)
                }
            });
            let Err(e) = r else {
                return (req.buf, Ok(()));
            };
            if e == MmcError::Gone || req.buf.len() != len {
                return (req.buf, Err(e));
            }
            let ready = self.recover(host, s);
            if tries == RETRIES || ready.is_err() {
                return (req.buf, Err(e));
            }
            tries += 1;
        }
    }

    /// Brings the card back to transfer state after a transfer that
    /// failed, which may have left it sending or receiving.
    fn recover(&self, host: &dyn Host, s: &Sleepable) -> Result<(), MmcError> {
        for _ in 0..RECOVERY_MS {
            let mut status =
                Request::new(cmd::SEND_STATUS, u32::from(self.rca) << 16, Response::Short);
            match host.request(s, &mut status) {
                Err(MmcError::Gone) => return Err(MmcError::Gone),
                Ok(()) if r1::state(status.answer[0]) == r1::STATE_TRAN => return Ok(()),
                Ok(())
                    if !matches!(r1::state(status.answer[0]), r1::STATE_DATA | r1::STATE_RCV) => {}
                _ => {
                    let mut stop = Request::new(cmd::STOP_TRANSMISSION, 0, Response::Busy);
                    let _ = host.request(s, &mut stop);
                }
            }
            host.sleep_ms(s, 1);
        }
        Err(MmcError::Timeout)
    }

    /// Erases sectors `start..stop`, whole erase sectors. The error comes
    /// with what was being done.
    pub fn erase(
        &self,
        host: &dyn Host,
        s: &Sleepable,
        start: u64,
        stop: u64,
    ) -> Result<(), (&'static str, MmcError)> {
        let send = |what, opcode, arg, response| {
            let mut req = Request::new(opcode, arg, response);
            host.request(s, &mut req).map_err(|e| (what, e))
        };
        let last = stop
            .checked_sub(1)
            .filter(|l| *l >= start && stop <= self.sectors)
            .ok_or(("Issuing erase command", MmcError::Invalid))?;
        let from = self
            .address(start)
            .map_err(|e| ("Setting erase start position", e))?;
        let to = self
            .address(last)
            .map_err(|e| ("Setting erase stop position", e))?;
        // By bytes, the last one's.
        let to = if self.high_capacity { to } else { to | 0x1ff };
        send(
            "Setting erase start position",
            cmd::ERASE_WR_BLK_START,
            from,
            Response::Short,
        )?;
        send(
            "Setting erase stop position",
            cmd::ERASE_WR_BLK_END,
            to,
            Response::Short,
        )?;
        send("Issuing erase command", cmd::ERASE, 0, Response::Busy)
    }
}

/// Deletes made into erases of whole erase sectors: the part of a delete
/// that fills none is kept, and joined with the next one beside it
/// (`mmcsd_delete`).
#[derive(Clone, Copy, Debug)]
pub struct Eraser {
    unit: u64,
    /// The sectors deleted but not erased.
    left: (u64, u64),
}

impl Eraser {
    /// For erase sectors of `unit` sectors.
    #[must_use]
    pub fn new(unit: u32) -> Self {
        Self {
            unit: u64::from(unit.max(1)),
            left: (0, 0),
        }
    }

    /// Sectors `block..end` are read or written: what is left over from
    /// deletes must not reach them.
    pub fn touched(&mut self, block: u64, end: u64) {
        if block < self.left.1 && end > self.left.0 {
            self.left = (0, 0);
        }
    }

    /// Deletes sectors `from..to`, calling `erase` for the whole erase
    /// sectors in them.
    pub fn delete<E>(
        &mut self,
        from: u64,
        to: u64,
        erase: impl FnOnce(u64, u64) -> Result<(), E>,
    ) -> Result<(), E> {
        let (mut block, mut end) = (from, to);
        if block > self.left.0 && block <= self.left.1 {
            block = self.left.0;
        }
        if end >= self.left.0 && end < self.left.1 {
            end = self.left.1;
        }
        let start = block.next_multiple_of(self.unit);
        let stop = end - end % self.unit;
        if start >= stop {
            self.left = (block, end);
            return Ok(());
        }
        erase(start, stop)?;
        self.left = if from >= self.left.0 || block == start {
            // The next delete is likely after this one...
            (stop, end)
        } else {
            // ...or before it.
            (block, start)
        };
        Ok(())
    }
}
