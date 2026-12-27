// SPDX-License-Identifier: BSD-2-Clause
//! The C of a module (docs/storage/zfs.md §6): compiled with clang as FreeBSD's kernel build compiles
//! it, position independent and on headers of our own, and checked to use no floating point or
//! vector register, which kernel code may not.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, thread};

use crate::arch::Arch;
use crate::util::{self, Result};

/// A module's C.
#[derive(Debug)]
pub(crate) struct CSources {
    /// Files listing sources, one a line, each with the directory their names start at.
    pub(crate) lists: &'static [(&'static str, &'static str)],
    /// Include directories, in order.
    pub(crate) includes: &'static [&'static str],
    /// A header every source is compiled after.
    pub(crate) force_include: &'static str,
    pub(crate) defines: &'static [&'static str],
    /// Flags for the sources whose listed name starts so.
    pub(crate) extra: &'static [(&'static str, &'static [&'static str])],
    /// Names the link keeps, with what they reach: what nothing in Rust refers to yet.
    pub(crate) keep: &'static [&'static str],
    /// Functions of these sources whose calls from other files go to `__wrap_` names, which the
    /// module defines and which reach the function as `__real_`.
    pub(crate) wrap: &'static [&'static str],
    /// Every directory whose contents the objects depend on.
    pub(crate) trees: &'static [&'static str],
}

/// OpenZFS's portable C (docs/storage/zfs.md §2), with the flags of FreeBSD 15.1's `sys/conf/kern.mk` and
/// `sys/modules/zfs/Makefile`.
pub(crate) const ZFS: CSources = CSources {
    lists: &[
        ("contrib/openzfs-abyss/files.txt", "contrib/openzfs/module"),
        ("contrib/openzfs-abyss/freebsd-files.txt", "contrib/freebsd"),
        ("contrib/openzfs-abyss/zlib-files.txt", "contrib/freebsd"),
        ("modules/zfs/c/files.txt", "modules/zfs/c"),
    ],
    includes: &[
        "contrib/openzfs-abyss/include/os/abyss",
        "contrib/openzfs/include",
        "contrib/openzfs/module/icp/include",
        "contrib/openzfs/include/os/freebsd/zfs",
        "contrib/freebsd/sys",
    ],
    force_include: "contrib/openzfs-abyss/include/os/abyss/force.h",
    defines: &[
        "__FreeBSD__=15",
        "__KERNEL__",
        "_KERNEL",
        "KLD_MODULE",
        "BUILDING_ZFS",
        "FREEBSD_NAMECACHE",
        "BITS_PER_LONG=64",
    ],
    extra: &[
        (
            "zstd/",
            &[
                "-U__BMI__",
                "-fno-tree-vectorize",
                "-Icontrib/openzfs/module/zstd/include",
            ],
        ),
        ("nvpair/nvpair.c", &["-DHAVE_RPC_TYPES"]),
        // Built as part of the C library, which they are.
        ("lib/libc/", &["-U_KERNEL"]),
        // The string buffer, as the C library builds it: it needs no more than that does.
        ("sys/kern/subr_sbuf.c", &["-U_KERNEL"]),
    ],
    wrap: &["ddt_unload", "spa_stats_destroy"],
    keep: &[
        "zfs_kmod_init",
        "zfs_kmod_fini",
        "zfsdev_ioctl_common",
        "__start_set_zfs_params",
        "__stop_set_zfs_params",
    ],
    trees: &["contrib", "modules/zfs/c"],
};

/// The porting layer's test (modules/ktest-spl), compiled as OpenZFS is, with what of the
/// porting layer's C it uses.
pub(crate) const SPL_TEST: CSources = CSources {
    lists: &[
        ("contrib/openzfs-abyss/freebsd-files.txt", "contrib/freebsd"),
        (
            "modules/ktest-spl/c/spl-files.txt",
            "contrib/openzfs/module",
        ),
        ("modules/ktest-spl/c/files.txt", "modules/ktest-spl/c"),
    ],
    wrap: &[],
    keep: &[],
    trees: &["contrib", "modules/ktest-spl/c"],
    ..ZFS
};

/// The compiler, `CLANG` or `clang`.
fn clang() -> String {
    std::env::var("CLANG").unwrap_or_else(|_| "clang".into())
}

/// What the compiler says of itself, for a build's identity (docs/drivers/modules.md §6.2).
pub(crate) fn compiler_identity() -> Result<String> {
    util::output(Command::new(clang()).arg("--version"))
}

