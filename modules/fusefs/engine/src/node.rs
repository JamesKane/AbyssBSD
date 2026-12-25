// SPDX-License-Identifier: BSD-2-Clause
//! What the kernel knows of a file: its attributes and until when they hold, which of them it
//! has changed itself, how often it looked the file up, and the handles open on it.
//!
//! Behavior reference: sys/fs/fuse/fuse_node.c, fuse_file.c and `fuse_internal_cache_attrs` of
//! fuse_internal.c, release/15.2.0.

use alloc::vec::Vec;

use abi::errno::Errno;
use abi::fcntl::{FREAD, FWRITE, O_EXEC};

use crate::wire::{Fields, Version};

/// Seconds and nanoseconds, as the protocol has them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub sec: u64,
    pub nsec: u32,
}

impl Time {
    /// The moment it is after `now`, as a validity: in nanoseconds, `u64::MAX` for never.
    /// Nanoseconds of a second or more count as just under one (`fuse_validity_2_bintime`).
    #[must_use]
    pub fn after(self, now: u64) -> u64 {
        self.sec
            .checked_mul(1_000_000_000)
            .and_then(|n| n.checked_add(u64::from(self.nsec.min(999_999_999))))
            .and_then(|n| n.checked_add(now))
            .unwrap_or(u64::MAX)
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.sec == 0 && self.nsec == 0
    }
}

/// `struct fuse_attr`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attr {
    pub ino: u64,
    pub size: u64,
    /// In units of 512 bytes.
    pub blocks: u64,
    pub atime: Time,
    pub mtime: Time,
    pub ctime: Time,
    /// With the file's type.
    pub mode: u32,
    pub nlink: u32,
    pub uid: u32,
    pub gid: u32,
    pub rdev: u32,
    /// 0 from a daemon that does not say.
    pub blksize: u32,
}

impl Attr {
    fn read(f: &mut Fields<'_>, version: Version) -> Self {
        let (ino, size, blocks) = (f.u64(), f.u64(), f.u64());
        let secs = [f.u64(), f.u64(), f.u64()];
        let [atime, mtime, ctime] = secs.map(|sec| Time { sec, nsec: f.u32() });
        let mut a = Self {
            ino,
            size,
            blocks,
            atime,
            mtime,
            ctime,
            mode: f.u32(),
            nlink: f.u32(),
            uid: f.u32(),
            gid: f.u32(),
            rdev: f.u32(),
            blksize: 0,
        };
        if version.has(9) {
            a.blksize = f.u32();
            f.u32();
        }
        a
    }

    /// The type's bits of the mode.
    #[must_use]
    pub const fn format(&self) -> u32 {
        self.mode & 0o170_000
    }
}

/// `struct fuse_entry_out`: what a name leads to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// 0 for a name known not to be there.
    pub node: u64,
    pub generation: u64,
    pub valid: Time,
    pub attr_valid: Time,
    pub attr: Attr,
}

impl Entry {
    /// Reads one, whose size was checked, and what follows it (CREATE's open file).
    #[must_use]
    pub fn parse(b: &[u8], version: Version) -> (Self, Fields<'_>) {
        let mut f = Fields::new(b);
        let (node, generation) = (f.u64(), f.u64());
        let secs = [f.u64(), f.u64()];
        let [valid, attr_valid] = secs.map(|sec| Time { sec, nsec: f.u32() });
        let attr = Attr::read(&mut f, version);
        let e = Self {
            node,
            generation,
            valid,
            attr_valid,
            attr,
        };
        (e, f)
    }

    /// Whether it may be the new file of type `format` that was asked for
    /// (`fuse_internal_checkentry`).
    ///
    /// # Errors
    /// `EINVAL` for another type; `EIO` for no node, or the root.
    pub fn check_new(&self, format: u32) -> Result<(), Errno> {
        if self.attr.format() != format {
            Err(Errno::EINVAL)
        } else if self.node == 0 || self.node == crate::wire::ROOT_ID {
            Err(Errno::EIO)
        } else {
            Ok(())
        }
    }
}

/// `struct fuse_attr_out`: GETATTR's and SETATTR's answer.
#[must_use]
pub fn parse_attr(b: &[u8], version: Version) -> (Time, Attr) {
    let mut f = Fields::new(b);
    let (sec, nsec) = (f.u64(), f.u32());
    f.u32();
    (Time { sec, nsec }, Attr::read(&mut f, version))
}

/// OPEN's flags (`FOPEN_*`).
pub const OPEN_DIRECT_IO: u32 = 1 << 0;
pub const OPEN_KEEP_CACHE: u32 = 1 << 1;
pub const OPEN_NOFLUSH: u32 = 1 << 5;

