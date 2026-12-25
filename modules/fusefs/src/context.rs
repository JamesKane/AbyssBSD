// SPDX-License-Identifier: BSD-2-Clause
//! What loading and unloading `fusefs.ko` does, and its sysctls.
//!
//! Behavior reference: sys/fs/fuse/fuse_main.c, release/15.2.0.

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use bus::DevNode;
use fusefs_engine::wire::VERSION;
use sched::Sleepable;
use sync::SpinLock;
use sysctl::{Number, Value};

use crate::device::Control;
use crate::kernel;
use crate::mount::{NAME, Type};
use crate::session::{self, CACHE_MODE};

static NODE: SpinLock<Option<DevNode>> = SpinLock::new(None);

pub(crate) fn load(s: &Sleepable) -> Result<(), Errno> {
    // `UID_ROOT`, `GID_OPERATOR`, 0666: who may mount is for `nmount` to say.
    let node = DevNode::publish("fuse", 0o666, 0, 5, Arc::new(Control)).ok_or(Errno::ENOMEM)?;
    let flags = abi::mount::VFCF_JAIL | abi::mount::VFCF_SYNTHETIC;
    if let Err(e) = vfs::types::register(NAME, flags, Arc::new(Type)) {
        node.revoke(s);
        return Err(e);
    }
    add_settings(s);
    *NODE.lock() = Some(node);
    Ok(())
}

/// Refused (`EBUSY`) while anything is mounted.
pub(crate) fn unload(s: &Sleepable) -> Result<(), Errno> {
    let Some(node) = NODE.lock().take() else {
        return Ok(());
    };
    if let Err(e) = vfs::types::unregister(NAME) {
        *NODE.lock() = Some(node);
        return Err(e);
    }
    kernel::with_sysctls(s, &mut |t| {
        let vfs = t.child(t.root(), "vfs");
        if let Some(ours) = vfs.and_then(|n| t.child(n, "fusefs")) {
            t.remove(ours);
        }
    });
    session::condemn_all();
    node.revoke(s);
    Ok(())
}

/// `vfs.fusefs`.
fn add_settings(s: &Sleepable) {
    kernel::with_sysctls(s, &mut |t| {
        let Some(vfs) = t.child(t.root(), "vfs") else {
            return;
        };
        let Ok(ours) = t.add_node(vfs, Number::Auto, "fusefs", "FUSE tunables") else {
            return;
        };
        for (name, what, v) in [
            (
                "kernelabi_major",
                "FUSE kernel abi major version",
                VERSION.major,
            ),
            (
                "kernelabi_minor",
                "FUSE kernel abi minor version",
                VERSION.minor,
            ),
        ] {
            let v = v.cast_signed();
            let _ = t.add_value(ours, Number::Auto, name, what, Value::int(v));
        }
        let _ = t.add_writable(
            ours,
            Number::Auto,
            "data_cache_mode",
            "Zero: disable caching of FUSE file data; One: write-through caching (default); \
             Two: write-back caching (generally unsafe)",
            0,
            Value::Int(Box::new(|| i32::from(CACHE_MODE.load(Ordering::Relaxed)))),
            Arc::new(|b: &[u8]| {
                // `sysctl_fuse_cache_mode`.
                let b = b.first_chunk::<4>().ok_or(Errno::EINVAL)?;
                match i32::from_ne_bytes(*b) {
                    v @ 0..=2 => {
                        CACHE_MODE.store(u8::try_from(v).unwrap_or(1), Ordering::Relaxed);
                        Ok(())
                    }
                    _ => Err(Errno::EDOM),
                }
            }),
        );
    });
}
