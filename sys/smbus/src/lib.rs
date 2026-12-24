// SPDX-License-Identifier: BSD-2-Clause
//! `smbus` and `smb`: the System Management Bus under its controller, and
//! `/dev/smbN` on it for `smbmsg(8)`.
//!
//! - A controller's driver implements [`Host`] and adds `smbus` in its
//!   start ([`add_bus`]), as a FreeBSD controller's attach adds its child.
//! - A [`Bus`] carries one transfer at a time. FreeBSD's callers take the
//!   bus and give it back (`smbus_request_bus`); here the transfer does.
//! - `smb` is a module GENERIC leaves out, which nothing loads by itself:
//!   each bus gets its `smb` child once it is loaded ([`set_loaded`]).
//!
//! The kernel installs its user-memory access ([`set_user_memory`])
//! before devices attach; `smb`'s requests are in [`smb`].
//!
//! Behavior reference: sys/dev/smbus/smbus.c, smbconf.c, smb.c.

#![no_std]
// The tests make a `Sleepable` for the host; the crate itself has no
// unsafe code.
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

extern crate alloc;

pub mod smb;

use alloc::format;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use abi::errno::Errno;
use abi::smb::SMB_MAXBLOCKSIZE;
use bus::{
    AttachCx, AttachError, DetachReason, DeviceId, Driver, DriverDecl, Ident, Ids, StartCx, StopCx,
    StopReason,
};
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::{Once, SpinLock};
use vfs::{CharDevice, Uio};

use crate::smb::UserMemory;

static USER: Once<&'static dyn UserMemory> = Once::new();

/// Installs the kernel's access to user memory, once, before devices
/// attach.
pub fn set_user_memory(m: &'static dyn UserMemory) {
    let _ = USER.set(m);
}

/// A target's address in FreeBSD's 8-bit form: the 7-bit address shifted
/// left once, the direction bit clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address(u8);

impl Address {
    /// The address `v`, or `None` if its direction bit is set. As in
    /// FreeBSD, only the low byte counts.
    #[must_use]
    pub fn new(v: i32) -> Option<Self> {
        let [low, ..] = v.to_le_bytes();
        (low & 1 == 0).then_some(Self(low))
    }

    /// The byte on the wire for a write to it.
    #[must_use]
    pub fn write(self) -> u8 {
        self.0
    }

    /// The byte on the wire for a read from it.
    #[must_use]
    pub fn read(self) -> u8 {
        self.0 | 1
    }
}

/// The data of a block transfer: 1 to 32 bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Block {
    len: u8,
    bytes: [u8; SMB_MAXBLOCKSIZE],
}

impl core::fmt::Debug for Block {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.bytes().fmt(f)
    }
}

impl Block {
    /// A block of `data`, or `None` if it is empty or too long.
    #[must_use]
    pub fn new(data: &[u8]) -> Option<Self> {
        let mut bytes = [0; SMB_MAXBLOCKSIZE];
        bytes.get_mut(..data.len())?.copy_from_slice(data);
        let len = u8::try_from(data.len()).ok().filter(|&n| n > 0)?;
        Some(Self { len, bytes })
    }

    /// Its bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    /// How many, as the count byte on the wire says it.
    #[must_use]
    pub fn count(&self) -> u8 {
        self.len
    }
}

/// A transfer, by the SMBus specification's protocols. `command` is the
/// command byte, which usually names a register of the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// The address with the write bit, and nothing more.
    QuickWrite,
    /// The address with the read bit, and nothing more.
    QuickRead,
    /// One byte out, with no command.
    SendByte(u8),
    /// One byte in, with no command.
    ReceiveByte,
    /// A byte out.
    WriteByte { command: u8, byte: u8 },
    /// A word out.
    WriteWord { command: u8, word: u16 },
    /// A byte in.
    ReadByte { command: u8 },
    /// A word in.
    ReadWord { command: u8 },
    /// A word out and a word in.
    ProcessCall { command: u8, word: u16 },
    /// A block out.
    BlockWrite { command: u8, data: Block },
    /// A block in.
    BlockRead { command: u8 },
}

