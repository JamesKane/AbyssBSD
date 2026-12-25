// SPDX-License-Identifier: BSD-2-Clause
//! QEMU's `edu` device (QEMU's `docs/specs/edu.rst`), which exists to be driven by a small
//! driver: the one loadable modules are tested with (docs/drivers/modules.md §9). It is built only as a
//! module, and only test images install it.
//!
//! `/dev/edu0` takes a 32-bit number in a write, which computes its factorial and waits for the
//! device's interrupt, and gives the last result to a read. So one I/O goes through the device
//! node, the registers, the interrupt handler, and a sleep and wakeup, which is what an unload
//! has to get out of safely.
//!
//! It also starts a thread and adds a sysctl, `dev.edu.<unit>.slow`, so that an unload has those
//! to wait for: the thread is told to end by `stop` and not joined, and lingers before it does;
//! writing 1 to the sysctl keeps a call in the module's code for a while.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use abi::errno::Errno;
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::PciId;
use irq::Filter;
use pci::bus::{Messages, PciChild};
use regs::Bytes;
use sched::lock::{LockClass, Mutex};
use sched::{IrqCx, Sleepable, WaitQueue};
use vfs::{CharDevice, Uio};

/// The identification register, and the revision 1.0 device's low byte of it.
const ID: usize = 0x00;
const ID_EDU: u32 = 0xed;
/// Written, starts the factorial of what was written; read, the result.
const FACTORIAL: usize = 0x08;
const STATUS: usize = 0x20;
/// Interrupt when the factorial is done.
const STATUS_IRQ_FACTORIAL: u32 = 0x80;
const IRQ_STATUS: usize = 0x24;
const IRQ_ACK: usize = 0x64;

static LOCK: LockClass = LockClass::new("edu", 500);

/// How long the thread stays after it was told to end, and a write of `slow` takes, in
/// microseconds: long enough for an unload that did not wait to have unmapped them.
const LINGER_US: u64 = 3_000;

/// What tells the thread to end. It holds nothing of the device, which may go first.
#[derive(Debug, Default)]
struct Ending {
    told: AtomicBool,
    wake: WaitQueue,
}

/// What the interrupt handler and the device node share.
#[derive(Debug)]
struct Shared {
    regs: MmioGrant<Bytes>,
    /// One computation at a time.
    busy: Mutex<()>,
    done: WaitQueue,
    /// Interrupts taken.
    interrupts: AtomicU32,
    /// The last result.
    result: AtomicU32,
}

#[derive(Debug)]
struct Edu {
    shared: Arc<Shared>,
    line: Mutex<Option<IrqLine>>,
    ending: Arc<Ending>,
    unit: u32,
    _messages: Messages,
}

/// `/dev/edu0`.
struct Node(Arc<Shared>);

impl CharDevice for Node {
    fn read(&self, _: &Sleepable, uio: &mut dyn Uio, _: u64, _: bool) -> Result<usize, Errno> {
        uio.copy_out(&self.0.result.load(Ordering::Acquire).to_le_bytes())
    }

    fn write(&self, s: &Sleepable, uio: &mut dyn Uio, _: u64, _: bool) -> Result<usize, Errno> {
        let mut n = [0; 4];
        if uio.copy_in(&mut n)? != n.len() {
            return Err(Errno::EINVAL);
        }
        let d = &*self.0;
        let _one = d.busy.lock(s);
        let before = d.interrupts.load(Ordering::Acquire);
        d.regs.write32(STATUS, STATUS_IRQ_FACTORIAL);
        d.regs.write32(FACTORIAL, u32::from_le_bytes(n));
        // Bounded: revocation waits for this call, so it must end whatever the device does.
        let done = bus::manager().wait_timeout(
            s,
            &d.done,
            &mut || d.interrupts.load(Ordering::Acquire) != before,
            1_000_000_000,
        );
        if !done {
            return Err(Errno::EIO);
        }
        d.result.store(d.regs.read32(FACTORIAL), Ordering::Release);
        Ok(n.len())
    }
}

fn interrupt(d: &Edu, _: usize, _: &IrqCx) -> Filter {
    let why = d.shared.regs.read32(IRQ_STATUS);
    if why == 0 {
        return Filter::Stray;
    }
    d.shared.regs.write32(IRQ_ACK, why);
    d.shared.interrupts.fetch_add(1, Ordering::Release);
    d.shared.done.wake_all();
    Filter::Handled
}

impl Driver for Edu {
    const NAME: &'static str = "edu";
    const IDS: Ids = Ids::Pci(&[PciId::device(0x1234, 0x11e8)]);

    fn describe(_: &Ident) -> String {
        "QEMU educational device".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let child = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        child.enable_memory();
        child.set_bus_master(true);
        let regs = cx.mmio_bytes(0)?;
        if regs.read32(ID) & 0xff != ID_EDU {
            return Err(AttachError::Device("not an edu device"));
        }
        let (line, messages) =
            pci::bus::msi_line(cx).map_err(|_| AttachError::Device("no message interrupt"))?;
        Ok(Self {
            shared: Arc::new(Shared {
                regs,
                busy: Mutex::new(&LOCK, ()),
                done: WaitQueue::new(),
                interrupts: AtomicU32::new(0),
                result: AtomicU32::new(0),
            }),
            line: Mutex::new(&LOCK, Some(line)),
            ending: Arc::default(),
            unit: cx.unit(),
            _messages: messages,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // Taken in its own statement: installing may sleep.
        let line = self.line.lock(cx.sleepable()).take();
        if let Some(line) = line {
            cx.interrupt(line, Some(interrupt), None, 0)?;
        }
        let ending = Arc::clone(&self.ending);
        sched::Builder::new("edu")
            .spawn(move |s| {
                let told = || ending.told.load(Ordering::Acquire);
                while !told() {
                    bus::manager().wait_timeout(s, &ending.wake, &mut || told(), 1_000_000_000);
                }
                bus::manager().delay_us(LINGER_US);
            })
            .map_err(|_| AttachError::NoMemory)?;
        let unit = self.unit;
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            sysctl::add_trigger(t, node, "slow", "Take a while", || {
                bus::manager().delay_us(LINGER_US);
                Ok(())
            });
        });
        cx.publish_dev(
            "edu0",
            0o600,
            0,
            0,
            Arc::new(Node(Arc::clone(&self.shared))),
        )
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        self.shared.regs.write32(STATUS, 0);
        self.ending.told.store(true, Ordering::Release);
        self.ending.wake.wake_all();
    }
}

/// The declaration a module's shim names.
pub const DRIVER: DriverDecl = DriverDecl::of::<Edu>();
