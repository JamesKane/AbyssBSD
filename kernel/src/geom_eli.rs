// SPDX-License-Identifier: BSD-2-Clause
//! GEOM's ELI class: GELI disk encryption (geli(8)), backlog N4 and docs/system/installer.md §2.4.
//!
//! An attached provider `P` gets a provider `P.eli` of its own, whose sectors are `P`'s
//! decrypted: reads are read from `P` and decrypted, writes encrypted and written to `P`, by the
//! class's threads (FreeBSD's `g_eli_worker`), so no completion runs under the disk class's
//! locks. `P` is held exclusively while attached (`g_eli_create`'s `g_access(cp, 1, 1, 1)`).
//! The metadata, keys and sector ciphers are `lib/fs/geli`'s.
//!
//! Requests (`gctl`, from geli(8)): `attach` (the user key geli(8) derived from the passphrase;
//! the kernel reads the metadata and opens the master key), `detach` and `onetime` (a random key
//! and no metadata: encrypted swap). At boot, before the root is mounted, every provider whose
//! metadata asks to be attached at boot (`geli init -b`) is attached with the keys the loader
//! handed over (`BootInfo::geli_keys`, FreeBSD's keybuf), which are then wiped.
//!
//! What it does not do (refused by name): data authentication, ciphers other than AES-XTS,
//! metadata before version 7, `setkey`/`delkey`/`kill`/`resize`/`suspend`, key files, and the
//! console passphrase prompt at boot (the loader asks instead).
//!
//! Behavior reference: sys/geom/eli/g_eli.c (`g_eli_taste`, `g_eli_create`, `g_eli_destroy`),
//! g_eli_ctl.c (`g_eli_ctl_attach`, `g_eli_ctl_detach`, `g_eli_ctl_onetime`), g_eli_privacy.c.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use geli::{Error as EliError, MasterKey, Metadata, Provider, flag};
use geom::ctl::{Request, Show};
use sched::{Sleepable, WaitQueue};
use storage::{Bio, BioError, BioOp, Disk, DiskInfo, DiskQueues, Hold, Rest};
use sync::SpinLock;

/// The class's name, as geli(8) and `confxml` give it.
pub(crate) const CLASS: &str = "ELI";
/// Whether the class is there. FreeBSD has it in a module (`geom_eli.ko`) that geli(8) or the
/// loader loads: `confxml` lists the class from then on, with or without an attached provider.
static LOADED: AtomicBool = AtomicBool::new(false);

/// Whether the class is among GEOM's: a request named it, or a provider was attached.
pub(crate) fn class_loaded() -> bool {
    LOADED.load(Ordering::Acquire)
}

/// The class is used: it is among GEOM's from now on.
pub(crate) fn load_class() {
    LOADED.store(true, Ordering::Release);
}

/// The suffix of a provider's decrypted provider.
const SUFFIX: &str = ".eli";
/// `G_ELI_VERSION`, which geli(8) reads from `kern.geom.eli.version`.
const VERSION: u32 = geli::VERSION;
/// How many times geli(8) overwrites metadata it destroys (`kern.geom.eli.overwrites`).
const OVERWRITES: u32 = 5;
/// Threads per attached provider (FreeBSD has one per CPU, `kern.geom.eli.threads`).
const MAX_THREADS: usize = 4;
/// The largest transfer one request may make.
const MAX_TRANSFER: usize = 128 * 1024;
/// opencrypto's AES-XTS (`CRYPTO_AES_XTS`).
const CRYPTO_AES_XTS: u16 = 22;

/// Requests waiting for a provider's threads, and whether it is going.
struct Queue {
    bios: SpinLock<(VecDeque<Bio>, bool)>,
    wake: WaitQueue,
}

impl DiskQueues for Queue {
    fn queues(&self) -> usize {
        1
    }

    fn submit(&self, _: &Sleepable, _: usize, bios: &mut VecDeque<Bio>) -> Rest {
        let mut q = self.bios.lock();
        if q.1 {
            drop(q);
            for bio in bios.drain(..) {
                bio.complete(Err(BioError::Gone));
            }
            return Rest::Resumed;
        }
        q.0.extend(bios.drain(..));
        drop(q);
        self.wake.wake_all();
        Rest::Resumed
    }
}

