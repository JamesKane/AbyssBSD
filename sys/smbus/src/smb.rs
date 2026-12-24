// SPDX-License-Identifier: BSD-2-Clause
//! `smb`'s requests on `/dev/smbN`, over a bus and the caller's memory.
//!
//! `SMB_BPCALL` (block process call) came after FreeBSD 15.2 and is not
//! here: `ENOTTY`, as on 15.2.
//!
//! Behavior reference: sys/dev/smbus/smb.c (`smbioctl`).

use abi::errno::Errno;
use abi::smb::{
    SMB_BREAD, SMB_BWRITE, SMB_MAXBLOCKSIZE, SMB_OLD_PCALL, SMB_OLD_READB, SMB_OLD_READW,
    SMB_PCALL, SMB_QUICK_READ, SMB_QUICK_WRITE, SMB_READB, SMB_READW, SMB_RECVB, SMB_SENDB,
    SMB_WRITEB, SMB_WRITEW, SmbCmd,
};

use crate::{Address, Block, Reply, Request};

/// The caller's memory, as the kernel's `copyin` and `copyout` reach it.
pub trait UserMemory: Sync {
    /// Copies `dst.len()` bytes from user address `src`.
    fn copy_in(&self, dst: &mut [u8], src: u64) -> Result<(), Errno>;
    /// Copies `src` to user address `dst`.
    fn copy_out(&self, dst: u64, src: &[u8]) -> Result<(), Errno>;
}

/// A block's length from a count the caller gave: at most what a transfer
/// carries, and `EINVAL` if negative.
fn clamp(count: i32) -> Result<usize, Errno> {
    usize::try_from(count)
        .map(|n| n.min(SMB_MAXBLOCKSIZE))
        .map_err(|_| Errno::EINVAL)
}

/// The block at `wbuf`. An empty one is `EINVAL`, as the controllers say.
fn block_in(mem: &dyn UserMemory, c: &SmbCmd) -> Result<Block, Errno> {
    let mut b = [0; SMB_MAXBLOCKSIZE];
    let data = &mut b[..clamp(c.wcount)?];
    if !data.is_empty() {
        mem.copy_in(data, c.wbuf)?;
    }
    Block::new(data).ok_or(Errno::EINVAL)
}

/// Gives the caller as much of `got` as it has room for, and says how much.
fn block_out(mem: &dyn UserMemory, c: &mut SmbCmd, got: &Block) -> Result<(), Errno> {
    let n = clamp(c.rcount)?.min(got.bytes().len());
    c.rcount = i32::try_from(n).unwrap_or(0);
    mem.copy_out(c.rbuf, &got.bytes()[..n])
}

/// What a byte or word read also does: a copy at `rbuf`, if there is one
/// with room for it.
fn data_out(mem: &dyn UserMemory, c: &mut SmbCmd, data: &[u8]) -> Result<(), Errno> {
    let n = i32::try_from(data.len()).unwrap_or(i32::MAX);
    if c.rbuf != 0 && c.rcount >= n {
        mem.copy_out(c.rbuf, data)?;
        c.rcount = n;
    }
    Ok(())
}

