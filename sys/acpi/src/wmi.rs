// SPDX-License-Identifier: BSD-2-Clause
//! `acpi_wmi`: Windows Management Instrumentation devices (`PNP0C14`), a
//! maker's own firmware interface. Its `_WDG` lists blocks by GUID: data to
//! read, methods to call, events. What they mean is the maker's; a block
//! with a GUID everyone uses describes the others.
//!
//! - `/dev/wmistatN` shows the list, one open at a time.
//! - `dev.acpi_wmi.N.bmof` is the description, a compiled Managed Object
//!   Format file.
//!
//! Attaching reads the list and that description, and calls nothing else.
//! Either may be a method: the OptiPlex 3060's lists ask its firmware, by a
//! system management interrupt, how many of some blocks there are.
//! FreeBSD's drivers for some laptops sit on top, calling methods and
//! taking events; none is here, so neither are the calls they would use.
//!
//! Behavior reference: sys/dev/acpi_support/acpi_wmi.c.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use aml::{Host, Interpreter, NodeId, Value};
use bus::{
    AttachCx, AttachError, Busy, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason,
};
use devtree::ids::AcpiId;
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sysctl::Number;
use vfs::{CharDevice, Uio};

use crate::bus::AcpiDevice;
use crate::service::service;

/// The length of an entry of `_WDG`.
const ENTRY: usize = 20;

/// A block's flags (`ACPI_WMI_REGFLAG_*`).
mod flag {
    /// Reading it is slow: it is to be switched on for the time.
    pub(super) const EXPENSIVE: u8 = 1 << 0;
    pub(super) const METHOD: u8 = 1 << 1;
    pub(super) const STRING: u8 = 1 << 2;
    pub(super) const EVENT: u8 = 1 << 3;
}

/// The GUID of the blocks' description
/// (`05901221-D566-11D1-B2F0-00A0C9062910`), as it is in memory.
const DESCRIPTION: [u8; 16] = [
    0x21, 0x12, 0x90, 0x05, 0x66, 0xd5, 0xd1, 0x11, 0xb2, 0xf0, 0x00, 0xa0, 0xc9, 0x06, 0x29, 0x10,
];

/// A block `_WDG` lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    guid: [u8; 16],
    /// The last two letters of its methods' names, or an event's number.
    id: [u8; 2],
    instances: u8,
    flags: u8,
}

/// The blocks of a `_WDG`; an entry cut short is not one.
fn blocks(wdg: &[u8]) -> Vec<Block> {
    let (entries, _) = wdg.as_chunks::<ENTRY>();
    entries
        .iter()
        .map(|e| {
            let mut guid = [0; 16];
            guid.copy_from_slice(&e[..16]);
            Block {
                guid,
                id: [e[16], e[17]],
                instances: e[18],
                flags: e[19],
            }
        })
        .collect()
}

