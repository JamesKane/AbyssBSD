// SPDX-License-Identifier: BSD-2-Clause
//! Loading and unloading modules (docs/drivers/modules.md §7): `sys/kld` checks and relocates the file,
//! this maps it, runs its entry point, and gives its drivers to the device manager; unloading
//! takes them back, waits until nothing can be running in the module, and unmaps it.
//!
//! A module is code the superuser chose to run in the kernel: the checks here are against a
//! damaged or mismatched file, not a hostile one.

use alloc::vec::Vec;

use abi::errno::Errno;
use addr::VirtAddr;
use kld::files::{File, Files};
use kld::image;
use sched::Sleepable;
use sched::lock::{LockClass, SxLock};
use sync::Once;

/// Held across a load or an unload (FreeBSD's `kld_sx`), and shared by what reads the table.
/// Below the locks of the device manager, which both take.
static KLD: LockClass = LockClass::new("kernel linker", 5);

/// What the kernel holds of a loaded file.
pub(crate) struct Loaded {
    pub(crate) base: VirtAddr,
    pub(crate) size: u64,
    /// Its drivers in the manager. `None` once they were removed and the module had to be kept.
    drivers: Option<bus::ModuleDrivers>,
    /// What its modules depend on: a file holding one of them is not unloaded before this one.
    depends: Vec<&'static str>,
    /// A detach left a grant of one of its drivers outstanding, or a failed load left something
    /// that may still reach it: it stays mapped for good.
    pinned: bool,
    /// Its unload handler, until it has run.
    unload: Option<module::Handler>,
}

/// The module that graphics drivers depend on, FreeBSD's name for the graphics core
/// (`drm-kmod`'s `drm.ko`), which is built in here.
pub(crate) const GRAPHICS: &str = "drmn";

static FILES: Once<SxLock<Files<Loaded>>> = Once::new();

/// The loaded files. File ids start at `first_file`, module ids at `first_module`: past what is
/// built into the kernel.
pub(crate) fn files(first_file: i32, first_module: i32) -> &'static SxLock<Files<Loaded>> {
    if FILES.get().is_none() {
        let _ = FILES.set(SxLock::new(&KLD, Files::new(first_file, first_module)));
    }
    FILES.get().expect("set above")
}

#[cfg(target_arch = "x86_64")]
const MACHINE: elf::Machine = elf::Machine::X86_64;
#[cfg(target_arch = "aarch64")]
const MACHINE: elf::Machine = elf::Machine::Aarch64;
#[cfg(target_arch = "riscv64")]
const MACHINE: elf::Machine = elf::Machine::Riscv64;

/// A mapped image that is unmapped unless it is kept.
struct Mapping {
    base: VirtAddr,
    size: u64,
    keep: bool,
}

impl Drop for Mapping {
    fn drop(&mut self) {
        if !self.keep {
            crate::mm::free_module(self.base, self.size);
        }
    }
}

/// Maps `file`, a module's contents, and runs its entry point: its declaration, checked to be of
/// this build before anything else of it is read.
fn map(name: &str, file: &[u8]) -> Result<(Mapping, &'static module::ModuleDecl), Errno> {
    let refuse = |why: &dyn core::fmt::Display| {
        kprintln!("link_elf: {name}: {why}");
        Errno::ENOEXEC
    };
    let parsed = image::Module::parse(file, MACHINE).map_err(|e| refuse(&e))?;
    let size = parsed.size();
    let len = usize::try_from(size).map_err(|_| Errno::ENOMEM)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| Errno::ENOMEM)?;
    bytes.resize(len, 0u8);
    let base = crate::mm::reserve_module(size).ok_or(Errno::ENOMEM)?;
    let mapping = Mapping {
        base,
        size,
        keep: false,
    };
    parsed
        .fill(&mut bytes, base.get(), &mut crate::exports::lookup)
        .map_err(|e| refuse(&e))?;
    crate::mm::map_module(base, &bytes, parsed.regions()).map_err(|_| Errno::ENOMEM)?;
    drop(bytes);
    let entry = (base + parsed.entry()).get() as *const ();
    // SAFETY: the address is in the mapped, relocated text, where the file says its entry point
    // is, and a module's entry point is this function (`module::module!`). That the file is what
    // it says is the superuser's word: loading it runs its code.
    let entry: fn() -> *const module::ModuleDecl = unsafe { core::mem::transmute(entry) };
    let decl = entry();
    let inside = (decl.addr() as u64)
        .checked_sub(base.get())
        .is_some_and(|at| {
            at.checked_add(size_of::<module::ModuleDecl>() as u64)
                .is_some_and(|end| end <= size)
        });
    let readable = inside
        && decl.is_aligned()
        && parsed.regions().iter().any(|r| {
            let at = decl.addr() as u64 - base.get();
            at >= r.start && at + size_of::<module::ModuleDecl>() as u64 <= r.start + r.len
        });
    if !readable {
        return Err(refuse(&"its entry point gave no declaration"));
    }
    // SAFETY: inside the mapped image, aligned, and `build` is the first field of the
    // `repr(C)` declaration, the same bytes in every build.
    let build = unsafe { decl.cast::<module::BuildId>().read() };
    if build != module::BuildId::THIS {
        return Err(refuse(&format_args!(
            "built for kernel {}, not this one ({})",
            Hex(&build.0),
            Hex(&module::BuildId::THIS.0)
        )));
    }
    // SAFETY: of this build, so the declaration has this layout; it is in the image, which
    // stays mapped while the reference lives (`load` keeps only copies of it past that). The
    // slices and strings it holds point where the module's link put them, which is trusted as
    // its code is.
    let decl = unsafe { &*decl };
    Ok((mapping, decl))
}

