// SPDX-License-Identifier: BSD-2-Clause
//! A program's memory as the kernel reaches it: the copies and the single
//! words that the kernel's `uaccess` is made of (docs/kernel/isa-seam.md §5,
//! contract 4).
//!
//! Each `arch/<isa>` crate implements [`UserMemory`] on a type without data,
//! `user::Memory`, and the kernel calls it by that name. Nothing here has a
//! default that could be wrong for a new architecture: it has to answer.
//!
//! Behavior reference: `copyin`, `copyout` (sys/<isa>/<isa>/copyinout.S,
//! amd64's support.S), `fueword`, `suword`, `casueword` (support.S).

/// A user access that faulted and could not be resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault;

/// The only accesses the kernel makes to user memory. Each may sleep: a page
/// that is not there is first the VM's to bring in. One that cannot be had
/// is a [`Fault`], and so is any other trap the access takes (alignment,
/// where the instruction needs it).
///
/// "In the user half" means that [`Self::address`] of the range's start, and
/// the start's plus its length, are at most `mmu::Paging::user_end()`. The
/// caller checks it: not every architecture's instructions here run with the
/// program's rights.
pub trait UserMemory {
    /// Whether a copy of no bytes still fails if its address is outside the
    /// user half (amd64's `copyin`; the others return first).
    const CHECKS_EMPTY: bool;

    /// The address the CPU uses for a program's `addr`: without the marks a
    /// program may keep in bits the CPU can be told to ignore (arm64's top
    /// byte), or `addr` itself. Whether it ignores them is the address
    /// space's (`mmu::Paging::activate`): where it does not, the access
    /// faults.
    fn address(addr: u64) -> u64;

    /// The FreeBSD version from which on a program linked for it has such
    /// marks ignored (arm64's `TBI_VERSION`); `None` where none has.
    const MARKS_SINCE: Option<i32>;

    /// Copies `len` bytes from user address `src` to `dst`.
    ///
    /// # Safety
    ///
    /// `dst` must be valid for writes of `len` bytes, and
    /// `[src, src + len)` must be in the user half.
    unsafe fn copy_in(dst: *mut u8, src: u64, len: usize) -> Result<(), Fault>;

    /// Copies `len` bytes from `src` to user address `dst`.
    ///
    /// # Safety
    ///
    /// `src` must be valid for reads of `len` bytes, and
    /// `[dst, dst + len)` must be in the user half.
    unsafe fn copy_out(dst: u64, src: *const u8, len: usize) -> Result<(), Fault>;

    /// Reads the 32-bit word at user address `addr`: in one access, if it is
    /// aligned. No ordering.
    ///
    /// # Safety
    ///
    /// `[addr, addr + 4)` must be in the user half.
    unsafe fn load_u32(addr: u64) -> Result<u32, Fault>;

    /// [`Self::load_u32`] for a 64-bit word.
    ///
    /// # Safety
    ///
    /// `[addr, addr + 8)` must be in the user half.
    unsafe fn load_u64(addr: u64) -> Result<u64, Fault>;

    /// Writes the 32-bit word at user address `addr`: in one access, if it
    /// is aligned. No ordering.
    ///
    /// # Safety
    ///
    /// `[addr, addr + 4)` must be in the user half.
    unsafe fn store_u32(addr: u64, v: u32) -> Result<(), Fault>;

    /// Replaces the 32-bit word at user address `addr` with `new` if it
    /// holds `old`, atomically; acquire and release if it did. Returns what
    /// it held: `old` exactly when the swap happened, so a store that failed
    /// for another reason (a lost reservation) is tried again here.
    ///
    /// # Safety
    ///
    /// `[addr, addr + 4)` must be in the user half.
    unsafe fn cas_u32(addr: u64, old: u32, new: u32) -> Result<u32, Fault>;

    /// [`Self::cas_u32`] for a 64-bit word.
    ///
    /// # Safety
    ///
    /// `[addr, addr + 8)` must be in the user half.
    unsafe fn cas_u64(addr: u64, old: u64, new: u64) -> Result<u64, Fault>;
}
