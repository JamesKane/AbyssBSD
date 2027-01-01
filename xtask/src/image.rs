// SPDX-License-Identifier: BSD-2-Clause
//! Disk images: a GPT disk with a FAT32 EFI System Partition holding the
//! loader at the removable-media boot path, the kernel at
//! `EFI/ABYSS/KERNEL`, the command line at `EFI/ABYSS/CMDLINE`, and the
//! memory disk (FreeBSD's `/rescue` and our test programs as a ustar
//! archive, once `cargo xtask fetch-base` has run) at `EFI/ABYSS/MD`.
//!
//! A UFS2 root variant (on FreeBSD, where `makefs` is) puts all of
//! `base.txz` and the kernel (`/boot/kernel.ABYSSBSD/kernel`) on a `freebsd-ufs`
//! partition after the ESP, where the loader looks first; the kernel
//! mounts it as root, and there is no memory disk.
//!
//! Images are reproducible: GUIDs and the volume serial derive from stable
//! names, and FAT timestamps are fixed.

use std::fs;
use std::path::PathBuf;

use crate::arch::Arch;
use crate::build;
use crate::cli::Args;
use crate::util::{self, Result};

const MIB: usize = 1 << 20;
const DISK_BYTES: usize = 512 * MIB;
/// The kernel's directory under a root ([`bootproto::KERNEL_DIR`]).
pub(crate) const KERNEL_DIR: &str = bootproto::KERNEL_DIR.split_at(1).1;
/// The ESP starts 1 MiB in, the usual alignment.
const ESP_FIRST_LBA: u64 = 2048;
/// Room for the debug kernel (about 270 MB unstripped, with the in-kernel
/// tests, on aarch64) and the memory-disk root (70 MB).
const ESP_BYTES: usize = 448 * MIB;

pub(crate) fn cmd(mut args: Args) -> Result<()> {
    let arch = Arch::one_from_args(&mut args)?;
    let opts = build::Options::from_args(&mut args);
    let cmdline = args.take_value("--cmdline")?.unwrap_or_default();
    let root = args.take_value("--root")?;
    let key = args.take_value("--authorized-key")?;
    args.finish()?;
    let path = match root.as_deref() {
        None | Some("md") => build(arch, opts, &cmdline)?,
        // The multi-user boot's root, as the `<arch>-multiuser` cases
        // boot it (makefs: FreeBSD only, so `--remote`): for a board.
        Some("installed") => {
            let cmdline = if cmdline.is_empty() {
                "boot_multicons=YES boot_serial=YES"
            } else {
                &cmdline
            };
            let _lock = lock()?;
            build_installed_root(arch, opts, cmdline)?
        }
        // That, on the network with `sshd` and root's key
        // (`--authorized-key`, the public key's text): for a board.
        Some("board") => {
            let key = key.ok_or("--root board needs --authorized-key <public key>")?;
            let cmdline = if cmdline.is_empty() {
                "boot_multicons=YES boot_serial=YES"
            } else {
                &cmdline
            };
            let _lock = lock()?;
            ufs_root(arch, opts, cmdline, Root::Board, Some(&key))?
        }
        // A system to carry to a machine on a USB stick
        // (docs/dev/build-and-test.md): `board`'s configuration without the
        // test programs, under labels no installed disk has.
        Some("stick") => {
            let key = key.ok_or("--root stick needs --authorized-key <public key>")?;
            let cmdline = if cmdline.is_empty() {
                "boot_multicons=YES boot_serial=YES"
            } else {
                &cmdline
            };
            let _lock = lock()?;
            build_stick_root(arch, opts, cmdline, &key)?
        }
        // What docs/system/installing.md puts on a disk: the base as the installer
        // leaves it and the kernel, with none of the test programs.
        Some("release") => {
            let cmdline = if cmdline.is_empty() {
                "boot_multicons=YES boot_serial=YES"
            } else {
                &cmdline
            };
            let _lock = lock()?;
            build_release_root(arch, opts, cmdline)?
        }
        // The installer's medium (docs/system/installer.md §4.7): `stick` with the
        // release image, `abyss-install` and the offline packages.
        Some("medium") => {
            let key = key.ok_or("--root medium needs --authorized-key <public key>")?;
            let cmdline = if cmdline.is_empty() {
                "boot_multicons=YES boot_serial=YES"
            } else {
                &cmdline
            };
            let _lock = lock()?;
            build_medium_root(arch, opts, cmdline, &key)?
        }
        Some(other) => {
            return Err(format!(
                "unknown root `{other}` (md, installed, board, stick, release, medium)"
            )
            .into());
        }
    };
    println!("{}", path.display());
    Ok(())
}

/// The files to put on the ESP, and a UFS2 image for a root partition.
#[derive(Debug)]
struct Contents<'a> {
    loader: &'a [u8],
    /// On the ESP; `None` when the UFS2 root holds it.
    kernel: Option<&'a [u8]>,
    cmdline: &'a str,
    md: Option<&'a [u8]>,
    ufs: Option<&'a [u8]>,
    /// The root is a ZFS pool (a `freebsd-zfs` partition), not UFS2.
    zfs: bool,
    /// The GPT labels of the ESP and the root.
    labels: (&'static str, &'static str),
}

/// Holds `build/`'s images to one maker at a time across processes (the
/// boot tier runs its cases side by side): taken around building an image
/// and copying it to a case's own name, released when dropped.
pub(crate) fn lock() -> Result<fs::File> {
    let dir = util::root().join("build");
    fs::create_dir_all(&dir)?;
    let f = fs::File::create(dir.join(".image-lock"))?;
    f.lock()?;
    Ok(f)
}

/// Builds the loader, the kernel, and the disk image, returning the image's
/// path.
pub(crate) fn build(arch: Arch, opts: build::Options, cmdline: &str) -> Result<PathBuf> {
    build_with(arch, opts, cmdline, &[])
}

/// As [`build`], with `extra` files (path on the memory disk, file here)
/// added to the memory disk.
pub(crate) fn build_with(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
    extra: &[(&str, &std::path::Path)],
) -> Result<PathBuf> {
    let images = build::all(arch, opts)?;
    let read = |p: &PathBuf| fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let (loader, kernel) = (read(&images.loader)?, read(&images.kernel)?);
    // The boot tests' kernels find their modules on the memory disk.
    let test_files = if opts.ktest {
        test_modules(&images)?
    } else {
        Vec::new()
    };
    let mut extra = extra.to_vec();
    extra.extend(
        test_files
            .iter()
            .map(|(path, file)| (path.as_str(), file.as_path())),
    );
    let md = crate::base::md_image(arch, &extra)?;
    let cmdline = with_shell(cmdline);
    let disk = make_disk(
        arch,
        &Contents {
            loader: &loader,
            kernel: Some(&kernel),
            cmdline: &cmdline,
            md: md.as_deref(),
            ufs: None,
            zfs: false,
            labels: ("efiboot0", "rootfs0"),
        },
    )?;
    let dir = util::root().join("build").join(arch.to_string());
    fs::create_dir_all(&dir)?;
    let name = if opts.ktest {
        "disk-ktest.img"
    } else {
        "disk.img"
    };
    let path = dir.join(name);
    fs::write(&path, &disk)?;
    Ok(path)
}

/// `cmdline` with `abyss.shell=1` unless it says otherwise: the memory
/// disk's and the test root's cases are typed at the boot shell, not
/// init's logins (the installed root's are).
fn with_shell(cmdline: &str) -> String {
    if cmdline.contains("abyss.shell") {
        cmdline.to_owned()
    } else {
        format!("abyss.shell=1 {cmdline}").trim_end().to_owned()
    }
}

/// The UFS2 root's `/etc/fstab`: its partitions by GPT label, as
/// FreeBSD's installer writes it.
fn fstab(efi: &str, root: &str) -> String {
    format!(
        "# Device\t\tMountpoint\tFStype\tOptions\tDump\tPass#\n\
         /dev/gpt/{root}\t/\t\tufs\trw\t1\t1\n\
         /dev/gpt/{efi}\t/boot/efi\tmsdosfs\trw,failok\t2\t2\n"
    )
}

