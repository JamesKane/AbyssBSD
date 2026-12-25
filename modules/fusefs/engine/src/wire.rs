// SPDX-License-Identifier: BSD-2-Clause
//! The messages: a request's header and body as the daemon reads them, a reply's header, and
//! which sizes of body a reply may have. Numbers are in the machine's own byte order.
//!
//! Behavior reference: sys/fs/fuse/fuse_kernel.h (under BSD-2-Clause) and `fuse_body_audit` of
//! fuse_ipc.c, both of release/15.2.0.

use alloc::vec::Vec;

use abi::errno::Errno;

/// The protocol's version here (`FUSE_KERNEL_VERSION`, `FUSE_KERNEL_MINOR_VERSION`).
pub const VERSION: Version = Version {
    major: 7,
    minor: 35,
};
/// The root directory's node (`FUSE_ROOT_ID`).
pub const ROOT_ID: u64 = 1;
/// `struct fuse_in_header`.
pub const REQUEST_HEADER: usize = 40;
/// `struct fuse_out_header`.
pub const REPLY_HEADER: usize = 16;
/// The longest target READLINK may answer with: a page.
const LINK_MAX: usize = 4096;

/// A side's version of the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
}

impl Version {
    /// Whether it is 7.`minor` or later (`fuse_libabi_geq`).
    #[must_use]
    pub const fn has(self, minor: u32) -> bool {
        self.major > 7 || (self.major == 7 && self.minor >= minor)
    }
}

/// A request's kind (`enum fuse_opcode`), those the kernel sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Op {
    Lookup = 1,
    Forget = 2,
    Getattr = 3,
    Setattr = 4,
    Readlink = 5,
    Symlink = 6,
    Mknod = 8,
    Mkdir = 9,
    Unlink = 10,
    Rmdir = 11,
    Rename = 12,
    Link = 13,
    Open = 14,
    Read = 15,
    Write = 16,
    Statfs = 17,
    Release = 18,
    Fsync = 20,
    Setxattr = 21,
    Getxattr = 22,
    Listxattr = 23,
    Removexattr = 24,
    Flush = 25,
    Init = 26,
    Opendir = 27,
    Readdir = 28,
    Releasedir = 29,
    Fsyncdir = 30,
    Getlk = 31,
    Setlk = 32,
    Setlkw = 33,
    Access = 34,
    Create = 35,
    Interrupt = 36,
    Bmap = 37,
    Destroy = 38,
    Fallocate = 43,
    Lseek = 46,
    CopyFileRange = 47,
}

impl Op {
    /// Its bit in a set of operations.
    #[must_use]
    pub const fn bit(self) -> u64 {
        1 << self as u32
    }

    /// Whether a successful reply's body may be `len` bytes long, `asked` being the most the
    /// request asked for (READ and READDIR) and `version` the daemon's.
    #[must_use]
    pub fn accepts(self, len: usize, asked: usize, version: Version) -> bool {
        const ATTR: usize = 88;
        // Attributes grew by a block size and a padding word in 7.9.
        let attr = if version.has(9) { ATTR } else { ATTR - 8 };
        match self {
            Self::Lookup | Self::Link | Self::Mkdir | Self::Mknod | Self::Symlink => {
                len == 40 + attr
            }
            Self::Create => len == 40 + attr + 16,
            Self::Getattr | Self::Setattr => len == 16 + attr,
            Self::Readlink => len <= LINK_MAX,
            Self::Open | Self::Opendir => len == 16,
            Self::Read | Self::Readdir => len <= asked,
            Self::Write | Self::CopyFileRange | Self::Bmap | Self::Lseek => len == 8,
            Self::Statfs => len == if version.has(4) { 80 } else { 48 },
            Self::Getxattr | Self::Listxattr => true,
            Self::Init => matches!(len, 8 | 24 | 64),
            Self::Getlk => len == 24,
            Self::Forget
            | Self::Unlink
            | Self::Rmdir
            | Self::Rename
            | Self::Release
            | Self::Releasedir
            | Self::Fsync
            | Self::Fsyncdir
            | Self::Setxattr
            | Self::Removexattr
            | Self::Flush
            | Self::Setlk
            | Self::Setlkw
            | Self::Access
            | Self::Interrupt
            | Self::Destroy
            | Self::Fallocate => len == 0,
        }
    }
}

/// On whose behalf a request is made (`struct fuse_in_header`'s last fields).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Who {
    pub uid: u32,
    pub gid: u32,
    pub pid: u32,
}

/// A request being written: its body follows the room kept for the header.
#[derive(Clone, Debug)]
pub struct Request {
    pub(crate) op: Op,
    pub(crate) node: u64,
    pub(crate) who: Who,
    /// The most a READ or READDIR reply may hold.
    pub(crate) asked: usize,
    bytes: Vec<u8>,
}

