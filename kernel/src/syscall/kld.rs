// SPDX-License-Identifier: BSD-2-Clause
//! The `kld*` and `mod*` system calls (FreeBSD's `kern_linker.c` and `kern_module.c`): over what
//! is built into the kernel and answers as a module, and over the files loaded
//! ([`crate::kld`]).

use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use sched::Sleepable;
use sched::lock::SxLock;

use super::SysResult;
use super::path::{at_vnode, user_path};
use crate::fs::Walk;
use crate::kld::Loaded;
use crate::proc::Process;
use crate::uaccess;

/// The loaded files, numbered after the kernel's and the built-in ones'.
fn files() -> &'static SxLock<kld::files::Files<Loaded>> {
    let past = |n: usize| i32::try_from(n + 1).unwrap_or(i32::MAX);
    crate::kld::files(
        past(1 + LOADABLE.len()),
        past(MODULES.len() + LOADABLE.len()),
    )
}

/// Modules built into the kernel, by the names `kldload` takes: the
/// tunnel devices' module and its two aliases (`if_tuntap`, `if_tun`,
/// `if_tap`), the bridge, `epair`, `vlan`, and `md`.
const BUILT_IN: &[&[u8]] = &[
    b"geom_md",
    b"if_epair",
    b"if_bridge",
    b"if_lagg",
    b"if_gif",
    b"if_tuntap",
    b"if_tun",
    b"if_tap",
    b"if_vlan",
];

/// Whether `name` is a module built into the kernel, loaded or not.
fn built_in(name: &[u8]) -> bool {
    MODULES.contains(&name)
}

/// `kldload(file)`. A module built in is `EEXIST`, as FreeBSD answers for one compiled into its
/// kernel; anything else is a file to load, its id returned.
pub(super) fn kldload(s: &Sleepable, file: u64) -> SysResult {
    user_path!(file = file);
    let p = Process::current().ok_or(Errno::EINVAL)?;
    // Nothing loads above securelevel 0 (FreeBSD's `kern_kldload`).
    let cred = p.cred();
    cred.securelevel_gt(0)?;
    cred.priv_check(crate::cred::Priv::KldLoad)?;
    let base = base_name(file);
    let name = base.strip_suffix(b".ko").unwrap_or(base);
    if let Some(l) = LOADABLE.iter().find(|l| l.name == name) {
        // A driver that is a module on FreeBSD (not in GENERIC): built
        // in, it attaches only once loaded.
        if (l.set)(s, true) {
            return Err(Errno::EEXIST);
        }
        return Ok(u64::from(l.file.cast_unsigned()));
    }
    if BUILT_IN.contains(&name) {
        return Err(Errno::EEXIST);
    }
    // A name with neither a slash nor a dot is a module's (`kern_kldload`).
    let is_path = file.contains(&b'/') || file.contains(&b'.');
    if !is_path && (built_in(file) || files().read(s).module_by_name(file).is_some()) {
        return Err(Errno::EEXIST);
    }
    let (path, vnode) = find(s, &p, file)?;
    let contents = crate::kld::read(s, &vnode)?;
    let id = crate::kld::load(s, files(), base_name(&path), &path, &contents, built_in)?;
    Ok(u64::from(id.cast_unsigned()))
}

/// Loads the modules the boot loader read for it (`loader.conf`'s `*_load`, and `zfs.ko` for a
/// ZFS root), before the root file system is mounted: the root may be one of theirs.
pub(crate) fn preload(s: &Sleepable) {
    let kernel = crate::kenv::get(b"kernelname").unwrap_or_default();
    let dir = match kernel.iter().rposition(|&b| b == b'/') {
        Some(end) => &kernel[..end],
        None => bootproto::KERNEL_DIR.as_bytes(),
    };
    for (name, range) in crate::boot::info().modules.iter() {
        // SAFETY: the loader's boot information names boot data it filled with the module's file,
        // RAM in the direct map that the memory map keeps from the allocator and nothing writes.
        let file = unsafe { crate::boot::phys_bytes(range) };
        let path = [dir, b"/", name.as_bytes()].concat();
        match crate::kld::load(s, files(), name.as_bytes(), &path, file, built_in) {
            Ok(id) => kprintln!(
                "kld: preloaded {name} ({} KiB) as file {id}",
                file.len() / 1024
            ),
            Err(e) => kprintln!("kld: preloading {name} failed with error {}", e.get()),
        }
    }
}