/// What a transfer brought in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Nothing: it only wrote.
    None,
    /// A byte.
    Byte(u8),
    /// A word.
    Word(u16),
    /// A block.
    Block(Block),
}

/// Why a transfer failed (`SMB_E*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmbError {
    /// The bytes on the bus made no sense (`SMB_EBUSERR`).
    Bus,
    /// The controller cannot do this protocol (`SMB_ENOTSUPP`).
    Unsupported,
    /// No target answered (`SMB_ENOACK`).
    NoAck,
    /// Another host had the bus (`SMB_ECOLLI`).
    Collision,
    /// The transfer was stopped (`SMB_EABORT`).
    Aborted,
    /// It did not end in time (`SMB_ETIMEOUT`).
    Timeout,
    /// The controller is in use (`SMB_EBUSY`).
    Busy,
    /// The controller is gone.
    Gone,
}

impl SmbError {
    /// `smbus_error`: the error number a caller sees.
    #[must_use]
    pub fn errno(self) -> Errno {
        match self {
            Self::Unsupported => Errno::ENODEV,
            Self::NoAck | Self::Gone => Errno::ENXIO,
            // `EWOULDBLOCK`.
            Self::Timeout => Errno::EAGAIN,
            Self::Busy => Errno::EBUSY,
            Self::Aborted | Self::Bus | Self::Collision => Errno::EIO,
        }
    }
}

/// A controller: it does one transfer at a time, which its [`Bus`] sees to.
pub trait Host: Send + Sync {
    /// Does `request` with the target at `address`, sleeping until it has
    /// ended. It must end by itself: detach waits for it.
    fn transfer(
        &self,
        s: &Sleepable,
        address: Address,
        request: &Request,
    ) -> Result<Reply, SmbError>;
}

static BUS: LockClass = LockClass::new("smbus", 250);

/// A bus: its controller, for one transfer at a time.
pub struct Bus {
    /// The controller's driver owns it, with the registers it was granted.
    host: Weak<dyn Host>,
    owner: Mutex<()>,
}

impl core::fmt::Debug for Bus {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Bus").finish_non_exhaustive()
    }
}

impl Bus {
    /// The bus of `host`.
    #[must_use]
    pub fn new(host: &Arc<dyn Host>) -> Self {
        Self {
            host: Arc::downgrade(host),
            owner: Mutex::new(&BUS, ()),
        }
    }

    /// Does a transfer once the bus is free. If it is in use, `nonblock`
    /// fails with [`SmbError::Timeout`] (`EWOULDBLOCK`), as FreeBSD's
    /// `SMB_DONTWAIT` does.
    pub fn transfer(
        &self,
        s: &Sleepable,
        address: Address,
        request: &Request,
        nonblock: bool,
    ) -> Result<Reply, SmbError> {
        let _owner = if nonblock {
            self.owner.try_lock().ok_or(SmbError::Timeout)?
        } else {
            self.owner.lock(s)
        };
        let host = self.host.upgrade().ok_or(SmbError::Gone)?;
        host.transfer(s, address, request)
    }
}

/// Adds the `smbus` of the controller `cx` starts.
pub fn add_bus<D: Driver>(cx: &mut StartCx<'_, D>, host: &Arc<dyn Host>) -> DeviceId {
    cx.add_child(
        Ident::Nexus(Smbus::NAME),
        Some(Arc::new(Bus::new(host))),
        Vec::new(),
    )
}

/// The buses there are, and whether each has an `smb`.
struct Buses {
    loaded: bool,
    list: Vec<Registered>,
}

struct Registered {
    node: DeviceId,
    bus: Weak<Bus>,
    smb: Option<DeviceId>,
}

static BUSES: SpinLock<Buses> = SpinLock::new(Buses {
    loaded: false,
    list: Vec::new(),
});

/// Whether `smb` is loaded.
#[must_use]
pub fn loaded() -> bool {
    BUSES.lock().loaded
}

