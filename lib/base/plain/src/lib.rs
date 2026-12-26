// SPDX-License-Identifier: BSD-2-Clause
//! Records that are nothing but their bytes, and so may be copied to and
//! from user memory, or into a file, as they are.
//!
//! [`Plain`] marks them. Integers and arrays of `Plain` types are; structs
//! become it by being declared in [`plain!`], which checks at compile time that
//! every field is and that nothing lies between them. What padding C leaves
//! has to be a field: a hidden one would carry kernel memory out.
//!
//! ```
//! plain::plain! {
//!     #[repr(C)]
//!     #[derive(Clone, Copy)]
//!     pub struct Entry {
//!         pub kind: u16,
//!         pub _pad: u16,
//!         pub size: u32,
//!     }
//! }
//! let e = Entry { kind: 1, _pad: 0, size: 2 };
//! assert_eq!(plain::bytes_of(&e), [1, 0, 0, 0, 2, 0, 0, 0]);
//! ```
//!
//! Padding is refused:
//!
//! ```compile_fail,E0080
//! plain::plain! {
//!     #[repr(C)]
//!     #[derive(Clone, Copy)]
//!     pub struct Padded { pub a: u8, pub b: u32 }
//! }
//! ```
//!
//! So are fields for which some bytes are no value:
//!
//! ```compile_fail,E0277
//! plain::plain! {
//!     #[repr(C)]
//!     #[derive(Clone, Copy)]
//!     pub struct Flag { pub on: bool }
//! }
//! ```
//!
//! And fields that are not always there, which could be counted for padding:
//!
//! ```compile_fail,E0026
//! plain::plain! {
//!     #[repr(C)]
//!     #[derive(Clone, Copy)]
//!     pub struct Maybe { pub a: u8, #[cfg(any())] pub b: [u8; 3], pub c: u32 }
//! }
//! ```
//!
//! ```compile_fail,E0025
//! plain::plain! {
//!     #[repr(C)]
//!     #[derive(Clone, Copy)]
//!     pub struct Twice { pub a: u8, #[cfg(any())] pub a: [u8; 3], pub c: u32 }
//! }
//! ```
//!
//! Nor can another struct of the name take the promise:
//!
//! ```compile_fail,E0308
//! plain::plain! {
//!     #[cfg(any())]
//!     #[repr(C)]
//!     #[derive(Clone, Copy)]
//!     pub struct Other { pub a: u32 }
//! }
//! #[derive(Clone, Copy)]
//! pub struct Other { pub a: char }
//! ```
//!
//! A generic struct names what it is `Plain` with, and each is checked:
//!
//! ```compile_fail,E0080
//! plain::plain! {
//!     for [u32, u64]
//!     #[repr(C)]
//!     #[derive(Clone, Copy)]
//!     pub struct Tagged<T> { pub tag: u32, pub value: T }
//! }
//! ```

#![no_std]

/// Types whose every bit pattern is a value and which have no padding.
///
/// # Safety
///
/// Implement only for such types: every one of the `size_of` bytes of every
/// value is initialized (no padding, no `MaybeUninit`), and no bit pattern is
/// invalid (`bool`, enums, references). Use [`plain!`] rather than implementing it
/// by hand.
pub unsafe trait Plain: Copy {}

macro_rules! integers {
    ($($t:ty),*) => { $(
        // SAFETY: integers have neither padding nor invalid patterns.
        unsafe impl Plain for $t {}
    )* };
}
integers!(
    u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize
);

// SAFETY: an array of plain elements has no padding between them.
unsafe impl<T: Plain, const N: usize> Plain for [T; N] {}

/// `N` words of padding, zero by default.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Padding<const N: usize>(pub [u64; N]);

impl<const N: usize> Default for Padding<N> {
    fn default() -> Self {
        Self([0; N])
    }
}

// SAFETY: laid out as its one field (`repr(transparent)`), which is `Plain`.
unsafe impl<const N: usize> Plain for Padding<N> {}