/// `struct fuse_open_out`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opened {
    pub handle: u64,
    pub flags: u32,
}

impl Opened {
    /// What stands for the answer of a daemon that has no OPEN.
    pub const IMPLIED: Self = Self {
        handle: 0,
        flags: OPEN_KEEP_CACHE,
    };

    #[must_use]
    pub fn read(f: &mut Fields<'_>) -> Self {
        Self {
            handle: f.u64(),
            flags: f.u32(),
        }
    }
}

/// What a handle is good for (`fufh_type_t`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Read,
    Write,
    Both,
    Execute,
}

impl Use {
    /// From an open file's `FREAD`, `FWRITE` and `O_EXEC` (`FEXEC`); `None` without any.
    #[must_use]
    pub const fn of(flags: u32) -> Option<Self> {
        match (flags & FREAD != 0, flags & FWRITE != 0) {
            (true, true) => Some(Self::Both),
            (false, true) => Some(Self::Write),
            (true, false) => Some(Self::Read),
            (false, false) if flags & O_EXEC != 0 => Some(Self::Execute),
            (false, false) => None,
        }
    }

    /// `O_RDONLY`, `O_WRONLY`, `O_RDWR` or `O_EXEC`, as the daemon is told.
    #[must_use]
    pub const fn flags(self) -> u32 {
        match self {
            Self::Read => 0,
            Self::Write => 1,
            Self::Both => 2,
            Self::Execute => O_EXEC,
        }
    }
}

/// Whose a handle is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct User {
    pub uid: u32,
    /// The real group.
    pub rgid: u32,
    pub pid: u32,
}

/// A file open at the daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    pub id: u64,
    pub usage: Use,
    pub user: User,
    pub flags: u32,
}

/// The handles open on a file, the latest first.
#[derive(Clone, Debug, Default)]
pub struct Handles(Vec<Handle>);

impl Handles {
    pub fn add(&mut self, h: Handle) {
        self.0.insert(0, h);
    }

    /// `user`'s own for `usage`, or for both ways where that serves: an open needs no other
    /// (`fuse_filehandle_validrw`).
    #[must_use]
    pub fn owned(&self, usage: Use, user: User) -> Option<Handle> {
        let exact = |u: Use| self.0.iter().find(|h| h.usage == u && h.user == user);
        exact(usage)
            .or_else(|| exact(Use::Both).filter(|_| usage != Use::Execute))
            .copied()
    }

    /// One for `usage` exactly, `user`'s if there is one (`fuse_filehandle_get`).
    #[must_use]
    pub fn exact(&self, usage: Use, user: Option<User>) -> Option<Handle> {
        let mut fit = self.0.iter().filter(|h| h.usage == usage);
        let first = fit.clone().next();
        fit.find(|h| Some(h.user) == user).or(first).copied()
    }

    /// One for `usage`, or else for both ways (`fuse_filehandle_getrw`).
    #[must_use]
    pub fn serving(&self, usage: Use, user: Option<User>) -> Option<Handle> {
        self.exact(usage, user)
            .or_else(|| self.exact(Use::Both, user))
    }

    /// Any, `user`'s if there is one (`fuse_filehandle_get_anyflags`).
    #[must_use]
    pub fn any(&self, user: Option<User>) -> Option<Handle> {
        let own = self.0.iter().find(|h| Some(h.user) == user);
        own.or_else(|| self.0.first()).copied()
    }

    #[must_use]
    pub fn all(&self) -> &[Handle] {
        &self.0
    }

    /// Takes `user`'s newest for `usage` exactly, to be released.
    #[must_use]
    pub fn take_one(&mut self, usage: Use, user: User) -> Option<Handle> {
        let i = self
            .0
            .iter()
            .position(|h| h.usage == usage && h.user == user)?;
        Some(self.0.remove(i))
    }

