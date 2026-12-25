// SPDX-License-Identifier: BSD-2-Clause
//! What a loadable module and the kernel share (docs/drivers/modules.md §5.3): the declaration a module's
//! entry point returns, the identity of a build, and [`module!`], which a module's shim crate
//! (`modules/<name>`) expands.

#![no_std]

use abi::errno::Errno;
use bus::DriverDecl;
use sched::Sleepable;

pub mod pnp;

/// The identity of a kernel build (docs/drivers/modules.md §6.2). A module loads only into the kernel of
/// its own build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildId(pub [u8; 32]);

impl BuildId {
    /// This build's, which `cargo xtask` puts in `ABYSS_BUILD_ID`. All zeros in a build without
    /// it (a check, or a host test), which no module loads into.
    pub const THIS: Self = match option_env!("ABYSS_BUILD_ID") {
        Some(hex) => Self::from_hex(hex),
        None => Self([0; 32]),
    };

    /// The identity in `hex`, 64 lower-case hexadecimal digits.
    const fn from_hex(hex: &str) -> Self {
        const fn digit(c: u8) -> u8 {
            match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => panic!("ABYSS_BUILD_ID is not hexadecimal"),
            }
        }
        let b = hex.as_bytes();
        assert!(b.len() == 64, "ABYSS_BUILD_ID is not 64 digits");
        let mut id = [0; 32];
        let mut i = 0;
        while i < 32 {
            id[i] = digit(b[2 * i]) << 4 | digit(b[2 * i + 1]);
            i += 1;
        }
        Self(id)
    }
}

/// What a module's entry point returns. `build` is first, at a place every build agrees on, so
/// that the kernel can compare it before it reads anything else.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ModuleDecl {
    /// The build the module is of.
    pub build: BuildId,
    /// FreeBSD's name for the module.
    pub name: &'static str,
    /// `MODULE_VERSION`.
    pub version: i32,
    /// The drivers it offers to the device manager.
    pub drivers: &'static [DriverDecl],
    /// `MODULE_DEPEND` names.
    pub depends: &'static [&'static str],
    /// What a module that is more than its drivers does when it is loaded (docs/drivers/modules.md
    /// §5.4). An error unloads it again, after `unload`.
    pub load: Option<Handler>,
    /// What it does before anything of it is taken away: an error refuses the unload, and after
    /// success its state is gone and it is not asked again. It must cope with a `load` that
    /// failed part way. A module with drivers has none.
    pub unload: Option<Handler>,
}

/// A module's load or unload handler.
pub type Handler = fn(&Sleepable) -> Result<(), Errno>;

/// The body of a module's shim crate: its declaration, its entry point (`abyss_module_entry`), and
/// a global allocator that forwards to the kernel's (`abyss_module_alloc`, which the kernel
/// exports). Panics go to the kernel's handler, an import like any other.
#[macro_export]
macro_rules! module {
    (
        name: $name:literal,
        version: $version:literal,
        drivers: [$($driver:expr),* $(,)?]
        $(, depends: [$($depends:literal),+ $(,)?])?
        $(, load: $load:path)?
        $(, unload: $unload:path)?
        $(,)?
    ) => {
        #[cfg(target_os = "none")]
        const _: () = {
            $crate::pnp_records!($name, $version, [$($driver),*]);

            static DRIVERS: [::bus::DriverDecl; <[&str]>::len(&[$(stringify!($driver)),*])] =
                [$($driver),*];
            static DECL: $crate::ModuleDecl = $crate::ModuleDecl {
                build: $crate::BuildId::THIS,
                name: $name,
                version: $version,
                drivers: &DRIVERS,
                depends: &[$($($depends),+)?],
                load: $crate::handler!($($load)?),
                unload: $crate::handler!($($unload)?),
            };

            #[unsafe(no_mangle)]
            fn abyss_module_entry() -> &'static $crate::ModuleDecl {
                &DECL
            }

            /// Stands for the symbol rustc's allocator shim defines in what it links itself;
            /// `cargo xtask`, which links modules, points that symbol here.
            #[unsafe(no_mangle)]
            fn abyss_module_shim_marker() {}

            // SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs),
            // and both sides are of one build.
            unsafe extern "Rust" {
                fn abyss_module_alloc(layout: ::core::alloc::Layout) -> *mut u8;
                fn abyss_module_dealloc(p: *mut u8, layout: ::core::alloc::Layout);
            }

            struct Forward;

            // SAFETY: forwards to the kernel heap, which upholds `GlobalAlloc`.
            unsafe impl ::core::alloc::GlobalAlloc for Forward {
                unsafe fn alloc(&self, layout: ::core::alloc::Layout) -> *mut u8 {
                    // SAFETY: the caller's contract is `GlobalAlloc::alloc`'s.
                    unsafe { abyss_module_alloc(layout) }
                }
                unsafe fn dealloc(&self, p: *mut u8, layout: ::core::alloc::Layout) {
                    // SAFETY: the caller's contract is `GlobalAlloc::dealloc`'s.
                    unsafe { abyss_module_dealloc(p, layout) }
                }
            }

            #[global_allocator]
            static FORWARD: Forward = Forward;
        };
    };
}

/// An optional handler of [`module!`].
#[macro_export]
#[doc(hidden)]
macro_rules! handler {
    () => {
        None
    };
    ($path:path) => {
        Some($path)
    };
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::BuildId;

    #[test]
    fn a_build_id_reads_its_digits() {
        let hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let id = BuildId::from_hex(hex);
        assert_eq!(id.0[0], 0);
        assert!(id.0.windows(2).all(|w| w[1] == w[0] + 1));
    }
}