impl Block {
    fn is(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    /// The name of the method or value `prefix` has for it (`WQAA`).
    /// None if firmware's letters cannot be in a name.
    fn name(&self, prefix: &str) -> Option<String> {
        let id = core::str::from_utf8(&self.id).ok()?;
        id.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            .then(|| format!("{prefix}{id}"))
    }

    /// Reads its first instance (`acpi_wmi_get_block`).
    fn read(&self, i: &mut Interpreter, h: &mut dyn Host, node: NodeId) -> Option<Value> {
        if self.is(flag::METHOD | flag::EVENT) {
            return None;
        }
        // One with no switch, or whose switch fails, is read all the same.
        let switch = |i: &mut Interpreter, h: &mut dyn Host, on| {
            if self.is(flag::EXPENSIVE)
                && let Some(name) = self.name("WC")
            {
                let _ = i.evaluate_child(node, &name, vec![Value::Integer(on)], h);
            }
        };
        let name = self.name("WQ")?;
        switch(i, h, 1);
        let v = i.evaluate_child(node, &name, vec![Value::Integer(0)], h);
        switch(i, h, 0);
        v.ok().flatten()
    }

    /// Its line of `/dev/wmistatN`.
    fn line(&self, out: &mut Vec<u8>) {
        let yes = |on| if on { "YES" } else { "NO" };
        let g = &self.guid;
        let mut s = String::new();
        // The first three fields are numbers, little-endian in memory.
        for (k, at) in [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15]
            .into_iter()
            .enumerate()
        {
            if matches!(k, 4 | 6 | 8 | 10) {
                s.push('-');
            }
            let _ = write!(s, "{:02X}", g[at]);
        }
        let expensive = yes(self.is(flag::EXPENSIVE));
        out.extend(format!("{{{s}}} {:3} {expensive:<5}", self.instances).bytes());
        if self.is(flag::METHOD) {
            out.extend([b'W', b'M', self.id[0], self.id[1], b' ']);
        } else {
            out.extend(b"NO   ");
        }
        out.extend(format!("{:<4}", yes(self.is(flag::STRING))).bytes());
        if self.is(flag::EVENT) {
            // A `+` for the blank would be an event some driver takes.
            out.extend(format!("0x{:02X}  -\n", self.id[0]).bytes());
        } else {
            out.extend(b"NO    ");
            out.extend(self.id);
            out.push(b'\n');
        }
    }
}

/// What `/dev/wmistatN` says.
fn listing(blocks: &[Block]) -> Vec<u8> {
    let mut out = b"GUID                                  INST EXPE METH STR EVENT OID\n".to_vec();
    blocks.iter().for_each(|b| b.line(&mut out));
    out
}

/// What a device's firmware says of itself.
#[derive(Debug)]
struct Found {
    blocks: Vec<Block>,
    /// The blocks' description, if there is one that can be read.
    bmof: Option<Vec<u8>>,
}

/// Reads the device at `node`; None without a `_WDG` to read.
fn find(i: &mut Interpreter, h: &mut dyn Host, node: NodeId) -> Option<Found> {
    let Ok(Some(Value::Buffer(wdg))) = i.evaluate_child(node, "_WDG", Vec::new(), h) else {
        return None;
    };
    let blocks = blocks(&wdg);
    let described = blocks.iter().find(|b| b.guid == DESCRIPTION);
    let bmof = match described.and_then(|b| b.read(i, h, node)) {
        Some(Value::Buffer(b)) => Some(b),
        _ => None,
    };
    Some(Found { blocks, bmof })
}

impl Found {
    fn described(&self) -> bool {
        self.blocks.iter().any(|b| b.guid == DESCRIPTION)
    }
}

static OPEN: LockClass = LockClass::new("wmistat open", 250);

/// `/dev/wmistatN`.
struct Node {
    text: Arc<[u8]>,
    /// Whether it is open.
    open: Arc<AtomicBool>,
}

impl CharDevice for Node {
    fn instance(&self, _: &Sleepable) -> Result<Option<Arc<dyn CharDevice>>, Errno> {
        if self.open.swap(true, Ordering::AcqRel) {
            return Err(Errno::EBUSY);
        }
        Ok(Some(Arc::new(Open {
            text: Arc::clone(&self.text),
            open: Arc::clone(&self.open),
            read: Mutex::new(&OPEN, 0),
        })))
    }
}

/// The one open of it, and how much has been read.
struct Open {
    text: Arc<[u8]>,
    open: Arc<AtomicBool>,
    read: Mutex<usize>,
}

impl CharDevice for Open {
    fn read(&self, s: &Sleepable, uio: &mut dyn Uio, _: u64, _: bool) -> Result<usize, Errno> {
        let mut at = self.read.lock(s);
        let n = uio.copy_out(&self.text[*at..])?;
        *at += n;
        Ok(n)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Release);
    }
}

/// `acpi_wmiN`.
#[derive(Debug)]
pub struct AcpiWmi {
    found: Found,
    open: Arc<AtomicBool>,
}

impl Driver for AcpiWmi {
    const NAME: &'static str = "acpi_wmi";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("PNP0C14")]);

