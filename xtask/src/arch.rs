// SPDX-License-Identifier: BSD-2-Clause
//! Target architectures and their per-arch facts.

use std::fmt;

use crate::cli::Args;
use crate::util::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arch {
    X86_64,
    Aarch64,
    Riscv64,
}

impl Arch {
    pub(crate) const ALL: [Self; 3] = [Self::X86_64, Self::Aarch64, Self::Riscv64];

    /// Those with everything a FreeBSD release has, to compare with and to
    /// install.
    const COMPLETE: [Self; 2] = [Self::X86_64, Self::Aarch64];

    pub(crate) fn parse(s: &str) -> Result<Self> {
        match s {
            "x86_64" | "amd64" => Ok(Self::X86_64),
            "aarch64" | "arm64" => Ok(Self::Aarch64),
            "riscv64" => Ok(Self::Riscv64),
            _ => Err(format!("unknown architecture `{s}` (x86_64, aarch64, riscv64)").into()),
        }
    }

    /// Reads `--arch`: one architecture, or every one for `all` (the default).
    pub(crate) fn from_args(args: &mut Args) -> Result<Vec<Self>> {
        match args.take_value("--arch")?.as_deref() {
            None | Some("all") => Ok(Self::ALL.to_vec()),
            Some(a) => Ok(vec![Self::parse(a)?]),
        }
    }

    /// [`Self::from_args`] for what riscv64 has no part in yet: images, packages
    /// and FreeBSD's own machines.
    pub(crate) fn complete_from_args(args: &mut Args) -> Result<Vec<Self>> {
        match args.take_value("--arch")?.as_deref() {
            None | Some("all") => Ok(Self::COMPLETE.to_vec()),
            Some(a) => {
                let arch = Self::parse(a)?;
                arch.complete()?;
                Ok(vec![arch])
            }
        }
    }

    /// An error for an architecture that is not one of [`Self::COMPLETE`].
    pub(crate) fn complete(self) -> Result<()> {
        if Self::COMPLETE.contains(&self) {
            Ok(())
        } else {
            Err(format!("not on {self} yet").into())
        }
    }

    /// Reads `--arch`, requiring exactly one (defaulting to the host's).
    pub(crate) fn one_from_args(args: &mut Args) -> Result<Self> {
        match args.take_value("--arch")? {
            Some(a) => Self::parse(&a),
            None if cfg!(target_arch = "aarch64") => Ok(Self::Aarch64),
            None => Ok(Self::X86_64),
        }
    }

    /// The loader's target. riscv64 has no UEFI one: `build` makes a UEFI
    /// application of the static PIE.
    pub(crate) const fn uefi_target(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64-unknown-uefi",
            Self::Aarch64 => "aarch64-unknown-uefi",
            Self::Riscv64 => self.kernel_target(),
        }
    }

    pub(crate) const fn kernel_target(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64-unknown-none",
            Self::Aarch64 => "aarch64-unknown-none-softfloat",
            Self::Riscv64 => "riscv64imac-unknown-none-elf",
        }
    }

    /// The removable-media boot path firmware looks for.
    pub(crate) const fn efi_boot_file(self) -> &'static str {
        match self {
            Self::X86_64 => "EFI/BOOT/BOOTX64.EFI",
            Self::Aarch64 => "EFI/BOOT/BOOTAA64.EFI",
            Self::Riscv64 => "EFI/BOOT/BOOTRISCV64.EFI",
        }
    }

    /// FreeBSD's name for the architecture (`uname -p`).
    pub(crate) const fn freebsd_name(self) -> &'static str {
        match self {
            Self::X86_64 => "amd64",
            Self::Aarch64 => "aarch64",
            Self::Riscv64 => "riscv64",
        }
    }

    pub(crate) const fn clang_target(self) -> &'static str {
        match self {
            Self::X86_64 => concat!("x86_64-unknown-freebsd", abi::freebsd_release!()),
            Self::Aarch64 => concat!("aarch64-unknown-freebsd", abi::freebsd_release!()),
            Self::Riscv64 => concat!("riscv64-unknown-freebsd", abi::freebsd_release!()),
        }
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::Riscv64 => "riscv64",
        })
    }
}
