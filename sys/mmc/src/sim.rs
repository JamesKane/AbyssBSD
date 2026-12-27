// SPDX-License-Identifier: BSD-2-Clause
//! A simulated SD memory card, for tests: it answers a command only in the
//! states the standard allows it in, and fails what it is told to.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

use crate::proto::{SECTOR, acmd, cmd, ocr, r1};

/// Where the card is in the standard's state diagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    Idle = 0,
    Ready = 1,
    Ident = 2,
    Standby = 3,
    Transfer = 4,
    Data = 5,
    Receive = 6,
}

/// What a card does with a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Nothing: the controller times out.
    Silent,
    Short(u32),
    Long([u32; 4]),
    /// An answer, then blocks to the controller until it is stopped if
    /// `more`.
    Send {
        r1: u32,
        block: usize,
        more: bool,
    },
    /// An answer, then blocks from the controller.
    Receive {
        r1: u32,
        more: bool,
    },
}

/// The card.
#[derive(Debug)]
pub struct SdCard {
    pub state: State,
    high_capacity: bool,
    /// Version 2 or later: it answers the interface condition.
    pub version_2: bool,
    /// It has the high-speed function.
    pub high_speed: bool,
    pub locked: bool,
    /// Tries at the operating conditions before it has powered up.
    pub power_up: u32,
    /// The sectors written, by number; the rest read as 0xff.
    pub blocks: BTreeMap<u64, Vec<u8>>,
    pub sectors: u64,
    app: bool,
    pub four_bit: bool,
    pub fast: bool,
    register: Vec<u8>,
    position: u64,
    erase: (u64, u64),
    /// The erases done.
    pub erased: Vec<(u64, u64)>,
    /// The commands taken, application commands with 100 added.
    pub log: Vec<u8>,
    /// Commands it stays silent for, as in the log, and how often.
    pub deaf: BTreeMap<u8, u32>,
    /// Status bits its next answer has.
    pub complaint: u32,
}

/// The relative address it gives.
pub const RCA: u16 = 0x4567;

impl SdCard {
    /// A high-capacity card of `mib` MiB (a multiple of 0.5 MiB blocks).
    #[must_use]
    pub fn high_capacity(mib: u64) -> Self {
        Self::new(true, mib * 2048)
    }

    /// A standard card of 1 GiB, with 1024-byte blocks by default.
    #[must_use]
    pub fn standard() -> Self {
        Self::new(false, 2 << 20)
    }

    fn new(high_capacity: bool, sectors: u64) -> Self {
        Self {
            state: State::Idle,
            high_capacity,
            version_2: high_capacity,
            high_speed: true,
            locked: false,
            power_up: 3,
            blocks: BTreeMap::new(),
            sectors,
            app: false,
            four_bit: false,
            fast: false,
            register: Vec::new(),
            position: 0,
            erase: (0, 0),
            erased: Vec::new(),
            log: Vec::new(),
            deaf: BTreeMap::new(),
            complaint: 0,
        }
    }

    /// Power off and on: the settings go, the data stays.
    pub fn power_cycle(&mut self) {
        self.state = State::Idle;
        (self.app, self.four_bit, self.fast) = (false, false, false);
    }

    /// The identification a SanDisk card has.
    #[must_use]
    pub fn cid() -> [u32; 4] {
        // 03 5344 "SD16G" 80 0028ff59 0 128: August 2018.
        [0x0353_4453, 0x4431_3647, 0x8000_28ff, 0x5901_2801]
    }

    fn csd(&self) -> [u32; 4] {
        if self.high_capacity {
            let c = u32::try_from(self.sectors / 1024 - 1).unwrap();
            [
                0x400e_0032,
                0x5b59_0000 | c >> 16,
                (c & 0xffff) << 16 | 0x7f80,
                0x0a40_4001,
            ]
        } else {
            // C_SIZE 4095, C_SIZE_MULT 7, blocks of 1024 bytes... which
            // makes 2 GiB: 2047 for 1 GiB.
            let (size, mult) = (2047u32, 7u32);
            [
                0x002f_0032,
                0x5b5a_0000 | size >> 2,
                (size & 3) << 30 | mult << 15 | 0x7f80,
                0x0a80_0001,
            ]
        }
    }

    fn r1(&mut self) -> u32 {
        let mut v = (self.state as u32) << 9 | 1 << 8 | core::mem::take(&mut self.complaint);
        if self.app {
            v |= r1::APP_CMD;
        }
        if self.locked {
            v |= r1::CARD_IS_LOCKED;
        }
        v
    }

    fn sector(&self, arg: u32) -> u64 {
        if self.high_capacity {
            u64::from(arg)
        } else {
            u64::from(arg) / SECTOR as u64
        }
    }

    fn send(&mut self, bytes: Vec<u8>) -> Answer {
        let r1 = self.r1();
        self.state = State::Data;
        self.register = bytes;
        Answer::Send {
            r1,
            block: self.register.len(),
            more: false,
        }
    }