/// An attached provider.
struct Attached {
    /// The decrypted provider (`P.eli`).
    disk: Arc<Disk>,
    /// The parent's name as it was attached by (`gpt/abyssroot`, `nda0p3`).
    parent_name: String,
    /// `G_ELI_FLAG_*`, and the key length in bits.
    flags: u32,
    keylen: u16,
    /// The provider it decrypts, held exclusively.
    parent: Arc<Disk>,
    _hold: Hold,
    queue: Arc<Queue>,
}

static ATTACHED: SpinLock<Vec<Attached>> = SpinLock::new(Vec::new());
/// The loader's keys, until the root is mounted.
static BOOT_KEYS: SpinLock<Vec<[u8; bootproto::GELI_KEY_LEN]>> = SpinLock::new(Vec::new());

/// Keeps the loader's GELI keys (wiped in the handoff by `boot::take_geli_keys`) until the root
/// is mounted.
pub(crate) fn take_boot_keys(keys: Vec<[u8; bootproto::GELI_KEY_LEN]>) {
    *BOOT_KEYS.lock() = keys;
}

/// A thread of a provider: takes requests one at a time and does them through the parent.
fn worker(s: &Sleepable, q: &Queue, parent: &Disk, provider: &Provider, delete: bool) {
    loop {
        q.wake.wait_until(s, || {
            let b = q.bios.lock();
            !b.0.is_empty() || b.1
        });
        let next = {
            let mut b = q.bios.lock();
            if b.1 && b.0.is_empty() {
                return;
            }
            b.0.pop_front()
        };
        let Some(mut bio) = next else { continue };
        let r = match bio.op {
            BioOp::Read => {
                let len = bio.buf.len();
                match parent.read(s, bio.offset, len) {
                    Ok(mut data) => {
                        let r = provider
                            .decrypt_with::<kcrypto::Xts>(bio.offset, &mut data)
                            .map_err(|_| BioError::Invalid);
                        if r.is_ok() {
                            bio.buf.copy_from(&data);
                        }
                        wipe(&mut data);
                        r
                    }
                    Err(e) => Err(e),
                }
            }
            BioOp::Write => {
                let mut data = bio.buf.to_vec();
                let r = match provider.encrypt_with::<kcrypto::Xts>(bio.offset, &mut data) {
                    Ok(()) => parent.write(s, bio.offset, &data),
                    Err(_) => Err(BioError::Invalid),
                };
                // Ciphertext, but the plaintext was here a moment ago.
                wipe(&mut data);
                r
            }
            BioOp::Flush => parent.flush(s),
            // `G_ELI_FLAG_NODELETE`: deletes are refused, so what was written stays unreadable.
            BioOp::Delete(_) if !delete => Err(BioError::NotSupported),
            BioOp::Delete(n) => parent.delete(s, bio.offset, n),
        };
        bio.complete(r);
    }
}

fn wipe(v: &mut [u8]) {
    v.fill(0);
    core::hint::black_box(&*v);
}

/// `g_eli_create`: publishes `parent`'s decrypted provider, under `name` + `.eli`.
fn create(
    s: &Sleepable,
    name: &str,
    parent: &storage::Named,
    md: &Metadata,
    key: &MasterKey,
) -> Result<Arc<Disk>, String> {
    load_class();
    let sector = parent.sector_size();
    let provider = Provider::new(md, key, sector).map_err(|e| format!("{e}"))?;
    if u64::from(md.sectorsize) < u64::from(sector) || !md.sectorsize.is_multiple_of(sector) {
        return Err(format!("Invalid sector size {} for {name}.", md.sectorsize));
    }
    let read_only = md.flags & flag::RO != 0 || parent.is_read_only();
    let hold = parent
        .claim_layer(s, "eli", !read_only)
        .map_err(|e| format!("Cannot access {name} (error={}).", e.get()))?;
    let delete = md.flags & NODELETE == 0 && parent.delete_max() > 0;
    let queue = Arc::new(Queue {
        bios: SpinLock::new((VecDeque::new(), false)),
        wake: WaitQueue::new(),
    });
    let provider = Arc::new(provider);
    let threads = sched::online_cpus().clamp(1, MAX_THREADS);
    let under = parent.clone().into_disk();
    for _ in 0..threads {
        let (q, p, k) = (
            Arc::clone(&queue),
            Arc::clone(&under),
            Arc::clone(&provider),
        );
        if sched::spawn("g_eli", sched::Priority::KERNEL, move |s| {
            worker(s, &q, &p, &k, delete)
        })
        .is_err()
        {
            stop(&queue);
            return Err(String::from("Cannot create kernel thread."));
        }
    }
    let ss = md.sectorsize as usize;
    let info = DiskInfo {
        name: "eli",
        unit: 0,
        sector_size: md.sectorsize,
        sectors: provider.data_bytes() / u64::from(md.sectorsize),
        max_transfer: (parent.max_transfer().min(MAX_TRANSFER) / ss * ss).max(ss),
        read_only,
        delete_max: if delete { parent.delete_max() } else { 0 },
        can_flush: true,
    };
    let disk = storage::disk::publish_provider(
        s,
        &format!("{name}{SUFFIX}"),
        info,
        Arc::clone(&queue) as Arc<dyn DiskQueues>,
        true,
    );
    kprintln!("GEOM_ELI: Device {name}{SUFFIX} created.");
    kprintln!("GEOM_ELI: Encryption: AES-XTS {}", md.keylen);
    kprintln!("GEOM_ELI:     Crypto: {}", crypto_mode());
    ATTACHED.lock().push(Attached {
        disk: Arc::clone(&disk),
        parent_name: String::from(name),
        flags: md.flags | if read_only { flag::RO } else { 0 },
        keylen: md.keylen,
        parent: under,
        _hold: hold,
        queue,
    });
    // What is on it (a pool's labels, a partition table) is found as on any new provider.
    storage::disk::retaste(s, &disk);
    Ok(disk)
}

