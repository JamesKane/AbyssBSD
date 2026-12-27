// SPDX-License-Identifier: BSD-2-Clause
//! Free blocks of pages in a row, for `sysctl`: how many there are of each
//! size (`vm.phys_free`), and how often one was asked for in vain
//! (`vm.block_failures`).
//!
//! Behavior reference: sys/vm/vm_phys.c (`sysctl_vm_phys_free`).

use alloc::string::String;
use core::fmt::Write as _;
use core::sync::atomic::{AtomicU64, Ordering};

use vm::{ORDERS, Order};

use super::{KERNEL_ZONE, PHYS, USER_ZONE};

/// Who asked for a block.
#[derive(Clone, Copy, Debug)]
pub(super) enum Asker {
    /// The kernel in a thread, which maps single pages instead or waits.
    Thread,
    /// An interrupt handler, which does without.
    Interrupt,
    /// A driver, for memory its device reads or writes.
    Device,
}

impl Asker {
    const NAMES: [&str; 3] = ["thread", "interrupt", "device"];
}

static FAILURES: [[AtomicU64; ORDERS]; Asker::NAMES.len()] =
    [const { [const { AtomicU64::new(0) }; ORDERS] }; Asker::NAMES.len()];

/// Counts a request for a block of `order` that found none.
#[cold]
pub(super) fn failed(asker: Asker, order: Order) {
    FAILURES[asker as usize][usize::from(order.get())].fetch_add(1, Ordering::Relaxed);
}

/// `vm.block_failures`: a line for each asker and size that had any.
pub(crate) fn failures(out: &mut String) {
    for (name, orders) in Asker::NAMES.iter().zip(&FAILURES) {
        for (order, n) in orders.iter().enumerate() {
            let n = n.load(Ordering::Relaxed);
            if n > 0 {
                let _ = write!(out, "\n{name} {}K: {n}", 4usize << order);
            }
        }
    }
}

/// FreeBSD's free pools: one it uses at boot alone (not on riscv64), the
/// objects', and the one the kernel's own pages come from.
const POOLS: &[Option<vm::phys::DomainId>] = if cfg!(target_arch = "riscv64") {
    &[Some(USER_ZONE), Some(KERNEL_ZONE)]
} else {
    &[None, Some(USER_ZONE), Some(KERNEL_ZONE)]
};

/// `vm.phys_free`, as FreeBSD prints it.
pub(crate) fn free(out: &mut String) {
    let counts = {
        let phys = PHYS.lock();
        let Some(a) = phys.as_ref() else {
            return;
        };
        let mut counts = [[0; ORDERS]; 3];
        for (c, pool) in counts.iter_mut().zip(POOLS) {
            *c = pool.map_or([0; ORDERS], |d| a.free_blocks(d));
        }
        counts
    };
    let counts = &counts[..POOLS.len()];
    out.push_str("\nDOMAIN 0:\n\nFREE LIST 0:\n\n  ORDER (SIZE)  |  NUMBER\n              ");
    for pool in 0..counts.len() {
        let _ = write!(out, "  |  POOL {pool}");
    }
    out.push_str("\n--            ");
    for _ in counts {
        out.push_str("-- --      ");
    }
    out.push_str("--\n");
    for order in (0..ORDERS).rev() {
        let _ = write!(out, "  {order:2} ({:6}K)", 4usize << order);
        for c in counts {
            let _ = write!(out, "  |  {:6}", c[order]);
        }
        out.push('\n');
    }
}
