// SPDX-License-Identifier: BSD-2-Clause
//! A volume's provider (docs/storage/zfs.md §10): a disk named `zvol/POOL/NAME`, published through
//! `sys/storage` where FreeBSD makes a GEOM provider (`volmode=geom`) or a device node
//! (`volmode=dev`, which no partition table is looked for on).
//!
//! The volume itself, its objset and its request handling are in `c/zvol_os.c`. This file gives
//! the provider its requests to send there, and tells that file when something holds the disk
//! (the first hold owns the objset, as `zvol_geom_open` does; the last gives it up).
//!
//! Behavior reference: sys/contrib/openzfs/module/os/freebsd/zfs/zvol_os.c.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_void};

use abi::errno::Errno;
use sched::Sleepable;
use storage::{Bio, BioError, BioOp, Disk, DiskInfo, DiskQueues, Rest};
use sync::SpinLock;

/// A request's command, as `zvol_os.c` numbers them.
const READ: c_int = 0;
const WRITE: c_int = 1;
const FLUSH: c_int = 2;
const DELETE: c_int = 3;

/// A volume's sector, `DEV_BSIZE`.
const SECTOR: u32 = 512;
/// The most one request carries.
const MAX_TRANSFER: usize = 128 * 1024;
/// The most one delete carries.
const DELETE_MAX: u64 = 1 << 30;

// SAFETY: modules/zfs/c/zvol_os.c defines these with these signatures.
unsafe extern "C" {
    fn zvol_abyss_reconcile(zv: *mut c_void, held: c_int) -> c_int;
    fn zvol_abyss_closed(zv: *mut c_void);
    fn zvol_abyss_request(zv: *mut c_void, request: *mut c_void, cmd: c_int, off: u64, len: u64);
}

/// The token a call that may sleep wants.
fn sleepable() -> Sleepable {
    // SAFETY: the C creates, renames and removes volumes from threads that may sleep, as
    // FreeBSD does in the same places.
    unsafe { Sleepable::assume() }
}

/// A volume's request queue: the disk's driver.
struct Queues {
    /// The `zvol_state_t`. It lives until the provider is removed, which waits for what is
    /// under way (`zvol_os_remove_minor`).
    zv: usize,
    /// Its disk, for the question whether anything holds it.
    disk: SpinLock<Weak<Disk>>,
}

impl Queues {
    /// Whether anything holds the disk: `otherwise` if it is not known yet.
    fn held(&self, otherwise: bool) -> bool {
        let disk = self.disk.lock().upgrade();
        disk.map_or(otherwise, |d| d.in_use())
    }

    fn start(&self, bio: Bio) {
        let (cmd, len) = match bio.op {
            BioOp::Read => (READ, bio.buf.len() as u64),
            BioOp::Write => (WRITE, bio.buf.len() as u64),
            BioOp::Flush => (FLUSH, 0),
            BioOp::Delete(n) => (DELETE, n),
        };
        let data = match bio.op {
            BioOp::Write => bio.buf.to_vec(),
            BioOp::Read => vec![0; bio.buf.len()],
            _ => Vec::new(),
        };
        let offset = bio.offset;
        let request = Box::into_raw(Box::new(Request { bio, data }));
        // SAFETY: `zv` is live while the disk takes requests; the request is handed to the C,
        // which gives it back once, to `abyss_zvol_request_done`.
        unsafe {
            zvol_abyss_request(self.zv as *mut c_void, request.cast(), cmd, offset, len);
        }
    }
}

/// A request under way: the bio, and the bytes the volume reads or writes.
struct Request {
    bio: Bio,
    data: Vec<u8>,
}

impl DiskQueues for Queues {
    fn queues(&self) -> usize {
        1
    }

    fn submit(&self, _s: &Sleepable, _q: usize, bios: &mut VecDeque<Bio>) -> Rest {
        while let Some(bio) = bios.pop_front() {
            self.start(bio);
        }
        Rest::Resumed
    }

    fn holds_changed(&self, s: Option<&Sleepable>) -> Result<(), Errno> {
        match s {
            Some(_) => {
                // SAFETY: as in `start`.
                let e = unsafe {
                    zvol_abyss_reconcile(self.zv as *mut c_void, c_int::from(self.held(true)))
                };
                if e == 0 {
                    Ok(())
                } else {
                    Err(Errno::from_raw(e).unwrap_or(Errno::EIO))
                }
            }
            None => {
                // SAFETY: as in `start`; the C counts the call, so that removal waits for it.
                unsafe { zvol_abyss_closed(self.zv as *mut c_void) };
                Ok(())
            }
        }
    }
}

/// What the C holds for a volume with a provider.
struct Provider {
    queues: Arc<Queues>,
    disk: SpinLock<Option<Arc<Disk>>>,
    stripe: u64,
    read_only: bool,
    taste: bool,
}

fn publish(p: &Provider, name: &str, sectors: u64) {
    let info = DiskInfo {
        name: "zvol",
        unit: 0,
        sector_size: SECTOR,
        sectors,
        max_transfer: MAX_TRANSFER,
        read_only: p.read_only,
        delete_max: DELETE_MAX,
        can_flush: true,
    };
    let s = sleepable();
    let dyn_queues: Arc<dyn DiskQueues> = Arc::clone(&p.queues) as Arc<dyn DiskQueues>;
    let disk =
        storage::disk::publish_provider(&s, &format!("zvol/{name}"), info, dyn_queues, p.taste);
    *p.queues.disk.lock() = Arc::downgrade(&disk);
    let mut d = disk.description();
    d.stripesize = p.stripe;
    disk.describe(d);
    *p.disk.lock() = Some(disk);
}