    /// The card takes `opcode`.
    pub fn command(&mut self, opcode: u8, arg: u32) -> Answer {
        let app = core::mem::take(&mut self.app);
        let named = if app { 100 + opcode } else { opcode };
        self.log.push(named);
        if let Some(n) = self.deaf.get_mut(&named)
            && *n > 0
        {
            *n -= 1;
            return Answer::Silent;
        }
        let mine = arg >> 16 == u32::from(RCA);
        if app {
            // Told of in the answer.
            self.app = true;
            let r = self.app_command(opcode, arg);
            self.app = false;
            return r;
        }
        match (opcode, self.state) {
            (cmd::GO_IDLE_STATE, _) => {
                self.power_cycle();
                Answer::Silent
            }
            (cmd::SEND_IF_COND, State::Idle) if self.version_2 => Answer::Short(arg & 0xfff),
            (cmd::ALL_SEND_CID, State::Ready) => {
                self.state = State::Ident;
                Answer::Long(Self::cid())
            }
            (cmd::SEND_RELATIVE_ADDR, State::Ident) => {
                self.state = State::Standby;
                Answer::Short(u32::from(RCA) << 16 | 0x500)
            }
            (cmd::SEND_CSD, State::Standby) if mine => Answer::Long(self.csd()),
            (cmd::SEND_STATUS, _) if mine && self.state as u32 >= State::Standby as u32 => {
                Answer::Short(self.r1())
            }
            (cmd::SELECT_CARD, State::Standby) if mine => {
                let r = self.r1();
                self.state = State::Transfer;
                Answer::Short(r)
            }
            (cmd::SELECT_CARD, State::Transfer) if !mine => {
                self.state = State::Standby;
                Answer::Silent
            }
            (cmd::APP_CMD, _) if mine || (arg == 0 && self.state as u32 <= State::Ident as u32) => {
                self.app = true;
                Answer::Short(self.r1())
            }
            (cmd::SET_BLOCKLEN, State::Transfer) => Answer::Short(self.r1()),
            (cmd::SWITCH_FUNC, State::Transfer) => {
                let mut r = vec![0u8; 64];
                r[13] = 1 | u8::from(self.high_speed) << 1;
                let want = arg & 0xf;
                let gets = match want {
                    0xf => u32::from(self.fast),
                    1 if self.high_speed => 1,
                    0 => 0,
                    _ => 0xf,
                };
                if arg >> 31 != 0 && gets != 0xf {
                    self.fast = gets == 1;
                }
                r[16] = gets.to_le_bytes()[0];
                self.send(r)
            }
            (cmd::READ_SINGLE_BLOCK | cmd::READ_MULTIPLE_BLOCK, State::Transfer) => {
                self.position = self.sector(arg);
                self.register.clear();
                let r1 = self.r1();
                self.state = State::Data;
                Answer::Send {
                    r1,
                    block: SECTOR,
                    more: opcode == cmd::READ_MULTIPLE_BLOCK,
                }
            }
            (cmd::WRITE_BLOCK | cmd::WRITE_MULTIPLE_BLOCK, State::Transfer) => {
                self.position = self.sector(arg);
                let r1 = self.r1();
                self.state = State::Receive;
                Answer::Receive {
                    r1,
                    more: opcode == cmd::WRITE_MULTIPLE_BLOCK,
                }
            }
            (cmd::STOP_TRANSMISSION, State::Data | State::Receive) => {
                let r = self.r1();
                self.state = State::Transfer;
                Answer::Short(r)
            }
            (cmd::ERASE_WR_BLK_START, State::Transfer) => {
                self.erase.0 = self.sector(arg);
                Answer::Short(self.r1())
            }
            (cmd::ERASE_WR_BLK_END, State::Transfer) => {
                self.erase.1 = self.sector(arg);
                Answer::Short(self.r1())
            }
            (cmd::ERASE, State::Transfer) => {
                let (from, to) = self.erase;
                self.blocks.retain(|b, _| *b < from || *b > to);
                self.erased.push((from, to + 1));
                Answer::Short(self.r1())
            }
            // Illegal, or for another card.
            _ => Answer::Silent,
        }
    }

    fn app_command(&mut self, opcode: u8, arg: u32) -> Answer {
        match (opcode, self.state) {
            (acmd::SD_SEND_OP_COND, State::Idle) => {
                let mut r = 0x00ff_8000;
                // One without the capacity bit offered does not power up.
                if arg & 0x00ff_8000 != 0 && (!self.high_capacity || arg & ocr::CCS != 0) {
                    if self.power_up > 0 {
                        self.power_up -= 1;
                    } else {
                        self.state = State::Ready;
                        r |= ocr::READY;
                        if self.high_capacity {
                            r |= ocr::CCS;
                        }
                    }
                }
                Answer::Short(r)
            }
            (acmd::SEND_SCR, State::Transfer) => {
                // Version 2, one and four bits.
                self.send(vec![0x02, 0x35, 0x80, 0, 0, 0, 0, 0])
            }
            (acmd::SD_STATUS, State::Transfer) => {
                let mut r = vec![0u8; 64];
                // Allocation units of 4 MiB, on newer cards.
                r[10] = u8::from(self.high_capacity) * 0x90;
                self.send(r)
            }
            (acmd::SET_CLR_CARD_DETECT, State::Transfer) => Answer::Short(self.r1()),
            (acmd::SET_BUS_WIDTH, State::Transfer) => {
                self.four_bit = arg == 2;
                Answer::Short(self.r1())
            }
            _ => Answer::Silent,
        }
    }

    /// The next block the card sends; `None` past its last sector.
    pub fn read_block(&mut self, more: bool) -> Option<Vec<u8>> {
        assert_eq!(self.state, State::Data, "not sending");
        if !more {
            self.state = State::Transfer;
        }
        if !self.register.is_empty() {
            return Some(core::mem::take(&mut self.register));
        }
        let at = self.position;
        self.position += 1;
        (at < self.sectors).then(|| {
            self.blocks
                .get(&at)
                .cloned()
                .unwrap_or_else(|| vec![0xff; SECTOR])
        })
    }

    /// The card takes a block.
    pub fn write_block(&mut self, data: &[u8], more: bool) {
        assert_eq!(self.state, State::Receive, "not receiving");
        assert_eq!(data.len(), SECTOR);
        if !more {
            self.state = State::Transfer;
        }
        assert!(self.position < self.sectors, "past the end");
        self.blocks.insert(self.position, data.to_vec());
        self.position += 1;
    }
}
