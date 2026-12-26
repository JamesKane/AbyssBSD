// SPDX-License-Identifier: BSD-2-Clause
//! `cargo xtask`: the single entry point for building, imaging, running and
//! testing AbyssBSD. See docs/dev/build-and-test.md.

mod abicheck;
mod acpidump;
mod arch;
mod audiocheck;
mod base;
mod build;
mod cli;
mod cmod;
mod codegen;
mod crash;
mod deploy;
mod deploy_case;
mod diff;
mod expect;
mod fattest;
mod fs;
mod graphics;
mod hints;
mod image;
mod install;
mod installer_case;
mod isotest;
mod json;
mod kyua;
mod loc;
mod module;
mod multiuser;
mod net;
mod netdiff;
mod nextboot;
mod package;
mod package_case;
mod pe;
mod perf;
mod pjdfstest;
mod pkgrepo;
mod policy;
mod qemu;
mod qmp;
mod remote;
mod rgegen;
mod rman;
mod stick;
mod syscalls;
mod test;
mod ufsverify;
mod unsafereview;
mod usertests;
mod util;
mod zfsroot;

use std::process::ExitCode;

use cli::Args;
use util::Result;

const USAGE: &str = "\
usage: cargo xtask [--remote] <command> [options]

commands:
  build       --arch <a|all> [--release] [--ktest]       build the loader
  image       --arch <a> [--release] [--ktest] [--root md|installed|board|stick|release]
                                                         build a GPT disk image with an ESP
  install     --arch <a> --image FILE --host H --disk D --serial S [--erase] [--swap SIZE]
                                                         the same onto a test machine started from a USB stick
  install-test --arch <a>                                docs/system/installing.md's steps onto an empty disk, then boot it (server only)
  graphics    --arch <a> --disk IMAGE --key PRIVATE_KEY [--install] [--out DIR]
                                                         the Sway acceptance run (docs/graphics/overview.md §11, tests/graphics)
  run         --arch <a> [--release] [--ktest] [--smp N] [--mem SIZE] [--gdb] [--display] [--usb] [--el2] [--iommu]
              [--qmp SOCK]                               ... with a QMP socket for `qmp`
  qmp         --sock SOCK [--type TEXT] [--key KEYS] [--move DX,DY] [--screendump FILE] [--unplug ID]
                                                         type on, move the mouse of, capture the screen of, or unplug from, a running QEMU
  test        [--tier unit|boot|all] [--arch <a|all>] [--case NAME] [--no-usb] [--quick] [--iommu]
                                                         run tests (default: all tiers); --case runs one boot
                                                         case (x86_64-console), --no-usb drops the USB set,
                                                         --quick leaves the shell cases' test programs out,
                                                         --iommu runs aarch64-multiuser behind an SMMUv3
  perf        [--suite p2|p3|p4|p5|zfs|vt|diag] [--runs N] [--prepare] [--freebsd-only]
                                                         compare with FreeBSD in bhyve (server only)
  net-soak    [--duration SECONDS] [--freebsd] [--probe FILE [--prof [--prof-cpu N] [--prof-thread NAME]]]
                                                         iperf3 for an hour with leak checks, or a probe (server only)
  ubench      [--arch <a|all>] [--runs N] [--bhyve]      the P4 suite on AbyssBSD alone (QEMU, or bhyve on the server)
  freebsd-shell                                          run the boot-to-shell script against FreeBSD (server only)
  freebsd-multiuser [--arch <a|all>] [--vmm qemu|bhyve] run the multi-user login script against FreeBSD (server only)
  freebsd-net [--arch <a|all>] [--vmm qemu|bhyve]  run the network script against FreeBSD (server only)
  netdiff [--freebsd] [--scenario NAME,...]  differential captures on the test bridge (server only)
  freebsd-usertests [--arch <a|all>] [--test N,...] [--repeat N] [--usb]  run tests/user on stock FreeBSD itself (server only)
  freebsd-diff [--arch <a|all>] [--scenario N,...]    record FreeBSD's output of tests/diff's scenarios (server only)
  kyua-baseline [--resume] [--only DIR,...]              record FreeBSD's kyua results per test case in bhyve (server only)
  kyua        [--resume] [--only DIR,...]                kyua's suite on AbyssBSD in bhyve, against FreeBSD's results (server only)
  kyua-board  --dir DIR --name NAME [--freebsd] [--out FILE]  a board run's results (tests/kyua/board), against the board's baseline
  kyua-compare --results FILE [--board]  a results file held to its baseline again (triage: the lists change, not the results)
  fetch-base  [--arch <a|all>]                           FreeBSD base.txz: /rescue image, sysroot (server only)
  fetch-base  --packages [--arch <a|all>] [--set NAME,..] [--upgrade]
                                                         FreeBSD's base packages (FreeBSD-set-base): a mirror
                                                         checked by signature and digest, and its files unpacked;
                                                         --upgrade: of 15.1 and 15.2, for the upgrade cases
  deploy      --machine x870e|opi6p [--kernel FILE] [--host H] [--reboot] [--keep] [--loader] [--dry-run]
                                                         try a kernel for one boot on a reference machine's AbyssBSD
                                                         disk (checked by serial number); --keep makes it the
                                                         machine's, --loader replaces the loader
  package     [--arch <a|all>] [--version V] [--key FILE] [--with DIR]
              [--public FILE] [--url URL]
                                                         the kernel and the loader as packages for pkg(8), and their
                                                         repository; off FreeBSD, what create.sh makes them from there
  acpidump    --arch <a> [--vmm qemu|bhyve] [--machine M] [--iommu] --out DIR
                                                         capture a VM's ACPI tables
  freebsd-record [--out DIR] [--usb | --shell-vm]        record FreeBSD's device tree in bhyve; --usb: its USB
                                                         and input devices, in QEMU and bhyve; --shell-vm: its
                                                         resources (devinfo -u, -rv) in the shell VMs (server only)
  fs-image    --fs ufs2|msdos --out IMG [--from DIR] [--size S] [--softdep]
                                                         make a file-system image with FreeBSD's tools (server only)
  fs-check    --fs ufs2|msdos IMG                        fsck an image read-only; fails unless clean (server only)
  crash-test  [--rounds N] [--arch A] [--seed S] [--journal] [--debug]  kill QEMU mid-workload on a soft-updates disk (--journal: journaled); fsck_ffs -p must repair
  ufs-verify  [--keep]                                   lib/fs/ufs against makefs and newfs images of base.txz (server only)
  check                                                  fmt, clippy (host and targets), policy
  policy                                                 dependency and license-header rules
  syscallgen  [--check] [--src DIR]                      regenerate lib/base/abi syscall tables (target release)
  rgegen      [--src DIR] [--check]                      regenerate drivers/net/rge register programs
  abi-check   [--arch <a|all>]                           verify ABI layouts on the build server
  loc [--rev R] [--files|--json|--html]                  lines of code by component and origin
  unsafe-report                                          count unsafe per crate
  unsafe-review [--record PATH,..|all --commit C --by WHO]  unsafe code changed since its review