fn arch_flags(arch: Arch) -> &'static [&'static str] {
    match arch {
        // As the Rust target: no red zone, no x87, MMX or SSE.
        Arch::X86_64 => &[
            "--target=x86_64-unknown-none-elf",
            "-mno-red-zone",
            "-mcmodel=small",
            "-mno-mmx",
            "-mno-sse",
            "-msoft-float",
            "-mno-aes",
            "-mno-avx",
        ],
        // As the Rust target: general registers only.
        Arch::Aarch64 => &[
            "--target=aarch64-unknown-none-elf",
            "-mgeneral-regs-only",
            "-ffixed-x18",
            "-mno-outline-atomics",
            "-mno-outline",
        ],
        // As the Rust target: no floating point.
        Arch::Riscv64 => &[
            "--target=riscv64-unknown-none-elf",
            "-march=rv64imac_zicsr_zifencei",
            "-mabi=lp64",
            "-mcmodel=medany",
            "-mno-relax",
        ],
    }
}

const FLAGS: &[&str] = &[
    "-std=gnu17",
    "-O2",
    "-ffreestanding",
    "-nostdinc",
    "-fwrapv",
    "-fno-strict-aliasing",
    "-fno-common",
    "-fno-omit-frame-pointer",
    "-mno-omit-leaf-frame-pointer",
    "-fPIE",
    "-fvisibility=hidden",
    "-fno-stack-protector",
    "-fno-asynchronous-unwind-tables",
    "-ffunction-sections",
    "-fdata-sections",
    "-w",
];

/// One source and its object.
#[derive(Debug)]
struct Unit {
    source: PathBuf,
    object: PathBuf,
    extra: &'static [&'static str],
}

fn units(sources: &CSources, out: &Path) -> Result<Vec<Unit>> {
    let root = util::root();
    let mut units = Vec::new();
    for &(list, base) in sources.lists {
        let text = fs::read_to_string(root.join(list)).map_err(|e| format!("{list}: {e}"))?;
        for name in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let extra = sources
                .extra
                .iter()
                .find(|(start, _)| name.starts_with(start))
                .map_or(&[][..], |&(_, flags)| flags);
            units.push(Unit {
                source: Path::new(base).join(name),
                object: out.join(name.replace('/', "_")).with_extension("o"),
                extra,
            });
        }
    }
    Ok(units)
}

/// The hash of everything the objects are made from.
fn stamp(sources: &CSources, flags: &[String]) -> Result<String> {
    let mut hash = crypto::sha256::Sha256::new();
    let mut add = |bytes: &[u8]| {
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    add(compiler_identity()?.as_bytes());
    for flag in flags {
        add(flag.as_bytes());
    }
    for (start, extra) in sources.extra {
        add(start.as_bytes());
        for flag in *extra {
            add(flag.as_bytes());
        }
    }
    let root = util::root();
    let mut files = Vec::new();
    for tree in sources.trees {
        util::walk(&root.join(tree), &mut files)?;
    }
    files.sort();
    for file in &files {
        add(file.to_string_lossy().as_bytes());
        add(&fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?);
    }
    Ok(hash.finish().iter().map(|b| format!("{b:02x}")).collect())
}

/// Compiles `sources` for `arch` into `out`, and returns the objects. A release build leaves
/// OpenZFS's assertions out, as FreeBSD's does.
pub(crate) fn compile(
    arch: Arch,
    release: bool,
    sources: &CSources,
    out: &Path,
) -> Result<Vec<PathBuf>> {
    let mut flags: Vec<String> = arch_flags(arch)
        .iter()
        .chain(FLAGS)
        .map(ToString::to_string)
        .collect();
    flags.extend(sources.defines.iter().map(|d| format!("-D{d}")));
    flags.push(format!(
        "-D__FreeBSD_version={}",
        abi::sysctl::identity::OSRELDATE
    ));
    if !release {
        flags.extend(["-DDEBUG".into(), "-DZFS_DEBUG".into()]);
    }
    flags.extend(sources.includes.iter().map(|i| format!("-I{i}")));
    flags.extend(["-include".into(), sources.force_include.into()]);

    let units = units(sources, out)?;
    let objects: Vec<PathBuf> = units.iter().map(|u| u.object.clone()).collect();
    let stamp = stamp(sources, &flags)?;
    let stamp_file = out.join("stamp");
    if fs::read_to_string(&stamp_file).is_ok_and(|s| s == stamp)
        && objects.iter().all(|o| o.is_file())
    {
        return Ok(objects);
    }
    match fs::remove_dir_all(out) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    fs::create_dir_all(out)?;

    let next = AtomicUsize::new(0);
    let failed: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let threads = thread::available_parallelism().map_or(4, usize::from);
    let clang = clang();
    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(unit) = units.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let output = Command::new(&clang)
                        .current_dir(util::root())
                        // Include directories of its own come before the common ones, and
                        // the other flags after, so that they can undo a common one.
                        .args(unit.extra.iter().filter(|f| f.starts_with("-I")))
                        .args(&flags)
                        .args(unit.extra.iter().filter(|f| !f.starts_with("-I")))
                        .arg("-c")
                        .arg(&unit.source)
                        .arg("-o")
                        .arg(&unit.object)
                        .output();
                    let error = match output {
                        Ok(o) if o.status.success() => continue,
                        Ok(o) => String::from_utf8_lossy(&o.stderr).into_owned(),
                        Err(e) => format!("{clang}: {e}"),
                    };
                    if let Ok(mut failed) = failed.lock() {
                        failed.push(format!("{}:\n{error}", unit.source.display()));
                    }
                }
            });
        }
    });
    let mut failed = failed.into_inner().map_err(|e| e.to_string())?;
    if !failed.is_empty() {
        failed.sort();
        let count = failed.len();
        failed.truncate(3);
        return Err(format!("{count} C files failed:\n{}", failed.join("\n")).into());
    }
    check_registers(arch, &objects)?;
    fs::write(stamp_file, stamp)?;
    Ok(objects)
}