    /// Takes them all, to be released.
    #[must_use]
    pub fn take(&mut self) -> Vec<Handle> {
        core::mem::take(&mut self.0)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Which attributes the kernel changed and the daemon has not been told of (`FN_*CHANGE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // each is one attribute
pub struct Dirty {
    pub size: bool,
    pub atime: bool,
    pub mtime: bool,
    pub ctime: bool,
}

/// What a daemon's attributes did to those known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken {
    /// The file's size as known before, if it is another now.
    pub resized_from: Option<u64>,
    /// The size changed under one the kernel had changed itself and not yet written.
    pub under_writes: bool,
    /// It changed while the attributes known still held.
    pub too_early: bool,
}

/// A file's attributes, as known.
#[derive(Clone, Copy, Debug, Default)]
pub struct Known {
    attr: Attr,
    /// Whether `attr`'s size is anything's.
    sized: bool,
    /// Until when they hold; 0 for not at all.
    until: u64,
    pub dirty: Dirty,
    /// When the kernel last told the daemon of a change: an answer to an older question says
    /// nothing new (`last_local_modify`).
    pub changed: u64,
}

impl Known {
    /// Them, if they hold at `now`.
    #[must_use]
    pub fn current(&self, now: u64) -> Option<&Attr> {
        (self.until > now).then_some(&self.attr)
    }

    /// Them, however old.
    #[must_use]
    pub const fn last(&self) -> &Attr {
        &self.attr
    }

    /// The size, if it is known: held, or the kernel's own.
    #[must_use]
    pub fn size(&self, now: u64) -> Option<u64> {
        (self.sized && (self.dirty.size || self.until > now)).then_some(self.attr.size)
    }

    /// Whether a size was ever told.
    #[must_use]
    pub const fn sized(&self) -> bool {
        self.sized
    }

    /// The daemon must be asked again.
    pub const fn forget(&mut self) {
        self.until = 0;
    }

    /// Takes the daemon's `new`, valid for `valid` from `now`; returns them as a `stat` shall
    /// see them, with what the kernel changed itself, if `answering` a GETATTR.
    pub fn take(&mut self, new: Attr, valid: Time, now: u64, answering: bool) -> (Attr, Taken) {
        let mut new = new;
        if answering {
            let d = self.dirty;
            if d.size {
                new.size = self.attr.size;
            }
            if d.atime {
                new.atime = self.attr.atime;
            }
            if d.mtime {
                new.mtime = self.attr.mtime;
            }
            if d.ctime {
                new.ctime = self.attr.ctime;
            }
        }
        let other = self.sized && new.size != self.attr.size;
        let taken = Taken {
            resized_from: other.then_some(self.attr.size),
            under_writes: other && self.dirty.size,
            too_early: other && self.dirty.size && !valid.is_zero(),
        };
        self.until = if valid.is_zero() { 0 } else { valid.after(now) };
        if valid.is_zero() {
            self.attr.size = new.size;
        } else {
            self.attr = new;
        }
        self.sized = true;
        (new, taken)
    }

    /// The kernel changed the size.
    pub fn resize(&mut self, size: u64) {
        self.attr.size = size;
        self.sized = true;
    }

    /// The kernel changed times; `t` is now.
    pub fn touch(&mut self, t: Time, which: Dirty) {
        if which.atime {
            self.attr.atime = t;
        }
        if which.mtime {
            self.attr.mtime = t;
        }
        if which.ctime {
            self.attr.ctime = t;
        }
        self.dirty.atime |= which.atime;
        self.dirty.mtime |= which.mtime;
        self.dirty.ctime |= which.ctime;
        self.dirty.size |= which.size;
    }

    /// The daemon knows the times now (`fuse_vnode_undirty_cached_timestamps`).
    pub const fn told(&mut self, atime: bool) {
        self.dirty.mtime = false;
        self.dirty.ctime = false;
        if atime {
            self.dirty.atime = false;
        }
    }

    /// A name of the file went; whether it was the last one known.
    pub const fn unlinked(&mut self) -> bool {
        let last = self.attr.nlink <= 1;
        self.attr.nlink = self.attr.nlink.saturating_sub(1);
        last
    }
}

/// An entry of READDIR's answer (`struct fuse_dirent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed<'a> {
    pub ino: u64,
    /// Where reading goes on after it.
    pub next: u64,
    /// Its `DT_*` type.
    pub kind: u32,
    pub name: &'a [u8],
}

impl<'a> Listed<'a> {
    /// Takes the next one off `rest`; `None` at the end, which may be in the midst of one.
    ///
    /// # Errors
    /// `EINVAL` for a name that is empty or too long.
    pub fn next(rest: &mut &'a [u8]) -> Result<Option<Self>, Errno> {
        /// What precedes the name, and the longest name (`MAXNAMLEN`).
        const HEAD: usize = 24;
        const NAME_MAX: usize = 255;
        let whole = *rest;
        if whole.len() < HEAD {
            return Ok(None);
        }
        let mut f = Fields::new(whole);
        let (ino, next, len, kind) = (f.u64(), f.u64(), f.u32() as usize, f.u32());
        // Entries are padded to 8 bytes.
        let size = HEAD.saturating_add(len).saturating_add(7) & !7;
        if whole.len() < size {
            return Ok(None);
        }
        if len == 0 || len > NAME_MAX {
            return Err(Errno::EINVAL);
        }
        *rest = &whole[size..];
        Ok(Some(Self {
            ino,
            next,
            kind,
            name: &whole[HEAD..HEAD + len],
        }))
    }
}
