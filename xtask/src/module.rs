// SPDX-License-Identifier: BSD-2-Clause
//! Loadable modules (docs/drivers/modules.md §5 and §6, docs/drivers/modules.md §4).
//!
//! A module is linked here, from the libraries Cargo built for the kernel's own invocation, into
//! a shared object that leaves every kernel function and static it uses undefined. Each of those
//! imports is then found in the kernel, by name or through a witness, and the kernel image gets
//! the table of them. An import the kernel lacks fails the build.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use elf::{Elf, FileType, SegmentKind};

use crate::arch::Arch;
use crate::cmod::{self, CSources};
use crate::util::{self, Result};

/// A loadable module.
#[derive(Debug)]
pub(crate) struct Module {
    /// FreeBSD's name for it: the file is `<name>.ko`.
    pub(crate) name: &'static str,
    /// The package of its shim (`modules/<name>`).
    pub(crate) package: &'static str,
    /// The crates that are the module's own, linked into it: the shim and the driver.
    own: &'static [&'static str],
    arches: &'static [Arch],
    /// A module only the tests load (docs/drivers/modules.md §9): on the boot tests' memory disk, and
    /// on no installed system.
    pub(crate) test: bool,
    /// Its C, if it has any (docs/storage/zfs.md §6).
    c: Option<&'static CSources>,
}

/// Every module, with the architectures whose kernels it is built for.
pub(crate) const MODULES: &[Module] = &[
    Module {
        name: "amdgpu",
        package: "module-amdgpu",
        own: &[
            "module_amdgpu",
            "drmn_amd",
            "amdgpu",
            "amd_kms",
            "displayport",
        ],
        arches: &[Arch::X86_64, Arch::Aarch64],
        test: false,
        c: None,
    },
    Module {
        name: "nvgpu",
        package: "module-nvgpu",
        own: &["module_nvgpu", "drmn_nvidia", "nvgpu"],
        arches: &[Arch::X86_64, Arch::Aarch64],
        test: false,
        c: None,
    },
    Module {
        name: "i915kms",
        package: "module-i915kms",
        own: &[
            "module_i915kms",
            "drmn_intel",
            "i915",
            "displayport",
            "range_alloc",
        ],
        arches: &[Arch::X86_64],
        test: false,
        c: None,
    },
    Module {
        name: "linlondp",
        package: "module-linlondp",
        own: &[
            "module_linlondp",
            "linlondp",
            "sky1_dp",
            "sky1_dp_tx",
            "displayport",
            "sky1_usbdp_phy",
        ],
        arches: &[Arch::Aarch64],
        test: false,
        c: None,
    },
    Module {
        name: "msm",
        package: "module-msm",
        own: &[
            "module_msm",
            "adreno_driver",
            "adreno",
            "qcom_cmddb",
            "qcom_dpu",
            "qcom_iris",
            "displayport",
        ],
        arches: &[Arch::Aarch64],
        test: false,
        c: None,
    },
    Module {
        name: "panthor",
        package: "module-panthor",
        own: &["module_panthor", "panthor_driver", "panthor"],
        arches: &[Arch::Aarch64],
        test: false,
        c: None,
    },
    // On installed systems since a ZFS root boots (Z4, docs/storage/zfs.md) and the installer offers the ZFS
    // layout (docs/system/installer.md I.4e3); loaded only where `loader.conf` says `zfs_load`.
    Module {
        name: "zfs",
        package: "module-zfs",
        own: &["module_zfs", "zfs_spl", "arch_setjmp"],
        arches: &Arch::ALL,
        test: false,
        c: Some(&cmod::ZFS),
    },
    // The packet filter, loaded where `rc.conf` says `pf_enable` (docs/net/pf.md).
    Module {
        name: "pf",
        package: "module-pf",
        own: &["module_pf", "pf_engine"],
        arches: &Arch::ALL,
        test: false,
        c: None,
    },
    Module {
        name: "pflog",
        package: "module-pflog",
        own: &["module_pflog"],
        arches: &Arch::ALL,
        test: false,
        c: None,
    },
    // Accept filters, loaded by `kldload` or `loader.conf` (docs/net/networking.md §14).
    Module {
        name: "accf_data",
        package: "module-accf-data",
        own: &["module_accf_data"],
        arches: &Arch::ALL,
        test: false,
        c: None,
    },
    Module {
        name: "accf_dns",
        package: "module-accf-dns",
        own: &["module_accf_dns"],
        arches: &Arch::ALL,
        test: false,
        c: None,
    },
    Module {
        name: "accf_http",
        package: "module-accf-http",
        own: &["module_accf_http"],
        arches: &Arch::ALL,
        test: false,
        c: None,
    },
    Module {
        name: "accf_tls",
        package: "module-accf-tls",
        own: &["module_accf_tls"],
        arches: &Arch::ALL,
        test: false,
        c: None,
    },
    // File systems in user space, loaded by `kldload` or `rc.conf`'s `kld_list` (docs/storage/fusefs.md).
    Module {
        name: "fusefs",
        package: "module-fusefs",
        own: &["module_fusefs", "fusefs_engine"],
        arches: &Arch::ALL,
        test: false,
        c: None,
    },
    // A file system in a module (docs/storage/vfs.md §16).
    Module {
        name: "ktest_fs",
        package: "module-ktest-fs",
        own: &["module_ktest_fs"],
        arches: &Arch::ALL,
        test: true,
        c: None,
    },
    // zfs.ko's porting layer and a test of it (docs/storage/zfs.md §4).
    Module {
        name: "ktest_spl",
        package: "module-ktest-spl",
        own: &["module_ktest_spl", "zfs_spl"],
        arches: &Arch::ALL,
        test: true,
        c: Some(&cmod::SPL_TEST),
    },
    Module {
        name: TEST_MODULE,
        package: "module-ktest-edu",
        own: &["module_ktest_edu", "edu"],
        arches: &Arch::ALL,
        test: true,
        c: None,
    },
    Module {
        name: "ktest_nodep",
        package: "module-ktest-nodep",
        own: &["module_ktest_nodep", "edu"],
        arches: &Arch::ALL,
        test: true,
        c: None,
    },
];