/// `G_ELI_FLAG_NODELETE`.
const NODELETE: u32 = 0x40;
/// `G_ELI_FLAG_WO_DETACH`: detach on last close (`geli attach -d`, `onetime -d`). Kept in the
/// flags; the provider is not yet detached by itself (it goes at shutdown).
const WO_DETACH: u32 = 0x4;

/// Fails what waits and ends the threads.
fn stop(q: &Queue) {
    let waiting = {
        let mut b = q.bios.lock();
        b.1 = true;
        core::mem::take(&mut b.0)
    };
    for bio in waiting {
        bio.complete(Err(BioError::Gone));
    }
    q.wake.wake_all();
}

/// `g_eli_destroy`: withdraws an attached provider; `EBUSY` while it is open, unless `force`.
fn destroy(s: &Sleepable, name: &str, force: bool) -> Result<(), String> {
    let name = name.strip_prefix("/dev/").unwrap_or(name);
    let wanted = if name.ends_with(SUFFIX) {
        String::from(name)
    } else {
        format!("{name}{SUFFIX}")
    };
    let found = {
        let mut list = ATTACHED.lock();
        let at = list.iter().position(|a| a.disk.name() == wanted);
        match at {
            Some(i) if !force && list[i].disk.in_use() => {
                return Err(format!(
                    "Cannot destroy device {wanted} (error={}).",
                    abi::errno::Errno::EBUSY.get()
                ));
            }
            Some(i) => list.remove(i),
            None => return Err(format!("Provider {} is invalid.", Show(name.as_bytes()))),
        }
    };
    storage::disk::withdraw(s, &found.disk);
    stop(&found.queue);
    kprintln!("GEOM_ELI: Device {wanted} destroyed.");
    drop(found);
    Ok(())
}

/// The last `sector` bytes of `disk`: where GELI keeps its metadata.
fn metadata_of(s: &Sleepable, disk: &Disk) -> Result<Metadata, EliError> {
    let sector = u64::from(disk.sector_size());
    let size = disk.bytes();
    if size < sector {
        return Err(EliError::NotGeli);
    }
    let last = disk
        .read(s, size - sector, usize::try_from(sector).unwrap_or(0))
        .map_err(|_| EliError::NotGeli)?;
    Metadata::parse(&last)
}

/// `g_eli_taste` at boot: every provider whose metadata asks to be attached at boot, with the
/// loader's keys; the keys are wiped once the root is mounted ([`forget_boot_keys`]).
pub(crate) fn taste_at_boot(s: &Sleepable) {
    if BOOT_KEYS.lock().is_empty() {
        return;
    }
    // The disks the buses are still finding first (`vfs_mountroot_wait`).
    bus::root_mount_wait(s);
    for disk in storage::disk::all() {
        if disk.name().ends_with(SUFFIX)
            || ATTACHED
                .lock()
                .iter()
                .any(|a| Arc::ptr_eq(&a.parent, &disk))
        {
            continue;
        }
        let Ok(md) = metadata_of(s, &disk) else {
            continue;
        };
        if md.provsize != disk.bytes()
            || md.flags & (flag::BOOT | flag::GELIBOOT) == 0
            || md.keys == 0
        {
            continue;
        }
        let key = BOOT_KEYS.lock().iter().find_map(|k| {
            let k = geli::UserKey(*k);
            md.unlock(&k).ok()
        });
        let Some(key) = key else {
            kprintln!("GEOM_ELI: No key from the loader opens {}.", disk.name());
            continue;
        };
        let named = storage::Named::from(Arc::clone(&disk));
        if let Err(e) = create(s, disk.name(), &named, &md, &key) {
            kprintln!("GEOM_ELI: {e}");
        }
    }
}

