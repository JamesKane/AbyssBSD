// SPDX-License-Identifier: BSD-2-Clause
//! Fingerprints of operating systems (`/etc/pf.os`): what a system's first
//! TCP segment looks like, and the systems that send such a one.
//!
//! Behavior reference: sys/netpfil/pf/pf_osfp.c, sys/netpfil/pf/pf.h.

use alloc::vec::Vec;

use abi::errno::Errno;

/// `struct pf_osfp_ioctl`, and `struct pf_osfp_entry` at its start: a list
/// pointer, the packed name, flags, and three names of 32 bytes.
pub(crate) const REQUEST: usize = 136;
const ENTRY: usize = 112;
const OS: core::ops::Range<usize> = 8..12;
const NAMES: usize = 16;
const NAME: usize = 32;

/// What a SYN is compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    options: u64,
    window: u16,
    size: u16,
    mss: u16,
    flags: u16,
    option_count: u8,
    window_scale: u8,
    ttl: u8,
}

/// A look, and the entries of the systems that have it, as they came: the
/// last first.
#[derive(Debug)]
struct Fingerprint {
    look: Look,
    systems: Vec<[u8; ENTRY]>,
}

/// The list, in the order it was filled.
#[derive(Debug, Default)]
pub(crate) struct Fingerprints(Vec<Fingerprint>);

fn half(b: &[u8; REQUEST], at: usize) -> u16 {
    u16::from_ne_bytes([b[at], b[at + 1]])
}

impl Fingerprints {
    pub(crate) const fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// `pf_osfp_add`.
    ///
    /// # Errors
    ///
    /// `EEXIST` if this system has this look already.
    pub(crate) fn add(&mut self, b: &[u8; REQUEST]) -> Result<(), Errno> {
        let mut options = [0; 8];
        options.copy_from_slice(&b[112..120]);
        let look = Look {
            options: u64::from_ne_bytes(options),
            window: half(b, 120),
            size: half(b, 122),
            mss: half(b, 124),
            flags: half(b, 126),
            option_count: b[128],
            window_scale: b[129],
            ttl: b[130],
        };
        let mut entry = [0; ENTRY];
        entry.copy_from_slice(&b[..ENTRY]);
        // Nothing of the caller's pointer is kept.
        entry[..OS.start].fill(0);
        for n in 0..3 {
            entry[NAMES + (n + 1) * NAME - 1] = 0;
        }
        let same = |e: &[u8; ENTRY]| e[OS] == entry[OS] && e[NAMES..] == entry[NAMES..];
        match self.0.iter_mut().find(|f| f.look == look) {
            Some(f) if f.systems.iter().any(same) => Err(Errno::EEXIST),
            Some(f) => {
                f.systems.push(entry);
                Ok(())
            }
            None => {
                self.0.push(Fingerprint {
                    look,
                    systems: alloc::vec![entry],
                });
                Ok(())
            }
        }
    }

    /// `pf_osfp_get`: number `fp_getnum` of all, in `b`'s place. As there,
    /// the TCP options are not told.
    ///
    /// # Errors
    ///
    /// `EBUSY` past the last.
    pub(crate) fn get(&self, b: &mut [u8; REQUEST]) -> Result<(), Errno> {
        let number = [b[132], b[133], b[134], b[135]];
        let (look, entry) = usize::try_from(i32::from_ne_bytes(number))
            .ok()
            .and_then(|n| {
                self.0
                    .iter()
                    .flat_map(|f| f.systems.iter().rev().map(|e| (&f.look, e)))
                    .nth(n)
            })
            .ok_or(Errno::EBUSY)?;
        b.fill(0);
        b[..ENTRY].copy_from_slice(entry);
        for (at, v) in [
            (120, look.window),
            (122, look.size),
            (124, look.mss),
            (126, look.flags),
        ] {
            b[at..at + 2].copy_from_slice(&v.to_ne_bytes());
        }
        b[129] = look.window_scale;
        b[130] = look.ttl;
        b[132..136].copy_from_slice(&number);
        Ok(())
    }
}