fn base_name(path: &[u8]) -> &[u8] {
    path.rsplit(|&b| b == b'/').next().unwrap_or(path)
}

/// The module file `name` stands for: the path itself if it has a slash, else the first of
/// `<name>.ko` and `<name>` in `kern.module_path` (`linker_search_kld`).
fn find(s: &Sleepable, p: &Process, name: &[u8]) -> Result<(Vec<u8>, Arc<vfs::Vnode>), Errno> {
    let open = |path: &[u8]| {
        let v = at_vnode(
            s,
            p,
            u64::from(abi::fcntl::AT_FDCWD.cast_unsigned()),
            path,
            Walk {
                follow: true,
                beneath: false,
                create: false,
            },
            false,
            &crate::capsicum::rights::of_open(0),
        )?;
        if v.kind() == vfs::Kind::Regular {
            Ok(v)
        } else {
            Err(Errno::ENOENT)
        }
    };
    if name.contains(&b'/') {
        return Ok((name.to_vec(), open(name)?));
    }
    let search = crate::mib::module_path();
    for dir in search.split(|&b| b == b';').filter(|d| !d.is_empty()) {
        for ext in [b".ko".as_slice(), b""] {
            let path = [dir, b"/", name, ext].concat();
            if let Ok(v) = open(&path) {
                return Ok((path, v));
            }
        }
    }
    Err(Errno::ENOENT)
}

/// A module FreeBSD's stock kernel has as a file, built in here but attached only once loaded
/// (`hidraw.ko`, `snd_dummy.ko`, `smb.ko`; docs/overview/deviations.md).
struct Loadable {
    /// The file's base name, without `.ko`.
    name: &'static [u8],
    /// Its file's id while loaded.
    file: i32,
    /// Its module.
    module: &'static [u8],
    loaded: fn() -> bool,
    /// Loads or unloads it; whether it was loaded before.
    set: fn(&sched::Sleepable, bool) -> bool,
}

fn set_hidraw(s: &sched::Sleepable, on: bool) -> bool {
    hidbus::set_hidraw(s, on)
}

fn set_snd_dummy(s: &sched::Sleepable, on: bool) -> bool {
    snd_dummy::set_loaded(s, crate::devices::nexus(), on)
}

/// The loadable files, in id order.
const LOADABLE: &[Loadable] = &[
    Loadable {
        name: b"hidraw",
        file: 2,
        module: b"hidbus/hidraw",
        loaded: hidbus::hidraw_loaded,
        set: set_hidraw,
    },
    Loadable {
        name: b"snd_dummy",
        file: 3,
        module: b"nexus/snd_dummy",
        loaded: snd_dummy::loaded,
        set: set_snd_dummy,
    },
    Loadable {
        name: b"smb",
        file: 4,
        module: b"smbus/smb",
        loaded: smbus::loaded,
        set: smbus::set_loaded,
    },
    Loadable {
        name: b"if_wg",
        file: 5,
        module: b"if_wg",
        loaded: crate::net::wg::loaded,
        set: crate::net::wg::set_loaded,
    },
];

/// The loadable file with id `id`, if loaded.
fn loaded_file(id: i32) -> Option<&'static Loadable> {
    LOADABLE.iter().find(|l| l.file == id && (l.loaded)())
}

/// The module id of `l` while loaded: after the kernel's, in file order.
fn loadable_module(l: &Loadable) -> Option<i32> {
    (l.loaded)().then(|| {
        let i = LOADABLE.iter().position(|x| x.file == l.file).unwrap_or(0);
        i32::try_from(MODULES.len() + 1 + i).unwrap_or(i32::MAX)
    })
}

/// The loadable module with module id `id`.
fn loadable_by_module(id: i32) -> Option<&'static Loadable> {
    LOADABLE.iter().find(|l| loadable_module(l) == Some(id))
}