/// A build identity, short.
struct Hex<'a>(&'a [u8; 32]);

impl core::fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0[..8].iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

/// Loads `file`, the contents of the file at `path`, as the file `name`. Returns its id.
/// `present` says whether a module is built into the kernel.
pub(crate) fn load(
    s: &Sleepable,
    files: &SxLock<Files<Loaded>>,
    name: &[u8],
    path: &[u8],
    file: &[u8],
    present: fn(&[u8]) -> bool,
) -> Result<i32, Errno> {
    let mut table = files.write(s);
    if table.by_name(name).is_some() {
        return Err(Errno::EEXIST);
    }
    let shown = core::str::from_utf8(name).unwrap_or("module");
    let (mut mapping, decl) = map(shown, file)?;
    // An unload handler tears the module's own state down before anything else is taken away,
    // and is not run again if the rest then fails: drivers, which stay attached then, could not
    // rely on that state.
    if decl.unload.is_some() && !decl.drivers.is_empty() {
        kprintln!("linker_load_file: {shown}: has both drivers and an unload handler");
        return Err(Errno::ENOEXEC);
    }
    for dep in decl.depends {
        if !present(dep.as_bytes()) && table.module_by_name(dep.as_bytes()).is_none() {
            kprintln!("linker_load_file: {shown}: depends on {dep}, which is not there");
            return Err(Errno::ENOENT);
        }
    }
    if present(decl.name.as_bytes()) || table.module_by_name(decl.name.as_bytes()).is_some() {
        return Err(Errno::EEXIST);
    }
    let (name, path) = (name.to_vec(), path.to_vec());
    let data = Loaded {
        base: mapping.base,
        size: mapping.size,
        drivers: None,
        depends: decl.depends.iter().map(|d| bus::intern(d)).collect(),
        pinned: false,
        unload: decl.unload,
    };
    // In the table before anything refers to the module: once its drivers are added it cannot
    // simply be unmapped. The name outlives it in what `kldstat` answered.
    let id = table
        .add(name, path, bus::intern(decl.name), decl.version, data)
        .ok_or(Errno::ENOMEM)?;
    if crate::prof::on() {
        // So that the profiler's addresses in a module can be looked up in its file.
        kprintln!(
            "kld: {} at {:#x}, {} bytes",
            decl.name,
            mapping.base.get(),
            mapping.size
        );
    }
    mapping.keep = true;
    if let Some(load) = decl.load
        && let Err(e) = load(s)
    {
        // As FreeBSD sends `MOD_UNLOAD` after a `MOD_LOAD` that failed, so that what the
        // handler had registered by then goes.
        if let Some(unload) = decl.unload {
            let _ = unload(s);
        }
        let mut file = table.remove(id).expect("added above");
        match drain(s, &file) {
            Ok(()) => unmap(&file),
            Err(what) => {
                kprintln!("linker_load_file: {shown}: {what}, so the file stays mapped");
                file.data.pinned = true;
                table.restore(file);
            }
        }
        return Err(e);
    }
    let drivers = bus::manager().add_drivers(s, decl.drivers);
    table.file_mut(id).expect("added above").data.drivers = Some(drivers);
    drop(table);
    // As FreeBSD's `kldload` returns once its drivers have probed and attached.
    bus::manager().wait_idle(s);
    Ok(id)
}

