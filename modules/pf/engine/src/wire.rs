// SPDX-License-Identifier: BSD-2-Clause
//! Netlink attributes as `pf`'s requests nest them, read with the checks of
//! FreeBSD's parsers: a number has its exact size, a name its end.
//!
//! Behavior reference: sys/netlink/netlink_message_parser.c.

use alloc::vec::Vec;

use abi::errno::Errno;
use net::netlink::Msg;

/// The attributes in `b`, in order: type, without the two flag bits, and
/// data. What is after a length that cannot be is not looked at.
pub(crate) fn attributes(mut b: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    core::iter::from_fn(move || {
        let (head, _) = b.split_first_chunk::<4>()?;
        let len = usize::from(u16::from_ne_bytes([head[0], head[1]]));
        let ty = u16::from_ne_bytes([head[2], head[3]]) & 0x3fff;
        let data = b.get(4..len)?;
        b = b.get(len.next_multiple_of(4)..).unwrap_or(&[]);
        Some((ty, data))
    })
}

/// A value of a fixed size.
pub(crate) trait Value: Sized {
    /// # Errors
    ///
    /// `EINVAL` for another size.
    fn read(b: &[u8]) -> Result<Self, Errno>;
    fn write(&self, m: &mut Msg, ty: u16);
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl Value for $t {
            fn read(b: &[u8]) -> Result<Self, Errno> {
                Ok(Self::from_ne_bytes(b.try_into().map_err(|_| Errno::EINVAL)?))
            }
            fn write(&self, m: &mut Msg, ty: u16) {
                m.attr(ty, &self.to_ne_bytes());
            }
        }
    )*};
}
numbers!(u8, u16, u32);

impl<const N: usize> Value for [u8; N] {
    fn read(b: &[u8]) -> Result<Self, Errno> {
        b.try_into().map_err(|_| Errno::EINVAL)
    }
    fn write(&self, m: &mut Msg, ty: u16) {
        m.attr(ty, self);
    }
}

/// A name that takes fewer than `N` bytes (`nlattr_get_chara`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Name<const N: usize>(Vec<u8>);

impl<const N: usize> Name<N> {
    /// # Errors
    ///
    /// `EINVAL` for one too long.
    pub(crate) fn new(name: &[u8]) -> Result<Self, Errno> {
        if name.len() >= N {
            return Err(Errno::EINVAL);
        }
        Ok(Self(name.to_vec()))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<const N: usize> Value for Name<N> {
    fn read(b: &[u8]) -> Result<Self, Errno> {
        let len = b.iter().position(|&c| c == 0).ok_or(Errno::EINVAL)?;
        Self::new(&b[..len])
    }
    fn write(&self, m: &mut Msg, ty: u16) {
        m.string(ty, &self.0);
    }
}