/// `kldunload(fileid)` and `kldunloadf(fileid, flags)`; the kernel cannot go.
pub(super) fn kldunload(s: &Sleepable, fileid: u64, flags: u64) -> SysResult {
    use abi::linker::{LINKER_UNLOAD_FORCE, LINKER_UNLOAD_NORMAL};
    let p = Process::current().ok_or(Errno::EINVAL)?;
    let cred = p.cred();
    cred.securelevel_gt(0)?;
    cred.priv_check(crate::cred::Priv::KldUnload)?;
    let force = match super::int(flags) {
        LINKER_UNLOAD_NORMAL => false,
        LINKER_UNLOAD_FORCE => true,
        _ => return Err(Errno::EINVAL),
    };
    let id = super::int(fileid);
    if let Some(l) = loaded_file(id) {
        (l.set)(s, false);
        return Ok(0);
    }
    if id == KERNEL_FILE {
        return Err(Errno::EBUSY);
    }
    crate::kld::unload(s, files(), id, force).map(|()| 0)
}

/// The kernel's file id.
const KERNEL_FILE: i32 = 1;

/// The modules the kernel file holds, by FreeBSD's module names
/// (`DECLARE_MODULE`'s, `bus/driver` for drivers), for what AbyssBSD
/// implements; `modfind` of any other is `ENOENT`, as on a kernel built
/// without it. Each one's id is its place here plus one.
const MODULES: &[&[u8]] = &[
    b"drmn",
    b"shell",
    b"elf64",
    b"sysvmsg",
    b"sysvsem",
    b"sysvshm",
    b"ufs",
    b"tmpfs",
    b"msdosfs",
    b"devfs",
    b"acl_posix1e",
    b"g_class",
    b"g_part",
    b"g_part_gpt",
    b"g_label",
    b"g_vfs",
    b"g_disk",
    b"g_dev",
    b"g_md",
    b"g_flashmap",
    b"g_raid",
    b"cam",
    b"xpt",
    b"da",
    b"nda",
    b"nvme",
    b"virtio",
    b"random_device",
    b"rootbus",
    b"efirt",
    b"mem",
    b"null",
    b"if_lo",
    b"if_vlan",
    b"if_epair",
    b"if_tuntap",
    b"if_tun",
    b"if_tap",
    b"if_bridge",
    b"if_lagg",
    b"if_gif",
    b"netlink",
    b"kbdmux",
    b"watchdog",
    b"pci/nvme",
    b"pci/xhci",
    b"pci/ahci",
    b"pci/virtio_pci_modern",
    b"uhub/uhub",
    b"uhub/umass",
    b"uhub/usbhid",
    b"usbhid/hidbus",
    b"hidbus/hkbd",
    b"hidbus/hms",
    b"hidbus/hcons",
    b"hidbus/hsctrl",
    b"hidmap",
    b"acpi/uart",
    b"nexus/efirtc",
    b"nullfs",
    b"fdescfs",
    b"cd9660",
    b"aio",
    // Appended, so that the ids above stay as they were.
    b"g_eli",
];

/// The module with id `id`.
fn module(s: &Sleepable, id: i32) -> Result<(i32, &'static [u8]), Errno> {
    if let Some(l) = loadable_by_module(id) {
        return Ok((id, l.module));
    }
    let i = usize::try_from(id).ok().and_then(|i| i.checked_sub(1));
    if let Some(name) = i.and_then(|i| MODULES.get(i)) {
        return Ok((id, name));
    }
    let files = files().read(s);
    let (_, m) = files.module(id).ok_or(Errno::ENOENT)?;
    Ok((id, m.name.as_bytes()))
}

/// `kldnext(fileid)`: the file after `fileid`, the kernel after 0.
pub(super) fn kldnext(s: &Sleepable, fileid: u64) -> SysResult {
    let files = files().read(s);
    // The loaded files, in id order, after the kernel.
    let after = |id: i32| {
        LOADABLE
            .iter()
            .find(|l| l.file > id && (l.loaded)())
            .map(|l| l.file)
            .or_else(|| files.after(id).map(|f| f.id))
            .map_or(0, |f| u64::from(f.cast_unsigned()))
    };
    match super::int(fileid) {
        0 => Ok(KERNEL_FILE as u64),
        KERNEL_FILE => Ok(after(KERNEL_FILE)),
        id if loaded_file(id).is_some() || files.file(id).is_some() => Ok(after(id)),
        _ => Err(Errno::ENOENT),
    }
}