    fn describe(_: &Ident) -> String {
        "ACPI-WMI mapping".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let svc = service().ok_or(AttachError::Decline)?;
        let node = cx
            .bus_data::<AcpiDevice>()
            .ok_or(AttachError::Decline)?
            .node;
        let found = svc
            .run(cx.sleepable(), move |i, h| find(i, h, node))
            .ok_or(AttachError::Device("couldn't parse _WDG"))?;
        if found.described() {
            svc.ops()
                .log(format_args!("acpi_wmi{}: Embedded MOF found", cx.unit()));
        }
        Ok(Self {
            found,
            open: Arc::new(AtomicBool::new(false)),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let unit = cx.unit();
        // UID_ROOT, GID_WHEEL, 0644.
        cx.publish_dev(
            &format!("wmistat{unit}"),
            0o644,
            0,
            0,
            Arc::new(Node {
                text: listing(&self.found.blocks).into(),
                open: Arc::clone(&self.open),
            }),
        )?;
        if let Some(bmof) = &self.found.bmof {
            bus::manager().sysctl(cx.sleepable(), &mut |t| {
                let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                    return;
                };
                let bytes = bmof.clone();
                let _ = t.add_value(
                    node,
                    Number::Auto,
                    "bmof",
                    "MOF Blob",
                    sysctl::Value::Opaque {
                        format: "A",
                        read: alloc::boxed::Box::new(move |out| out.extend_from_slice(&bytes)),
                    },
                );
            });
        }
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}

    fn may_detach(&self) -> Result<(), Busy> {
        if self.open.load(Ordering::Acquire) {
            Err(Busy)
        } else {
            Ok(())
        }
    }
}

/// The declaration for the build's driver table.
pub const WMI: DriverDecl = DriverDecl::of::<AcpiWmi>();

#[cfg(test)]
mod tests {
    use super::*;

    /// Each WMI device of a corpus machine, in the order of its namespace:
    /// its path and what is found.
    fn devices(machine: &str) -> Vec<(String, Found)> {
        let (mut i, mut h) = acpi_corpus::load(machine);
        let mut out = Vec::new();
        for d in i.devices() {
            if i.hid(d, &mut h).ok().flatten().as_deref() == Some("PNP0C14") {
                let path = i.path(d).to_text();
                let f = find(&mut i, &mut h, d).unwrap_or_else(|| {
                    panic!(
                        "{path}: {:?}",
                        i.evaluate_child(d, "_WDG", Vec::new(), &mut h)
                    )
                });
                out.push((path, f));
            }
        }
        out
    }

    /// The OptiPlex 3060's five devices read as under FreeBSD 15.2, but
    /// for the numbers of instances: two lists take those from firmware
    /// that only the machine has.
    #[test]
    fn the_optiplexs_are_as_freebsd_shows_them() {
        let recorded = include_str!("../../../tests/corpus/opt3060/freebsd/wmistat.txt");
        let mut ours = String::new();
        for (n, (path, f)) in devices("opt3060").iter().enumerate() {
            let len = f.bmof.as_ref().expect("described").len();
            ours += &format!("acpi_wmi{n} handle={path} bmof {len}\n");
            ours += core::str::from_utf8(&listing(&f.blocks)).unwrap();
        }
        let uncounted = |l: &str| match l.strip_prefix('{') {
            Some(b) => format!("{{{}   ?{}\n", &b[..37], &b[41..]),
            None => format!("{l}\n"),
        };
        let ours: String = ours.lines().map(uncounted).collect();
        // Without the checksums.
        let theirs: String = recorded
            .lines()
            .map(|l| match l.split_once(" bmof ") {
                Some((dev, b)) => format!("{dev} bmof {}\n", b.split(' ').next().unwrap()),
                None => uncounted(l),
            })
            .collect();
        assert_eq!(ours, theirs);
    }

    /// Every description is of the kind it should be: a compressed file,
    /// which begins with its mark and has its length.
    #[test]
    fn descriptions_are_compiled_mof() {
        for m in ["opt3060", "x870e"] {
            let all = devices(m);
            assert!(!all.is_empty(), "{m}");
            for (path, f) in all {
                let b = f.bmof.expect("described");
                assert_eq!(b[..8], *b"FOMB\x01\0\0\0", "{m} {path}");
                let len = u32::from_le_bytes(b[8..12].try_into().unwrap());
                assert!(16 + len as usize <= b.len(), "{m} {path}: {len}");
            }
        }
    }

    #[test]
    fn odd_firmware_does_no_harm() {
        assert!(blocks(&[]).is_empty());
        let mut e = [0u8; ENTRY];
        e[..16].copy_from_slice(&DESCRIPTION);
        e[16..].copy_from_slice(&[0xff, b'"', 0xff, 0xff]);
        // An entry, and part of another.
        let twice = [e, e].concat();
        let b = blocks(&twice[..ENTRY + 19]);
        assert_eq!(b.len(), 1);
        // Letters that are none name nothing.
        assert_eq!(b[0].name("WQ"), None);
        let text = listing(&b);
        assert!(text.ends_with(b"} 255 YES  WM\xff\" YES 0xFF  -\n"));
    }
}