/// The test driver's module, from which the damaged ones are made ([`damaged`]).
pub(crate) const TEST_MODULE: &str = "ktest_edu";

/// Copies of the test module `bytes`, of build `build`, each broken in one way the kernel must
/// refuse (docs/drivers/modules.md §9).
pub(crate) fn damaged(bytes: &[u8], build: &str) -> Result<Vec<(&'static str, Vec<u8>)>> {
    let image = Elf::parse(bytes)?;
    let mut out = Vec::new();

    // Another build's: its identity, wherever it sits, has one bit the other way.
    let id: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&build[2 * i..2 * i + 2], 16).map_err(|e| e.to_string()))
        .collect::<std::result::Result<_, _>>()?;
    let mut copy = bytes.to_vec();
    let mut found = 0;
    for at in 0..=copy.len() - id.len() {
        if copy[at..at + id.len()] == id[..] {
            copy[at] ^= 1;
            found += 1;
        }
    }
    if found == 0 {
        return Err("the test module does not hold its build identity".into());
    }
    out.push(("ktest_otherbuild", copy));

    // A relocation that would write into the text.
    let rela = image
        .dynamic()?
        .and_then(|d| d.rela)
        .ok_or("the test module has no relocations")?;
    let at = usize::try_from(image.vaddr_to_offset(rela, 24)?)?;
    let mut copy = bytes.to_vec();
    copy[at..at + 8].copy_from_slice(&image.entry.to_le_bytes());
    out.push(("ktest_badreloc", copy));

    // An import no kernel has: a letter of its name changed.
    let mut copy = bytes.to_vec();
    let symbols = image.dynamic_symbols()?;
    let name = image
        .relocations()?
        .iter()
        .chain(image.plt_relocations()?.iter())
        .find_map(|r| match r {
            elf::Relocation::Symbolic { symbol, .. } => symbols
                .get(symbol)
                .ok()
                .filter(|s| !s.defined)
                .map(|s| s.name),
            _ => None,
        })
        .ok_or("the test module imports nothing")?;
    let at = bytes
        .windows(name.len() + 1)
        .position(|w| w[..name.len()] == *name && w[name.len()] == 0)
        .ok_or("the test module's import has no name")?;
    copy[at + name.len() - 1] ^= 1;
    out.push(("ktest_noimport", copy));

    // PT_GNU_RELRO that does not start on a page.
    let (phoff, phnum) = image.program_headers();
    let mut copy = bytes.to_vec();
    let relro = (0..phnum)
        .map(|i| usize::try_from(phoff).unwrap_or(0) + 56 * i)
        .find(|&p| bytes.get(p..p + 4) == Some(&0x6474_e552_u32.to_le_bytes()))
        .ok_or("the test module has no PT_GNU_RELRO")?;
    let vaddr = u64::from_le_bytes(bytes[relro + 16..relro + 24].try_into()?);
    copy[relro + 16..relro + 24].copy_from_slice(&(vaddr + 8).to_le_bytes());
    out.push(("ktest_relro", copy));
    Ok(out)
}

/// Crates with no state of their own (which `check_state` holds them to), of which a module links
/// its own copy.
const PURE: &[&str] = &[
    "abi",
    "addr",
    // The kernel's `memcpy` and the rest, which a module would otherwise take from the
    // toolchain, whose copies run every copy as three string instructions.
    "arch_aarch64_mem",
    "arch_x86_64_mem",
    "crypto",
    "drm_fourcc",
    "edid",
    "intmap",
    "kms_check",
    "nv",
    "regs",
];
/// The toolchain's libraries, likewise.
const TOOLCHAIN: &[&str] = &["core", "alloc", "compiler_builtins"];
/// The entry point, the one symbol a module exports.
const ENTRY: &str = "abyss_module_entry";
/// The shim's stand-in for the marker of rustc's allocator shim (`module::module!`).
const MARKER_STAND_IN: &str = "abyss_module_shim_marker";
const MARKER: &str = "__rust_no_alloc_shim_is_unstable";
/// The ends of a module's section of records (`module::pnp`).
const SET_START: &str = "__start_set_modmetadata_set";
const SET_STOP: &str = "__stop_set_modmetadata_set";
/// The kernel's section of `export::keep!` tables.
const KEEP: &str = "abyss_keep";
/// The kernel's section for the export table (kernel/src/exports.rs).
const EXPORTS: &str = ".abyss_exports";

