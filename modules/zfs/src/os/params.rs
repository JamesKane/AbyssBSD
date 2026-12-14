// SPDX-License-Identifier: BSD-2-Clause
//! The tunables, `vfs.zfs.*`, and the version nodes `zfs(8)` will not run without. The records
//! are those the C's `ZFS_MODULE_PARAM` macros leave in one section (sys/mod.h). A value may
//! come at load from the kernel environment (`vfs.zfs.arc.max="..."`).
//!
//! The setters FreeBSD writes by hand are here too: each has the C's handler shape, so that a
//! record names it, and does with the value what FreeBSD's does.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/zfs/sysctl_os.c.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::sync::atomic::{
    AtomicBool, AtomicI32, AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};

use abi::errno::Errno;
use sched::Sleepable;
use sysctl::{NodeId, Number, Tree, Value, WriteFn};

/// A record of the `set_zfs_params` section (sys/mod.h).
#[repr(C)]
struct Parameter {
    scope: *const c_char,
    name: *const c_char,
    description: *const c_char,
    /// Null for a virtual one.
    variable: *mut c_void,
    handler: Option<Handler>,
    kind: c_int,
    writable: c_int,
}

const INT: c_int = 1;
const UINT: c_int = 2;
const U64: c_int = 3;
const ULONG: c_int = 4;
const STRING: c_int = 5;

/// `SYSCTL_HANDLER_ARGS`.
type Handler = unsafe extern "C" fn(*mut c_void, *mut c_void, isize, *mut Request) -> c_int;

/// `struct sysctl_req` (sys/mod.h), ours: what is read goes to a `Vec`.
#[repr(C)]
pub(super) struct Request {
    new: *const u8,
    new_len: usize,
    old: *mut Vec<u8>,
    old_len: usize,
}

/// Each scope a record names, and the nodes under `vfs.zfs` it stands for. A name's
/// underscores do not say where it divides.
const SCOPES: &[(&str, &[&str])] = &[
    ("zfs", &[]),
    ("zfs_arc", &["arc"]),
    ("zfs_brt", &["brt"]),
    ("zfs_condense", &["condense"]),
    ("zfs_dbuf", &["dbuf"]),
    ("zfs_dbuf_cache", &["dbuf_cache"]),
    ("zfs_deadman", &["deadman"]),
    ("zfs_dedup", &["dedup"]),
    ("zfs_l2arc", &["l2arc"]),
    ("zfs_livelist", &["livelist"]),
    ("zfs_livelist_condense", &["livelist", "condense"]),
    ("zfs_lua", &["lua"]),
    ("zfs_metaslab", &["metaslab"]),
    ("zfs_mg", &["mg"]),
    ("zfs_multihost", &["multihost"]),
    ("zfs_prefetch", &["prefetch"]),
    ("zfs_reconstruct", &["reconstruct"]),
    ("zfs_recv", &["recv"]),
    ("zfs_send", &["send"]),
    ("zfs_spa", &["spa"]),
    ("zfs_trim", &["trim"]),
    ("zfs_txg", &["txg"]),
    ("zfs_vdev", &["vdev"]),
    ("zfs_vdev_file", &["vdev", "file"]),
    ("zfs_vdev_mirror", &["vdev", "mirror"]),
    ("zfs_vol", &["vol"]),
    ("zfs_vnops", &["vnops"]),
    ("zfs_zevent", &["zevent"]),
    ("zfs_zil", &["zil"]),
    ("zfs_zio", &["zio"]),
];

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs), and both
// are of one build.
unsafe extern "Rust" {
    safe fn abyss_with_sysctls(s: &Sleepable, f: &mut dyn FnMut(&mut Tree));
    safe fn abyss_getenv(name: &[u8]) -> Option<Vec<u8>>;
    safe fn abyss_console_write(text: &[u8]);
}

// SAFETY: the linker makes the two bounds of the section, which holds `Parameter`s;
// modules/zfs/c/os_layer.c defines the constants, never written.
unsafe extern "C" {
    static __start_set_zfs_params: Parameter;
    static __stop_set_zfs_params: Parameter;
    safe static zfs_abyss_ioctl_version: c_int;
    static zfs_abyss_module_version: c_char;
}

/// Whether writers may still call into ZFS, and how many are.
static OPEN: AtomicBool = AtomicBool::new(false);
static WRITERS: AtomicUsize = AtomicUsize::new(0);

fn records() -> &'static [Parameter] {
    // SAFETY: the two bounds of one section, an array of records between them.
    unsafe {
        let start = &raw const __start_set_zfs_params;
        let stop = &raw const __stop_set_zfs_params;
        core::slice::from_raw_parts(start, stop.offset_from_unsigned(start))
    }
}

/// # Safety
/// `text` is a string of the module's own.
unsafe fn text(text: *const c_char) -> &'static str {
    // SAFETY: the caller's contract.
    unsafe { CStr::from_ptr(text) }.to_str().unwrap_or("")
}

