// SPDX-License-Identifier: BSD-2-Clause
//! How deep a call into ZFS goes into its caller's kernel stack (docs/storage/zfs.md §7,
//! docs/storage/zfs.md §7), measured in debug builds: the stack below the call is painted, and what
//! is no longer painted afterwards counts, interrupts taken meanwhile and all. Each path keeps
//! its own deepest, printed when it grows.

#![allow(
    clippy::cast_possible_truncation,
    reason = "an address of these 64-bit targets"
)]

/// The paths measured.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Path {
    /// `/dev/zfs`'s, with its vector.
    Ioctl(u32),
    Lookup,
    Readdir,
    Readlink,
    Read,
    /// A page fault's fill (`zfs_getpages`).
    Fill,
    /// A mapping's pages written back (`zfs_putpages`).
    Put,
    /// `zfs_clone_range`.
    Clone,
    Write,
    Fsync,
    /// `zfs_create`, `zfs_mkdir`, `zfs_symlink`.
    Create,
    Link,
    /// `zfs_remove`, `zfs_rmdir`.
    Remove,
    /// An unlinked file freed at its vnode's reclaim (`zfs_rmnode`).
    Free,
    Rename,
    /// `zfs_setattr`, a truncate's frees among it.
    Setattr,
}

#[cfg(debug_assertions)]
mod marks {
    use alloc::format;
    use core::sync::atomic::{AtomicU32, Ordering};

    use super::Path;

    // SAFETY: the kernel defines it with this signature (kernel/src/exports.rs), and both
    // are of one build.
    unsafe extern "Rust" {
        safe fn abyss_console_write(text: &[u8]);
    }

    const PAINT: u64 = 0x5afe_57ac_5afe_57ac;
    /// What is left unpainted below the frame that paints.
    const MARGIN: u64 = 512;

    /// The deepest so far, by path.
    static DEEPEST: [AtomicU32; 16] = [const { AtomicU32::new(0) }; 16];

    pub(crate) fn measure<R>(path: Path, f: impl FnOnce() -> R) -> R {
        let Some((bottom, top)) = sched::current().stack_bounds() else {
            return f();
        };
        let here = 0_u64;
        let low = core::ptr::from_ref(core::hint::black_box(&here)).addr() as u64 - MARGIN;
        let words = |from: u64, to: u64| (from..to).step_by(8);
        for at in words(bottom, low) {
            // SAFETY: the calling thread's own stack, below every live frame of it; an
            // interrupt taken here has returned before the next write.
            unsafe {
                core::ptr::with_exposed_provenance_mut::<u64>(at as usize).write_volatile(PAINT)
            };
        }
        let result = f();
        let touched = words(bottom, low).find(|&at| {
            // SAFETY: as above.
            unsafe {
                core::ptr::with_exposed_provenance::<u64>(at as usize).read_volatile() != PAINT
            }
        });
        let used = u32::try_from(top - touched.unwrap_or(low)).unwrap_or(u32::MAX);
        let (slot, name) = match path {
            Path::Ioctl(vector) => (0, format!("ioctl {vector:#x}")),
            Path::Lookup => (1, "lookup".into()),
            Path::Readdir => (2, "readdir".into()),
            Path::Readlink => (3, "readlink".into()),
            Path::Read => (4, "read".into()),
            Path::Fill => (5, "a page fill".into()),
            Path::Write => (6, "write".into()),
            Path::Fsync => (7, "fsync".into()),
            Path::Create => (8, "create".into()),
            Path::Link => (9, "link".into()),
            Path::Remove => (10, "remove".into()),
            Path::Free => (11, "an unlinked file's free".into()),
            Path::Rename => (12, "rename".into()),
            Path::Setattr => (13, "setattr".into()),
            Path::Put => (14, "a page write-back".into()),
            Path::Clone => (15, "a clone".into()),
        };
        if used > DEEPEST[slot].fetch_max(used, Ordering::Relaxed) {
            let line = format!(
                "zfs: {name} used {used} of {} bytes of its caller's stack\n",
                top - bottom
            );
            abyss_console_write(line.as_bytes());
        }
        result
    }
}

/// `f`, its stack use measured as `path`'s in a debug build.
pub(crate) fn measure<R>(path: Path, f: impl FnOnce() -> R) -> R {
    #[cfg(debug_assertions)]
    return marks::measure(path, f);
    #[cfg(not(debug_assertions))]
    {
        let _ = path;
        f()
    }
}