/// Wipes the loader's keys: the root is mounted (`g_eli_taste` takes no more after it).
pub(crate) fn forget_boot_keys() {
    let mut keys = BOOT_KEYS.lock();
    for k in keys.iter_mut() {
        wipe(k);
    }
    keys.clear();
}

/// An `int` (or `intmax_t`) argument of `req`, as geli(8) sends them.
fn int(req: &Request, name: &str) -> Option<i64> {
    let v = req.param(name)?;
    match v.len() {
        4 => Some(i64::from(i32::from_ne_bytes(v.try_into().ok()?))),
        8 => Some(i64::from_ne_bytes(v.try_into().ok()?)),
        _ => None,
    }
}

/// Like [`int`], recording the error geli(8)'s kernel gives for a missing one.
fn need(req: &mut Request, name: &str) -> Option<i64> {
    let v = int(req, name);
    if v.is_none() {
        req.error(format_args!("No '{name}' argument."));
    }
    v
}

/// `gctl_get_provider`: the provider argument `arg0` names, with or without `/dev/`.
fn provider_arg(req: &mut Request) -> Option<(String, storage::Named)> {
    let Some(raw) = req.ascii("arg0") else {
        req.error(format_args!("No 'arg0' argument."));
        return None;
    };
    let name = String::from_utf8_lossy(&raw).into_owned();
    let name = String::from(name.strip_prefix("/dev/").unwrap_or(&name));
    match storage::find_named(&name) {
        Some(p) => Some((name, p)),
        None => {
            req.error(format_args!(
                "Provider {} is invalid.",
                Show(name.as_bytes())
            ));
            None
        }
    }
}

/// `g_eli_config`: the class's requests.
pub(crate) fn ctlreq(s: &Sleepable, req: &mut Request, verb: &[u8]) {
    match verb {
        b"attach" => ctl_attach(s, req),
        b"detach" | b"stop" => ctl_detach(s, req),
        b"onetime" => ctl_onetime(s, req),
        b"setkey" | b"delkey" | b"kill" | b"resize" | b"suspend" | b"resume" | b"configure"
        | b"version" => {
            req.error(format_args!("Verb {} is not supported here.", Show(verb)));
        }
        _ => {
            req.error(format_args!("Unknown verb."));
        }
    }
}

/// `g_eli_ctl_attach`.
fn ctl_attach(s: &Sleepable, req: &mut Request) {
    let Some(nargs) = need(req, "nargs") else {
        return;
    };
    if nargs != 1 {
        req.error(format_args!("Invalid number of arguments."));
        return;
    }
    let Some(detach) = need(req, "detach") else {
        return;
    };
    let Some(readonly) = need(req, "readonly") else {
        return;
    };
    let dryrun = int(req, "dryrun").unwrap_or(0) != 0;
    if detach != 0 && readonly != 0 {
        req.error(format_args!("Options -d and -r are mutually exclusive."));
        return;
    }
    let Some((name, parent)) = provider_arg(req) else {
        return;
    };
    let mut md = match metadata_of(s, &parent) {
        Ok(md) => md,
        Err(EliError::Unsupported(what)) => {
            req.error(format_args!("Invalid or unsupported algorithms ({what})."));
            return;
        }
        Err(_) => {
            req.error(format_args!("Cannot read metadata from {name} (error=22)."));
            return;
        }
    };
    if md.keys == 0 {
        req.error(format_args!("No valid keys on {name}."));
        return;
    }
    let key = match req.param("key") {
        Some(k) if k.len() == geli::KEY_LEN => {
            let mut u = [0u8; geli::KEY_LEN];
            u.copy_from_slice(k);
            geli::UserKey(u)
        }
        _ => {
            req.error(format_args!("No 'key' argument."));
            return;
        }
    };
    let Ok(mkey) = md.unlock(&key) else {
        req.error(format_args!("Wrong key for {name}."));
        return;
    };
    if detach != 0 {
        md.flags |= WO_DETACH;
    }
    if readonly != 0 {
        md.flags |= flag::RO;
    }
    if ATTACHED
        .lock()
        .iter()
        .any(|a| a.disk.name() == format!("{name}{SUFFIX}"))
    {
        req.error(format_args!("Provider {name}{SUFFIX} already exists."));
        return;
    }
    if !dryrun && let Err(e) = create(s, &name, &parent, &md, &mkey) {
        req.error(format_args!("{e}"));
    }
}

