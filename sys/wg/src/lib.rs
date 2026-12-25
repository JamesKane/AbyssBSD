// SPDX-License-Identifier: BSD-2-Clause
//! `wg(4)`, WireGuard (docs/net/interfaces.md §3).
//!
//! The protocol knows no interface, socket or clock: [`noise`] has the
//! handshake and the keys it leaves, [`cookie`] what keeps a flood of
//! handshakes off. What time it is and random bytes come from the caller, as
//! an [`Env`]. The interface is in [`device`], a packet's way through it,
//! [`conf`], what is set of it, [`timers`], and [`mod@work`], what is done
//! on other threads.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod allowed;
pub mod conf;
pub mod cookie;
pub mod device;
pub mod noise;
pub mod timers;
pub mod work;

/// A key: public, secret, or shared.
pub type Key = [u8; 32];

/// Nanoseconds in a second.
pub const SECOND: u64 = 1_000_000_000;

/// The time and random bytes, for one call.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    /// Nanoseconds since boot.
    pub now: u64,
    /// The time of day: seconds since the epoch, and nanoseconds.
    pub real: (u64, u32),
    /// Fills a buffer with random bytes.
    pub random: &'a dyn Fn(&mut [u8]),
}

impl core::fmt::Debug for Env<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Env")
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

impl Env<'_> {
    fn bytes<const N: usize>(&self) -> [u8; N] {
        let mut b = [0; N];
        (self.random)(&mut b);
        b
    }

    /// Whether more than `after` nanoseconds went by since `then`; one that
    /// never was is long ago.
    fn is_past(&self, then: Option<u64>, after: u64) -> bool {
        then.is_none_or(|t| self.now > t.saturating_add(after))
    }
}

/// Bytes that are overwritten once they are done with, and never shown.
#[derive(Clone)]
struct Secret<const N: usize>([u8; N]);

impl<const N: usize> Drop for Secret<N> {
    fn drop(&mut self) {
        crypto::wipe(&mut self.0);
    }
}

impl<const N: usize> core::fmt::Debug for Secret<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Secret")
    }
}

#[cfg(test)]
mod device_tests;
#[cfg(test)]
mod tests;