impl Parameter {
    fn scope(&self) -> &'static str {
        // SAFETY: the record's strings are literals.
        unsafe { text(self.scope) }
    }

    fn name(&self) -> &'static str {
        // SAFETY: as above.
        unsafe { text(self.name) }
    }

    fn path(&self) -> Option<&'static [&'static str]> {
        SCOPES.iter().find(|(s, _)| *s == self.scope()).map(|x| x.1)
    }

    /// The value of a numeric one, widened.
    fn number(&self) -> u64 {
        let v = self.variable;
        // SAFETY: the variable is one of the record's kind, a word the C reads and writes
        // without a lock, as these do.
        unsafe {
            match self.kind {
                INT => u64::from(
                    (*v.cast::<AtomicI32>())
                        .load(Ordering::Relaxed)
                        .cast_unsigned(),
                ),
                UINT => u64::from((*v.cast::<AtomicU32>()).load(Ordering::Relaxed)),
                _ => (*v.cast::<AtomicU64>()).load(Ordering::Relaxed),
            }
        }
    }

    /// The value of a 32-bit one.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the number of a 32-bit kind is widened from 32 bits"
    )]
    fn word(&self) -> u32 {
        self.number() as u32
    }

    /// Sets it from `bytes`, through its handler if it has one.
    fn set(&self, bytes: &[u8]) -> Result<(), Errno> {
        if let Some(handler) = self.handler {
            let mut request = Request {
                new: bytes.as_ptr(),
                new_len: bytes.len(),
                old: core::ptr::null_mut(),
                old_len: 0,
            };
            // SAFETY: a handler of the record's, given its variable and a request of new
            // bytes, on a thread that may sleep.
            let error =
                unsafe { handler(core::ptr::null_mut(), self.variable, 0, &raw mut request) };
            return match error {
                0 => Ok(()),
                e => Err(Errno::from_raw(e.abs()).unwrap_or(Errno::EINVAL)),
            };
        }
        let v = self.variable;
        // SAFETY: as `number`.
        unsafe {
            match self.kind {
                INT => (*v.cast::<AtomicI32>()).store(
                    i32::from_ne_bytes(*bytes.first_chunk().ok_or(Errno::EINVAL)?),
                    Ordering::Relaxed,
                ),
                UINT => (*v.cast::<AtomicU32>()).store(
                    u32::from_ne_bytes(*bytes.first_chunk().ok_or(Errno::EINVAL)?),
                    Ordering::Relaxed,
                ),
                U64 | ULONG => (*v.cast::<AtomicU64>()).store(
                    u64::from_ne_bytes(*bytes.first_chunk().ok_or(Errno::EINVAL)?),
                    Ordering::Relaxed,
                ),
                // A string of the C's own: writing one needs its handler.
                _ => return Err(Errno::EPERM),
            }
        }
        Ok(())
    }

    /// Appends a string one's value.
    fn read_string(&self, out: &mut String) {
        if let Some(handler) = self.handler {
            let mut bytes = Vec::new();
            let mut request = Request {
                new: core::ptr::null(),
                new_len: 0,
                old: &raw mut bytes,
                old_len: usize::MAX,
            };
            // SAFETY: as `set`, asking only to read.
            unsafe { handler(core::ptr::null_mut(), self.variable, 0, &raw mut request) };
            let end = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
            out.push_str(&String::from_utf8_lossy(&bytes[..end]));
            return;
        }
        // SAFETY: a `char *` variable, which is a string or null.
        unsafe {
            let s = (*self.variable.cast::<AtomicPtr<c_char>>()).load(Ordering::Acquire);
            if !s.is_null() {
                out.push_str(&CStr::from_ptr(s).to_string_lossy());
            }
        }
    }

    fn value(&'static self) -> Value {
        // A record is in the module's read-only data, for as long as its nodes.
        match self.kind {
            // FreeBSD shows an unsigned one that has a handler as `int`, but for the
            // sector shifts.
            UINT if self.handler.is_some() && !self.name().ends_with("_auto_ashift") => {
                Value::Int(Box::new(move || self.word().cast_signed()))
            }
            INT => Value::Int(Box::new(move || self.word().cast_signed())),
            UINT => Value::Uint(Box::new(move || self.word())),
            U64 => Value::U64(Box::new(move || self.number())),
            ULONG => Value::Ulong(Box::new(move || self.number())),
            _ => Value::Str(Box::new(move |out| self.read_string(out))),
        }
    }

    fn writer(&'static self) -> WriteFn {
        Arc::new(move |bytes: &[u8]| guarded(|| self.set(bytes)))
    }
}

// SAFETY: the records are read-only, and what they point to is shared as C's parameters are.
unsafe impl Sync for Parameter {}

/// Runs a write, unless the module is going.
fn guarded(f: impl FnOnce() -> Result<(), Errno>) -> Result<(), Errno> {
    WRITERS.fetch_add(1, Ordering::SeqCst);
    let result = if OPEN.load(Ordering::SeqCst) {
        f()
    } else {
        Err(Errno::ENXIO)
    };
    WRITERS.fetch_sub(1, Ordering::SeqCst);
    result
}

