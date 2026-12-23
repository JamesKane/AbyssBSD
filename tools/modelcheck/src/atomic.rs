// SPDX-License-Identifier: BSD-2-Clause
//! `core::sync::atomic`, as far as it is needed, for code under
//! [`check`](crate::check).

use std::panic::Location;
use std::sync::atomic::AtomicU64 as Host;
pub use std::sync::atomic::Ordering;

use crate::exec;

/// `core::sync::atomic::fence`.
#[track_caller]
pub fn fence(order: Ordering) {
    assert!(
        order != Ordering::Relaxed,
        "there is no such thing as a relaxed fence"
    );
    exec::fence(order, Location::caller());
}

/// Where the value lives: the run and the location in it, 0 until first
/// used in the run. All-zero bytes are a location holding zero, as with the
/// real types.
#[derive(Debug)]
pub(crate) struct Cell {
    pub(crate) place: Host,
    pub(crate) initial: u64,
}

macro_rules! atomic {
    ($name:ident, $t:ty, $v:ident, $to:expr, $from:expr) => {
        #[derive(Debug)]
        pub struct $name(Cell);

        impl $name {
            const fn to($v: $t) -> u64 {
                $to
            }

            const fn from($v: u64) -> $t {
                $from
            }

            #[must_use]
            pub const fn new(value: $t) -> Self {
                Self(Cell {
                    place: Host::new(0),
                    initial: Self::to(value),
                })
            }

            #[track_caller]
            pub fn load(&self, order: Ordering) -> $t {
                assert!(
                    !matches!(order, Ordering::Release | Ordering::AcqRel),
                    "a load cannot release"
                );
                Self::from(exec::load(&self.0, order, Location::caller()))
            }

            #[track_caller]
            pub fn store(&self, value: $t, order: Ordering) {
                assert!(
                    !matches!(order, Ordering::Acquire | Ordering::AcqRel),
                    "a store cannot acquire"
                );
                exec::store(&self.0, Self::to(value), order, Location::caller());
            }

            #[track_caller]
            pub fn swap(&self, value: $t, order: Ordering) -> $t {
                self.modify(order, order, |_| Some(value))
                    .unwrap_or_else(|v| v)
            }

            #[track_caller]
            pub fn compare_exchange(
                &self,
                current: $t,
                new: $t,
                success: Ordering,
                failure: Ordering,
            ) -> Result<$t, $t> {
                self.modify(success, failure, |v| (v == current).then_some(new))
            }

            #[track_caller]
            fn modify(
                &self,
                success: Ordering,
                failure: Ordering,
                f: impl Fn($t) -> Option<$t>,
            ) -> Result<$t, $t> {
                exec::modify(&self.0, success, failure, Location::caller(), |v| {
                    f(Self::from(v)).map(Self::to)
                })
                .map(Self::from)
                .map_err(Self::from)
            }
        }
    };
}

atomic!(AtomicBool, bool, v, v as u64, v != 0);

macro_rules! integer {
    ($name:ident, $t:ty, $v:ident, $to:expr, $from:expr) => {
        atomic!($name, $t, $v, $to, $from);

        impl $name {
            #[track_caller]
            pub fn fetch_add(&self, n: $t, order: Ordering) -> $t {
                self.modify(order, order, |v| Some(v.wrapping_add(n)))
                    .unwrap_or_else(|v| v)
            }

            #[track_caller]
            pub fn fetch_sub(&self, n: $t, order: Ordering) -> $t {
                self.modify(order, order, |v| Some(v.wrapping_sub(n)))
                    .unwrap_or_else(|v| v)
            }

            #[track_caller]
            pub fn fetch_or(&self, n: $t, order: Ordering) -> $t {
                self.modify(order, order, |v| Some(v | n))
                    .unwrap_or_else(|v| v)
            }

            #[track_caller]
            pub fn fetch_and(&self, n: $t, order: Ordering) -> $t {
                self.modify(order, order, |v| Some(v & n))
                    .unwrap_or_else(|v| v)
            }
        }
    };
}

integer!(AtomicU64, u64, v, v, v);
integer!(AtomicUsize, usize, v, v as u64, from_u64(v));
integer!(AtomicI64, i64, v, v.cast_unsigned(), v.cast_signed());
integer!(
    AtomicI32,
    i32,
    v,
    v.cast_unsigned() as u64,
    low(v).cast_signed()
);

/// The host is a 64-bit one.
#[expect(clippy::cast_possible_truncation, reason = "it came from a usize")]
const fn from_u64(v: u64) -> usize {
    v as usize
}

/// Only 32-bit values are stored where this reads.
#[expect(clippy::cast_possible_truncation, reason = "it came from an i32")]
const fn low(v: u64) -> u32 {
    v as u32
}