impl Request {
    /// A request of kind `op` about node `node`, with room for a body of `len` bytes.
    ///
    /// # Errors
    /// `ENOMEM`.
    pub fn new(op: Op, node: u64, who: Who, len: usize) -> Result<Self, Errno> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(REQUEST_HEADER + len)
            .map_err(|_| Errno::ENOMEM)?;
        bytes.resize(REQUEST_HEADER, 0);
        Ok(Self {
            op,
            node,
            who,
            asked: 0,
            bytes,
        })
    }

    /// Sets the most the reply may hold.
    #[must_use]
    pub fn asking(mut self, most: usize) -> Self {
        self.asked = most;
        self
    }

    #[must_use]
    pub fn u32(mut self, v: u32) -> Self {
        self.bytes.extend_from_slice(&v.to_ne_bytes());
        self
    }

    #[must_use]
    pub fn u64(mut self, v: u64) -> Self {
        self.bytes.extend_from_slice(&v.to_ne_bytes());
        self
    }

    /// A name, and the NUL that ends it.
    #[must_use]
    pub fn name(mut self, name: &[u8]) -> Self {
        self.bytes.extend_from_slice(name);
        self.bytes.push(0);
        self
    }

    /// `len` bytes that `fill` writes: a WRITE's data.
    ///
    /// # Errors
    /// `ENOMEM`, or what `fill` says.
    pub fn data(
        mut self,
        len: usize,
        fill: impl FnOnce(&mut [u8]) -> Result<(), Errno>,
    ) -> Result<Self, Errno> {
        let at = self.bytes.len();
        self.bytes.try_reserve(len).map_err(|_| Errno::ENOMEM)?;
        self.bytes.resize(at + len, 0);
        fill(&mut self.bytes[at..])?;
        Ok(self)
    }

    /// The whole message, numbered `unique`.
    pub(crate) fn finish(mut self, unique: u64) -> Vec<u8> {
        // Bodies are at most a write's: far below 4 GiB.
        let len = u32::try_from(self.bytes.len()).unwrap_or(u32::MAX);
        let h = &mut self.bytes[..REQUEST_HEADER];
        h[0..4].copy_from_slice(&len.to_ne_bytes());
        h[4..8].copy_from_slice(&(self.op as u32).to_ne_bytes());
        h[8..16].copy_from_slice(&unique.to_ne_bytes());
        h[16..24].copy_from_slice(&self.node.to_ne_bytes());
        h[24..28].copy_from_slice(&self.who.uid.to_ne_bytes());
        h[28..32].copy_from_slice(&self.who.gid.to_ne_bytes());
        h[32..36].copy_from_slice(&self.who.pid.to_ne_bytes());
        self.bytes
    }
}

/// A reply's header (`struct fuse_out_header`), as the daemon wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplyHeader {
    pub len: u32,
    /// 0 or a negated error number; a notification's code if `unique` is 0.
    pub error: i32,
    pub unique: u64,
}

impl ReplyHeader {
    #[must_use]
    pub fn parse(b: &[u8; REPLY_HEADER]) -> Self {
        let mut f = Fields::new(b);
        Self {
            len: f.u32(),
            error: f.u32().cast_signed(),
            unique: f.u64(),
        }
    }
}

/// Reads a body's fields in turn. Past its end they are 0: bodies are of a checked size, and the
/// shorter ones of old daemons lack the last fields.
#[derive(Clone, Debug)]
pub struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    #[must_use]
    pub const fn new(b: &'a [u8]) -> Self {
        Self(b)
    }

    fn take<const N: usize>(&mut self) -> [u8; N] {
        if let Some((v, rest)) = self.0.split_first_chunk::<N>() {
            self.0 = rest;
            *v
        } else {
            self.0 = &[];
            [0; N]
        }
    }

    pub fn u16(&mut self) -> u16 {
        u16::from_ne_bytes(self.take())
    }

    pub fn u32(&mut self) -> u32 {
        u32::from_ne_bytes(self.take())
    }

    pub fn u64(&mut self) -> u64 {
        u64::from_ne_bytes(self.take())
    }

    /// What is left.
    #[must_use]
    pub const fn rest(self) -> &'a [u8] {
        self.0
    }
}

/// STATFS's answer (`struct fuse_kstatfs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Statfs {
    pub blocks: u64,
    pub bfree: u64,
    pub bavail: u64,
    pub files: u64,
    pub ffree: u64,
    pub bsize: u32,
    pub namelen: u32,
    pub frsize: u32,
}

impl Statfs {
    #[must_use]
    pub fn parse(b: &[u8]) -> Self {
        let mut f = Fields::new(b);
        Self {
            blocks: f.u64(),
            bfree: f.u64(),
            bavail: f.u64(),
            files: f.u64(),
            ffree: f.u64(),
            bsize: f.u32(),
            namelen: f.u32(),
            frsize: f.u32(),
        }
    }
}