/// Where the root image keeps the static tools.
pub(crate) const STATIC_TOOLS: &str = "usr/tests/static";
/// Where the root keeps `tests/user`'s programs dynamically linked.
pub(crate) const DYNAMIC_TESTS: &str = "usr/tests/abyss-dynamic";
/// The parts of FreeBSD's `/usr/tests` (from `tests.txz`) the root holds.
/// FreeBSD's test directories the root image carries and `run-atf` runs
/// (`atf_verdict` holds their results to FreeBSD's).
/// A directory or a single program.
pub(crate) const FREEBSD_TESTS: &[&str] = &[
    "usr/tests/sys/sound",
    "usr/tests/lib/libthr",
    "usr/tests/lib/libc/gen",
    "usr/tests/lib/libc/sys/msgctl_test",
    "usr/tests/lib/libc/sys/msgget_test",
    "usr/tests/lib/libc/sys/msgrcv_test",
    "usr/tests/lib/libc/sys/msgsnd_test",
    "usr/tests/sys/kern/sysv_test",
    "usr/tests/sys/posixshm",
    "usr/tests/sys/kqueue",
    "usr/tests/sys/kern/pipe",
    "usr/tests/sys/kern/timerfd",
    "usr/tests/lib/libc/sys/clock_gettime_test",
    "usr/tests/lib/libc/sys/clock_nanosleep_test",
    "usr/tests/lib/libc/sys/getitimer_test",
    "usr/tests/lib/libc/sys/kevent_test",
    "usr/tests/lib/libc/sys/nanosleep_test",
    "usr/tests/lib/libc/sys/poll_test",
    "usr/tests/lib/libc/sys/select_test",
    "usr/tests/lib/libc/sys/sigtimedwait_test",
    "usr/tests/lib/libc/sys/timer_create_test",
    "usr/tests/sys/kern/unix_dgram",
    "usr/tests/sys/kern/unix_passfd_dgram",
    "usr/tests/sys/kern/unix_passfd_stream",
    "usr/tests/sys/kern/unix_seqpacket_test",
    "usr/tests/sys/kern/unix_stream",
    "usr/tests/sys/kern/socket_msg_trunc",
    "usr/tests/sys/kern/socket_msg_waitall",
    "usr/tests/sys/kern/shutdown_dgram",
    "usr/tests/sys/kern/listener_wakeup",
    "usr/tests/lib/libc/sys/bind_test",
    "usr/tests/lib/libc/sys/connect_test",
    "usr/tests/lib/libc/sys/getsockname_test",
    "usr/tests/lib/libc/sys/socketpair_test",
    "usr/tests/sys/kern/tty",
    "usr/tests/sys/kern/tty_pts",
    "usr/tests/lib/libc/ttyio",
    "usr/tests/lib/libutil/forkpty_test",
    "usr/tests/lib/libc/sys/setuid_test",
    "usr/tests/lib/libc/sys/issetugid_test",
    "usr/tests/lib/libc/sys/getlogin_test",
    "usr/tests/lib/libc/sys/setrlimit_test",
    "usr/tests/lib/libc/sys/kill_test",
    "usr/tests/lib/libc/sys/getgroups_test",
    "usr/tests/lib/libc/sys/chroot_test",
    "usr/tests/lib/libc/sys/mlock_test",
    "usr/tests/sys/kern/reaper",
    "usr/tests/sys/kern/pdeathsig",
    // What `exec_inherit` runs (from `srcdir`), not a test itself.
    "usr/tests/sys/kern/pdeathsig_helper",
    "usr/tests/sys/kern/logsigexit_test",
    "usr/tests/sys/kern/procdesc",
    "usr/tests/sys/kern/sysctl_security_jail_children",
    "usr/tests/sys/kern/jailmeta",
    "usr/tests/sys/kern/jaildesc",
    "usr/tests/sys/kern/jail_lookup_root",
    "usr/tests/sys/kern/ktrace_test",
    "usr/tests/sys/kern/ptrace_test",
    "usr/tests/sys/capsicum",
    "usr/tests/usr.sbin/jail",
    "usr/tests/usr.bin/procstat",
    "usr/tests/sys/kern/ktls_test",
    "usr/tests/sys/aio",
];

/// `ABYSS_ATF`: while working on a feature, the test directories (of
/// [`FREEBSD_TESTS`], space-separated) `run-atf` runs instead of all of
/// them; the shell case then runs only those (see docs/dev/build-and-test.md).
pub(crate) fn atf_only() -> Option<Vec<String>> {
    let v = std::env::var("ABYSS_ATF").ok()?;
    let dirs: Vec<String> = v.split_ascii_whitespace().map(str::to_owned).collect();
    (!dirs.is_empty()).then_some(dirs)
}

/// Where the root image keeps pjdfstest.
pub(crate) const PJDFSTEST: &str = "usr/tests/pjdfstest";

/// Stands in for `openssl md5`, which pjdfstest's scripts use to make
/// names, until base's own `openssl` can run (P6).
const OPENSSL_MD5: &str = "#!/bin/sh\n\
                           [ \"$*\" = md5 ] || { echo \"openssl: only md5 here\" >&2; exit 1; }\n\
                           exec md5\n";

