// SPDX-License-Identifier: BSD-2-Clause
//! Building the loader and kernel images.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::arch::Arch;
use crate::cli::Args;
use crate::module;
use crate::util::{self, Result};

/// What to build.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    pub(crate) release: bool,
    /// Build the in-image test runners instead of the normal boot path.
    pub(crate) ktest: bool,
}

impl Options {
    pub(crate) fn from_args(args: &mut Args) -> Self {
        Self {
            release: args.take_flag("--release"),
            ktest: args.take_flag("--ktest"),
        }
    }

    fn profile_dir(self) -> &'static str {
        if self.release { "release" } else { "debug" }
    }

    /// Test and normal builds use separate target directories so they do
    /// not rebuild each other.
    fn target_dir(self) -> &'static str {
        if self.ktest { "target/ktest" } else { "target" }
    }
}

/// The built images for one architecture.
#[derive(Debug)]
pub(crate) struct Images {
    pub(crate) loader: PathBuf,
    pub(crate) kernel: PathBuf,
    /// The modules of the kernel's build, and its identity.
    pub(crate) modules: Vec<(&'static module::Module, PathBuf)>,
    pub(crate) build_id: String,
}

pub(crate) fn cmd(mut args: Args) -> Result<()> {
    let arches = Arch::from_args(&mut args)?;
    let opts = Options::from_args(&mut args);
    args.finish()?;
    for arch in arches {
        let images = all(arch, opts)?;
        println!("{arch}: {}", images.loader.display());
        println!("{arch}: {}", images.kernel.display());
    }
    Ok(())
}

/// Builds the loader and the kernel.
pub(crate) fn all(arch: Arch, opts: Options) -> Result<Images> {
    let loader = loader(arch, opts)?;
    let (kernel, build_id) = kernel(arch, opts)?;
    Ok(Images {
        loader,
        kernel,
        modules: module::for_arch(arch)
            .map(|m| (m, out_dir(arch, opts).join(format!("{}.ko", m.name))))
            .collect(),
        build_id,
    })
}

/// Where [`all`] leaves the kernel ELF (with full symbols, for debuggers) and the modules of
/// its build.
pub(crate) fn kernel_path(arch: Arch, opts: Options) -> PathBuf {
    out_dir(arch, opts).join("kernel")
}

fn out_dir(arch: Arch, opts: Options) -> PathBuf {
    profile_dir(arch.kernel_target(), opts).join("out")
}

fn profile_dir(target: &str, opts: Options) -> PathBuf {
    util::root()
        .join(opts.target_dir())
        .join(target)
        .join(opts.profile_dir())
}

pub(crate) fn loader(arch: Arch, opts: Options) -> Result<PathBuf> {
    let target = arch.uefi_target();
    let mut cargo = cargo(opts, target);
    cargo.args(["--package", "loader-efi"]);
    if opts.ktest {
        cargo.args(["--features", "ktest"]);
    }
    util::run(&mut cargo)?;
    let dir = profile_dir(target, opts);
    let efi = dir.join("loader-efi.efi");
    if arch == Arch::Riscv64 {
        let pie = std::fs::read(dir.join("loader-efi"))?;
        std::fs::write(&efi, crate::pe::from_pie(&pie)?)?;
    }
    Ok(efi)
}

/// Builds the kernel and its modules in one Cargo invocation, so that the crates they share are
/// compiled identically (docs/drivers/modules.md §6.1), links the modules, and writes the kernel's
/// export table.
fn kernel(arch: Arch, opts: Options) -> Result<(PathBuf, String)> {
    let target = arch.kernel_target();
    let mut cargo = cargo(opts, target);
    cargo.args(["--package", "kernel"]);
    for m in module::for_arch(arch) {
        cargo.args(["--package", m.package]);
    }
    if opts.ktest {
        cargo.args(["--features", "kernel/ktest"]);
    }
    cargo.arg("--message-format=json-render-diagnostics");
    let build_id = module::build_id(target, opts.profile_dir(), opts.ktest)?;
    cargo.env("ABYSS_BUILD_ID", &build_id);
    cargo.stderr(Stdio::inherit());
    let built = cargo.output()?;
    if !built.status.success() {
        return Err(format!("building the {arch} kernel failed ({})", built.status).into());
    }
    let libs = module::Libraries::from_messages(&String::from_utf8_lossy(&built.stdout), target);
    let linked = profile_dir(target, opts).join("kernel");
    let kernel = module::finish(arch, target, &linked, &libs, &out_dir(arch, opts))?;
    if !has_note(&std::fs::read(&kernel)?) {
        return Err(format!("the {arch} kernel lacks the note the loader knows it by").into());
    }
    Ok((kernel, build_id))
}

/// Whether kernel `file` has its note ([`bootproto::KernelNote`]) in a `PT_NOTE` segment, with
/// this tree's handoff version.
fn has_note(file: &[u8]) -> bool {
    let Ok(elf) = elf::Elf::parse(file) else {
        return false;
    };
    elf.segments()
        .filter_map(std::result::Result::ok)
        .filter(|s| s.kind == elf::SegmentKind::Note)
        .filter_map(|s| elf.notes(&s).ok())
        .flatten()
        .any(|n| {
            n.name == bootproto::KernelNote::NAME
                && n.kind == bootproto::KernelNote::KIND
                && n.desc == bootproto::VERSION.to_le_bytes()
        })
}

fn cargo(opts: Options, target: &str) -> Command {
    let mut cargo = util::cargo();
    cargo.args(["build", "--target", target]);
    cargo.args(["--target-dir", opts.target_dir()]);
    if opts.release {
        cargo.arg("--release");
    }
    cargo
}