/// `g_eli_ctl_detach`: each `argN` named.
fn ctl_detach(s: &Sleepable, req: &mut Request) {
    let Some(nargs) = need(req, "nargs") else {
        return;
    };
    if nargs <= 0 {
        req.error(format_args!("Missing device(s)."));
        return;
    }
    let Some(force) = need(req, "force") else {
        return;
    };
    let Some(_last) = need(req, "last") else {
        return;
    };
    for i in 0..nargs {
        let param = format!("arg{i}");
        let Some(raw) = req.ascii(&param) else {
            req.error(format_args!("No '{param}' argument."));
            return;
        };
        let name = String::from_utf8_lossy(&raw).into_owned();
        if let Err(e) = destroy(s, &name, force != 0) {
            req.error(format_args!("{e}"));
            return;
        }
    }
}

/// `g_eli_ctl_onetime`: a random master key, no metadata on disk (swap).
fn ctl_onetime(s: &Sleepable, req: &mut Request) {
    let Some(nargs) = need(req, "nargs") else {
        return;
    };
    if nargs != 1 {
        req.error(format_args!("Invalid number of arguments."));
        return;
    }
    let mut flags = flag::ONETIME;
    if int(req, "detach").unwrap_or(0) != 0 {
        flags |= WO_DETACH;
    }
    if int(req, "notrim").unwrap_or(0) != 0 {
        flags |= NODELETE;
    }
    if req
        .param("aalgo")
        .is_some_and(|a| geom::ctl::c_str(a) != b"" && geom::ctl::c_str(a) != b"none")
    {
        req.error(format_args!("Data authentication is not supported here."));
        return;
    }
    // `g_eli_str2ealgo`'s names; geli(8)'s default is "aes".
    let ealgo = req.ascii("ealgo").unwrap_or_else(|| b"aes".to_vec());
    let known = |n: &[u8]| ealgo.eq_ignore_ascii_case(n);
    if !(known(b"aes") || known(b"aes-xts")) {
        if [
            b"null".as_slice(),
            b"null-cbc",
            b"aes-cbc",
            b"camellia",
            b"camellia-cbc",
        ]
        .iter()
        .any(|n| known(n))
        {
            req.error(format_args!("Only AES-XTS is supported here."));
        } else {
            req.error(format_args!("Invalid encryption algorithm."));
        }
        return;
    }
    let keylen = match need(req, "keylen") {
        Some(0 | 128) => 128,
        Some(256) => 256,
        Some(_) => {
            req.error(format_args!("Invalid key length."));
            return;
        }
        None => return,
    };
    let Some((name, parent)) = provider_arg(req) else {
        return;
    };
    let sectorsize = match need(req, "sectorsize") {
        Some(0) => parent.sector_size(),
        Some(n) => match u32::try_from(n) {
            Ok(n)
                if n.is_power_of_two() && n.is_multiple_of(parent.sector_size()) && n <= 65536 =>
            {
                n
            }
            _ => {
                req.error(format_args!("Invalid sector size."));
                return;
            }
        },
        None => return,
    };
    let mut mkey = MasterKey([0; 2 * geli::KEY_LEN]);
    if crate::random::fill(&mut mkey.0).is_err() {
        req.error(format_args!(
            "Cannot generate a key: the random device is not seeded."
        ));
        return;
    }
    let md = Metadata {
        version: VERSION,
        flags,
        ealgo: CRYPTO_AES_XTS,
        keylen,
        aalgo: 0,
        provsize: parent.bytes(),
        sectorsize,
        keys: 1,
        iterations: 0,
        salt: [0; geli::SALT_LEN],
        mkeys: [0; 2 * geli::MKEY_LEN],
    };
    if ATTACHED
        .lock()
        .iter()
        .any(|a| a.disk.name() == format!("{name}{SUFFIX}"))
    {
        req.error(format_args!("Provider {name}{SUFFIX} already exists."));
        return;
    }
    if let Err(e) = create(s, &name, &parent, &md, &mkey) {
        req.error(format_args!("{e}"));
    }
}