/// One request, its argument in `arg`; `transfer` does it on the bus.
pub fn ioctl(
    mem: &dyn UserMemory,
    req: u32,
    arg: &mut [u8],
    transfer: &mut dyn FnMut(Address, &Request) -> Result<Reply, Errno>,
) -> Result<(), Errno> {
    let mut c = SmbCmd::from_bytes(arg).ok_or(Errno::ENOTTY)?;
    let address = Address::new(c.slave).ok_or(Errno::EINVAL)?;
    let command = c.cmd;
    let word = u16::from_le_bytes(c.wdata);
    let request = match req {
        SMB_QUICK_WRITE => Request::QuickWrite,
        SMB_QUICK_READ => Request::QuickRead,
        SMB_SENDB => Request::SendByte(command),
        SMB_RECVB => Request::ReceiveByte,
        SMB_WRITEB => Request::WriteByte {
            command,
            byte: c.wdata[0],
        },
        SMB_WRITEW => Request::WriteWord { command, word },
        SMB_READB | SMB_OLD_READB => Request::ReadByte { command },
        SMB_READW | SMB_OLD_READW => Request::ReadWord { command },
        SMB_PCALL | SMB_OLD_PCALL => Request::ProcessCall { command, word },
        SMB_BWRITE => Request::BlockWrite {
            command,
            data: block_in(mem, &c)?,
        },
        SMB_BREAD => {
            clamp(c.rcount)?;
            Request::BlockRead { command }
        }
        _ => return Err(Errno::ENOTTY),
    };
    match transfer(address, &request)? {
        Reply::None => {}
        // The byte received takes the command's place.
        Reply::Byte(b) if request == Request::ReceiveByte => c.cmd = b,
        Reply::Byte(b) => {
            c.rdata[0] = b;
            data_out(mem, &mut c, &[b])?;
        }
        Reply::Word(w) => {
            c.rdata = w.to_le_bytes();
            data_out(mem, &mut c, &w.to_le_bytes())?;
        }
        Reply::Block(b) => block_out(mem, &mut c, &b)?,
    }
    c.store(arg);
    Ok(())
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;
    use core::cell::RefCell;

    use abi::smb::{SMB_OLD_TRANS, SMBCMD_LEN};

    use super::*;

    /// User memory at 0x1000; anything else faults.
    struct Memory(sync::SpinLock<Vec<u8>>);

    const USER: u64 = 0x1000;

    impl Memory {
        fn new(b: &[u8]) -> Self {
            Self(sync::SpinLock::new(b.to_vec()))
        }
    }

    impl UserMemory for Memory {
        fn copy_in(&self, dst: &mut [u8], src: u64) -> Result<(), Errno> {
            let at = usize::try_from(src.checked_sub(USER).ok_or(Errno::EFAULT)?).unwrap();
            let m = self.0.lock();
            dst.copy_from_slice(m.get(at..at + dst.len()).ok_or(Errno::EFAULT)?);
            Ok(())
        }
        fn copy_out(&self, dst: u64, src: &[u8]) -> Result<(), Errno> {
            let at = usize::try_from(dst.checked_sub(USER).ok_or(Errno::EFAULT)?).unwrap();
            let mut m = self.0.lock();
            m.get_mut(at..at + src.len())
                .ok_or(Errno::EFAULT)?
                .copy_from_slice(src);
            Ok(())
        }
    }

    fn arg(c: &SmbCmd) -> [u8; SMBCMD_LEN] {
        let mut b = [0; SMBCMD_LEN];
        c.store(&mut b);
        b[4..6].copy_from_slice(&c.wdata);
        b[8..12].copy_from_slice(&c.slave.to_ne_bytes());
        b[16..24].copy_from_slice(&c.wbuf.to_ne_bytes());
        b[32..40].copy_from_slice(&c.rbuf.to_ne_bytes());
        b
    }

    /// Runs `req`; its result, what the bus was asked, and the argument
    /// after it.
    fn run(
        mem: &Memory,
        req: u32,
        c: &SmbCmd,
        reply: Result<Reply, Errno>,
    ) -> (Result<(), Errno>, Option<Request>, SmbCmd) {
        let mut b = arg(c);
        let asked = RefCell::new(None);
        let r = ioctl(mem, req, &mut b, &mut |a, r| {
            assert_eq!(a.write(), 0xa0);
            *asked.borrow_mut() = Some(*r);
            reply
        });
        (r, asked.into_inner(), SmbCmd::from_bytes(&b).unwrap())
    }

    const BASE: SmbCmd = SmbCmd {
        cmd: 7,
        reserved: 0,
        op: 0,
        wdata: [0x34, 0x12],
        rdata: [0; 2],
        slave: 0xa0,
        wbuf: 0,
        wcount: 0,
        rbuf: 0,
        rcount: 0,
    };

    #[test]
    fn plain_requests_reach_the_bus() {
        let m = Memory::new(&[]);
        for (req, want) in [
            (SMB_QUICK_WRITE, Request::QuickWrite),
            (SMB_QUICK_READ, Request::QuickRead),
            (SMB_SENDB, Request::SendByte(7)),
            (
                SMB_WRITEB,
                Request::WriteByte {
                    command: 7,
                    byte: 0x34,
                },
            ),
            (
                SMB_WRITEW,
                Request::WriteWord {
                    command: 7,
                    word: 0x1234,
                },
            ),
        ] {
            let (r, asked, after) = run(&m, req, &BASE, Ok(Reply::None));
            assert_eq!((r, asked, after), (Ok(()), Some(want), BASE));
        }
        let (r, _, after) = run(&m, SMB_RECVB, &BASE, Ok(Reply::Byte(0x99)));
        assert_eq!((r, after.cmd, after.rdata), (Ok(()), 0x99, [0, 0]));
    }

    #[test]
    fn reads_answer_in_the_argument_and_at_rbuf() {
        let m = Memory::new(&[0; 4]);
        let (_, _, after) = run(&m, SMB_READB, &BASE, Ok(Reply::Byte(0x5a)));
        assert_eq!((after.rdata, after.rcount), ([0x5a, 0], 0));
        let room = SmbCmd {
            rbuf: USER,
            rcount: 4,
            ..BASE
        };
        let (_, _, after) = run(&m, SMB_READW, &room, Ok(Reply::Word(0xbeef)));
        assert_eq!((after.rdata, after.rcount), ([0xef, 0xbe], 2));
        assert_eq!(*m.0.lock(), [0xef, 0xbe, 0, 0]);
        // No room for a word: only the argument has it.
        let one = SmbCmd { rcount: 1, ..room };
        let (r, asked, after) = run(&m, SMB_PCALL, &one, Ok(Reply::Word(0x1111)));
        assert_eq!((r, after.rcount), (Ok(()), 1));
        let (command, word) = (7, 0x1234);
        assert_eq!(asked, Some(Request::ProcessCall { command, word }));
        assert_eq!(*m.0.lock(), [0xef, 0xbe, 0, 0]);
    }

    #[test]
    fn blocks_are_clamped_and_copied() {
        let long: Vec<u8> = (0..40).collect();
        let m = Memory::new(&long);
        let w = SmbCmd {
            wbuf: USER,
            wcount: 40,
            ..BASE
        };
        let (r, asked, _) = run(&m, SMB_BWRITE, &w, Ok(Reply::None));
        let data = Block::new(&long[..32]).unwrap();
        assert_eq!(r, Ok(()));
        assert_eq!(asked, Some(Request::BlockWrite { command: 7, data }));
        let rd = SmbCmd {
            rbuf: USER,
            rcount: 3,
            ..BASE
        };
        let five = Reply::Block(Block::new(&[9, 8, 7, 6, 5]).unwrap());
        let (r, _, after) = run(&m, SMB_BREAD, &rd, Ok(five));
        assert_eq!((r, after.rcount), (Ok(()), 3));
        assert_eq!(m.0.lock()[..4], [9, 8, 7, 3]);
        // More room than data: the count is what came.
        let more = SmbCmd { rcount: 1000, ..rd };
        let (_, _, after) = run(&m, SMB_BREAD, &more, Ok(five));
        assert_eq!(after.rcount, 5);
    }

    #[test]
    fn bad_requests_never_reach_the_bus() {
        let m = Memory::new(&[0; 4]);
        let bad = |c: SmbCmd, req| {
            let (r, asked, _) = run(&m, req, &c, Ok(Reply::None));
            assert_eq!(asked, None);
            r.unwrap_err()
        };
        assert_eq!(
            bad(
                SmbCmd {
                    slave: 0xa1,
                    ..BASE
                },
                SMB_READB
            ),
            Errno::EINVAL
        );
        assert_eq!(bad(BASE, SMB_OLD_TRANS), Errno::ENOTTY);
        // An empty block, a negative length, and memory that is not there.
        assert_eq!(bad(BASE, SMB_BWRITE), Errno::EINVAL);
        assert_eq!(
            bad(SmbCmd { wcount: -1, ..BASE }, SMB_BWRITE),
            Errno::EINVAL
        );
        assert_eq!(bad(SmbCmd { rcount: -1, ..BASE }, SMB_BREAD), Errno::EINVAL);
        assert_eq!(bad(SmbCmd { wcount: 1, ..BASE }, SMB_BWRITE), Errno::EFAULT);
        assert_eq!(
            ioctl(&m, SMB_READB, &mut [0; 8], &mut |_, _| unreachable!()),
            Err(Errno::ENOTTY)
        );
    }

    #[test]
    fn a_failed_transfer_leaves_the_argument() {
        let m = Memory::new(&[0; 4]);
        let (r, _, after) = run(&m, SMB_READB, &BASE, Err(Errno::ENXIO));
        assert_eq!((r, after), (Err(Errno::ENXIO), BASE));
    }

    #[test]
    fn errors_are_smbus_errors() {
        use crate::SmbError as E;
        for (e, n) in [
            (E::Unsupported, Errno::ENODEV),
            (E::NoAck, Errno::ENXIO),
            (E::Timeout, Errno::EAGAIN),
            (E::Busy, Errno::EBUSY),
            (E::Collision, Errno::EIO),
            (E::Aborted, Errno::EIO),
            (E::Bus, Errno::EIO),
        ] {
            assert_eq!(e.errno(), n);
        }
    }
}