/// `kldfind(file)`: the kernel's id for `kernel`, by base name.
pub(super) fn kldfind(s: &Sleepable, file: u64) -> SysResult {
    user_path!(file = file);
    let name = file.rsplit(|&b| b == b'/').next().unwrap_or(file);
    // A built-in module's file is the kernel that holds it: `kldstat -n
    // if_epair.ko` succeeds as it does where the module was loaded, which
    // is what a jail, unable to load it, checks for (`vnet_init`).
    let module = name.strip_suffix(b".ko").filter(|m| BUILT_IN.contains(m));
    if let Some(l) = LOADABLE
        .iter()
        .find(|l| (l.loaded)() && name.strip_suffix(b".ko").unwrap_or(name) == l.name)
    {
        return Ok(u64::from(l.file.cast_unsigned()));
    }
    if name == b"kernel" || module.is_some() {
        return Ok(KERNEL_FILE as u64);
    }
    files()
        .read(s)
        .by_name(name)
        .map(|f| u64::from(f.id.cast_unsigned()))
        .ok_or(Errno::ENOENT)
}

/// `kldstat(fileid, stat)`: the file's record, in either version's size. The kernel's address
/// is the link address, not where KASLR put it; a module's is where it is.
pub(super) fn kldstat(s: &Sleepable, fileid: u64, stat: u64) -> SysResult {
    use abi::linker::{KLD_FILE_STAT_1_SIZE, KldFileStat};
    let id = super::int(fileid);
    let version = uaccess::load_u32(stat)?;
    let version = usize::try_from(version).unwrap_or(usize::MAX);
    let mut st = KldFileStat {
        version: i32::try_from(version).unwrap_or(0),
        name: [0; abi::linker::MAXPATHLEN],
        refs: 1,
        id,
        _pad0: [0; 4],
        address: 0,
        size: 0,
        pathname: [0; abi::linker::MAXPATHLEN],
    };
    // Cut to the fields' lengths, with their NULs.
    let put = |to: &mut [u8], from: &[u8]| {
        let n = from.len().min(to.len() - 1);
        to[..n].copy_from_slice(&from[..n]);
    };
    if id == KERNEL_FILE {
        let k = crate::boot::info().kernel;
        st.refs = i32::try_from(MODULES.len() + 1).unwrap_or(i32::MAX);
        st.address = k.virt.get().wrapping_sub(k.slide);
        st.size = k.size;
        put(&mut st.name, b"kernel");
        put(&mut st.pathname, &crate::mib::kernel_file());
    } else if let Some(l) = loaded_file(id) {
        // Its code is the kernel's: no address or size of its own.
        let name = [l.name, b".ko"].concat();
        put(&mut st.name, &name);
        let kernel = crate::mib::kernel_file();
        let dir = kernel.len() - base_name(&kernel).len();
        put(&mut st.pathname, &[&kernel[..dir], &name].concat());
    } else {
        let files = files().read(s);
        let f = files.file(id).ok_or(Errno::ENOENT)?;
        st.address = f.data.base.get();
        st.size = f.data.size;
        put(&mut st.name, &f.name);
        put(&mut st.pathname, &f.path);
    }
    if version != KLD_FILE_STAT_1_SIZE && version != size_of::<KldFileStat>() {
        return Err(Errno::EINVAL);
    }
    uaccess::copy_out(stat, &uaccess::bytes_of(&st)[..version])?;
    Ok(0)
}

/// `kldfirstmod(fileid)`: the kernel's first module.
pub(super) fn kldfirstmod(s: &Sleepable, fileid: u64) -> SysResult {
    let id = super::int(fileid);
    if let Some(l) = loaded_file(id)
        && let Some(m) = loadable_module(l)
    {
        return Ok(u64::from(m.cast_unsigned()));
    }
    if id == KERNEL_FILE {
        return Ok(1);
    }
    let files = files().read(s);
    let f = files.file(id).ok_or(Errno::ENOENT)?;
    Ok(f.modules
        .first()
        .map_or(0, |m| u64::from(m.id.cast_unsigned())))
}