/// Declares a struct, as written, that is [`Plain`]: every field's type must
/// be, and the struct must have no padding. It is `#[repr(C)]`, or its fields
/// are in no order one can rely on; `cargo xtask check` looks for it. A generic one, with one type
/// parameter, is `Plain` with the types listed before it (`for [A, B]`).
#[macro_export]
macro_rules! plain {
    (
        $(#[$m:meta])*
        $vis:vis struct $name:ident {
            $($(#[$fm:meta])* $fvis:vis $field:ident : $ty:ty),* $(,)?
        }
    ) => {
        $(#[$m])*
        $vis struct $name {
            $($(#[$fm])* $fvis $field: $ty),*
        }
        const _: () = {
            const fn plain<T: $crate::Plain>() {}
            $(plain::<$ty>();)*
            // These are the struct's fields, once each and of these types,
            // whatever a `cfg` left out.
            #[allow(dead_code, clippy::large_types_passed_by_value)]
            fn fields(v: $name) {
                let $name { $($field),* } = v;
                $(let _: $ty = $field;)*
            }
            assert!(
                ::core::mem::size_of::<$name>() == 0 $(+ ::core::mem::size_of::<$ty>())*,
                "a Plain struct must have no padding"
            );
        };
        // SAFETY: every field is `Plain`, and they fill the struct (checked
        // just above).
        unsafe impl $crate::Plain for $name {}
    };
    (
        $(#[$m:meta])*
        $vis:vis struct $name:ident($fvis:vis $ty:ty);
    ) => {
        $(#[$m])*
        $vis struct $name($fvis $ty);
        const _: () = {
            const fn plain<T: $crate::Plain>() {}
            plain::<$ty>();
            #[allow(dead_code, clippy::large_types_passed_by_value)]
            fn field(v: $name) {
                let $name(f) = v;
                let _: $ty = f;
            }
            assert!(
                ::core::mem::size_of::<$name>() == ::core::mem::size_of::<$ty>(),
                "a Plain struct must have no padding"
            );
        };
        // SAFETY: its one field is `Plain` and fills it (checked just above).
        unsafe impl $crate::Plain for $name {}
    };
    (
        for [$($with:ty),* $(,)?]
        $(#[$m:meta])*
        $vis:vis struct $name:ident<$p:ident> {
            $($(#[$fm:meta])* $fvis:vis $field:ident : $ty:ty),* $(,)?
        }
    ) => {
        $(#[$m])*
        $vis struct $name<$p> {
            $($(#[$fm])* $fvis $field: $ty),*
        }
        const _: () = {
            const fn plain<T: $crate::Plain>() {}
            const fn check<$p: $crate::Plain>() {
                $(plain::<$ty>();)*
                assert!(
                    ::core::mem::size_of::<$name<$p>>()
                        == 0 $(+ ::core::mem::size_of::<$ty>())*,
                    "a Plain struct must have no padding"
                );
            }
            #[allow(dead_code, clippy::large_types_passed_by_value)]
            fn fields<$p: $crate::Plain>(v: $name<$p>) {
                let $name { $($field),* } = v;
                $(let _: $ty = $field;)*
            }
            $(check::<$with>();)*
        };
        $(
            // SAFETY: every field is `Plain`, and they fill the struct
            // (checked just above).
            unsafe impl $crate::Plain for $name<$with> {}
        )*
    };
}

/// The bytes of `v`.
#[must_use]
pub fn bytes_of<T: Plain>(v: &T) -> &[u8] {
    // SAFETY: all the bytes of a `Plain` value are initialized; the slice borrows `v` for its lifetime.
    unsafe { core::slice::from_raw_parts(core::ptr::from_ref(v).cast::<u8>(), size_of::<T>()) }
}

/// The bytes of `v`, to fill in place.
pub fn bytes_of_mut<T: Plain>(v: &mut T) -> &mut [u8] {
    // SAFETY: as for `bytes_of`; any bytes written are a valid `T` (it is
    // `Plain`), and the slice borrows `v` mutably for its lifetime.
    unsafe { core::slice::from_raw_parts_mut(core::ptr::from_mut(v).cast::<u8>(), size_of::<T>()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    crate::plain! {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        struct Inner {
            a: u16,
            b: [u8; 2],
        }
    }

    crate::plain! {
        for [Inner, u32]
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        struct Outer<T> {
            head: u32,
            body: T,
        }
    }

    #[test]
    fn a_record_is_its_bytes_and_back() {
        let v = Outer {
            head: 0x0403_0201,
            body: Inner {
                a: 0x0605,
                b: [7, 8],
            },
        };
        assert_eq!(bytes_of(&v), [1, 2, 3, 4, 5, 6, 7, 8]);
        let mut w = Outer::<Inner>::default();
        bytes_of_mut(&mut w).copy_from_slice(bytes_of(&v));
        assert_eq!(v, w);
        assert_eq!(
            bytes_of(&Outer {
                head: 0,
                body: 1u32
            })
            .len(),
            8
        );
    }
}