/// The class's `kern.geom.eli` node: `version` (geli(8) checks it) and `overwrites`.
pub(crate) fn init(s: &Sleepable) {
    use sysctl::Number;
    crate::sysctl::with(s, |t| {
        let Some(kern) = t.child(t.root(), "kern") else {
            return;
        };
        let Some(g) = t.child(kern, "geom") else {
            return;
        };
        let Ok(eli) = t.add_node(g, Number::Auto, "eli", "GEOM_ELI stuff") else {
            return;
        };
        let _ = t.add_value(
            eli,
            Number::Auto,
            "version",
            "GELI version",
            sysctl::Value::Uint(alloc::boxed::Box::new(|| VERSION)),
        );
        let _ = t.add_value(
            eli,
            Number::Auto,
            "overwrites",
            "Number of times on-disk keys should be overwritten when destroying them",
            sysctl::Value::Uint(alloc::boxed::Box::new(|| OVERWRITES)),
        );
    });
}

/// An attached provider as `kern.geom.confxml` shows it.
pub(crate) struct Info {
    /// The provider it decrypts.
    pub(crate) parent: String,
    pub(crate) read_only: bool,
    /// Its geom's configuration (`g_eli_dumpconf`).
    pub(crate) config: Vec<geom::Field>,
}

/// The names `g_eli_dumpconf` gives the flags, in its order.
const FLAG_NAMES: [(u32, &str); 15] = [
    (0x0010_0000, "SUSPEND"),
    (0x0008_0000, "SINGLE-KEY"),
    (0x0004_0000, "NATIVE-BYTE-ORDER"),
    (flag::ONETIME, "ONETIME"),
    (flag::BOOT, "BOOT"),
    (WO_DETACH, "W-DETACH"),
    (0x8, "RW-DETACH"),
    (flag::AUTH, "AUTH"),
    (0x0001_0000, "W-OPEN"),
    (0x0002_0000, "DESTROY"),
    (flag::RO, "READ-ONLY"),
    (NODELETE, "NODELETE"),
    (flag::GELIBOOT, "GELIBOOT"),
    (flag::GELIDISPLAYPASS, "GELIDISPLAYPASS"),
    (0x200, "AUTORESIZE"),
];

/// `d`'s ELI geom, if `d` is an attached provider.
pub(crate) fn info(d: &Arc<Disk>) -> Option<Info> {
    let list = ATTACHED.lock();
    let a = list.iter().find(|a| Arc::ptr_eq(&a.disk, d))?;
    let names: Vec<&str> = FLAG_NAMES
        .iter()
        .filter(|&&(f, _)| a.flags & f != 0)
        .map(|&(_, n)| n)
        .collect();
    // One key per 2^20 sectors (`g_eli_key_init`); each is derived when used, none are cached.
    let keys =
        (a.disk.bytes().saturating_sub(1) >> 20) / u64::from(a.disk.sector_size().max(1)) + 1;
    let mut config = alloc::vec![
        geom::Field::new("KeysTotal", keys),
        geom::Field::new("KeysAllocated", keys),
        geom::Field::new(
            "Flags",
            if names.is_empty() {
                String::from("NONE")
            } else {
                names.join(", ")
            }
        ),
    ];
    if a.flags & flag::ONETIME == 0 {
        config.push(geom::Field::new("UsedKey", 0));
    }
    config.extend([
        geom::Field::new("Version", VERSION),
        geom::Field::new("Crypto", crypto_mode()),
        geom::Field::new("KeyLength", a.keylen),
        geom::Field::new("EncryptionAlgorithm", "AES-XTS"),
        geom::Field::new("State", "ACTIVE"),
    ]);
    Some(Info {
        parent: a.parent_name.clone(),
        read_only: a.flags & flag::RO != 0,
        config,
    })
}

/// `g_eli_dumpconf`'s name for how sectors are encrypted: the CPU's AES instructions are
/// FreeBSD's `aesni` and `armv8crypto`, "accelerated software".
fn crypto_mode() -> &'static str {
    if kcrypto::accelerated() {
        "accelerated software"
    } else {
        "software"
    }
}
