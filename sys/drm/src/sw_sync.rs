// SPDX-License-Identifier: BSD-2-Clause
//! `/dev/sw_sync`: timelines that a program advances by hand, and fences
//! that finish when a timeline reaches a number. It is how tests give the
//! synchronisation objects and sync files fences they control (igt's
//! `sw_sync`); Linux has it in its debugging file system, and only root may
//! open it here too.
//!
//! Opening makes a timeline, at 0. `CREATE_FENCE` (`_IOWR('W', 0, 40)`)
//! gives back a sync file for the fence at a number; `INC` (`_IOW('W', 1, 4)`)
//! moves the timeline on, finishing the fences it passes. Closing the file
//! finishes every fence left on it, as cancelled.

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use sched::Sleepable;
use sync::{Once, SpinLock};
use vfs::CharDevice;

use crate::SyncFile;
use crate::fence::{Completer, completion};

/// `_IOWR('W', 0, 40)`: value in, a name, the new descriptor out.
pub(crate) const CREATE_FENCE: u32 = 0xc028_5700;
/// `_IOW('W', 1, 4)`.
pub(crate) const INC: u32 = 0x8004_5701;
/// Bytes of `struct sw_sync_create_fence_data`.
const CREATE_LEN: usize = 40;
/// Where its descriptor is.
const FD_AT: usize = 36;
/// Fences one timeline may have outstanding.
const MAX_FENCES: usize = 4096;

/// One open of `/dev/sw_sync`: a timeline. Closing it drops the fences left
/// on it, which finish as failed.
struct Timeline(SpinLock<State>);

impl Timeline {
    /// Takes out a fence the timeline has reached.
    fn take_passed(&self) -> Option<Completer> {
        let mut t = self.0.lock();
        let at = t.pending.iter().position(|(seqno, _)| t.passed(*seqno))?;
        Some(t.pending.remove(at).1)
    }
}

struct State {
    value: u32,
    /// The fences not finished yet, by their number.
    pending: Vec<(u32, Completer)>,
}

impl State {
    /// Whether the timeline has reached `seqno`. Numbers wrap: it has once it
    /// is at or past it by less than half the range.
    fn passed(&self, seqno: u32) -> bool {
        self.value.wrapping_sub(seqno).cast_signed() >= 0
    }
}

impl CharDevice for Timeline {
    fn ioctl_file(
        &self,
        s: &Sleepable,
        req: u32,
        arg: &mut [u8],
        _fflag: u32,
    ) -> Result<usize, Errno> {
        match req {
            CREATE_FENCE => {
                if arg.len() < CREATE_LEN {
                    return Err(Errno::EINVAL);
                }
                let seqno = u32::from_le_bytes([arg[0], arg[1], arg[2], arg[3]]);
                let env = crate::env().ok_or(Errno::ENXIO)?;
                let (end, fence) = completion();
                {
                    let mut t = self.0.lock();
                    if t.passed(seqno) {
                        drop(t);
                        end.complete();
                    } else {
                        t.pending.retain(|(_, c)| !c.is_unwatched());
                        if t.pending.len() >= MAX_FENCES {
                            return Err(Errno::ENOMEM);
                        }
                        t.pending.push((seqno, end));
                    }
                }
                let fd = (env.export_syncfile)(s, SyncFile::new(alloc::vec![fence]), true)?;
                arg[FD_AT..FD_AT + 4].copy_from_slice(&fd.to_le_bytes());
                Ok(0)
            }
            INC => {
                if arg.len() < 4 {
                    return Err(Errno::EINVAL);
                }
                let count = u32::from_le_bytes([arg[0], arg[1], arg[2], arg[3]]);
                {
                    let mut t = self.0.lock();
                    t.value = t.value.wrapping_add(count);
                }
                // One at a time, each finished outside the lock: that wakes
                // its waiters.
                while let Some(end) = self.take_passed() {
                    end.complete();
                }
                Ok(0)
            }
            _ => Err(Errno::ENOTTY),
        }
    }
}

/// The node: each open is a timeline of its own.
pub(crate) struct Node;

impl CharDevice for Node {
    fn instance(&self, _: &Sleepable) -> Result<Option<Arc<dyn CharDevice>>, Errno> {
        let open: Arc<dyn CharDevice> = Arc::new(Timeline(SpinLock::new(State {
            value: 0,
            pending: Vec::new(),
        })));
        Ok(Some(open))
    }
}

/// Makes `/dev/sw_sync`, once (with the first card, when devfs is there).
pub(crate) fn register() {
    static MADE: Once<()> = Once::new();
    // `set` succeeds for the first caller only.
    if MADE.set(()).is_ok() {
        let _ = vfs::devices::make_dev(b"sw_sync", 0o600, 0, 0, Arc::new(Node));
    }
}
