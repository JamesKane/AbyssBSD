// SPDX-License-Identifier: BSD-2-Clause
//! Extended attributes, whose names carry their namespace on the daemon's side: `user.NAME`.
//!
//! Behavior reference: `fuse_vnop_getextattr` and its like in sys/fs/fuse/fuse_vnops.c,
//! release/15.2.0.

use alloc::vec::Vec;

use abi::errno::Errno;
use fusefs_engine::wire::{Fields, Op, Request};
use fusefs_engine::xattr;
use sched::Sleepable;
use security::Priv;
use vfs::Cred;
use vfs::node::Extattr;
use vfs::ops::{VREAD, VWRITE, extattr as space};

use super::File;
use crate::session::Warning;

const fn prefix(ns: u8) -> &'static [u8] {
    if ns == space::SYSTEM {
        b"system."
    } else {
        b"user."
    }
}

impl File {
    /// Whether the daemon has `op`, the mount takes a change (`want` is `VWRITE`), and `cred`
    /// may (`fuse_extattr_check_cred`).
    fn extattr_check(
        &self,
        s: &Sleepable,
        op: Op,
        cred: &Cred,
        ns: u8,
        want: u32,
    ) -> Result<(), Errno> {
        self.alive()?;
        if !self.may_have(op) {
            return Err(Errno::EOPNOTSUPP);
        }
        if want == VWRITE && self.read_only() {
            return Err(Errno::EROFS);
        }
        if !self.default_permissions() {
            Ok(())
        } else if ns == space::SYSTEM {
            cred.priv_check(Priv::VfsExtattrSystem)
        } else {
            self.access(s, cred, want)
        }
    }

    /// The answer, or `EOPNOTSUPP` from a daemon without `op`.
    fn ask_extattr(&self, s: &Sleepable, op: Op, r: Request) -> Result<Vec<u8>, Errno> {
        self.ask_if_there(s, op, r)?.ok_or(Errno::EOPNOTSUPP)
    }

    /// Adds the attribute's name to a request.
    fn attribute(r: Request, ns: u8, name: &[u8]) -> Request {
        r.name(&[prefix(ns), name].concat())
    }

    pub(super) fn get_extattr(
        &self,
        s: &Sleepable,
        cred: &Cred,
        ns: u8,
        name: &[u8],
        room: Option<usize>,
    ) -> Result<Extattr, Errno> {
        self.extattr_check(s, Op::Getxattr, cred, ns, VREAD)?;
        // 0 asks for the size.
        let size = room.map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX));
        let r = self.request(Op::Getxattr, cred, 8 + 8 + name.len())?;
        let r = r.asking(size as usize).u32(size).u32(0);
        let body = self.ask_extattr(s, Op::Getxattr, Self::attribute(r, ns, name))?;
        Ok(if size == 0 {
            match room {
                None => Extattr::Size(Fields::new(&body).u32() as usize),
                Some(_) => Extattr::Value(Vec::new()),
            }
        } else {
            Extattr::Value(body)
        })
    }

    pub(super) fn set_extattr(
        &self,
        s: &Sleepable,
        cred: &Cred,
        ns: u8,
        name: &[u8],
        value: &[u8],
    ) -> Result<(), Errno> {
        self.extattr_check(s, Op::Setxattr, cred, ns, VWRITE)?;
        let size = u32::try_from(value.len()).map_err(|_| Errno::ENOSPC)?;
        let r = self.request(Op::Setxattr, cred, 16 + 8 + name.len() + value.len())?;
        let mut r = r.u32(size).u32(0);
        if self.shared.session.agreed().is_some_and(|a| a.setxattr_ext) {
            r = r.u32(0).u32(0);
        }
        let r = Self::attribute(r, ns, name).data(value.len(), |b| {
            b.copy_from_slice(value);
            Ok(())
        })?;
        match self.ask_extattr(s, Op::Setxattr, r) {
            // The value was copied in already: the call cannot be made again.
            Err(Errno::ERESTART) => Err(Errno::EINTR),
            r => r.map(|_| ()),
        }
    }

    pub(super) fn delete_extattr(
        &self,
        s: &Sleepable,
        cred: &Cred,
        ns: u8,
        name: &[u8],
    ) -> Result<(), Errno> {
        self.extattr_check(s, Op::Removexattr, cred, ns, VWRITE)?;
        let r = self.request(Op::Removexattr, cred, 8 + name.len())?;
        let r = Self::attribute(r, ns, name);
        self.ask_extattr(s, Op::Removexattr, r).map(|_| ())
    }

    pub(super) fn list_extattr(
        &self,
        s: &Sleepable,
        cred: &Cred,
        ns: u8,
    ) -> Result<Vec<Vec<u8>>, Errno> {
        self.extattr_check(s, Op::Listxattr, cred, ns, VREAD)?;
        let r = self.request(Op::Listxattr, cred, 8)?.u32(0).u32(0);
        let body = self.ask_extattr(s, Op::Listxattr, r)?;
        let size = Fields::new(&body).u32();
        if size == 0 {
            return Ok(Vec::new());
        }
        let r = self.request(Op::Listxattr, cred, 8)?;
        let r = r.asking(size as usize).u32(size).u32(0);
        let mut list = match self.ask_extattr(s, Op::Listxattr, r) {
            // It grew meanwhile: from the start, by way of user space and its signals.
            Err(Errno::ERANGE) => return Err(Errno::ERESTART),
            r => r?,
        };
        if list.len() > size as usize {
            self.shared.session.warn(Warning::ListLong);
            list.truncate(size as usize);
        }
        xattr::names(&list, prefix(ns)).inspect_err(|&e| {
            if e == Errno::EIO {
                self.shared.session.warn(Warning::ListNul);
            }
        })
    }
}