/// Unloads file `id` (`kldunload`; with `force`, `kldunload -f`).
pub(crate) fn unload(
    s: &Sleepable,
    files: &SxLock<Files<Loaded>>,
    id: i32,
    force: bool,
) -> Result<(), Errno> {
    let mut table = files.write(s);
    let Some(mut file) = table.remove(id) else {
        return Err(Errno::ENOENT);
    };
    let needed = !force
        && file
            .modules
            .iter()
            .any(|m| table.iter().any(|f| f.data.depends.contains(&m.name)));
    if needed {
        table.restore(file);
        return Err(Errno::EBUSY);
    }
    if file.data.pinned {
        table.restore(file);
        return Err(Errno::EBUSY);
    }
    // A graphics driver's fences, buffers, and cards are in what user space holds of the
    // graphics core: it goes only when that is nothing, `kldunload -f` or not
    // (docs/drivers/modules.md §7.5). Held until the module is gone, so nothing is opened meanwhile.
    let quiesce = if file.data.depends.contains(&GRAPHICS) {
        match drm::quiesce(s) {
            Some(q) => Some(q),
            None => {
                table.restore(file);
                return Err(Errno::EBUSY);
            }
        }
    } else {
        None
    };
    // The module's own refusal comes before anything of it is taken away.
    if let Some(unload) = file.data.unload {
        if let Err(e) = unload(s) {
            table.restore(file);
            return Err(e);
        }
        file.data.unload = None;
    }
    // `None` once an earlier unload removed them and found something still in the module.
    if let Some(mut drivers) = file.data.drivers.take() {
        match bus::manager().remove_drivers(s, &mut drivers, force) {
            Ok(()) => {}
            Err(bus::RemoveError::Busy) => {
                file.data.drivers = Some(drivers);
                table.restore(file);
                return Err(Errno::EBUSY);
            }
            Err(bus::RemoveError::Pinned) => {
                // Its drivers are gone, but something of it may still be reached: it stays.
                kprintln!(
                    "kldunload: {}: a detach leaked grants, so the file stays mapped",
                    core::str::from_utf8(&file.name).unwrap_or("module")
                );
                file.data.pinned = true;
                table.restore(file);
                return Err(Errno::EBUSY);
            }
        }
    }
    if let Err(what) = drain(s, &file) {
        kprintln!(
            "kldunload: {}: {what}, so the file stays mapped; try again",
            core::str::from_utf8(&file.name).unwrap_or("module")
        );
        table.restore(file);
        return Err(Errno::EBUSY);
    }
    unmap(&file);
    drop(quiesce);
    Ok(())
}

/// How long `drain` waits for what is left to finish.
const DRAIN_NS: u64 = 10_000_000_000;

/// Waits for what may still be running in a module whose drivers are gone, or may still drop
/// something of its, and says what did not finish: cards something refers to, threads the
/// module started, and sysctl handlers called before their nodes went.
fn drain(s: &Sleepable, file: &File<Loaded>) -> Result<(), &'static str> {
    let deadline = crate::time::now_ns().saturating_add(DRAIN_NS);
    let wait = |done: &dyn Fn() -> bool| {
        while !done() {
            if crate::time::now_ns() >= deadline {
                return false;
            }
            crate::time::sleep_ns(s, 1_000_000);
        }
        true
    };
    // Handlers first: one that was running may still start a thread.
    if !crate::sysctl::drain_handlers(&|done| wait(done)) {
        return Err("a sysctl handler is still running");
    }
    if !wait(&|| drm::retired_cards() == 0) {
        return Err("a graphics card it made is still referred to");
    }
    let start = usize::try_from(file.data.base.get()).expect("address");
    let len = usize::try_from(file.data.size).expect("size");
    if !wait(&|| sched::threads_from(start, len) == 0) {
        return Err("a thread it started is still running");
    }
    Ok(())
}

/// Unmaps the file, once nothing can be pointing at it ([`drain`]). Its drivers are gone, and
/// with their bindings every handler and device node of theirs; no call is inside, as the
/// gates and the manager's wait for attaches and detaches saw to.
fn unmap(file: &File<Loaded>) {
    let (base, size) = (file.data.base, file.data.size);
    // What was deferred past a read section may be a closure of the module's.
    net_quiesce();
    pci::msi::quiesce(&mut || sched::yield_now());
    // An interrupt on every CPU: whatever one was running with interrupts masked has ended.
    crate::smp::barrier_cpus(u64::MAX >> (64 - sched::online_cpus().clamp(1, 64)));
    let at = usize::try_from(base.get()).expect("address");
    sched::lock::contention::forget(at, usize::try_from(size).expect("size"));
    crate::mm::free_module(base, size);
}

/// One grace period of the network epoch, and the calls it deferred.
fn net_quiesce() {
    let pause = &mut || sched::yield_now();
    net::view::NET_EPOCH.synchronize(pause);
    net::view::NET_EPOCH.drain(pause);
}

/// The contents of a module file.
pub(crate) fn read(s: &Sleepable, file: &vfs::Vnode) -> Result<Vec<u8>, Errno> {
    let size = file.size(s)?;
    if size > image::MAX_IMAGE {
        return Err(Errno::ENOEXEC);
    }
    let size = usize::try_from(size).map_err(|_| Errno::ENOEXEC)?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(size).map_err(|_| Errno::ENOMEM)?;
    buf.resize(size, 0u8);
    let mut done = 0;
    while done < size {
        let mut r = vfs::ReadBuf::new(&mut buf[done..]);
        let n = file.read_at(s, done as u64, &mut r)?;
        if n == 0 {
            break;
        }
        done += n;
    }
    buf.truncate(done);
    Ok(buf)
}