/// The modules `arch`'s kernel has.
pub(crate) fn for_arch(arch: Arch) -> impl Iterator<Item = &'static Module> {
    MODULES.iter().filter(move |m| m.arches.contains(&arch))
}

/// The libraries one `cargo build` reported, by crate name.
#[derive(Debug, Default)]
pub(crate) struct Libraries(BTreeMap<String, PathBuf>);

impl Libraries {
    /// Reads the `compiler-artifact` messages in `json` for the libraries built for `target`.
    pub(crate) fn from_messages(json: &str, target: &str) -> Self {
        let mut libs = BTreeMap::new();
        for line in json.lines() {
            if !line.contains("\"reason\":\"compiler-artifact\"") {
                continue;
            }
            let Some(files) = line
                .split_once("\"filenames\":[")
                .and_then(|(_, rest)| rest.split_once(']').map(|(files, _)| files.split(',')))
            else {
                continue;
            };
            for file in files.map(|f| f.trim_matches('"')) {
                let path = Path::new(file);
                if !file.contains(target) || path.extension().is_none_or(|e| e != "rlib") {
                    continue;
                }
                // lib<crate>-<hash>.rlib, or lib<crate>.rlib for a package asked for: a crate's
                // name has no hyphen.
                if let Some(stem) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.strip_prefix("lib"))
                {
                    let name = stem.split_once('-').map_or(stem, |(name, _)| name);
                    libs.insert(name.to_string(), path.to_path_buf());
                }
            }
        }
        Self(libs)
    }
}

/// The identity of a build (docs/drivers/modules.md §6.2), as `ABYSS_BUILD_ID` passes it: the compiler,
/// the target, the profile, the flags, and the workspace's sources.
pub(crate) fn build_id(target: &str, profile: &str, ktest: bool) -> Result<String> {
    let mut hash = crypto::sha256::Sha256::new();
    let mut add = |bytes: &[u8]| {
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    add(util::output(Command::new("rustc").arg("-vV").current_dir(util::root()))?.as_bytes());
    add(cmod::compiler_identity()?.as_bytes());
    add(target.as_bytes());
    add(profile.as_bytes());
    add(&[u8::from(ktest)]);
    let mut vars: Vec<(String, String)> = std::env::vars()
        .filter(|(name, _)| name.ends_with("RUSTFLAGS") || name.starts_with("CARGO_PROFILE_"))
        .collect();
    vars.sort();
    for (name, value) in &vars {
        add(name.as_bytes());
        add(value.as_bytes());
    }
    let root = util::root();
    let mut files = Vec::new();
    for top in [
        "arch", "boot", "contrib", "drivers", "kernel", "lib", "modules", "platform", "sys",
    ] {
        util::walk(&root.join(top), &mut files)?;
    }
    for top in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
    ] {
        files.push(root.join(top));
    }
    files.sort();
    for file in &files {
        let name = file.strip_prefix(&root).unwrap_or(file);
        add(name.to_string_lossy().as_bytes());
        add(&fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?);
    }
    Ok(hash.finish().iter().map(|b| format!("{b:02x}")).collect())
}

