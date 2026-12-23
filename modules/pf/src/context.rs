// SPDX-License-Identifier: BSD-2-Clause
//! What loading and unloading `pf.ko` does (`pf_load`, `pf_unload`), and its
//! control device.
//!
//! Behavior reference: sys/netpfil/pf/pf_ioctl.c.

use alloc::sync::Arc;

use abi::errno::Errno;
use bus::DevNode;
use net::Vnet;
use net::genl::{self, Registration};
use pf_engine::{Stacks, User};
use sched::Sleepable;
use sync::SpinLock;
use vfs::{CharDevice, Uio};

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs), and both are
// of one build. Those declared safe touch only what they are lent, or read the calling
// process's own settings.
unsafe extern "Rust" {
    safe fn abyss_random_fill(to: &mut [u8]) -> bool;
    safe fn abyss_curvnet() -> Arc<Vnet>;
    safe fn abyss_securelevel_gt(level: i32) -> bool;
    fn abyss_copyin(from: u64, to: *mut u8, len: usize) -> bool;
    fn abyss_copyout(from: *const u8, to: u64, len: usize) -> bool;
}

fn random() -> u32 {
    let mut b = [0; 4];
    // Before the generator is seeded, 0: `set hostid` can name one.
    let _ = abyss_random_fill(&mut b);
    u32::from_ne_bytes(b)
}

/// What a load made, for the unload.
struct Loaded {
    stacks: Arc<Stacks>,
    family: Registration,
    node: DevNode,
}

static LOADED: SpinLock<Option<Loaded>> = SpinLock::new(None);

pub(crate) fn load(s: &Sleepable) -> Result<(), Errno> {
    let stacks = Arc::new(Stacks::new(random));
    let control = Arc::new(Control(Arc::clone(&stacks)));
    // `UID_ROOT`, `GID_WHEEL`, 0600.
    let node = DevNode::publish("pf", 0o600, 0, 0, control).ok_or(Errno::EEXIST)?;
    let family = match genl::register(Arc::clone(&stacks) as Arc<dyn genl::Family>) {
        Ok(f) => f,
        Err(e) => {
            node.revoke(s);
            return Err(e);
        }
    };
    *LOADED.lock() = Some(Loaded {
        stacks,
        family,
        node,
    });
    Ok(())
}

/// Nobody can ask for anything first, then the packets are let go by, then
/// nothing is left. It never refuses, as FreeBSD's does not.
pub(crate) fn unload(s: &Sleepable) -> Result<(), Errno> {
    let Some(l) = LOADED.lock().take() else {
        return Ok(());
    };
    let pause = &mut || sched::yield_now();
    l.node.revoke(s);
    l.family.withdraw(pause);
    l.stacks.shut(pause);
    Ok(())
}

/// `/dev/pf`.
struct Control(Arc<Stacks>);

impl CharDevice for Control {
    fn ioctl_file(
        &self,
        _s: &Sleepable,
        request: u32,
        argument: &mut [u8],
        flags: u32,
    ) -> Result<usize, Errno> {
        let secure = abyss_securelevel_gt(2);
        self.0
            .ioctl(
                &abyss_curvnet(),
                request,
                argument,
                (flags, secure),
                &Caller,
            )
            .map(|()| 0)
    }

    fn read(
        &self,
        _s: &Sleepable,
        _uio: &mut dyn Uio,
        _offset: u64,
        _nonblock: bool,
    ) -> Result<usize, Errno> {
        Err(Errno::ENODEV)
    }
}

/// The calling process's memory.
struct Caller;

impl User for Caller {
    fn copy_in(&self, from: u64, to: &mut [u8]) -> Result<(), Errno> {
        // SAFETY: `to` is writable for its length and lent to this call alone; the kernel
        // checks the address.
        if unsafe { abyss_copyin(from, to.as_mut_ptr(), to.len()) } {
            Ok(())
        } else {
            Err(Errno::EFAULT)
        }
    }

    fn copy_out(&self, from: &[u8], to: u64) -> Result<(), Errno> {
        // SAFETY: `from` is readable for its length; the kernel checks the address.
        if unsafe { abyss_copyout(from.as_ptr(), to, from.len()) } {
            Ok(())
        } else {
            Err(Errno::EFAULT)
        }
    }
}