/// Runs FreeBSD's test programs as kyua would (docs/kernel/processes.md §14):
/// those a directory's Kyuafiles list (ATF and plain programs), or a
/// program named itself. Each case runs in its own directory, killed after
/// 300 seconds (kyua's default timeout), with `TMPDIR` its directory and, if it requires an
/// unprivileged user, as `tests` (as kyua does with
/// `unprivileged_user=tests`), with a line `atf: <path under
/// /usr/tests>:<case> <result>` per case: an ATF program's result as it
/// wrote it, a plain program's (one case, `main`) from its exit as kyua
/// reports it.
const RUN_ATF: &str = r#"#!/bin/sh
progs() {
	for d in @DIRS@; do
		if [ -d $d ]; then
			for k in $(/usr/tests/static/find $d -name Kyuafile); do
				sed -n "/required_kmods/!s|^atf_test_program{name=\"\([^\"]*\)\".*|atf:${k%/*}/\1|p" $k
				sed -n "s|^atf_test_program{name=\"\([^\"]*\)\".*required_kmods=\"\([^\"]*\)\".*|atf=\2:${k%/*}/\1|p" $k
				sed -n "/required_programs/!s|^plain_test_program{name=\"\([^\"]*\)\".*|plain:${k%/*}/\1|p" $k
				sed -n "s|^plain_test_program{name=\"\([^\"]*\)\", required_programs=\"\([^\"]*\)\".*|plain=\2:${k%/*}/\1|p" $k
			done
		else
			echo "atf:$d"
		fi
	done
}
for e in $(progs); do
	kind=${e%%:*}
	p=${e#*:}
	[ -x "$p" ] || continue
	echo "atf-prog: ${p#/usr/tests/} free=$(/sbin/sysctl -n vm.stats.vm.v_free_count 2> /dev/null)"
	# A plain program's required programs, as kyua checks them; an ATF
	# program's required modules (none load here), for each of its cases.
	pkmods=
	case $kind in
	atf=*)
		pkmods=${kind#atf=}
		kind=atf
		;;
	plain=*)
		need=${kind#plain=}
		kind=plain
		if ! command -v $need > /dev/null 2>&1; then
			echo "atf: ${p#/usr/tests/}:main skipped: Required program '$need' not found in PATH"
			continue
		fi
		;;
	esac
	if [ $kind = plain ]; then
		cases=main
	else
		cases=$($p -l | sed -n 's/^ident: //p')
	fi
	for c in $cases; do
		echo "atf-case: ${p#/usr/tests/}:$c"
		w=$(mktemp -d /tmp/atf.XXXXXX)
		# As kyua with `unprivileged_user=tests`: a case that requires
		# an unprivileged user runs as `tests`.
		u=
		[ $kind = atf ] && u=$($p -l | sed -n "/^ident: $c\$/,/^\$/s/^require.user: //p")
		# Of FreeBSD CI's configuration (kyua.rs's KYUA_CONF), `ci` and
		# `allow_sysctl_side_effects` are defined here, and no modules
		# are loaded: a case that needs more is skipped, as kyua
		# reports it.
		if [ $kind = atf ]; then
			cfg=$($p -l | sed -n "/^ident: $c\$/,/^\$/s/^require.config: //p")
			miss=
			for v in $cfg; do
				case $v in
				ci|allow_sysctl_side_effects) ;;
				*) miss=${miss:-$v} ;;
				esac
			done
			if [ -n "$miss" ]; then
				echo "atf: ${p#/usr/tests/}:$c skipped: Required configuration property '$miss' not defined"
				rmdir $w
				continue
			fi
			kmods=$($p -l | sed -n "/^ident: $c\$/,/^\$/s/^require.kmods: //p")
			kmods=${kmods:-$pkmods}
			# One loaded at boot (`snd_dummy_load=yes`) is there.
			missing=
			for m in $kmods; do
				/sbin/kldstat -q -n $m.ko 2> /dev/null || missing="$missing $m"
			done
			kmods=${missing# }
			if [ -n "$kmods" ]; then
				echo "atf: ${p#/usr/tests/}:$c skipped: Required kmods are not loaded: $kmods."
				rmdir $w
				continue
			fi
		fi
		as="/usr/tests/static/asuser -"
		if [ "$u" = unprivileged ]; then
			chown tests $w
			as="/usr/tests/static/asuser tests"
		fi
		if [ $kind = plain ]; then
			(cd $w && TMPDIR=$w exec $as $p) > $w.out 2>&1 &
		else
			(cd $w && TMPDIR=$w exec $as $p -v ci=true -v allow_sysctl_side_effects=1 -r $w.res -s ${p%/*} $c) > $w.out 2>&1 &
		fi
		pid=$!
		# The watchdog takes its `sleep` with it when told to go.
		(trap 'kill $sp 2> /dev/null; exit 0' TERM; sleep @TIMEOUT@ & sp=$!; wait $sp && kill -9 $pid 2> /dev/null) &
		watch=$!
		wait $pid
		st=$?
		kill $watch 2> /dev/null
		# A case with a cleanup routine has it run after its body, in
		# the same directory and as the same user, as kyua does.
		if [ $kind = atf ] && [ -n "$($p -l | sed -n "/^ident: $c\$/,/^\$/s/^has.cleanup: true$/y/p")" ]; then
			(cd $w && TMPDIR=$w exec $as $p -v ci=true -v allow_sysctl_side_effects=1 -s ${p%/*} $c:cleanup) >> $w.out 2>&1
		fi
		r=
		if [ $kind = plain ]; then
			if [ $st -eq 0 ]; then
				r=passed
			elif [ $st -gt 128 ]; then
				r="broken: Received signal $((st - 128))"
			else
				r="failed: Returned non-success exit status $st"
			fi
		else
			# `read`, not `head`: base's `head` needs Casper (P6.5).
			[ -f $w.res ] && read -r r < $w.res
		fi
		echo "atf: ${p#/usr/tests/}:$c ${r:-broken: no result}"
		# What a case that did not pass said, for the log.
		case "$r" in
		passed*|skipped*|expected_failure*) ;;
		*) while read -r l; do echo "atf-out: $l"; done < $w.out ;;
		esac
		rm -rf $w $w.res $w.out
	done
done
echo atf-done-$((6*7))
"#;

/// As [`build`], with the root on a UFS2 partition that `makefs` makes
/// (FreeBSD only), with soft updates: all of `base.txz` (owners and flags
/// from its specification), the kernel at `/boot/kernel.ABYSSBSD/kernel`, an
/// `/etc/fstab`, the memory disk's `/usr/tests`, in [`STATIC_TOOLS`]
/// static `find`, `mtree`, and what pjdfstest's scripts need, with the
/// base's specifications (`base.mtree` for owners, modes, and flags;
/// `base-data.mtree` for sizes and digests), and pjdfstest in
/// [`PJDFSTEST`]. The loader finds the kernel there and
/// hands the kernel the fstab's root; there is no memory disk.
pub(crate) fn build_ufs_root(arch: Arch, opts: build::Options, cmdline: &str) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Tests, None)
}

/// As [`build_ufs_root`], on a ZFS pool: the loader reads the kernel and `loader.conf` from the
/// pool, and the kernel mounts `zfs:abzroot/ROOT/default` as the root.
pub(crate) fn build_zfs_root(arch: Arch, opts: build::Options, cmdline: &str) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::ZfsTests, None)
}

/// The root docs/system/installing.md installs: [`build_installed_root`]'s system
/// without the test programs, and with GPT labels (and an `fstab`) that do
/// not collide with a FreeBSD installation's on the same machine.
pub(crate) fn build_release_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Release, None)
}

/// As [`build_ufs_root`], with what FreeBSD's installer adds to the base
/// ([`crate::multiuser::installed_files`]): the multi-user boot's root
/// (docs/kernel/processes.md §14).
pub(crate) fn build_installed_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Installed, None)
}

/// As [`build_installed_root`], with `pkg` and a repository of our own packages
/// ([`Root::Packages`]).
pub(crate) fn build_packages_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Packages, None)
}

/// The multi-user boot test's root ([`Root::Multiuser`]).
pub(crate) fn build_multiuser_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Multiuser, None)
}

/// The system a USB stick carries ([`Root::Stick`]), root let in by
/// `key` (an OpenSSH public key's text).
pub(crate) fn build_stick_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
    key: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Stick, Some(key))
}

/// The installer's medium ([`Root::Medium`]), root let in by `key`. It
/// carries the packages an install is made of.
pub(crate) fn build_medium_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
    key: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Medium, Some(key))
}

/// A reference machine's AbyssBSD disk ([`Root::Machine`]), root let in
/// by `key`.
pub(crate) fn build_machine_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
    key: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Machine, Some(key))
}

/// As [`build_installed_root`], with the installer's lines for a DHCP and
/// SLAAC `vtnet0` and `sshd` ([`crate::net`]): the networked boot's root
/// (docs/net/networking.md §16.4).
pub(crate) fn build_net_root(arch: Arch, opts: build::Options, cmdline: &str) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Net, None)
}

/// As [`build_installed_root`], with all of FreeBSD's `/usr/tests` (from
/// `tests.txz`): the root `cargo xtask kyua` runs the suite on
/// (docs/kernel/processes.md §14).
pub(crate) fn build_kyua_root(arch: Arch, opts: build::Options, cmdline: &str) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Kyua, None)
}

/// The modules the boot tests load, with the damaged copies of the test module, as memory disk
/// paths and the files here. `amdgpu` is one, though no test boot's machine has its hardware:
/// the tests see with it what an unload of a graphics module waits for.
fn test_modules(images: &build::Images) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    for (module, path) in images.modules.iter().filter(|(m, _)| {
        m.test || matches!(m.name, "amdgpu" | "zfs") || m.name.starts_with("accf_")
    }) {
        files.push((format!("{KERNEL_DIR}/{}.ko", module.name), path.clone()));
        if module.name == crate::module::TEST_MODULE {
            let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            for (name, bytes) in crate::module::damaged(&bytes, &images.build_id)? {
                let file = path.with_file_name(format!("{name}.ko"));
                fs::write(&file, bytes)?;
                files.push((format!("{KERNEL_DIR}/{name}.ko"), file));
            }
        }
    }
    Ok(files)
}

/// Which UFS2 root to make.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    /// The base and the test programs.
    Tests,
    /// That, on a ZFS pool `makefs` makes (docs/storage/zfs.md), booted by the loader's own reader.
    ZfsTests,
    /// That, as the installer leaves it.
    Installed,
    /// That, with a network interface and `sshd` configured.
    Net,
    /// That, with the whole of FreeBSD's test suite.
    Kyua,
    /// The installed root on whatever network a board has, with `sshd`
    /// and root's key ([`crate::net::board_files`]).
    Board,
    /// The installed root alone: no test programs.
    Release,
    /// [`Root::Release`] with [`Root::Board`]'s network, `sshd` and key,
    /// for a USB stick: it starts a machine whose own disks may hold
    /// FreeBSD or AbyssBSD, or nothing.
    Stick,
    /// [`Root::Release`] with the same, as a reference machine's AbyssBSD
    /// disk is.
    Machine,
    /// The installed root of the multi-user boot test: with the test
    /// driver's module in the kernel's directory for `devmatch` to load.
    Multiuser,
    /// The installed root with `pkg-static` and, in `/repo`, the packages of
    /// [`crate::package::repository`].
    Packages,
    /// The installed root with everything in it installed by `pkg`, and nothing from `base.txz`
    /// ([`crate::pkgrepo::install`]).
    Pkgbase,
    /// [`Root::Pkgbase`] of the release before, with this one's packages in `/repo-base` and
    /// ours in `/repo`, for `pkg` to upgrade.
    Upgrade,
    /// That on a ZFS pool, and with FreeBSD's kernel installed beside ours.
    UpgradeZfs,
    /// The installed root of the release before, from its `base.txz`, with a network: for
    /// `freebsd-update` to patch.
    Update,
    /// [`Root::Stick`] carrying the installer: [`Root::Release`]'s disk,
    /// cut into its ESP and root, `abyss-install`, and the offline packages
    /// (docs/system/installer.md §4.7).
    Medium,
}

impl Root {
    /// Whether it is a pool.
    const fn zfs(self) -> bool {
        matches!(self, Root::ZfsTests | Root::UpgradeZfs)
    }

    /// Whether it is to be upgraded.
    const fn upgrade(self) -> bool {
        matches!(self, Root::Upgrade | Root::UpgradeZfs)
    }

    /// The GPT labels of the ESP and the root.
    const fn labels(self) -> (&'static str, &'static str) {
        match self {
            Root::Release | Root::Machine => ("abyssefi", "abyssroot"),
            // Nothing else uses these: the stick's `fstab` must not find
            // a partition of the machine's own.
            Root::Stick | Root::Medium => ("stickefi", "stickroot"),
            Root::ZfsTests | Root::UpgradeZfs => ("efizfs0", "abzroot"),
            _ => ("efiboot0", "rootfs0"),
        }
    }
}

fn ufs_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
    root: Root,
    authorized_key: Option<&str>,
) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let images = build::all(arch, opts)?;
    let read = |p: &PathBuf| fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let loader = read(&images.loader)?;
    let dir = util::root().join("build").join(arch.to_string());
    let name = match root {
        Root::Tests => "ufsroot",
        Root::ZfsTests => "zfsroot",
        Root::Installed => "installedroot",
        Root::Net => "netroot",
        Root::Kyua => "kyuaroot",
        Root::Board => "boardroot",
        Root::Release => "releaseroot",
        Root::Stick => "stickroot",
        Root::Machine => "machineroot",
        Root::Multiuser => "multiuserroot",
        Root::Packages => "packagesroot",
        Root::Pkgbase => "pkgbaseroot",
        Root::Upgrade => "upgraderoot",
        Root::UpgradeZfs => "upgradezfsroot",
        Root::Update => "updateroot",
        Root::Medium => "mediumroot",
    };
    let tests = !matches!(
        root,
        Root::Release
            | Root::Stick
            | Root::Machine
            | Root::Medium
            | Root::Pkgbase
            | Root::Upgrade
            | Root::UpgradeZfs
            | Root::Update
    );
    let zfs = root.zfs();
    // What goes over the base: made afresh each time.
    let stage = dir.join(name);
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(stage.join("etc"))?;
    // The tree under it, and its owners and modes.
    let (base, base_spec) = if root == Root::Pkgbase || root.upgrade() {
        use crate::pkgrepo::{BEFORE, FREEBSD_KERNEL, THIS, install};
        let base = dir.join("pkgbase-tree");
        let ours = crate::package::repository(arch, opts)?;
        let mut spec = match root {
            Root::Upgrade => install(&BEFORE, &[], arch, &ours, &base)?,
            Root::UpgradeZfs => install(&BEFORE, &[FREEBSD_KERNEL], arch, &ours, &base)?,
            _ => install(&THIS, &[], arch, &ours, &base)?,
        };
        // Our packages' files, and what install scripts made: all root's.
        let known = spec_names(&spec);
        let mut rest = String::new();
        add_spec(&base, &base, &known, &mut rest)?;
        spec.push_str(&rest);
        (base, spec)
    } else {
        stage_kernel(&images, &stage)?;
        let release = match root {
            Root::Update => crate::base::BEFORE,
            _ => crate::base::RELEASE,
        };
        let spec = fs::read_to_string(crate::base::spec_of(release, arch)?)?;
        (crate::base::full_of(release, arch)?, spec)
    };
    let hints = stage.join(KERNEL_DIR).join(crate::module::HINTS);
    if root == Root::Multiuser {
        // The test driver's module beside the others, for `devmatch` to load: FreeBSD 15.1's
        // reads only the first `linker.hints` on the module path, so it has to be in that one.
        let test = crate::module::TEST_MODULE;
        for (_, path) in images.modules.iter().filter(|(m, _)| m.name == test) {
            fs::copy(path, stage.join(format!("{KERNEL_DIR}/{test}.ko")))?;
        }
        let mut files = Vec::new();
        for entry in fs::read_dir(stage.join(KERNEL_DIR))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".ko") {
                files.push((name, fs::read(entry.path())?));
            }
        }
        fs::write(&hints, crate::hints::linker_hints(&files)?)?;
    }
    let (efi_label, root_label) = root.labels();
    let mut table = fstab(efi_label, root_label);
    if matches!(root, Root::Stick | Root::Medium) {
        // A stick is slow to write and wears out.
        table.push_str("tmpfs\t\t\t/tmp\t\ttmpfs\trw,mode=1777\t0\t0\n");
    }
    if root == Root::Medium {
        // The live medium is never written (docs/system/installer.md §3): the root and
        // the ESP read-only, the writable directories in memory ([`stage_live`]).
        table = table
            .replace("\tufs\trw\t", "\tufs\tro\t")
            .replace("\tmsdosfs\trw,", "\tmsdosfs\tro,");
    }
    if zfs {
        // The root comes from the pool, not from the table.
        table = format!(
            "# Device\t\tMountpoint\tFStype\tOptions\tDump\tPass#\n/dev/gpt/{efi_label}\t/boot/efi\tmsdosfs\trw,failok\t2\t2\n"
        );
        // A ZFS root needs its module and the pool's cache-free import (docs/storage/zfs.md).
        fs::create_dir_all(stage.join("boot"))?;
        fs::write(stage.join("boot/loader.conf"), "zfs_load=\"YES\"\n")?;
    }
    fs::write(stage.join("etc/fstab"), table)?;
    if !matches!(root, Root::Tests | Root::ZfsTests) {
        let files = if matches!(root, Root::Net | Root::Update) {
            crate::net::installed_files(&base)?
        } else if matches!(root, Root::Board | Root::Machine) {
            crate::net::board_files(&base, authorized_key.unwrap_or_default())?
        } else if matches!(root, Root::Stick | Root::Medium) {
            crate::net::stick_files(&base, authorized_key.unwrap_or_default())?
        } else {
            crate::multiuser::installed_files(&base)?
        };
        for (path, mode, data) in files {
            let dst = stage.join(path);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&dst, data)?;
            fs::set_permissions(&dst, fs::Permissions::from_mode(mode))?;
        }
        // sshd refuses keys in a directory others can read.
        let ssh = stage.join("root/.ssh");
        if ssh.is_dir() {
            fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700))?;
        }
    }
    if tests {
        stage_tests(arch, root, &dir, name, &stage)?;
    }
    if root.upgrade() {
        stage_upgrade(arch, opts, &stage)?;
    }
    if root == Root::UpgradeZfs {
        // As bsdinstall leaves a system on a pool.
        let conf = stage.join("etc/rc.conf");
        let text = fs::read_to_string(&conf)? + "zfs_enable=\"YES\"\n";
        fs::write(&conf, text)?;
    }
    if root == Root::Packages {
        util::run(
            std::process::Command::new("cp")
                .arg("-R")
                .arg(crate::package::repository(arch, opts)?)
                .arg(stage.join("repo")),
        )?;
        stage_pkg(&inputs_dir(arch)?.join("packages"), &stage)?;
    }
    if root == Root::Medium {
        // The EFI partition of an installed disk, whose command line the installer completes.
        let disk = make_disk(
            arch,
            &Contents {
                loader: &loader,
                kernel: None,
                cmdline,
                md: None,
                ufs: None,
                zfs: false,
                labels: Root::Release.labels(),
            },
        )?;
        let at = usize::try_from(ESP_FIRST_LBA)? * gpt::SECTOR;
        let ours = crate::package::repository(arch, opts)?;
        stage_installer(arch, &disk[at..at + ESP_BYTES], ours, &stage)?;
        stage_live(arch, &dir, &stage)?;
    }
    // `ABYSS_ROOT_TREE=DIR`: a tree laid over the root of a development image (packages
    // unpacked under `usr/local`, firmware a board needs), all of it root's.
    if let Some(tree) = std::env::var_os("ABYSS_ROOT_TREE").filter(|t| !t.is_empty()) {
        let tree = PathBuf::from(tree);
        if !tree.is_dir() {
            return Err(format!("ABYSS_ROOT_TREE: {} is not a directory", tree.display()).into());
        }
        util::run(
            std::process::Command::new("cp")
                .arg("-R")
                .arg(tree.join("."))
                .arg(&stage),
        )?;
    }
    // Owners and modes for what the base's specification lacks.
    let known = spec_names(&base_spec);
    // Entries without flags get none: makefs would otherwise copy the
    // extracted files' own, and ZFS (the build server's) marks every new
    // file `uarch`, which an installed root has not.
    let (signature, entries) = base_spec
        .split_once('\n')
        .filter(|(first, _)| first.starts_with("#mtree"))
        .unwrap_or(("#mtree", &base_spec));
    let mut spec = format!("{signature}\n/set flags=none\n{entries}");
    add_spec(&stage, &stage, &known, &mut spec)?;
    let spec_path = dir.join(format!("{name}.mtree"));
    fs::write(&spec_path, spec)?;

    let img = dir.join(format!("{name}.img"));
    let _ = fs::remove_file(&img);
    if zfs {
        // A pool of one disk with the boot environment `abzroot/ROOT/default`, as FreeBSD's
        // installer lays it out; the staged tree and the base go in it.
        util::run(
            std::process::Command::new("makefs")
                .args(["-t", "zfs", "-s", if root.upgrade() { "5g" } else { "3g" }])
                .args([
                    "-o",
                    "poolname=abzroot,ashift=12,rootpath=/,bootfs=abzroot/ROOT/default",
                ])
                .args(["-o", "fs=abzroot;mountpoint=none"])
                .args(["-o", "fs=abzroot/ROOT;mountpoint=none"])
                .args(["-o", "fs=abzroot/ROOT/default;mountpoint=/"])
                .arg("-F")
                .arg(&spec_path)
                .arg(&img)
                .arg(&base)
                .arg(&stage),
        )?;
    } else {
        util::run(
            std::process::Command::new("makefs")
                .args(["-t", "ffs", "-o", "version=2,softupdates=1"])
                // Room for the tests to write; in the kyua root, also for the
                // packages its harness adds (Python, Perl: about 350 MB in
                // 10,000 files). `-b` counts bytes.
                .args(match root {
                    Root::Kyua => ["-b", "1g", "-f", "30000"],
                    // `pkg` keeps the packages it fetches, and writes the new files first.
                    Root::Upgrade | Root::Update => ["-b", "2g", "-f", "50000"],
                    // `ABYSS_ROOT_FREE=6g`: room for a package set (a graphics
                    // stack is a few gigabytes), for a development image.
                    _ => match std::env::var("ABYSS_ROOT_FREE") {
                        Ok(v) if !v.is_empty() => {
                            ["-b", Box::leak(v.into_boxed_str()) as &str, "-f", "100000"]
                        }
                        _ => ["-b", "25%", "-f", "25%"],
                    },
                })
                .arg("-F")
                .arg(&spec_path)
                .arg(&img)
                .arg(&base)
                .arg(&stage),
        )?;
    }
    let ufs = read(&img)?;
    fs::remove_file(&img)?;
    let cmdline = match root {
        Root::Tests | Root::ZfsTests => with_shell(cmdline),
        Root::Installed
        | Root::Net
        | Root::Kyua
        | Root::Board
        | Root::Release
        | Root::Stick
        | Root::Machine
        | Root::Multiuser
        | Root::Packages
        | Root::Pkgbase
        | Root::Upgrade
        | Root::UpgradeZfs
        | Root::Update
        | Root::Medium => cmdline.to_owned(),
    };
    let disk = make_disk(
        arch,
        &Contents {
            loader: &loader,
            kernel: None,
            cmdline: &cmdline,
            md: None,
            ufs: Some(&ufs),
            zfs,
            labels: root.labels(),
        },
    )?;
    let path = dir.join(match root {
        Root::Tests => "disk-ufs.img",
        Root::ZfsTests => "disk-zfs.img",
        Root::Installed => "disk-installed.img",
        Root::Net => "disk-net.img",
        Root::Kyua => "disk-kyua.img",
        Root::Board => "disk-board.img",
        Root::Release => "disk-release.img",
        Root::Stick => "disk-stick.img",
        Root::Machine => "disk-machine.img",
        Root::Multiuser => "disk-multiuser-root.img",
        Root::Packages => "disk-packages.img",
        Root::Pkgbase => "disk-pkgbase.img",
        Root::Upgrade => "disk-upgrade.img",
        Root::UpgradeZfs => "disk-upgrade-zfs.img",
        Root::Update => "disk-update.img",
        Root::Medium => "disk-medium.img",
    });
    fs::write(&path, &disk)?;
    Ok(path)
}

/// A system all of packages: FreeBSD's base, and our kernel and loader ([`Root::Pkgbase`]).
pub(crate) fn build_pkgbase_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Pkgbase, None)
}

/// A system all of the packages of the release before, and the packages to upgrade it with
/// ([`Root::Upgrade`]).
pub(crate) fn build_upgrade_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Upgrade, None)
}

/// That on a pool, with FreeBSD's kernel beside ours ([`Root::UpgradeZfs`]).
pub(crate) fn build_upgrade_zfs_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::UpgradeZfs, None)
}

/// A system of the release before, from `base.txz`, for `freebsd-update` ([`Root::Update`]).
pub(crate) fn build_update_root(
    arch: Arch,
    opts: build::Options,
    cmdline: &str,
) -> Result<PathBuf> {
    ufs_root(arch, opts, cmdline, Root::Update, None)
}

/// This release's packages and ours, and the configuration that names them, onto the stage of a
/// system to upgrade.
fn stage_upgrade(arch: Arch, opts: build::Options, stage: &std::path::Path) -> Result<()> {
    for (from, name) in [
        (crate::pkgrepo::AFTER.repository(arch)?, "repo-base"),
        (crate::package::repository(arch, opts)?, "repo"),
    ] {
        util::run(
            std::process::Command::new("cp")
                .arg("-R")
                .arg(from)
                .arg(stage.join(name)),
        )?;
    }
    let repos = stage.join("usr/local/etc/pkg/repos");
    fs::create_dir_all(&repos)?;
    let at = |name| std::path::Path::new("/").join(name);
    fs::write(
        repos.join("FreeBSD.conf"),
        format!(
            "{}FreeBSD-ports: {{ enabled: no }}\nFreeBSD-ports-kmods: {{ enabled: no }}\n",
            crate::pkgrepo::repositories(&at("repo-base"), &at("repo"))
        ),
    )?;
    Ok(())
}

/// Where the medium's inputs are made (`installer/tools/medium-inputs`),
/// on the build server.
fn inputs_dir(arch: Arch) -> Result<PathBuf> {
    let home = std::env::var("HOME").map_err(|_| "no HOME")?;
    Ok(PathBuf::from(home)
        .join("abyss/installer-inputs")
        .join(arch.freebsd_name()))
}

/// [`inputs_dir`], with all the medium needs in it.
fn installer_inputs(arch: Arch) -> Result<PathBuf> {
    let dir = inputs_dir(arch)?;
    if !dir.join("bundle/abyss-install").is_file()
        || !dir.join("packages/packagesite.pkg").is_file()
        || !dir.join("firmware").is_file()
    {
        return Err(format!(
            "{} lacks abyss-install, the packages or the firmware list: run installer/tools/medium-inputs {}",
            dir.display(),
            arch.freebsd_name()
        )
        .into());
    }
    Ok(dir)
}

/// The installer onto the medium's stage (docs/system/installer.md §4.5):
/// `abyss-install` with its libraries in `/usr/local/libexec/abyss-install`
/// and a command in `/usr/local/sbin`; under `/usr/local/share/abyss-install`
/// the EFI partition an install gets (`esp`), the packages of its system
/// (`ours` and FreeBSD's) and the desktops', and what names them; and
/// `pkg-static` from the repository's own `pkg`, which `pkg(7)`, base's
/// bootstrap, would otherwise fetch from the network.
fn stage_installer(arch: Arch, esp: &[u8], ours: PathBuf, stage: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let inputs = installer_inputs(arch)?;
    const SHARE: &str = "usr/local/share/abyss-install";
    let share = stage.join(SHARE);
    let libexec = stage.join("usr/local/libexec/abyss-install");
    fs::create_dir_all(&share)?;
    fs::create_dir_all(&libexec)?;
    fs::create_dir_all(stage.join("usr/local/sbin"))?;
    for entry in fs::read_dir(inputs.join("bundle"))? {
        let entry = entry?;
        fs::copy(entry.path(), libexec.join(entry.file_name()))?;
    }
    let command = stage.join("usr/local/sbin/abyss-install");
    fs::write(
        &command,
        "#!/bin/sh\n# The installer's root service (docs/system/installer.md §4.1).\n\
         exec /usr/local/libexec/abyss-install/abyss-install \"$@\"\n",
    )?;
    fs::set_permissions(&command, fs::Permissions::from_mode(0o755))?;
    fs::write(share.join("esp.img"), esp)?;
    // The system: FreeBSD's packages, with their signature, and ours.
    for (from, name) in [
        (crate::pkgrepo::THIS.repository(arch)?, "base-packages"),
        (ours, "abyss-packages"),
    ] {
        util::run(
            std::process::Command::new("cp")
                .arg("-R")
                .arg(from)
                .arg(share.join(name)),
        )?;
    }
    fs::write(
        share.join("base"),
        format!(
            "{}\nAbyssBSD-kernel\n{}",
            crate::pkgrepo::BASE.replace(',', "\n"),
            crate::package::public_package()
        ),
    )?;
    util::run(
        std::process::Command::new("cp")
            .arg("-R")
            .arg(inputs.join("packages"))
            .arg(share.join("packages")),
    )?;
    fs::create_dir_all(share.join("repos"))?;
    fs::write(
        share.join("repos/medium.conf"),
        format!(
            "# The medium's own packages; nothing is fetched (docs/system/installer.md §4.5).\n\
             medium: {{ url: \"file:///{SHARE}/packages\", signature_type: \"none\", enabled: yes }}\n{}",
            crate::pkgrepo::repositories(
                &std::path::Path::new("/").join(SHARE).join("base-packages"),
                &std::path::Path::new("/").join(SHARE).join("abyss-packages"),
            )
        ),
    )?;
    fs::write(share.join("system"), "pkg\ndoas\n")?;
    // The firmware packages the medium carries: an install gets those fwget(8)
    // names for its machine (bsdinstall's firmware step).
    fs::copy(inputs.join("firmware"), share.join("firmware"))?;
    // The system carries zfs.ko, so it can be installed on a pool (docs/system/installer.md §4.4).
    fs::write(share.join("layouts"), "ufs\nzfs\nencrypted-zfs\n")?;
    // A desktop is offered when its package is in the repository; pkg
    // brings what it needs from there.
    fs::create_dir_all(share.join("desktops"))?;
    // Ours are in `All`, those `pkg fetch` brought in `All/Hashed`.
    let mut names = Vec::new();
    for dir in ["packages/All", "packages/All/Hashed"] {
        for entry in fs::read_dir(share.join(dir))? {
            names.push(entry?.file_name().to_string_lossy().into_owned());
        }
    }
    let carries = |name: &str| {
        names.iter().any(|n| {
            n.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        })
    };
    if carries("otorongo-") {
        fs::write(share.join("desktops/otorongo"), "otorongo\n")?;
    }
    // Its own package is with the kernel's; the medium's have FreeBSD's part of it.
    if carries("sway-") {
        fs::write(share.join("desktops/sway"), "AbyssBSD-sway\n")?;
    }
    stage_pkg(&share.join("packages"), stage)
}

/// `pkg-static` from the `pkg` of repository `packages`: `pkg(7)`, base's bootstrap, would fetch it.
fn stage_pkg(packages: &std::path::Path, stage: &std::path::Path) -> Result<()> {
    let pkg = fs::read_dir(packages.join("All/Hashed"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("pkg-"))
        })
        .ok_or("the installer's packages have no pkg")?;
    util::run(
        std::process::Command::new("tar")
            .arg("-xf")
            .arg(&pkg)
            .arg("-C")
            .arg(stage)
            .arg("/usr/local/sbin/pkg-static"),
    )?;
    Ok(())
}

/// `rc.conf`'s lines for the live session: the root stays read-only, the
/// `live` account ([`LIVE_RC`]) is logged in to Otorongo with the Installer
/// open, and `abyss-install --serve` answers it (docs/system/installer.md §3, §4.6).
const LIVE_RC_CONF: &str = "root_rw_mount=\"NO\"\n\
    abyss_live_enable=\"YES\"\n\
    abyss_install_enable=\"YES\"\n\
    abyss_install_user=\"live\"\n\
    seatd_enable=\"YES\"\n\
    otorongo_session_enable=\"YES\"\n\
    otorongo_session_user=\"live\"\n\
    otorongo_session_autologin=\"YES\"\n\
    otorongo_settings_helper_enable=\"YES\"\n\
    otorongo_authd_enable=\"YES\"\n";

/// Where the medium keeps the window.
pub(crate) const INSTALLER_APP: &str = "usr/local/Applications/Utilities/Installer.app";

/// `rc.d/abyss_live`: the live session's account, made at each boot in the
/// memory `/etc` and `/var`, with the Installer as its login item.
const LIVE_RC: &str = r#"#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PROVIDE: abyss_live
# REQUIRE: FILESYSTEMS var tmp
# BEFORE: LOGIN
#
# The live medium's session account (docs/system/installer.md §3): made at each boot,
# since /etc and /var are in memory; no password, logged in automatically.

. /etc/rc.subr

name="abyss_live"
rcvar="abyss_live_enable"
start_cmd="abyss_live_start"
stop_cmd=":"

abyss_live_start()
{
	/usr/sbin/pw usershow live >/dev/null 2>&1 && return 0
	/bin/mkdir -p /var/home
	/usr/sbin/pw useradd live -c "AbyssBSD Live" -d /var/home/live -m -G video -s /bin/sh -h -
	/bin/mkdir -p /var/home/live/.config
	/bin/cat > /var/home/live/.config/org.otorongo.loginwindow.plist <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>AutoLaunchedApplicationDictionary</key><array>
<dict><key>Path</key><string>/%APP%/Contents/FreeBSD/Installer</string></dict>
</array></dict></plist>
PLIST
	/usr/sbin/chown -R live:live /var/home/live/.config
}

load_rc_config $name
run_rc_command "$1"
"#;

/// `rc.d/abyss_install`: `abyss-install --serve` (docs/system/installer.md §4.6).
const INSTALL_RC: &str = r#"#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PROVIDE: abyss_install
# REQUIRE: LOGIN abyss_live
# BEFORE: otorongo_session
# KEYWORD: shutdown
#
# abyss_install_enable (bool): YES serves /var/run/abyss-install.sock.
# abyss_install_user (string): the one account besides root that may install.

. /etc/rc.subr

name="abyss_install"
rcvar="abyss_install_enable"

load_rc_config $name

: ${abyss_install_enable:="NO"}
: ${abyss_install_user:=""}

# rc.subr would run the service through su(1) as ${name}_user: the account is
# the service's argument here, and the service is root's.
serves="${abyss_install_user}"
unset abyss_install_user

pidfile="/var/run/${name}.pid"
procname="/usr/local/libexec/abyss-install/abyss-install"
command="/usr/sbin/daemon"
command_args="-f -p ${pidfile} -o /var/log/abyss-install.log ${procname} --serve ${serves:+--user ${serves}}"

run_rc_command "$1"
"#;

/// The firmware packages the installer inputs carry (`installer-inputs/<arch>/firmware`).
fn firmware_packages(inputs: &std::path::Path) -> Result<Vec<String>> {
    Ok(fs::read_to_string(inputs.join("firmware"))?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

/// The live medium (docs/system/installer.md §3, I.4e2), over what
/// [`stage_installer`] staged: Otorongo installed from the medium's own
/// repository, the window, the session's account and services, and a
/// read-only root whose `/etc` is copied into memory at boot by FreeBSD's
/// `rc.initdiskless` (`/etc/diskless`, `/conf/base/etc`); `/var` and `/tmp`
/// are memory file systems by `rc`'s defaults (`varmfs`, `tmpmfs`) once the
/// root is not writable.
fn stage_live(arch: Arch, dir: &std::path::Path, stage: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let full = crate::base::full(arch)?;
    let inputs = installer_inputs(arch)?;
    // `pkg -r` as this user: the packages' scripts make their users and
    // groups with `pw -R`, which needs the root's account files. makefs will
    // not merge a file the base has too, so they leave the stage afterwards
    // for `/conf/base/etc`, which becomes `/etc`.
    const ACCOUNTS: [&str; 5] = ["group", "master.passwd", "passwd", "pwd.db", "spwd.db"];
    let etc = stage.join("etc");
    for f in ACCOUNTS {
        fs::copy(full.join("etc").join(f), etc.join(f))?;
        fs::set_permissions(etc.join(f), fs::Permissions::from_mode(0o600))?;
    }
    let work = dir.join("medium-pkg");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(work.join("repos"))?;
    let share = stage.join("usr/local/share/abyss-install");
    fs::write(
        work.join("repos/medium.conf"),
        format!(
            "medium: {{ url: \"file://{}\", signature_type: \"none\", enabled: yes }}\n",
            share.join("packages").display()
        ),
    )?;
    let abi = match arch {
        Arch::X86_64 => "FreeBSD:15:amd64",
        Arch::Aarch64 => "FreeBSD:15:aarch64",
        Arch::Riscv64 => "FreeBSD:15:riscv64",
    };
    let out = std::process::Command::new("pkg")
        .args(["-o", "INSTALL_AS_USER=yes", "-o", &format!("ABI={abi}")])
        .args(["-o", "OSVERSION=1500000", "-o", "IGNORE_OSVERSION=yes"])
        .arg("-o")
        .arg(format!("REPOS_DIR={}", work.join("repos").display()))
        .arg("-o")
        .arg(format!("PKG_CACHEDIR={}", work.join("cache").display()))
        .arg("-r")
        .arg(stage)
        .args(["install", "-y", "-q", "otorongo"])
        // Every firmware package carried, so the medium's own GPU has its
        // display firmware (a mode change needs it) whatever the machine.
        .args(firmware_packages(&inputs)?)
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "installing otorongo on the medium: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    let _ = fs::remove_dir_all(&work);
    run_triggers(stage)?;
    // The window, which lsd lists with the other utilities.
    let app = stage.join(INSTALLER_APP);
    fs::create_dir_all(app.parent().ok_or("no parent")?)?;
    util::run(
        std::process::Command::new("cp")
            .arg("-R")
            .arg(inputs.join("Installer.app"))
            .arg(&app),
    )?;
    let rc_d = stage.join("usr/local/etc/rc.d");
    fs::create_dir_all(&rc_d)?;
    for (name, text) in [
        (
            "abyss_live",
            LIVE_RC.replace("/%APP%", &format!("/{INSTALLER_APP}")),
        ),
        ("abyss_install", INSTALL_RC.to_owned()),
    ] {
        fs::write(rc_d.join(name), text)?;
        fs::set_permissions(rc_d.join(name), fs::Permissions::from_mode(0o755))?;
    }
    // abyss-install's mount point: the root cannot make it at run time.
    fs::create_dir_all(stage.join("mnt/abyss-install"))?;
    let rc = etc.join("rc.conf");
    let mut text = fs::read_to_string(&rc)?;
    text.push_str(LIVE_RC_CONF);
    fs::write(&rc, text)?;
    // rc runs rc.initdiskless when /etc/diskless exists.
    fs::write(etc.join("diskless"), "")?;
    // `/conf/base/etc`: the base's `/etc` with the stage's over it.
    let conf = stage.join("conf/base/etc");
    fs::create_dir_all(&conf)?;
    for from in [full.join("etc"), etc.clone()] {
        util::run(
            std::process::Command::new("cp")
                .arg("-Rp")
                .arg(format!("{}/.", from.display()))
                .arg(&conf),
        )?;
    }
    // In 512-byte sectors, as `rc.initdiskless` reads it: 32 MiB of tmpfs.
    fs::write(conf.join("md_size"), "65536\n")?;
    // Whatever of base's the packages changed (the accounts, `shells`) lives on
    // in `/conf/base/etc` only: makefs will not merge a file both trees have.
    remove_base_files(&full.join("etc"), &etc)?;
    Ok(())
}

/// What the packages' triggers would have done: `pkg` only notes them when it
/// installs into another root, to be run from inside it (`pkg triggers`), and
/// this user may not `chroot(2)`. They build the databases of file types,
/// icons, picture formats and settings, without which no GTK program starts.
/// The databases are the same on every architecture, so this machine's copies
/// of the programs make them. A trigger not known here is an error.
fn run_triggers(stage: &std::path::Path) -> Result<()> {
    use std::process::Command;
    let local = stage.join("usr/local");
    let deferred = stage.join("var/db/pkg/triggers");
    for e in fs::read_dir(&deferred)? {
        let path = e?.path();
        let text = fs::read_to_string(&path)?;
        // The script follows the paths that set it off.
        let script = text.split_once("--end args").map_or(&*text, |(_, s)| s);
        let program = script
            .split_once("pkg.exec({\"/usr/local/bin/")
            .and_then(|(_, s)| s.split_once('"'))
            .map(|(name, _)| name);
        match program {
            Some("update-mime-database") => {
                util::run(Command::new("update-mime-database").arg(local.join("share/mime")))?;
            }
            Some("glib-compile-schemas") => {
                util::run(
                    Command::new("glib-compile-schemas").arg(local.join("share/glib-2.0/schemas")),
                )?;
            }
            Some("gtk-update-icon-cache") => {
                for theme in fs::read_dir(local.join("share/icons"))? {
                    util::run(
                        Command::new("gtk-update-icon-cache")
                            .args(["-q", "-t", "-f"])
                            .arg(theme?.path()),
                    )?;
                }
            }
            Some("gdk-pixbuf-query-loaders") => {
                // It loads each module to ask it, so this machine's modules
                // answer for the stage's, by the same paths.
                let dir = "lib/gdk-pixbuf-2.0/2.10.0";
                let mut modules = Vec::new();
                for m in fs::read_dir(local.join(dir).join("loaders"))? {
                    let name = m?.file_name();
                    if name.as_encoded_bytes().ends_with(b".so") {
                        let here = std::path::Path::new("/usr/local")
                            .join(dir)
                            .join("loaders")
                            .join(name);
                        if !here.is_file() {
                            return Err(format!("this machine lacks {}", here.display()).into());
                        }
                        modules.push(here);
                    }
                }
                modules.sort();
                let out = Command::new("gdk-pixbuf-query-loaders")
                    .args(&modules)
                    .output()?;
                if !out.status.success() {
                    return Err("gdk-pixbuf-query-loaders failed".into());
                }
                fs::write(local.join(dir).join("loaders.cache"), out.stdout)?;
            }
            // Fonts are listed in `/var`, which the live medium has in memory,
            // and by each program that finds no list. No package on the medium
            // has a GIO module, and GIO wants no list of none.
            Some("fc-cache" | "gio-querymodules") => {}
            other => {
                return Err(format!(
                    "{}: a package's trigger this does not know ({other:?})",
                    path.display()
                )
                .into());
            }
        }
    }
    fs::remove_dir_all(&deferred)?;
    Ok(())
}

/// Removes from `stage` every file that `base` has at the same path.
fn remove_base_files(base: &std::path::Path, stage: &std::path::Path) -> Result<()> {
    for e in fs::read_dir(stage)? {
        let e = e?;
        let (b, path) = (base.join(e.file_name()), e.path());
        if e.file_type()?.is_dir() {
            if b.is_dir() {
                remove_base_files(&b, &path)?;
            }
        } else if b.symlink_metadata().is_ok() {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// The test programs and their tools, onto a root's stage.
fn stage_tests(
    arch: Arch,
    root: Root,
    dir: &std::path::Path,
    name: &str,
    stage: &std::path::Path,
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(stage.join(STATIC_TOOLS))?;
    if let Some(md) = crate::base::md_image(arch, &[])? {
        let tar = dir.join(format!("{name}-md.tar"));
        fs::write(&tar, md)?;
        util::run(
            std::process::Command::new("tar")
                .arg("-xf")
                .arg(&tar)
                .arg("-C")
                .arg(stage)
                .arg("usr/tests"),
        )?;
        fs::remove_file(&tar)?;
    }
    for (name, bin) in crate::base::static_tools(arch)? {
        fs::copy(&bin, stage.join(STATIC_TOOLS).join(name))?;
    }
    // FreeBSD's own tests of what has landed, from `tests.txz`, or all
    // of them.
    if root == Root::Kyua {
        util::run(
            std::process::Command::new("cp")
                .arg("-R")
                .arg(crate::base::tests(arch)?.join("usr/tests/."))
                .arg(stage.join("usr/tests")),
        )?;
    }
    for dir in FREEBSD_TESTS.iter().filter(|_| root != Root::Kyua) {
        let dst = stage.join(dir);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        util::run(
            std::process::Command::new("cp")
                .arg("-R")
                .arg(crate::base::tests(arch)?.join(dir))
                .arg(&dst),
        )?;
    }
    // The differential scenarios and their helpers.
    crate::diff::stage(arch, stage)?;
    // The user tests again, dynamically linked.
    let dynamic = stage.join(DYNAMIC_TESTS);
    fs::create_dir_all(&dynamic)?;
    for (name, bin) in crate::base::dynamic_user_tests(arch, &dir.join("user-dynamic"))? {
        fs::copy(&bin, dynamic.join(name))?;
    }
    {
        let shim = stage.join(STATIC_TOOLS).join("openssl");
        fs::write(&shim, OPENSSL_MD5)?;
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o555))?;
        let atf = stage.join(STATIC_TOOLS).join("run-atf");
        let dirs: Vec<String> = atf_only()
            .unwrap_or_else(|| FREEBSD_TESTS.iter().map(|d| (*d).to_owned()).collect())
            .iter()
            .map(|d| format!("/{d}"))
            .collect();
        // kyua's 300 seconds, unless `ABYSS_ATF_TIMEOUT` (while working
        // on a feature) says otherwise.
        let timeout = std::env::var("ABYSS_ATF_TIMEOUT")
            .ok()
            .filter(|t| t.parse::<u32>().is_ok())
            .unwrap_or_else(|| "300".into());
        fs::write(
            &atf,
            RUN_ATF
                .replace("@DIRS@", &dirs.join(" "))
                .replace("@TIMEOUT@", &timeout),
        )?;
        fs::set_permissions(&atf, fs::Permissions::from_mode(0o555))?;
    }
    util::run(
        std::process::Command::new("cp")
            .arg("-R")
            .arg(crate::base::pjdfstest_suite(arch)?)
            .arg(stage.join(PJDFSTEST)),
    )?;
    // What the root should hold, for its `mtree` to check.
    let tools = stage.join(STATIC_TOOLS);
    fs::copy(crate::base::spec(arch)?, tools.join("base.mtree"))?;
    fs::copy(crate::base::data_spec(arch)?, tools.join("base-data.mtree"))?;
    Ok(())
}

/// The paths an mtree specification has.
fn spec_names(spec: &str) -> std::collections::HashSet<&str> {
    spec.lines()
        .filter_map(|l| l.split_ascii_whitespace().next())
        .collect()
}

/// The kernel, the release's modules and their hints, in the kernel's directory of `stage`.
fn stage_kernel(images: &build::Images, stage: &std::path::Path) -> Result<()> {
    let dir = stage.join(KERNEL_DIR);
    fs::create_dir_all(&dir)?;
    fs::copy(&images.kernel, dir.join("kernel"))?;
    // Every root has the release's modules, ZFS among them (the test root's pjdfstest runs on a
    // pool, docs/storage/zfs.md §10).
    for (module, path) in images.modules.iter().filter(|(m, _)| !m.test) {
        fs::copy(path, dir.join(format!("{}.ko", module.name)))?;
    }
    // What `devmatch` chooses a module by (docs/drivers/modules.md §8.2).
    let hints = crate::module::HINTS;
    fs::copy(images.kernel.with_file_name(hints), dir.join(hints))?;
    Ok(())
}

/// Appends to `spec` an entry, root's, for everything under `at` (within
/// `stage`) that `known` lacks.
fn add_spec(
    stage: &std::path::Path,
    at: &std::path::Path,
    known: &std::collections::HashSet<&str>,
    spec: &mut String,
) -> Result<()> {
    use std::fmt::Write as _;
    use std::os::unix::fs::PermissionsExt;
    let mut entries: Vec<_> = fs::read_dir(at)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for e in entries {
        let path = e.path();
        let rel = path.strip_prefix(stage).map_err(|e| e.to_string())?;
        let name = format!("./{}", mtree_name(rel.as_os_str().as_encoded_bytes()));
        let meta = e.metadata()?;
        if !known.contains(name.as_str()) {
            let mode = meta.permissions().mode() & 0o7777;
            // `tests.txz` has symbolic links.
            let kind = if meta.is_dir() {
                "dir".to_owned()
            } else if meta.is_symlink() {
                let to = fs::read_link(&path)?;
                format!(
                    "link link={}",
                    mtree_name(to.as_os_str().as_encoded_bytes())
                )
            } else {
                "file".to_owned()
            };
            let _ = writeln!(
                spec,
                "{name} type={kind} mode={mode:o} uid=0 gid=0 flags=none"
            );
        }
        if meta.is_dir() {
            add_spec(stage, &path, known, spec)?;
        }
    }
    Ok(())
}

/// A path as an mtree specification writes it (`vis(3)`'s octal escapes, as
/// `mtree -c` does): a space, a `#`, a backslash, and any byte that is not a
/// printable ASCII character becomes `\ooo`, so a name such as
/// `Activity Monitor.app` stays one word.
pub(crate) fn mtree_name(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_graphic() && b != b'#' && b != b'\\' {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("\\{b:03o}"));
        }
    }
    out
}

/// The byte range of the UFS2 partition on a disk image
/// [`build_ufs_root`] made.
pub(crate) fn ufs_partition(disk: &std::path::Path) -> Result<std::ops::Range<u64>> {
    let p = table(disk)?
        .into_iter()
        .find(|p| p.type_guid == gpt::types::FREEBSD_UFS)
        .ok_or("no freebsd-ufs partition")?;
    Ok(byte_range(&p))
}

/// The byte range of each partition on a disk image, in the table's order.
pub(crate) fn partitions(disk: &std::path::Path) -> Result<Vec<std::ops::Range<u64>>> {
    Ok(table(disk)?.iter().map(byte_range).collect())
}

fn byte_range(p: &gpt::Partition) -> std::ops::Range<u64> {
    let sector = gpt::SECTOR as u64;
    p.first_lba * sector..(p.last_lba + 1) * sector
}

/// The partitions in a disk image's GPT.
fn table(disk: &std::path::Path) -> Result<Vec<gpt::Partition>> {
    let mut f = fs::File::open(disk).map_err(|e| format!("{}: {e}", disk.display()))?;
    let mut head = vec![0u8; 34 * gpt::SECTOR];
    std::io::Read::read_exact(&mut f, &mut head)?;
    let h = gpt::PrimaryHeader::read(&head[gpt::SECTOR..2 * gpt::SECTOR])
        .map_err(|e| format!("GPT: {e:?}"))?;
    let at = usize::try_from(h.entries_lba).unwrap_or(0) * gpt::SECTOR;
    let len = h.entries_len;
    let table = gpt::Table::from_parts(&h, head.get(at..at + len).ok_or("GPT entries")?)
        .map_err(|e| format!("GPT: {e:?}"))?;
    Ok(table.partitions().collect())
}

/// Reads a file from the ESP of a disk image `build` made.
pub(crate) fn read_esp_file(disk: &std::path::Path, path: &str) -> Result<Vec<u8>> {
    let bytes = fs::read(disk).map_err(|e| format!("{}: {e}", disk.display()))?;
    let start = usize::try_from(ESP_FIRST_LBA).unwrap_or(0) * gpt::SECTOR;
    let esp = bytes
        .get(start..start + ESP_BYTES)
        .ok_or("disk image too small")?;
    let v = fat::Volume::open(esp).map_err(|e| format!("ESP: {e:?}"))?;
    v.read_file(path)
        .map_err(|e| format!("ESP {path}: {e:?}").into())
}

/// The spare partition of a ZFS root's disk.
const SPARE_BYTES: usize = 512 * MIB;

/// A GUID derived from a stable name, so rebuilt images are identical.
fn stable_guid(name: &str) -> guid::Guid {
    let mut bytes = [0u8; 16];
    for (salt, chunk) in (0u8..).zip(bytes.as_chunks_mut::<4>().0) {
        let mut c = crc::Crc32::new();
        c.update(name.as_bytes());
        c.update(&[salt]);
        *chunk = c.finish().to_le_bytes();
    }
    guid::Guid::v8_from_bytes(bytes)
}

fn make_disk(arch: Arch, contents: &Contents<'_>) -> Result<Vec<u8>> {
    let esp_sectors = (ESP_BYTES / gpt::SECTOR) as u64;
    // A stick sits beside disks other images were copied to, and no two
    // partitions of one machine may share a GUID (`/dev/gptid`).
    let image = if contents.labels == Root::Stick.labels() {
        format!("abyss-{arch}-stick")
    } else {
        format!("abyss-{arch}")
    };
    let esp = gpt::PartitionSpec {
        type_guid: gpt::types::EFI_SYSTEM,
        unique_guid: stable_guid(&format!("{image}-esp")),
        first_lba: ESP_FIRST_LBA,
        last_lba: ESP_FIRST_LBA + esp_sectors - 1,
        attributes: 0,
        name: contents.labels.0,
    };
    // The UFS2 root, 1 MiB-aligned after the ESP; the disk grows to fit
    // it and the backup table.
    let ufs_first = gpt::align_up(ESP_FIRST_LBA + esp_sectors, 2048);
    let ufs_part = contents.ufs.map(|u| gpt::PartitionSpec {
        type_guid: if contents.zfs {
            gpt::types::FREEBSD_ZFS
        } else {
            gpt::types::FREEBSD_UFS
        },
        unique_guid: stable_guid(&format!("{image}-rootfs")),
        first_lba: ufs_first,
        last_lba: ufs_first + (u.len() / gpt::SECTOR) as u64 - 1,
        attributes: 0,
        name: contents.labels.1,
    });
    // A ZFS root's disk has a spare partition after it for the test to make a second pool in.
    let spare_first = contents
        .ufs
        .map(|u| gpt::align_up(ufs_first + (u.len() / gpt::SECTOR) as u64, 2048));
    let spare_sectors = (SPARE_BYTES / gpt::SECTOR) as u64;
    let spare_part = contents
        .zfs
        .then_some(())
        .and(spare_first)
        .map(|first| gpt::PartitionSpec {
            type_guid: gpt::types::FREEBSD_ZFS,
            unique_guid: stable_guid(&format!("{image}-spare")),
            first_lba: first,
            last_lba: first + spare_sectors - 1,
            attributes: 0,
            name: "abzspare",
        });
    let spare_end = spare_part.as_ref().map_or(0, |p| {
        (usize::try_from(p.last_lba).unwrap_or(0) + 1) * gpt::SECTOR
    });
    let bytes = match contents.ufs {
        Some(u) => (usize::try_from(ufs_first).unwrap_or(0) * gpt::SECTOR + u.len() + MIB)
            .next_multiple_of(MIB)
            .max(DISK_BYTES)
            .max((spare_end + MIB).next_multiple_of(MIB)),
        None => DISK_BYTES,
    };
    let mut disk = vec![0u8; bytes];
    let parts: Vec<gpt::PartitionSpec<'_>> = core::iter::once(esp)
        .chain(ufs_part)
        .chain(spare_part)
        .collect();
    gpt::write(&mut disk, stable_guid(&format!("{image}-disk")), &parts)
        .map_err(|e| format!("GPT: {e:?}"))?;
    if let Some(u) = contents.ufs {
        let at = usize::try_from(ufs_first).unwrap_or(0) * gpt::SECTOR;
        disk[at..at + u.len()].copy_from_slice(u);
    }

    let mut root = fat::Dir::new();
    let md = contents.md.map(|m| ("EFI/ABYSS/MD", m));
    let kernel = contents.kernel.map(|k| ("EFI/ABYSS/KERNEL", k));
    for (path, data) in [
        (arch.efi_boot_file(), contents.loader),
        ("EFI/ABYSS/CMDLINE", contents.cmdline.as_bytes()),
    ]
    .into_iter()
    .chain(kernel)
    .chain(md)
    {
        root.insert_file(path, data)
            .map_err(|e| format!("ESP tree ({path}): {e:?}"))?;
    }
    let opts = fat::FormatOptions {
        volume_id: crc::crc32(format!("abyss-{arch}-esp").as_bytes()),
        label: fat::VolumeLabel::new("ABYSS_ESP").map_err(|e| format!("{e:?}"))?,
        hidden_sectors: u32::try_from(ESP_FIRST_LBA).unwrap_or(0),
        timestamp: fat::Timestamp::EPOCH,
    };
    let start = usize::try_from(ESP_FIRST_LBA).unwrap_or(0) * gpt::SECTOR;
    let volume = &mut disk[start..start + ESP_BYTES];
    fat::format(volume, &opts, &root).map_err(|e| format!("FAT32: {e:?}"))?;

    // Read everything back through the parsers before handing it out.
    let table = gpt::Table::read(&disk).map_err(|e| format!("GPT read-back: {e:?}"))?;
    if table.partitions().count()
        != 1 + usize::from(contents.ufs.is_some()) + usize::from(contents.zfs)
    {
        return Err("GPT read-back: wrong partition count".into());
    }
    let v = fat::Volume::open(&disk[start..start + ESP_BYTES])
        .map_err(|e| format!("FAT read-back: {e:?}"))?;
    for (path, data) in core::iter::once((arch.efi_boot_file(), contents.loader)).chain(kernel) {
        if v.read_file(path)
            .map_err(|e| format!("FAT read-back ({path}): {e:?}"))?
            != data
        {
            return Err(format!("FAT read-back: {path} contents differ").into());
        }
    }
    Ok(disk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mtree_names_escape_what_would_split_them() {
        assert_eq!(
            mtree_name(b"usr/local/Applications/Activity Monitor.app"),
            "usr/local/Applications/Activity\\040Monitor.app"
        );
        assert_eq!(
            mtree_name(b"a#b\\c\tc\xc3\xa9"),
            "a\\043b\\134c\\011c\\303\\251"
        );
        assert_eq!(mtree_name(b"etc/rc.conf"), "etc/rc.conf");
    }

    #[test]
    fn images_are_reproducible() {
        let contents = Contents {
            loader: b"MZ fake loader",
            kernel: Some(b"\x7fELF fake kernel"),
            cmdline: "kaslr=0",
            md: Some(b"ustar"),
            ufs: None,
            zfs: false,
            labels: ("efiboot0", "rootfs0"),
        };
        let a = make_disk(Arch::X86_64, &contents).unwrap();
        let b = make_disk(Arch::X86_64, &contents).unwrap();
        assert!(a == b);
        let c = make_disk(Arch::Aarch64, &contents).unwrap();
        assert!(a != c);
    }

    /// A stick beside a disk any other image was copied to: no label and
    /// no GUID twice on the machine.
    #[test]
    fn a_stick_shares_no_name_with_a_disk() {
        let names = |root: Root| {
            let contents = Contents {
                loader: b"MZ fake loader",
                kernel: None,
                cmdline: "",
                md: None,
                ufs: Some(&[0; 2 * MIB]),
                zfs: false,
                labels: root.labels(),
            };
            let disk = make_disk(Arch::X86_64, &contents).unwrap();
            let table = gpt::Table::read(&disk).unwrap();
            let guids: Vec<_> = table.partitions().map(|p| p.unique_guid).collect();
            (root.labels(), guids)
        };
        let ((stick_esp, stick_root), stick_guids) = names(Root::Stick);
        assert_eq!(stick_guids.len(), 2);
        for root in [Root::Release, Root::Board] {
            let ((esp, ufs), guids) = names(root);
            assert!(stick_esp != esp && stick_root != ufs);
            assert!(guids.iter().all(|g| !stick_guids.contains(g)));
        }
    }
}