/// `kldsym(fileid, cmd, data)`: modules export no symbols, and the kernel's are not given out.
pub(super) fn kldsym() -> SysResult {
    Err(Errno::ENOENT)
}

/// `modnext(modid)`: the module after `modid`, the first after 0; 0
/// after the last.
pub(super) fn modnext(s: &Sleepable, modid: u64) -> SysResult {
    let id = super::int(modid);
    match id {
        0 => Ok(1),
        // The kernel's last, then the loaded files'.
        _ if usize::try_from(id).is_ok_and(|i| i >= MODULES.len()) => {
            module(s, id)?;
            Ok(next_loaded(s, id))
        }
        _ => modfnext(s, modid),
    }
}

/// The id of the first loaded file's module after module `id`, or 0.
fn next_loaded(s: &Sleepable, id: i32) -> u64 {
    LOADABLE
        .iter()
        .filter_map(loadable_module)
        .filter(|m| *m > id)
        .min()
        .or_else(|| files().read(s).module_after(id).map(|m| m.id))
        .map_or(0, |m| u64::from(m.cast_unsigned()))
}

/// `modfnext(modid)`: the next module in `modid`'s file.
pub(super) fn modfnext(s: &Sleepable, modid: u64) -> SysResult {
    let (id, _) = module(s, super::int(modid))?;
    // A loaded file holds one module; the kernel's run on.
    Ok(if usize::try_from(id).is_ok_and(|i| i < MODULES.len()) {
        u64::from(id.cast_unsigned()) + 1
    } else {
        0
    })
}

/// `modstat(modid, stat)`: its name, references, id, and (past the first
/// version) data, in whichever of the three versions the caller's
/// `version` names, as `sys_modstat` does. The name is cut to the
/// version's length, its NUL included when it fits.
pub(super) fn modstat(s: &Sleepable, modid: u64, stat: u64) -> SysResult {
    use abi::linker::{MODULE_STAT_V1_SIZE, MODULE_STAT_V2_SIZE, ModuleStat, ModuleStatV2};
    // `buf` is zero: the NUL is there unless the name fills it.
    fn name_into(buf: &mut [u8], name: &[u8]) {
        let n = name.len().min(buf.len());
        buf[..n].copy_from_slice(&name[..n]);
    }
    let (id, name) = module(s, super::int(modid))?;
    let version = uaccess::load_u32(stat)?;
    let version = usize::try_from(version).unwrap_or(usize::MAX);
    let record = if version == size_of::<ModuleStat>() {
        let mut st = ModuleStat {
            version: 0,
            name: [0; abi::linker::MAXMODNAME],
            refs: 1,
            id,
            _pad0: [0; 4],
            data: 0,
        };
        name_into(&mut st.name, name);
        uaccess::bytes_of(&st).to_vec()
    } else if version == MODULE_STAT_V1_SIZE || version == MODULE_STAT_V2_SIZE {
        let mut st = ModuleStatV2 {
            version: 0,
            name: [0; abi::linker::MAXMODNAMEV1V2],
            refs: 1,
            id,
            _pad0: [0; 4],
            data: 0,
        };
        name_into(&mut st.name, name);
        uaccess::bytes_of(&st).to_vec()
    } else {
        return Err(Errno::EINVAL);
    };
    // `version` is not written back.
    uaccess::copy_out(stat + 4, &record[4..version])?;
    Ok(0)
}

/// `modfind(name)`: the id of the module `name`.
pub(super) fn modfind(s: &Sleepable, name: u64) -> SysResult {
    let name = uaccess::copy_in_str_vec(name, abi::linker::MAXMODNAME)?;
    if let Some(l) = LOADABLE.iter().find(|l| l.module == name.as_slice())
        && let Some(m) = loadable_module(l)
    {
        return Ok(u64::from(m.cast_unsigned()));
    }
    if let Some(i) = MODULES.iter().position(|m| *m == name.as_slice()) {
        return Ok(i as u64 + 1);
    }
    files()
        .read(s)
        .module_by_name(&name)
        .map(|(_, m)| u64::from(m.id.cast_unsigned()))
        .ok_or(Errno::ENOENT)
}