/// Whether an instruction's operands name a floating point or vector register.
fn uses_vector(arch: Arch, operands: &str) -> bool {
    let mut words = operands.split(|c: char| !(c.is_ascii_alphanumeric() || c == '%'));
    match arch {
        Arch::X86_64 => words.any(|w| {
            ["%xmm", "%ymm", "%zmm", "%mm", "%st"]
                .iter()
                .any(|r| w.starts_with(r))
        }),
        Arch::Aarch64 => words.any(|w| {
            let mut chars = w.chars();
            matches!(chars.next(), Some('v' | 'q' | 'd' | 's' | 'h' | 'b'))
                && chars.clone().next().is_some()
                && chars.all(|c| c.is_ascii_digit())
        }),
        // The compiler cannot: the target has neither.
        Arch::Riscv64 => false,
    }
}

fn check_registers(arch: Arch, objects: &[PathBuf]) -> Result<()> {
    let objdump = std::env::var("OBJDUMP").unwrap_or_else(|_| "llvm-objdump".into());
    let text = util::output(
        Command::new(&objdump)
            .args(["-d", "--no-show-raw-insn", "--no-leading-addr"])
            .args(objects),
    )?;
    let mut function = "";
    for line in text.lines() {
        if let Some(name) = line.strip_suffix(">:") {
            function = name.trim_start_matches('<');
            continue;
        }
        // "\tmnemonic\toperands # comment", a branch target in angle brackets.
        let Some(operands) = line.trim_start().split_once('\t').map(|(_, rest)| rest) else {
            continue;
        };
        let operands = operands.split(['<', '#']).next().unwrap_or("");
        let operands = operands.split("//").next().unwrap_or("");
        if uses_vector(arch, operands) {
            return Err(format!(
                "{function} uses a floating point or vector register: {}",
                line.trim()
            )
            .into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Arch, uses_vector};

    #[test]
    fn vector_registers_are_seen_and_general_ones_are_not() {
        assert!(uses_vector(Arch::X86_64, "%xmm0, (%rax)"));
        assert!(uses_vector(Arch::X86_64, "%mm1, %mm2"));
        assert!(!uses_vector(Arch::X86_64, "0x8(%rsp), %rdi"));
        assert!(uses_vector(Arch::Aarch64, "q0, [sp]"));
        assert!(uses_vector(Arch::Aarch64, "v1.16b, v2.16b"));
        assert!(!uses_vector(Arch::Aarch64, "x0, x1, lsl #3"));
        assert!(!uses_vector(Arch::Aarch64, "w8, [sp, #0x1c]"));
        assert!(!uses_vector(Arch::Aarch64, "0xb4"));
    }
}