architectures: x86_64, aarch64
--remote runs the command on the build server ($ABYSS_BUILD_HOST, default ssh alias abyss-build)";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut args = Args::from_env();
    if args.take_flag("--help") || args.take_flag("-h") {
        println!("{USAGE}");
        return Ok(());
    }
    if args.take_flag("--remote") {
        return remote::run(&args.into_remaining());
    }
    let Some(cmd) = args.next_positional() else {
        println!("{USAGE}");
        return Err("no command given".into());
    };
    match cmd.as_str() {
        "build" => build::cmd(args),
        "image" => image::cmd(args),
        "install" => install::cmd_over_ssh(args),
        "install-test" => install::cmd(args),
        "run" => qemu::cmd_run(args),
        "graphics" => graphics::cmd(args),
        "qmp" => qmp::cmd(args),
        "test" => test::cmd(args),
        "perf" => perf::cmd(args),
        "net-soak" => perf::cmd_soak(args),
        "ubench" => perf::cmd_ubench(args),
        "freebsd-record" => perf::cmd_record(args),
        "fs-image" => fs::cmd_image(args),
        "fs-check" => fs::cmd_check(args),
        "crash-test" => crash::cmd(args),
        "pjdfstest" => pjdfstest::cmd(args),
        "ufs-verify" => ufsverify::cmd(args),
        "fetch-base" => base::cmd(args),
        "freebsd-shell" => expect::cmd_freebsd_shell(args),
        "freebsd-multiuser" => multiuser::cmd_freebsd_multiuser(args),
        "freebsd-net" => net::cmd_freebsd_net(args),
        "netdiff" => netdiff::cmd_netdiff(args),
        "freebsd-usertests" => usertests::cmd(args),
        "freebsd-diff" => diff::cmd_freebsd_diff(args),
        "kyua-baseline" => kyua::cmd_kyua_baseline(args),
        "kyua" => kyua::cmd_kyua(args),
        "kyua-board" => kyua::cmd_kyua_board(args),
        "kyua-compare" => kyua::cmd_kyua_compare(args),
        "acpidump" => acpidump::cmd(args),
        "deploy" => deploy::cmd(args),
        "package" => package::cmd(args),
        "check" => test::cmd_check(args),
        "policy" => policy::cmd(args),
        "syscallgen" => syscalls::cmd(args),
        "rgegen" => rgegen::cmd(args),
        "abi-check" => abicheck::cmd(args),
        "loc" => loc::cmd(args),
        "unsafe-report" => policy::cmd_unsafe_report(args),
        "unsafe-review" => unsafereview::cmd(args),
        other => Err(format!("unknown command `{other}`\n\n{USAGE}").into()),
    }
}
