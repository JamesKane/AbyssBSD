// SPDX-License-Identifier: BSD-2-Clause
//! Page table isolation's tables (amd64; `arch::isolate` says what for and
//! switches between them): the few kernel mappings user mode runs with,
//! and the roots that have them.
//!
//! Behavior reference: sys/amd64/amd64/pmap.c (`pmap_pti_init`,
//! `pmap_pti_add_kva`, `pmap_pinit_pml4_pti`).

use core::sync::atomic::{AtomicBool, Ordering};

use addr::{PhysAddr, VirtAddr};
use pt::{Attrs, Memory, PageSize, PageTable};
use sync::SpinLock;
use vm::Order;

use super::{Format, Frames};
use crate::arch::isolate::{self, Shared, USER_ROOT};

/// The mappings, under a root no CPU loads: each space's second root has
/// its entries, and so its tables.
static SHARED: SpinLock<Option<PageTable<Format>>> = SpinLock::new(None);
/// A space has taken them: from now on the root's entries stay.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// The frames of a space's two roots.
const PAIR: Order = Order::new(1).unwrap();

/// Turns it on if this CPU needs it, or as `vm.pmap.pti` says.
///
/// # Safety
///
/// As [`isolate::enable`]'s, but for the tables.
pub(crate) unsafe fn init() {
    // What is no number does not turn it off.
    let on = crate::boot::value("vm.pmap.pti")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .map_or_else(isolate::needed, |v| v != 0);
    if !on {
        return;
    }
    let table = PageTable::new(&mut Frames, PageSize::Size4K).expect("isolation root");
    *SHARED.lock() = Some(table);
    for s in isolate::shared() {
        share(s);
    }
    // SAFETY: per the caller's contract; the tables hold what they must,
    // and `new_root` gives each space its second root.
    unsafe { isolate::enable() };
    kprintln!(
        "isolation: user mode's page tables hold no kernel memory{}",
        if isolate::has_pcid() { " (PCID)" } else { "" }
    );
}

/// Has user mode's tables map a CPU's block, before the CPU starts.
pub(crate) fn add_cpu(block: Shared) {
    if isolate::on() {
        share(block);
    }
}

fn share(s: Shared) {
    assert!(!TAKEN.load(Ordering::Relaxed), "a space has the entries");
    let attrs = match (s.exec, s.write) {
        (true, _) => Attrs::KERNEL_RX,
        (false, false) => Attrs::KERNEL_RO,
        (false, true) => Attrs::KERNEL_RW,
    };
    let attrs = Attrs {
        global: false,
        ..attrs
    };
    let mut shared = SHARED.lock();
    let table = shared.as_mut().expect("isolation tables");
    for off in (0..s.len).step_by(4096) {
        let va = VirtAddr::new(s.start) + off;
        let pa = super::translate(va).expect("kernel memory is mapped").pa;
        table
            .map(&mut Frames, va, pa, 4096, attrs)
            .unwrap_or_else(|e| panic!("isolation: mapping {va:?}: {e:?}"));
    }
}

/// An empty user table with two roots, the second with the mappings here.
pub(super) fn new_root() -> Option<PageTable<Format>> {
    let root = super::alloc_pages(PAIR)?;
    let user = second(root);
    let mut mem = Frames;
    mem.frame(root).fill(0);
    let shared = SHARED.lock();
    let from = shared.as_ref().expect("isolation tables").root();
    TAKEN.store(true, Ordering::Relaxed);
    // An entry at a time, off the stack; the lower half is empty.
    for i in 0..pt::ENTRIES {
        let entry = mem.frame(from)[i];
        mem.frame(user)[i] = entry;
    }
    drop(shared);
    Some(PageTable::mirrored(root, user, PageSize::Size4K))
}

pub(super) fn free_root(root: PhysAddr) {
    super::free_pages(root, PAIR);
}

/// The root user mode runs on.
fn second(root: PhysAddr) -> PhysAddr {
    root + USER_ROOT
}

#[cfg(feature = "ktest")]
mod tests {
    use alloc::boxed::Box;

    use ktest::ktest;

    use super::*;
    use crate::proc::{Exit, Process};

    ktest! {
        /// User mode runs on its space's second root, which maps for the
        /// kernel the entry code, the IDT and each CPU's block, and no
        /// other memory of the kernel's.
        fn user_tables_hold_no_kernel_memory() {
            if !isolate::on() {
                kprintln!("isolation: off; skipped");
                return;
            }
            // SAFETY: tests run on kmain, a thread with interrupts enabled
            // that holds no lock.
            let s = unsafe { sched::Sleepable::assume() };
            let script = b"ulimit -t 2; while :; do :; done";
            let p = Process::spawn(
                &s,
                b"/rescue/sh",
                &[b"sh", b"-c", script],
                &[b"PATH=/rescue"],
                None,
            )
            .unwrap();
            crate::time::sleep_ns(&s, 1_000_000_000);
            let space = p.space();
            let shared = isolate::shared();
            let heap = Box::new(0u64);
            let direct = space.with_root(|root| bootproto::layout::dmap(second(root)).unwrap());
            let hidden = [
                ("a stack", core::ptr::from_ref(&s) as u64),
                ("the heap", core::ptr::from_ref(&*heap) as u64),
                ("the kernel's code", share as *const () as u64),
                ("the kernel's data", (&raw const SHARED) as u64),
                ("the direct map", direct.get()),
            ];
            for (what, va) in hidden {
                assert!(super::super::translate(VirtAddr::new(va)).is_some(), "{what}");
            }
            // The CPU marks the root entries it goes through, and only user
            // mode goes through this root.
            const ACCESSED: u64 = 1 << 5;
            let (mut used, mut kernel, mut wrong, mut entry) = (false, 0, 0, false);
            let mut seen = [false; 5];
            space.with_root(|root| {
                let mut mem = Frames;
                let user = second(root);
                used = mem.frame(user)[..256].iter().any(|e| *e & ACCESSED != 0);
                let table = PageTable::<Format>::from_root(user);
                table.for_each_leaf(&mut mem, &mut |va, size, attrs| {
                    if va >> 47 != 0 {
                        kernel += size.bytes();
                        let bad = attrs.user || attrs.global || (attrs.exec && attrs.write);
                        wrong += u32::from(bad);
                    }
                });
                let start = VirtAddr::new(shared[0].start);
                entry = table.translate(&mut mem, start).is_some();
                for (seen, (_, va)) in seen.iter_mut().zip(hidden) {
                    *seen = table.translate(&mut mem, VirtAddr::new(va)).is_some();
                }
            });
            assert!(used, "user mode did not run on it");
            assert!(entry && wrong == 0);
            assert_eq!(seen, [false; 5], "user mode maps one of {hidden:x?}");
            let others = u64::try_from(sched::online_cpus()).unwrap() - 1;
            let expected = shared.iter().map(|r| r.len).sum::<u64>() + others * shared[2].len;
            assert_eq!(kernel, expected);
            drop(space);
            assert!(matches!(p.wait(&s), Exit::Signal(..)));
            kprintln!("isolation: {} KiB of the kernel, PCID {}", kernel >> 10, isolate::has_pcid());
        }
    }
}
