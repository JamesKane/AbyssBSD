// SPDX-License-Identifier: BSD-2-Clause
//! `/dev/fuse`: each open is a session of its own, read and written by a daemon.
//!
//! Behavior reference: sys/fs/fuse/fuse_device.c, release/15.2.0.

use alloc::boxed::Box;
use alloc::sync::Arc;

use abi::errno::Errno;
use abi::event::{
    EV_EOF, EVFILT_READ, EVFILT_WRITE, Kevent, POLLIN, POLLOUT, POLLRDNORM, POLLWRNORM,
};
use event::{Filter, Knote, Note, Wake};
use sched::Sleepable;
use vfs::{CharDevice, Uio};

use crate::kernel;
use crate::session::Session;

/// The node; it does nothing itself.
pub(crate) struct Control;

/// Its address names the node's device.
static NODE: u8 = 0;

/// What names the device behind `/dev/fuse` ([`CharDevice::identity`]).
pub(crate) fn node_identity() -> usize {
    core::ptr::from_ref(&NODE).addr()
}

impl CharDevice for Control {
    fn identity(&self) -> usize {
        node_identity()
    }

    fn instance(&self, _s: &Sleepable) -> Result<Option<Arc<dyn CharDevice>>, Errno> {
        Ok(Some(Arc::new(Open(Session::open(kernel::cred())))))
    }
}

/// One open of it.
struct Open(Arc<Session>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl CharDevice for Open {
    fn identity(&self) -> usize {
        self.0.identity()
    }

    fn read(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        _offset: u64,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        self.0.read(s, uio, nonblock)
    }

    fn write(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        _offset: u64,
        _nonblock: bool,
    ) -> Result<usize, Errno> {
        self.0.write(s, uio)
    }

    /// Readable with a message there or at the end; always writable.
    fn poll(&self, events: i16, w: Option<&Arc<dyn Wake>>) -> i16 {
        let mut now = events & (POLLOUT | POLLWRNORM);
        let read = events & (POLLIN | POLLRDNORM);
        if read != 0 {
            if let Some(w) = w {
                self.0.notify.record(w);
            }
            if self.0.readable().is_none_or(|n| n > 0) {
                now |= read;
            }
        }
        now
    }

    fn kqfilter(&self, kev: &Kevent) -> Result<Box<dyn Filter>, Errno> {
        match kev.filter {
            EVFILT_READ => Ok(Box::new(Readable(Arc::clone(&self.0)))),
            EVFILT_WRITE => Ok(Box::new(Writable)),
            _ => Err(Errno::EINVAL),
        }
    }
}

/// `fuse_device_rfiltops`: the messages there are, or the end.
struct Readable(Arc<Session>);

impl Filter for Readable {
    fn attach(&self, kn: &Arc<Knote>) -> Result<(), Errno> {
        self.0.notify.add(kn);
        Ok(())
    }

    fn detach(&self, kn: &Knote) {
        self.0.notify.remove(kn);
    }

    fn event(&self, _kn: &Knote, note: &mut Note, _hint: u64) -> bool {
        match self.0.readable() {
            None => {
                note.kev.flags |= EV_EOF;
                note.kev.fflags = Errno::ENODEV.get().cast_unsigned();
                note.kev.data = 1;
                true
            }
            Some(0) => false,
            Some(n) => {
                note.kev.data = i64::try_from(n).unwrap_or(i64::MAX);
                true
            }
        }
    }

    fn level(&self) -> bool {
        true
    }

    fn fork(&self, _kn: &Knote) -> Option<Box<dyn Filter>> {
        Some(Box::new(Self(Arc::clone(&self.0))))
    }
}

/// `fuse_device_wfiltops`: always.
struct Writable;

impl Filter for Writable {
    fn event(&self, _kn: &Knote, note: &mut Note, _hint: u64) -> bool {
        note.kev.data = 0;
        true
    }

    fn fork(&self, _kn: &Knote) -> Option<Box<dyn Filter>> {
        Some(Box::new(Self))
    }
}