/// Links `arch`'s modules into `out`, and writes the kernel image `out/kernel`: `linked`, the
/// kernel as Cargo left it, with the table of what the modules import and without the relocations
/// that were kept to make it.
pub(crate) fn finish(
    arch: Arch,
    target: &str,
    linked: &Path,
    libs: &Libraries,
    out: &Path,
) -> Result<PathBuf> {
    // A build that fails leaves no kernel and no module behind, old or new.
    let remove = || -> Result<()> {
        for name in MODULES
            .iter()
            .map(|m| format!("{}.ko", m.name))
            .chain(["kernel".into(), HINTS.into()])
        {
            match fs::remove_file(out.join(&name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    };
    fs::create_dir_all(out)?;
    remove()?;
    let finished = link_and_export(arch, target, linked, libs, out);
    if finished.is_err() {
        remove()?;
    }
    finished
}

fn link_and_export(
    arch: Arch,
    target: &str,
    linked: &Path,
    libs: &Libraries,
    out: &Path,
) -> Result<PathBuf> {
    let bytes = fs::read(linked).map_err(|e| format!("{}: {e}", linked.display()))?;
    let kernel = Image::parse(&bytes).map_err(|e| format!("{}: {e}", linked.display()))?;
    let resolver = Resolver::new(&kernel)?;
    // Beside the output directory: the objects outlive a link that fails.
    let release = out.parent().is_some_and(|p| p.ends_with("release"));
    let mut exports: BTreeMap<Vec<u8>, u64> = BTreeMap::new();
    let mut unexported: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for module in for_arch(arch) {
        let objects = match module.c {
            Some(c) => cmod::compile(
                arch,
                release,
                c,
                &out.with_file_name("cmod").join(module.name),
            )
            .map_err(|e| format!("{}.ko: {e}", module.name))?,
            None => Vec::new(),
        };
        let path = link(module, target, libs, &objects, out)?;
        let bytes = fs::read(&path)?;
        let image = Image::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        image
            .check(module, |name| resolver.defines(name))
            .map_err(|e| format!("{}.ko: {e}", module.name))?;
        let mut missing = Vec::new();
        for name in image.imports()? {
            // A module reaches the kernel by Rust's names and by the few the kernel exports on
            // purpose. Any other is C's, undefined: it would bind to whatever the kernel has of
            // that name, whatever its calling convention (docs/storage/zfs.md §3.1).
            if !name.starts_with(b"_R") && !name.starts_with(b"abyss_") {
                missing.push(format!("{} (not defined in the module)", demangled(name)));
                continue;
            }
            match resolver.resolve(name) {
                Ok(Some(addr)) => {
                    exports.insert(name.to_vec(), addr);
                }
                Ok(None) => missing.push(demangled(name)),
                Err(e) => missing.push(e.to_string()),
            }
        }
        for what in missing {
            unexported.entry(what).or_default().push(module.name);
        }
    }
    // Every module's, at once: one build shows the whole list.
    if !unexported.is_empty() {
        let list: Vec<String> = unexported
            .iter()
            .map(|(what, modules)| format!("{what}\n    (imported by {})", modules.join(", ")))
            .collect();
        return Err(format!(
            "modules import what the {arch} kernel does not export (docs/drivers/modules.md §5.3):\n  {}",
            list.join("\n  ")
        )
        .into());
    }
    write_hints(arch, out)?;
    write_kernel(&kernel, &exports, linked, out)
}

/// The hints file `devmatch(8)` reads, beside the modules in `out` and installed with them.
pub(crate) const HINTS: &str = "linker.hints";

/// Writes `out/linker.hints` for the modules an installed system has.
fn write_hints(arch: Arch, out: &Path) -> Result<()> {
    let mut files = Vec::new();
    for module in for_arch(arch).filter(|m| !m.test) {
        let name = format!("{}.ko", module.name);
        let bytes = fs::read(out.join(&name))?;
        files.push((name, bytes));
    }
    fs::write(out.join(HINTS), crate::hints::linker_hints(&files)?)?;
    Ok(())
}

/// Writes `out/kernel` from `linked` with the table of `exports`.
fn write_kernel(
    kernel: &Image<'_>,
    exports: &BTreeMap<Vec<u8>, u64>,
    linked: &Path,
    out: &Path,
) -> Result<PathBuf> {
    let section = kernel
        .elf
        .section_by_name(EXPORTS.as_bytes())?
        .ok_or("the kernel has no export section")?;
    let mut table = vec![0; usize::try_from(section.size)?];
    let entries: Vec<(&[u8], u64)> = exports.iter().map(|(n, &a)| (n.as_slice(), a)).collect();
    export::encode(&entries, &mut table).map_err(|e| format!("the export table: {e:?}"))?;
    let blob = out.join("exports.bin");
    fs::write(&blob, &table)?;
    let image = out.join("kernel");
    let mut update = std::ffi::OsString::from(format!("{EXPORTS}="));
    update.push(&blob);
    util::run(
        Command::new(tool("rust-objcopy")?)
            .arg("--wildcard")
            // `.rela<section>`, and `.rela.dyn`, which is the image's own.
            .args(["--remove-section=.rela*", "--remove-section=!.rela.dyn"])
            // The labels riscv64's relocations name, 100 MB of them.
            .arg("--discard-locals")
            .arg("--update-section")
            .arg(update)
            .arg(linked)
            .arg(&image),
    )?;
    Ok(image)
}

/// A tool that comes with rustc.
pub(crate) fn tool(name: &str) -> Result<PathBuf> {
    let sysroot = util::output(
        Command::new("rustc")
            .args(["--print", "sysroot"])
            .current_dir(util::root()),
    )?;
    let version = util::output(Command::new("rustc").arg("-vV").current_dir(util::root()))?;
    let host = version
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .ok_or("rustc -vV names no host")?;
    Ok(Path::new(sysroot.trim())
        .join("lib/rustlib")
        .join(host)
        .join("bin")
        .join(name))
}

/// What `config`, Cargo's, has rustc tell LLVM when it compiles for `target`.
fn llvm_args(config: &str, target: &str) -> Vec<String> {
    let section = format!("[target.{target}]");
    let lines = config.lines().skip_while(|l| l.trim() != section).skip(1);
    lines
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once("llvm-args=")?.1.split('"').next())
        .flat_map(str::split_whitespace)
        .map(str::to_owned)
        .collect()
}

/// Links `<name>.ko`. rustc's allocator-shim marker is defined only by rustc's own final links,
/// and its name carries a hash, so a first link finds it and a second points it at the shim.
fn link(
    module: &Module,
    target: &str,
    libs: &Libraries,
    objects: &[PathBuf],
    out: &Path,
) -> Result<PathBuf> {
    let script = out.join("module.ver");
    fs::write(&script, format!("{{ global: {ENTRY}; local: *; }};\n"))?;
    let mut inputs = Vec::new();
    for &name in module.own.iter().chain(PURE) {
        match libs.0.get(name) {
            Some(path) => inputs.push(path.clone()),
            None if module.own.contains(&name) => {
                return Err(format!("{}: Cargo built no library for {name}", module.name).into());
            }
            None => {}
        }
    }
    let sysroot = util::output(
        Command::new("rustc")
            .args(["--print", "target-libdir", "--target", target])
            .current_dir(util::root()),
    )?;
    for entry in fs::read_dir(sysroot.trim())? {
        let path = entry?.path();
        let ours = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| {
                n.strip_prefix("lib")?
                    .strip_suffix(".rlib")?
                    .rsplit_once('-')
            })
            .is_some_and(|(name, _)| TOOLCHAIN.contains(&name));
        if ours {
            inputs.push(path);
        }
    }
    let path = out.join(format!("{}.ko", module.name));
    let config = fs::read_to_string(util::root().join(".cargo/config.toml"))?;
    let llvm_args = llvm_args(&config, target);
    let lld = |marker: Option<&str>| {
        let mut c = Command::new(tool("rust-lld")?);
        c.args(["-flavor", "gnu", "-shared", "-Bsymbolic", "--gc-sections"])
            .arg(format!("--version-script={}", script.display()))
            .args(["-e", ENTRY, "-u", ENTRY, "-u", MARKER_STAND_IN])
            .args(["-z", "notext", "-z", "separate-loadable-segments"])
            .args(["-z", "max-page-size=4096"])
            // FreeBSD's `kldxref` looks symbols up in a System V hash table. It finds the
            // records by the names of their section's ends, which the linker defines too late
            // for the version script to make local, and which keep the section.
            .args(["--hash-style=sysv", "-z", "nostart-stop-gc"])
            .args(["-z", "start-stop-visibility=default"])
            .args(["-u", SET_START, "-u", SET_STOP]);
        // A release build's libraries are bitcode: the linker makes the code, and knows
        // nothing of what rustc was told.
        for a in &llvm_args {
            c.args(["-mllvm", a]);
        }
        if let Some(marker) = marker {
            c.arg(format!("--defsym={marker}={MARKER_STAND_IN}"));
        }
        for name in module.c.map_or(&[][..], |c| c.wrap) {
            c.arg(format!("--wrap={name}"));
        }
        for name in module.c.map_or(&[][..], |c| c.keep) {
            c.args(["-u", name]);
        }
        c.args(objects).args(&inputs).arg("-o").arg(&path);
        util::run(&mut c)
    };
    lld(None)?;
    let bytes = fs::read(&path)?;
    let image = Image::parse(&bytes)?;
    let marker = image
        .imports()?
        .into_iter()
        .filter_map(|n| std::str::from_utf8(n).ok())
        .find(|n| n.contains(MARKER))
        .map(str::to_string);
    if let Some(marker) = marker {
        lld(Some(&marker))?;
    }
    // As FreeBSD installs them: the module stripped, its debug information beside it.
    fs::copy(&path, path.with_extension("ko.debug"))?;
    util::run(
        Command::new(tool("rust-objcopy")?)
            .arg("--strip-debug")
            .arg(&path),
    )?;
    Ok(path)
}

/// `name`, demangled, without crate hashes. The compiler orders the bounds of a `dyn` type by a
/// hash that depends on the target: here they have one order.
fn demangled(name: &[u8]) -> String {
    demangle::Demangled(name).to_string().replace(
        "core::marker::Send + core::marker::Sync",
        "core::marker::Sync + core::marker::Send",
    )
}

const SYM_SIZE: usize = 24;
const RELA_SIZE: usize = 24;
const SHN_UNDEF: u16 = 0;
const STT_OBJECT: u8 = 1;
const STT_TLS: u8 = 6;
const STB_LOCAL: u8 = 0;
const STT_FUNC: u8 = 2;
const R_RISCV_RELATIVE: u32 = 3;

/// One symbol of a symbol table.
#[derive(Clone, Copy, Debug)]
struct Sym<'a> {
    name: &'a [u8],
    value: u64,
    size: u64,
    kind: u8,
    binding: u8,
    section: u16,
}