/// A number as `loader.conf` writes one: decimal or `0x`, with `k`, `m`, `g` or `t`.
fn parse(value: &[u8]) -> Option<u64> {
    let s = core::str::from_utf8(value).ok()?.trim();
    let (s, shift) = match s.as_bytes().last()?.to_ascii_lowercase() {
        b'k' => (&s[..s.len() - 1], 10),
        b'm' => (&s[..s.len() - 1], 20),
        b'g' => (&s[..s.len() - 1], 30),
        b't' => (&s[..s.len() - 1], 40),
        _ => (s, 0),
    };
    let n = match s.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok()?,
        None => match s.strip_prefix('-') {
            Some(n) => n.parse::<u64>().ok()?.wrapping_neg(),
            None => s.parse().ok()?,
        },
    };
    n.checked_shl(shift)
}

/// Sets what the kernel environment sets, before ZFS starts, as `CTLFLAG_TUN` does.
#[allow(
    clippy::cast_possible_truncation,
    reason = "a number too big for an int is cut to one, as FreeBSD's tunables are"
)]
pub(crate) fn tune() {
    for p in records().iter().filter(|p| p.writable != 0) {
        let Some(path) = p.path() else { continue };
        let mut name = String::from("vfs.zfs");
        for part in path.iter().copied().chain([p.name()]) {
            name.push('.');
            name.push_str(part);
        }
        let Some(value) = abyss_getenv(name.as_bytes()) else {
            continue;
        };
        let set = if p.kind == STRING {
            p.set(&value)
        } else {
            match parse(&value) {
                Some(n) if p.kind == INT || p.kind == UINT => p.set(&(n as u32).to_ne_bytes()),
                Some(n) => p.set(&n.to_ne_bytes()),
                None => Err(Errno::EINVAL),
            }
        };
        if set.is_err() {
            refused(&name);
        }
    }
    setters::tune(|name| parse(&abyss_getenv(format!("vfs.zfs.{name}").as_bytes())?));
}

/// Says that a value from the kernel environment was not taken.
fn refused(name: &str) {
    abyss_console_write(format!("zfs: {name}: the tunable was refused\n").as_bytes());
}

/// The child of `parent` named `name`, made if it is not there.
fn node(t: &mut Tree, parent: NodeId, name: &str, description: &str) -> Option<NodeId> {
    t.child(parent, name)
        .or_else(|| t.add_node(parent, Number::Auto, name, description).ok())
}

fn add(t: &mut Tree, parent: NodeId, p: &'static Parameter) {
    // SAFETY: the record's strings are literals.
    let description = unsafe { text(p.description) };
    let added = if p.writable != 0 {
        t.add_writable(
            parent,
            Number::Auto,
            p.name(),
            description,
            0,
            p.value(),
            p.writer(),
        )
    } else {
        t.add_value(parent, Number::Auto, p.name(), description, p.value())
    };
    if added.is_err() {
        sched::lock::report(format_args!("zfs: sysctl {} is there twice", p.name()));
    }
}

/// Makes `vfs.zfs`.
pub(crate) fn publish(s: &Sleepable) {
    OPEN.store(true, Ordering::SeqCst);
    abyss_with_sysctls(s, &mut |t| {
        let Some(zfs) = t
            .child(t.root(), "vfs")
            .and_then(|vfs| node(t, vfs, "zfs", "ZFS file system"))
        else {
            return;
        };
        if let Some(version) = node(t, zfs, "version", "ZFS versions") {
            // SAFETY: a string of the module's, never written.
            let module = unsafe { text(&raw const zfs_abyss_module_version) };
            let _ = t.add_value(
                version,
                Number::Auto,
                "module",
                "OpenZFS module version",
                Value::text(module),
            );
            let _ = t.add_value(
                version,
                Number::Auto,
                "ioctl",
                "ZFS_IOCTL_VERSION",
                Value::int(zfs_abyss_ioctl_version),
            );
        }
        for p in records() {
            let Some(path) = p.path() else {
                sched::lock::report(format_args!("zfs: parameter scope {} unknown", p.scope()));
                continue;
            };
            let parent = path
                .iter()
                .try_fold(zfs, |parent, part| node(t, parent, part, "ZFS"));
            if let Some(parent) = parent {
                add(t, parent, p);
            }
        }
        setters::legacy(t, zfs);
        if let Some(version) = node(t, zfs, "version", "ZFS versions") {
            // `ZFS_ACL_VERSION`, `SPA_VERSION` and `ZPL_VERSION`.
            for (name, v) in [("acl", 1), ("spa", 5000), ("zpl", 5)] {
                let _ = t.add_value(version, Number::Auto, name, "ZFS version", Value::int(v));
            }
        }
    });
}

/// Takes `vfs.zfs` away, waiting for a write in it.
pub(crate) fn retire(s: &Sleepable) {
    abyss_with_sysctls(s, &mut |t| {
        let zfs = t.child(t.root(), "vfs").and_then(|vfs| t.child(vfs, "zfs"));
        if let Some(zfs) = zfs {
            t.remove(zfs);
        }
    });
    OPEN.store(false, Ordering::SeqCst);
    while WRITERS.load(Ordering::SeqCst) != 0 {
        sched::yield_now();
    }
}

mod setters;
