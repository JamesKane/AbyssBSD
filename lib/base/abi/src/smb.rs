// SPDX-License-Identifier: BSD-2-Clause
//! `/dev/smbN` (`dev/smbus/smb.h`): the requests `smbmsg(8)` and other
//! SMBus tools send to `smb`, and their argument.
//!
//! Addresses are FreeBSD's 8-bit form: the 7-bit address shifted left
//! once, the low bit clear.
//!
//! Behavior reference: sys/dev/smbus/smb.h, sys/dev/smbus/smb.c.

use crate::ioctl::{IOC_IN, IOC_OUT};
use crate::layout::{Arches, ConstValue};

/// `struct smbcmd`: the argument of every request.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SmbCmd {
    /// The command byte; the byte itself of `SMB_SENDB` and `SMB_RECVB`.
    pub cmd: u8,
    /// Unused.
    pub reserved: u8,
    /// Unused.
    pub op: u16,
    /// The byte or word to write.
    pub wdata: [u8; 2],
    /// The byte or word read.
    pub rdata: [u8; 2],
    /// The target's address, shifted left once.
    pub slave: i32,
    /// The block to write (a user address).
    pub wbuf: u64,
    /// Its length.
    pub wcount: i32,
    /// Where to put what is read (a user address).
    pub rbuf: u64,
    /// The room there; then how much came.
    pub rcount: i32,
}

/// `sizeof(struct smbcmd)`.
pub const SMBCMD_LEN: usize = 48;
const _: () = assert!(size_of::<SmbCmd>() == SMBCMD_LEN);

/// The most bytes a block transfer carries.
pub const SMB_MAXBLOCKSIZE: usize = 32;

fn array<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    let mut v = [0; N];
    v.copy_from_slice(&b[at..at + N]);
    v
}

impl SmbCmd {
    /// The structure in an ioctl argument, or `None` if it is not one.
    #[must_use]
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() != SMBCMD_LEN {
            return None;
        }
        Some(Self {
            cmd: b[0],
            reserved: b[1],
            op: u16::from_ne_bytes(array(b, 2)),
            wdata: array(b, 4),
            rdata: array(b, 6),
            slave: i32::from_ne_bytes(array(b, 8)),
            wbuf: u64::from_ne_bytes(array(b, 16)),
            wcount: i32::from_ne_bytes(array(b, 24)),
            rbuf: u64::from_ne_bytes(array(b, 32)),
            rcount: i32::from_ne_bytes(array(b, 40)),
        })
    }

    /// Puts what a request may change (the command byte, the data read,
    /// the counts) back into its argument, leaving the padding as it came.
    pub fn store(&self, b: &mut [u8]) {
        if b.len() != SMBCMD_LEN {
            return;
        }
        b[0] = self.cmd;
        b[6..8].copy_from_slice(&self.rdata);
        b[24..28].copy_from_slice(&self.wcount.to_ne_bytes());
        b[40..44].copy_from_slice(&self.rcount.to_ne_bytes());
    }
}

// 48 bytes, well within `IOCPARM_MASK`.
#[allow(clippy::cast_possible_truncation)]
const fn ioc(dir: u32, num: u32) -> u32 {
    dir | ((SMBCMD_LEN as u32) << 16) | (b'i' as u32) << 8 | num
}

const INOUT: u32 = IOC_IN | IOC_OUT;

/// Only the address, with the write bit.
pub const SMB_QUICK_WRITE: u32 = ioc(IOC_IN, 1);
/// Only the address, with the read bit.
pub const SMB_QUICK_READ: u32 = ioc(IOC_IN, 2);
/// Sends one byte, with no command.
pub const SMB_SENDB: u32 = ioc(IOC_IN, 3);
/// Receives one byte, with no command.
pub const SMB_RECVB: u32 = ioc(INOUT, 4);
/// Writes a byte.
pub const SMB_WRITEB: u32 = ioc(IOC_IN, 5);
/// Writes a word.
pub const SMB_WRITEW: u32 = ioc(IOC_IN, 6);
/// Reads a byte.
pub const SMB_READB: u32 = ioc(INOUT, 7);
/// Reads a word.
pub const SMB_READW: u32 = ioc(INOUT, 8);
/// Writes a word and reads one.
pub const SMB_PCALL: u32 = ioc(INOUT, 9);
/// Writes a block.
pub const SMB_BWRITE: u32 = ioc(IOC_IN, 10);
/// Reads a block.
pub const SMB_BREAD: u32 = ioc(INOUT, 11);
/// No longer answered (`ENOTTY`).
pub const SMB_OLD_TRANS: u32 = ioc(INOUT, 12);

/// `SMB_READB` as older programs have it: the byte goes to
/// `rbuf` only.
pub const SMB_OLD_READB: u32 = ioc(IOC_IN, 7);
/// `SMB_READW`, likewise.
pub const SMB_OLD_READW: u32 = ioc(IOC_IN, 8);
/// `SMB_PCALL`, likewise.
pub const SMB_OLD_PCALL: u32 = ioc(IOC_IN, 9);

pub(crate) const CONSTANTS: &[ConstValue] = &[
    c("SMB_MAXBLOCKSIZE", SMB_MAXBLOCKSIZE as i64),
    c("SMB_QUICK_WRITE", SMB_QUICK_WRITE as i64),
    c("SMB_QUICK_READ", SMB_QUICK_READ as i64),
    c("SMB_SENDB", SMB_SENDB as i64),
    c("SMB_RECVB", SMB_RECVB as i64),
    c("SMB_WRITEB", SMB_WRITEB as i64),
    c("SMB_WRITEW", SMB_WRITEW as i64),
    c("SMB_READB", SMB_READB as i64),
    c("SMB_READW", SMB_READW as i64),
    c("SMB_PCALL", SMB_PCALL as i64),
    c("SMB_BWRITE", SMB_BWRITE as i64),
    c("SMB_BREAD", SMB_BREAD as i64),
    c("SMB_OLD_TRANS", SMB_OLD_TRANS as i64),
];

const fn c(c_name: &'static str, value: i64) -> ConstValue {
    ConstValue {
        c_name,
        header: "dev/smbus/smb.h",
        value,
        arches: Arches::All,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_freebsds() {
        assert_eq!(SMB_QUICK_WRITE, 0x8030_6901);
        assert_eq!(SMB_READB, 0xc030_6907);
        assert_eq!(SMB_OLD_READB, 0x8030_6907);
        assert_eq!(SMB_BREAD, 0xc030_690b);
    }

    #[test]
    fn a_request_reads_its_argument_and_stores_only_results() {
        let mut b = [0xee_u8; SMBCMD_LEN];
        b[0] = 5;
        b[8..12].copy_from_slice(&0xa0_i32.to_ne_bytes());
        b[32..40].copy_from_slice(&0x4000_u64.to_ne_bytes());
        b[40..44].copy_from_slice(&7_i32.to_ne_bytes());
        let mut c = SmbCmd::from_bytes(&b).unwrap();
        assert_eq!((c.cmd, c.slave, c.rbuf, c.rcount), (5, 0xa0, 0x4000, 7));
        c.rdata = [1, 2];
        c.rcount = 2;
        let before = b;
        c.store(&mut b);
        assert_eq!(SmbCmd::from_bytes(&b), Some(c));
        // The padding is the caller's.
        assert_eq!((&b[12..16], &b[28..32]), (&before[12..16], &before[28..32]));
        assert_eq!(SmbCmd::from_bytes(&b[1..]), None);
    }
}