/// What the module build reads of an ELF file.
struct Image<'a> {
    elf: Elf<'a>,
}

fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(at..at + 4).ok_or("short ELF file")?.try_into()?,
    ))
}

fn u64_at(b: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        b.get(at..at + 8).ok_or("short ELF file")?.try_into()?,
    ))
}

impl<'a> Image<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self> {
        Ok(Self {
            elf: Elf::parse(bytes)?,
        })
    }

    /// The symbols of the table in section `name`, in order (so that a relocation's index
    /// finds its symbol).
    fn symbols(&self, name: &str) -> Result<Vec<Sym<'a>>> {
        let table = self
            .elf
            .section_by_name(name.as_bytes())?
            .ok_or_else(|| format!("no {name}"))?;
        let strings = self.elf.section(usize::try_from(table.link)?)?;
        let strings = self.elf.bytes(strings.offset, strings.size)?;
        let (entries, _) = self
            .elf
            .bytes(table.offset, table.size)?
            .as_chunks::<SYM_SIZE>();
        entries
            .iter()
            .map(|e| {
                let at = u32_at(e, 0)? as usize;
                let tail = strings.get(at..).ok_or("symbol name out of range")?;
                let end = tail
                    .iter()
                    .position(|&c| c == 0)
                    .ok_or("unterminated name")?;
                Ok(Sym {
                    name: &tail[..end],
                    value: u64_at(e, 8)?,
                    size: u64_at(e, 16)?,
                    kind: e[4] & 0xf,
                    binding: e[4] >> 4,
                    section: u16::from_le_bytes([e[6], e[7]]),
                })
            })
            .collect()
    }

    /// The names a module leaves to the kernel.
    fn imports(&self) -> Result<Vec<&'a [u8]>> {
        Ok(self
            .symbols(".dynsym")?
            .into_iter()
            .filter(|s| s.section == SHN_UNDEF && !s.name.is_empty())
            .map(|s| s.name)
            .collect())
    }

    /// The `(offset, type, symbol index, addend)` entries of the relocation section `name`.
    fn relocations(&self, name: &str) -> Result<Vec<(u64, u32, usize, i64)>> {
        let Some(section) = self.elf.section_by_name(name.as_bytes())? else {
            return Ok(Vec::new());
        };
        let (entries, _) = self
            .elf
            .bytes(section.offset, section.size)?
            .as_chunks::<RELA_SIZE>();
        entries
            .iter()
            .map(|e| {
                let info = u64_at(e, 8)?;
                Ok((
                    u64_at(e, 0)?,
                    (info & 0xffff_ffff) as u32,
                    usize::try_from(info >> 32)?,
                    u64_at(e, 16)?.cast_signed(),
                ))
            })
            .collect()
    }

    /// The checks of docs/drivers/modules.md §6.1 and §5.2 on a linked module.
    fn check(&self, module: &Module, kernel: impl Fn(&[u8]) -> bool) -> Result<()> {
        if self.elf.file_type != FileType::Shared {
            return Err("not a shared object".into());
        }
        for s in self.elf.segments() {
            let s = s?;
            match s.kind {
                SegmentKind::Interp => return Err("has an interpreter".into()),
                SegmentKind::Tls => return Err("has thread-local storage".into()),
                SegmentKind::Load if s.perms.write && s.perms.exec => {
                    return Err("has a writable and executable segment".into());
                }
                SegmentKind::GnuRelro if s.vaddr % 4096 != 0 => {
                    return Err("its RELRO does not start on a page".into());
                }
                SegmentKind::Dynamic => {
                    let (entries, _) = self.elf.segment_data(&s)?.as_chunks::<16>();
                    for e in entries {
                        match u64_at(e, 0)? {
                            0 => break,
                            1 => return Err("needs another library".into()),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        // RELATIVE, GLOB_DAT, JUMP_SLOT and the absolute word, of each architecture.
        let allowed: &[u32] = match self.elf.machine {
            elf::Machine::X86_64 => &[8, 6, 7, 1],
            elf::Machine::Aarch64 => &[1027, 1025, 1026, 257],
            // There a slot of the global offset table is an absolute word.
            elf::Machine::Riscv64 => &[3, 5, 2],
            elf::Machine::Other(_) => &[],
        };
        for name in [".rela.dyn", ".rela.plt"] {
            for (offset, kind, ..) in self.relocations(name)? {
                if !allowed.contains(&kind) {
                    return Err(format!("relocation of type {kind} at {offset:#x}").into());
                }
            }
        }
        self.check_state(module, kernel)
    }

    /// A module holds no second copy of kernel state: every writable variable it defines is of
    /// its own crates or of the toolchain's. Its C's variables have no crate in their names, and
    /// are its own where the kernel has none of that name.
    fn check_state(&self, module: &Module, kernel: impl Fn(&[u8]) -> bool) -> Result<()> {
        let mut writable = BTreeSet::new();
        for (i, s) in self.elf.sections().enumerate() {
            let name = self.elf.section_name(&s?)?;
            if name.starts_with(b".data") && !name.starts_with(b".data.rel.ro")
                || name.starts_with(b".bss")
                || name.starts_with(b".tbss")
            {
                writable.insert(u16::try_from(i)?);
            }
        }
        for s in self.symbols(".symtab")? {
            if s.kind == STT_TLS {
                return Err(format!("thread-local {}", demangled(s.name)).into());
            }
            if s.kind != STT_OBJECT || s.size == 0 || !writable.contains(&s.section) {
                continue;
            }
            // A compiler's label for several variables put together, each of which has its own
            // symbol too. riscv64's relocations keep these.
            if s.name.starts_with(b".L") {
                continue;
            }
            if module.c.is_some() && !s.name.starts_with(b"_R") && !kernel(s.name) {
                continue;
            }
            let name = demangled(s.name);
            let path = name.trim_start_matches('<');
            let owner = path.split_once("::").map_or(path, |(krate, _)| krate);
            if !module.own.iter().chain(TOOLCHAIN).any(|&c| c == owner) {
                return Err(format!("has its own copy of the variable {name}").into());
            }
        }
        Ok(())
    }
}

/// Finds a module's imports in the kernel.
///
/// A name is not enough. The kernel's whole-program optimizer may change how a local function is
/// called, or how a local variable is laid out, wherever it sees every use. It cannot where the
/// address escapes into a `#[used]` table (`export::keep!`), so a local symbol is exported only
/// if a table holds it.
struct Resolver<'a> {
    /// Defined symbols by name; `None` for a name two local symbols share.
    by_name: BTreeMap<&'a [u8], Option<Target>>,
    /// Stand-ins (`export::standin!`), by the demangled name each stands for.
    standins: BTreeMap<String, u64>,
    /// What each witness calls, likewise.
    witnessed: BTreeMap<String, BTreeSet<u64>>,
    /// The addresses the `keep!` tables hold.
    kept: BTreeSet<u64>,
    /// What the kept functions call.
    called_by_kept: BTreeSet<u64>,
    /// The kernel's symbols by address, to name what a witness calls.
    functions: BTreeMap<u64, &'a [u8]>,
}

/// A symbol a module can be given.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    addr: u64,
    local: bool,
}

/// Whether `name` is `RawVec::grow_one`, the one local function exported without being in a
/// table, as it cannot be named. It writes through its `&mut self`, so the argument stays a
/// pointer; and a kept function that calls it (a `Vec::push`, or a witness) passes it a `Vec`
/// the compiler knows nothing about, so it cannot assume which.
fn is_grow_one(name: &str) -> bool {
    name.starts_with("<alloc::raw_vec::RawVec<") && name.ends_with(">::grow_one")
}

/// The call and jump relocations of `machine`, by way of a table of addresses too, its pc-relative ones, and the distance from the
/// word those patch to the address the instruction counts from.
fn relocation_kinds(machine: elf::Machine) -> (&'static [u32], &'static [u32], i64) {
    match machine {
        // PLT32, GOTPCREL, GOTPCRELX, REX_GOTPCRELX; those and PC32. An address may be taken from
        // the table for something else than a call, so a caller looks what is there.
        elf::Machine::X86_64 => (&[4, 9, 41, 42], &[2, 4, 9, 41, 42], 4),
        // JAL, CALL, CALL_PLT.
        elf::Machine::Riscv64 => (&[17, 18, 19], &[], 0),
        // JUMP26, CALL26. aarch64's addends need no bias.
        _ => (&[282, 283], &[], 0),
    }
}

impl<'a> Resolver<'a> {
    fn defines(&self, name: &[u8]) -> bool {
        self.by_name.contains_key(name)
    }

    fn new(kernel: &Image<'a>) -> Result<Self> {
        let symbols = kernel.symbols(".symtab")?;
        let mut by_name: BTreeMap<&[u8], Option<Target>> = BTreeMap::new();
        let mut functions = BTreeMap::new();
        // Local symbols first, so that a global one of the same name replaces them.
        for global in [false, true] {
            for s in &symbols {
                let local = s.binding == STB_LOCAL;
                if s.section == SHN_UNDEF || s.name.is_empty() || local == global {
                    continue;
                }
                let target = Target {
                    addr: s.value,
                    local,
                };
                by_name
                    .entry(s.name)
                    .and_modify(|t| {
                        if global {
                            *t = Some(target);
                        } else if t.is_some_and(|t| t.addr != s.value) {
                            *t = None;
                        }
                    })
                    .or_insert(Some(target));
                if s.kind == STT_FUNC {
                    functions.insert(s.value, s.name);
                }
            }
        }
        let (calls, pc_relative, bias) = relocation_kinds(kernel.elf.machine);
        let target = |&(_, kind, index, addend): &(u64, u32, usize, i64)| -> Result<u64> {
            let sym = symbols.get(index).ok_or("relocation names no symbol")?;
            let bias = if pc_relative.contains(&kind) { bias } else { 0 };
            Ok(sym.value.wrapping_add_signed(addend + bias))
        };
        let keep = kernel
            .elf
            .section_by_name(KEEP.as_bytes())?
            .ok_or("the kernel has no table of what modules may import")?;
        let table = keep.addr..keep.addr + keep.size;
        // For riscv64 the linker leaves no types in the section's own relocations: the image's
        // name the same addresses.
        let kept = if kernel.elf.machine == elf::Machine::Riscv64 {
            kernel
                .relocations(".rela.dyn")?
                .iter()
                .filter(|r| table.contains(&r.0) && r.1 == R_RISCV_RELATIVE)
                .map(|r| r.3.cast_unsigned())
                .collect()
        } else {
            kernel
                .relocations(&format!(".rela{KEEP}"))?
                .iter()
                .filter(|r| table.contains(&r.0))
                .map(target)
                .collect::<Result<BTreeSet<u64>>>()?
        };
        let mut text = kernel.relocations(".rela.text")?;
        text.sort_unstable_by_key(|r| r.0);
        // The calls in the function at `s`.
        let calls_in = |s: &Sym<'_>| {
            let first = text.partition_point(|r| r.0 < s.value);
            text[first..]
                .iter()
                .take_while(|r| r.0 < s.value + s.size)
                .filter(|r| calls.contains(&r.1))
                .map(target)
                .collect::<Result<BTreeSet<u64>>>()
        };
        let mut called_by_kept = BTreeSet::new();
        for s in &symbols {
            if s.kind == STT_FUNC && kept.contains(&s.value) {
                called_by_kept.extend(calls_in(s)?);
            }
        }
        let mut standins = BTreeMap::new();
        let mut witnessed = BTreeMap::new();
        for s in &symbols {
            if let Some(wanted) = s.name.strip_prefix(export::STANDIN.as_bytes()) {
                standins.insert(String::from_utf8_lossy(wanted).into_owned(), s.value);
            }
            let Some(wanted) = s.name.strip_prefix(export::WITNESS.as_bytes()) else {
                continue;
            };
            let mut targets = calls_in(s)?;
            // A build with checks calls what panics as well.
            targets.retain(|t| functions.get(t).is_some_and(|n| is_grow_one(&demangled(n))));
            witnessed.insert(String::from_utf8_lossy(wanted).into_owned(), targets);
        }
        Ok(Self {
            by_name,
            standins,
            witnessed,
            kept,
            called_by_kept,
            functions,
        })
    }

    /// The kernel address a module's import of `name` is given, or `None` if the kernel has
    /// nothing for it.
    fn resolve(&self, name: &[u8]) -> Result<Option<u64>> {
        let wanted = demangled(name);
        if let Some(&addr) = self.standins.get(&wanted) {
            return Ok(Some(addr));
        }
        match self.by_name.get(name) {
            // A Rust symbol that is global in this build is local, changed or gone in an
            // optimized one, so it is held to the same rule in every build: a debug build
            // fails where a release build would. C's few names are exported as they are.
            Some(Some(t)) if self.kept.contains(&t.addr) || !name.starts_with(b"_R") => {
                Ok(Some(t.addr))
            }
            Some(Some(t)) if is_grow_one(&wanted) && self.called_by_kept.contains(&t.addr) => {
                Ok(Some(t.addr))
            }
            // The exact copy is unpinned, but a witness reaches another of the same one.
            Some(Some(_)) if is_grow_one(&wanted) && self.witnessed.contains_key(&wanted) => {
                self.witness(&wanted)
            }
            Some(Some(_)) => Err(format!(
                "{wanted} is in the kernel, but in no table, so an optimized kernel may lack it, \
                 or call it or lay it out differently: name it with export::keep!, mark a small \
                 function #[inline], or give it a stand-in"
            )
            .into()),
            Some(None) => Err(format!("the kernel has two of {wanted}").into()),
            None => self.witness(&wanted),
        }
    }

    /// What survived of an instantiation whose name is gone to function merging. Only a
    /// `grow_one` can be taken this way ([`is_grow_one`]).
    fn witness(&self, wanted: &str) -> Result<Option<u64>> {
        let Some(targets) = self.witnessed.get(wanted) else {
            return Ok(None);
        };
        let mut targets = targets.iter();
        let (Some(&target), None) = (targets.next(), targets.next()) else {
            return Err(format!(
                "the witness for {wanted} calls {} functions, not one",
                self.witnessed[wanted].len()
            )
            .into());
        };
        let found = self.functions.get(&target).map(|n| demangled(n));
        if is_grow_one(wanted) && found.as_deref().is_some_and(is_grow_one) {
            Ok(Some(target))
        } else {
            Err(format!(
                "the witness for {wanted} calls {}, which cannot be exported for it",
                found.as_deref().unwrap_or("no function")
            )
            .into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_are_linked_with_what_the_kernel_is_compiled_with() {
        let config = include_str!("../../.cargo/config.toml");
        assert_eq!(
            llvm_args(config, "x86_64-unknown-none"),
            ["-max-store-memcpy=16"]
        );
        assert!(llvm_args(config, "aarch64-unknown-none-softfloat").is_empty());
    }

    #[test]
    fn only_raw_vec_grow_one_is_exported_outside_a_table() {
        assert!(is_grow_one("<alloc::raw_vec::RawVec<u64>>::grow_one"));
        assert!(!is_grow_one("<vm::Pool>::grow_one"));
        assert!(!is_grow_one(
            "<alloc::raw_vec::RawVec<u64>>::grow_one::helper"
        ));
    }

    #[test]
    fn libraries_come_from_artifact_messages_for_the_target() {
        let json = concat!(
            r#"{"reason":"compiler-artifact","filenames":["/t/x-none/debug/deps/libbus-01ab.rlib","/t/x-none/debug/deps/libbus-01ab.rmeta"]}"#,
            "\n",
            r#"{"reason":"compiler-artifact","filenames":["/t/debug/deps/libhost-02cd.rlib"]}"#,
            "\n",
            r#"{"reason":"compiler-artifact","filenames":["/t/x-none/debug/libshim.rlib"]}"#,
            "\n",
            r#"{"reason":"build-finished","success":true}"#,
        );
        let libs = Libraries::from_messages(json, "x-none");
        assert_eq!(libs.0.len(), 2);
        assert!(libs.0.contains_key("shim"));
        assert_eq!(
            libs.0["bus"],
            Path::new("/t/x-none/debug/deps/libbus-01ab.rlib")
        );
    }
}
