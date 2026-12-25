// SPDX-License-Identifier: BSD-2-Clause
//! The file system type `fusefs`: a mount joins a session to the namespace.
//!
//! Behavior reference: sys/fs/fuse/fuse_vfsops.c, release/15.2.0.

use alloc::boxed::Box;
use alloc::sync::Arc;

use abi::errno::Errno;
use fusefs_engine::agree::BLOCK;
use fusefs_engine::options::{Options, number};
use sched::Sleepable;
use security::{Cred, Priv};
use vfs::namei::{self, Lookup};
use vfs::types::{FsType, MountRequest};
use vfs::{FileSystem, Kind, Mount, MountInfo};

use crate::device;
use crate::fs::Fuse;
use crate::kernel;
use crate::session::{self, Session};

pub(crate) const NAME: &str = "fusefs";

pub(crate) struct Type;

impl FsType for Type {
    fn mount(
        &self,
        s: &Sleepable,
        req: &MountRequest<'_>,
    ) -> Result<(MountInfo, Box<dyn FileSystem>), Errno> {
        let options = Options::parse(|name| req.get(name));
        let from = req.get(b"from").ok_or(Errno::ENOENT)?;
        let fd = req
            .get(b"fd")
            .and_then(number)
            .ok_or(Errno::EINVAL)?
            .cast_signed();
        let cred = kernel::cred();
        check_device(s, from, &cred)?;
        // One that is no `/dev/fuse`, or another device's, has no session.
        let session = kernel::with_device(s, fd, session::find)?.ok_or(Errno::ENXIO)?;
        if session.is_dead() {
            return Err(Errno::ENOTCONN);
        }
        may_mount(&options, &session, &cred)?;
        session.attach(options)?;
        let who = kernel::who(&cred);
        let info = MountInfo {
            type_name: NAME,
            // Whether its files are local, the kernel cannot tell.
            flags: req.flags & !abi::mount::MNT_LOCAL,
            from: req.get(b"fsname=").unwrap_or(from).to_vec(),
            io_size: BLOCK,
        };
        let subtype = req.get(b"subtype=").map(<[u8]>::to_vec);
        // The daemon answers when it runs; nobody waits for it here.
        session.begin(who)?;
        Ok((info, Box::new(Fuse::new(session, subtype, cred))))
    }

    fn users_may_mount(&self) -> bool {
        true
    }

    /// Nothing of the options may change; the flags may (`fuse_vfs_remount`).
    fn update(
        &self,
        _s: &Sleepable,
        m: &Arc<Mount>,
        req: &MountRequest<'_>,
    ) -> Option<Result<(), Errno>> {
        let fs = m.fs();
        let session = fs.as_any().downcast_ref::<Fuse>()?.session();
        let new = session.options().map(|o| (o, o.updated(|n| req.get(n))));
        let Some((_, new)) = new.filter(|(old, new)| old.unchanged_by(new)) else {
            return Some(Err(Errno::EOPNOTSUPP));
        };
        if session.is_dead() {
            return Some(Err(Errno::ENOTCONN));
        }
        may_mount(&new, session, &kernel::cred()).err().map(Err)
    }
}

/// Letting others in takes a privilege, and so does mounting what another user serves.
fn may_mount(o: &Options, session: &Session, cred: &Cred) -> Result<(), Errno> {
    if o.allow_other || cred.uid != session.owner.uid {
        cred.priv_check(Priv::VfsMountNonuser)?;
    }
    Ok(())
}

/// `from` names `/dev/fuse` (`fuse_getdevice`).
fn check_device(s: &Sleepable, from: &[u8], cred: &Cred) -> Result<(), Errno> {
    let ns = namei::global().ok_or(Errno::ENXIO)?;
    let root = ns.root();
    let l = Lookup {
        start: root,
        root,
        follow: true,
        beneath: false,
        create: false,
        cred,
    };
    let v = ns.lookup(s, &l, from)?;
    if v.kind() != Kind::CharDevice {
        return Err(Errno::ENXIO);
    }
    if v.device(s)?.ops.identity() == device::node_identity() {
        Ok(())
    } else {
        Err(Errno::ENXIO)
    }
}