/// # Safety
/// `name` is a C string; `zv` is the volume, which outlives the provider.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_provider_new(
    name: *const c_char,
    zv: *mut c_void,
    volsize: u64,
    volblocksize: u64,
    readonly: c_int,
    taste: c_int,
) -> *mut c_void {
    // SAFETY: the caller's contract.
    let Ok(name) = unsafe { CStr::from_ptr(name) }.to_str() else {
        return core::ptr::null_mut();
    };
    let provider = Box::new(Provider {
        queues: Arc::new(Queues {
            zv: zv as usize,
            disk: SpinLock::new(Weak::new()),
        }),
        disk: SpinLock::new(None),
        stripe: volblocksize,
        read_only: readonly != 0,
        taste: taste != 0,
    });
    publish(&provider, name, volsize / u64::from(SECTOR));
    Box::into_raw(provider).cast()
}

/// # Safety
/// `provider` is one `abyss_zvol_provider_new` made, or null; it is not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_provider_remove(provider: *mut c_void) {
    if provider.is_null() {
        return;
    }
    // SAFETY: the caller's contract.
    let provider = unsafe { Box::from_raw(provider.cast::<Provider>()) };
    let disk = provider.disk.lock().take();
    if let Some(disk) = disk {
        storage::disk::withdraw(&sleepable(), &disk);
    }
}

/// Takes the provider's disk away and waits for the calls inside it; the provider stays, for the
/// tasks that still hold it, until [`abyss_zvol_provider_remove`].
///
/// # Safety
/// As [`abyss_zvol_provider_remove`], and not used again but for the tasks that hold it.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_provider_withdraw(provider: *mut c_void) {
    if provider.is_null() {
        return;
    }
    // SAFETY: the caller's contract.
    let p = unsafe { &*provider.cast::<Provider>() };
    let disk = p.disk.lock().take();
    if let Some(disk) = disk {
        storage::disk::withdraw(&sleepable(), &disk);
    }
}

/// Withers the provider and makes another under the new name (`g_wither_provider`,
/// `g_new_providerf`): its holders of the old have `ENXIO`.
///
/// # Safety
/// As [`abyss_zvol_provider_remove`], and `name` is a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_provider_rename(
    provider: *mut c_void,
    name: *const c_char,
) -> c_int {
    // SAFETY: the caller's contract.
    let (p, name) = unsafe { (&*provider.cast::<Provider>(), CStr::from_ptr(name)) };
    let Ok(name) = name.to_str() else {
        return Errno::EINVAL.get();
    };
    let old = p.disk.lock().take();
    let Some(old) = old else {
        return Errno::ENXIO.get();
    };
    let sectors = old.sectors();
    storage::disk::withdraw(&sleepable(), &old);
    publish(p, name, sectors);
    0
}

/// # Safety
/// As [`abyss_zvol_provider_remove`].
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_provider_resize(provider: *mut c_void, volsize: u64) {
    // SAFETY: the caller's contract.
    let p = unsafe { &*provider.cast::<Provider>() };
    let disk = p.disk.lock().clone();
    if let Some(disk) = disk {
        storage::disk::resize(&sleepable(), &disk, volsize / u64::from(SECTOR));
    }
}

/// Looks for a partition table on the provider, holding it, from a thread that may sleep.
///
/// # Safety
/// As [`abyss_zvol_provider_remove`].
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_provider_taste(provider: *mut c_void) {
    // SAFETY: the caller's contract.
    let p = unsafe { &*provider.cast::<Provider>() };
    let disk = p.disk.lock().clone();
    if let Some(disk) = disk
        && p.taste
    {
        storage::disk::retaste(&sleepable(), &disk);
    }
}

/// Whether anything holds the provider's disk.
///
/// # Safety
/// As [`abyss_zvol_provider_remove`].
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_provider_held(provider: *mut c_void) -> c_int {
    // SAFETY: the caller's contract.
    let p = unsafe { &*provider.cast::<Provider>() };
    c_int::from(p.queues.held(false))
}

fn failure(error: c_int) -> BioError {
    match error {
        e if e == Errno::EROFS.get() => BioError::ReadOnly,
        e if e == Errno::ENXIO.get() => BioError::Gone,
        e if e == Errno::EINVAL.get() => BioError::Invalid,
        e if e == Errno::EOPNOTSUPP.get() => BioError::NotSupported,
        _ => BioError::Io,
    }
}

/// The request ended: a read's bytes go to its buffer, and the bio is finished.
///
/// # Safety
/// `request` is one `Queues::start` handed over, and not used again.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_request_done(request: *mut c_void, error: c_int) {
    // SAFETY: the caller's contract.
    let Request { mut bio, data } = *unsafe { Box::from_raw(request.cast::<Request>()) };
    if error == 0 {
        if bio.op == BioOp::Read {
            bio.buf.copy_from(&data);
        }
        bio.complete(Ok(()));
    } else {
        bio.complete(Err(failure(error)));
    }
}

/// The bytes a request reads into or writes from.
///
/// # Safety
/// `request` is one `Queues::start` handed over and not yet finished.
#[unsafe(no_mangle)]
unsafe extern "C" fn abyss_zvol_request_data(request: *mut c_void) -> *mut u8 {
    // SAFETY: the caller's contract; only the C that took the request touches it until done.
    unsafe { (*request.cast::<Request>()).data.as_mut_ptr() }
}