/// Loads or unloads `smb` (`kldload smb`, `kldunload smb`): every bus gets
/// its `smb` child or loses it, and the call returns once it has. Returns
/// whether it was loaded before.
pub fn set_loaded(s: &Sleepable, on: bool) -> bool {
    let m = bus::manager();
    let work: Vec<(DeviceId, Option<DeviceId>, Option<Arc<Bus>>)> = {
        let mut b = BUSES.lock();
        if b.loaded == on {
            return on;
        }
        b.loaded = on;
        b.list
            .iter_mut()
            .map(|r| (r.node, r.smb.take(), r.bus.upgrade()))
            .collect()
    };
    for (node, smb, bus) in work {
        if let Some(c) = smb {
            let name = m.nameunit(c, s);
            m.delete_child(c, DetachReason::DriverChange, s);
            if let Some(n) = name {
                m.log(format_args!("{n}: detached"));
            }
        }
        if let Some(bus) = bus.filter(|_| on) {
            let c = m.add_child(s, node, Ident::Nexus(Smb::NAME), Some(bus), Vec::new(), &[]);
            set_child(node, c);
            m.wait_settled(c, s);
        }
    }
    !on
}

fn set_child(node: DeviceId, smb: DeviceId) {
    if let Some(r) = BUSES.lock().list.iter_mut().find(|r| r.node == node) {
        r.smb = Some(smb);
    }
}

/// `smbusN`.
#[derive(Debug)]
pub struct Smbus {
    bus: Arc<Bus>,
}

impl Driver for Smbus {
    const NAME: &'static str = "smbus";
    const IDS: Ids = Ids::Nexus(&["smbus"]);

    fn describe(_: &Ident) -> String {
        "System Management Bus".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let bus = cx.bus_data_arc::<Bus>().ok_or(AttachError::Decline)?;
        Ok(Self { bus })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let node = cx.node();
        let loaded = {
            let mut b = BUSES.lock();
            b.list.push(Registered {
                node,
                bus: Arc::downgrade(&self.bus),
                smb: None,
            });
            b.loaded
        };
        // One loaded after this finds the bus in the list, without a child.
        if loaded {
            let bus = Arc::clone(&self.bus);
            let c = cx.add_child(Ident::Nexus(Smb::NAME), Some(bus), Vec::new());
            set_child(node, c);
        }
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        let me = Arc::as_ptr(&self.bus);
        BUSES
            .lock()
            .list
            .retain(|r| !core::ptr::eq(r.bus.as_ptr(), me));
    }
}

/// `smbN`.
#[derive(Debug)]
pub struct Smb {
    bus: Arc<Bus>,
}

impl Driver for Smb {
    const NAME: &'static str = "smb";
    const IDS: Ids = Ids::Nexus(&["smb"]);

    fn describe(_: &Ident) -> String {
        "SMBus generic I/O".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let bus = cx.bus_data_arc::<Bus>().ok_or(AttachError::Decline)?;
        Ok(Self { bus })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // UID_ROOT, GID_WHEEL, 0600, as `smb_attach` makes it.
        let path = format!("smb{}", cx.unit());
        cx.publish_dev(&path, 0o600, 0, 0, Arc::new(Node(Arc::clone(&self.bus))))
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// `/dev/smbN`.
struct Node(Arc<Bus>);

impl CharDevice for Node {
    // `smb_cdevsw` has neither: `ENODEV`.
    fn read(&self, _: &Sleepable, _: &mut dyn Uio, _: u64, _: bool) -> Result<usize, Errno> {
        Err(Errno::ENODEV)
    }

    fn write(&self, _: &Sleepable, _: &mut dyn Uio, _: u64, _: bool) -> Result<usize, Errno> {
        Err(Errno::ENODEV)
    }

    fn ioctl_file(
        &self,
        s: &Sleepable,
        req: u32,
        arg: &mut [u8],
        fflag: u32,
    ) -> Result<usize, Errno> {
        let mem = USER.get().ok_or(Errno::ENXIO)?;
        let nonblock = fflag & abi::fcntl::O_NONBLOCK != 0;
        smb::ioctl(*mem, req, arg, &mut |a, r| {
            self.0.transfer(s, a, r, nonblock).map_err(SmbError::errno)
        })
        .map(|()| 0)
    }
}

/// The bus driver, for the build's driver table.
pub const SMBUS: DriverDecl = DriverDecl::of::<Smbus>();
/// `smb`, likewise.
pub const SMB: DriverDecl = DriverDecl::of::<Smb>();
