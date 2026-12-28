// SPDX-License-Identifier: BSD-2-Clause
//! TPM 2.0 drivers, for one that firmware describes in ACPI (`MSFT0101`).
//! The `TPM2` table says which interface it has, and so which driver takes
//! it: `tpmtis` the FIFO ([`tis`]), `tpmcrb` the command response buffer
//! ([`crb`]), started by its registers alone or through ACPI ([`start`]).
//!
//! - `/dev/tpm0` is the TPM itself, for `tpm2-tss` and its tools: a write
//!   sends one command and returns once the TPM has answered, and reads
//!   on the same open bring the response. Commands of different opens take
//!   turns.
//! - The TPM is an entropy source ([`read`]), and is told of a shutdown,
//!   so that it does not take the next start for one after a power
//!   failure. A firmware TPM of AMD's is no entropy source: while one runs
//!   a command, all processors can stall (AMD's advisory PA-410).
//! - The drivers poll. An interrupt could only save looks at the status
//!   register, one each millisecond while a command runs, and the routes
//!   firmware describes are often wrong.
//!
//! Behavior reference: sys/dev/tpm/tpm20.c, tpm_tis_core.c, tpm_tis_acpi.c,
//! and tpm_crb.c of FreeBSD 16-CURRENT.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod command;
pub mod crb;
pub mod start;
pub mod tis;
mod window;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use abi::errno::Errno;
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Gate, Ident, Ids, MmioGrant, StartCx, StopCx,
    StopReason,
};
use devtree::ids::AcpiId;
use regs::Bytes;
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::SpinLock;
use vfs::{CharDevice, Uio};

use crate::command::{HEADER, MAX, Status};
use crate::tis::{Hardware, reg};

/// Where the `TPM2` table has the address of the control area, and its
/// start method.
const CONTROL_AREA: usize = 40;
const START_METHOD: usize = 48;

/// The first and the longest wait before asking a busy TPM again, in
/// milliseconds (`TPM2_RETRY_INITIAL_MS`, `TPM2_RETRY_MAX_MS`).
const RETRY_FIRST_MS: u64 = 20;
const RETRY_LAST_MS: u64 = 2000;

static OPEN: LockClass = LockClass::new("tpm open", 250);
static CHIP: LockClass = LockClass::new("tpm chip", 260);

/// How a TPM is given commands, by the `TPM2` table's start method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Method {
    /// The FIFO interface (`TPM2_START_METHOD_TIS`).
    Fifo,
    /// The control area at this address, by its registers alone
    /// (`TPM2_START_METHOD_CRB`).
    Crb(u64),
    /// The same, and firmware is to be told (`TPM2_START_METHOD_ACPI`).
    Acpi(u64),
}

impl Method {
    /// What `table` says; none for a method without a driver.
    fn of(table: &[u8]) -> Option<Self> {
        let method = u32::from_le_bytes(*table.get(START_METHOD..)?.first_chunk()?);
        let area = u64::from_le_bytes(*table.get(CONTROL_AREA..)?.first_chunk()?);
        match method {
            2 => Some(Self::Acpi(area)),
            6 => Some(Self::Fifo),
            7 => Some(Self::Crb(area)),
            _ => None,
        }
    }

    /// This machine's.
    fn here() -> Option<Self> {
        Self::of(&bus::manager().acpi_table(*b"TPM2")?)
    }
}

/// The registers, for a thread that may sleep.
struct Access<'a>(&'a MmioGrant<Bytes>, &'a Sleepable);

impl Hardware for Access<'_> {
    fn read8(&self, offset: usize) -> u8 {
        self.0.read8(offset)
    }
    fn write8(&self, offset: usize, v: u8) {
        self.0.write8(offset, v);
    }
    fn read32(&self, offset: usize) -> u32 {
        self.0.read32(offset)
    }
    fn write32(&self, offset: usize, v: u32) {
        self.0.write32(offset, v);
    }
    fn sleep(&self) {
        bus::manager().sleep_ms(self.1, 1);
    }
    fn spin(&self) {
        bus::manager().delay_us(1);
    }
}

/// What a TPM is given commands through.
enum Interface {
    Fifo(MmioGrant<Bytes>),
    Buffer(window::Crb),
}

/// A TPM, for one command at a time.
struct Chip {
    name: &'static str,
    unit: u32,
    interface: Mutex<Interface>,
}

impl Chip {
    fn say(&self, what: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("{}{}: {what}", self.name, self.unit));
    }

    /// Sends `command` to the TPM behind `interface`; its response.
    fn send(&self, s: &Sleepable, interface: &Interface, command: &[u8]) -> Result<Vec<u8>, Errno> {
        match interface {
            Interface::Fifo(regs) => tis::transmit(&Access(regs, s), command).map_err(|e| {
                self.say(format_args!("{e}"));
                Errno::EIO
            }),
            Interface::Buffer(crb) => crb.transmit(self, s, command).map_err(|e| {
                self.say(format_args!("{e}"));
                match e {
                    crb::CrbError::TooBig => Errno::E2BIG,
                    _ => Errno::EIO,
                }
            }),
        }
    }

    /// `tpm20_shutdown`: tells the TPM that power may go. A busy TPM is
    /// asked again, about four seconds in all.
    fn shutdown(&self, s: &Sleepable) {
        let interface = self.interface.lock(s);
        let mut delay = RETRY_FIRST_MS;
        loop {
            let Ok(r) = self.send(s, &interface, &command::shutdown()) else {
                return;
            };
            match command::status(&r) {
                Status::Success => return,
                Status::Again if delay <= RETRY_LAST_MS => {
                    bus::manager().sleep_ms(s, delay);
                    delay *= 2;
                }
                other => {
                    self.say(format_args!("Shutdown failed: {other:x?}"));
                    return;
                }
            }
        }
    }
}

/// The TPM that gives entropy, with the gate detach closes.
static SOURCE: SpinLock<Option<(Arc<Gate>, Arc<Chip>)>> = SpinLock::new(None);

/// Whether a TPM is attached as an entropy source.
#[must_use]
pub fn present() -> bool {
    SOURCE.lock().is_some()
}

/// Puts random bytes from the TPM into `out`; how many. None if there is
/// no TPM, it is running a command (a key can take it many seconds), or it
/// fails.
pub fn read(s: &Sleepable, out: &mut [u8]) -> usize {
    let source = SOURCE.lock().clone();
    let Some((gate, chip)) = source else { return 0 };
    let Ok(_inside) = gate.enter() else { return 0 };
    let Some(interface) = chip.interface.try_lock() else {
        return 0;
    };
    let ask = u16::try_from(out.len()).unwrap_or(u16::MAX);
    let Ok(r) = chip.send(s, &interface, &command::get_random(ask)) else {
        return 0;
    };
    let bytes = command::random(&r).unwrap_or(&[]);
    let n = bytes.len().min(out.len());
    out[..n].copy_from_slice(&bytes[..n]);
    n
}

/// `/dev/tpm0`.
struct Node(Arc<Chip>);

impl CharDevice for Node {
    fn instance(&self, _: &Sleepable) -> Result<Option<Arc<dyn CharDevice>>, Errno> {
        Ok(Some(Arc::new(Open {
            chip: Arc::clone(&self.0),
            response: Mutex::new(&OPEN, Response::default()),
        })))
    }
}

/// What is left to read of the last command's response.
#[derive(Default)]
struct Response {
    bytes: Vec<u8>,
    read: usize,
}

/// One open of it (`struct tpm_priv`).
struct Open {
    chip: Arc<Chip>,
    response: Mutex<Response>,
}

impl CharDevice for Open {
    fn read(&self, s: &Sleepable, uio: &mut dyn Uio, _: u64, _: bool) -> Result<usize, Errno> {
        let mut r = self.response.lock(s);
        let n = uio.copy_out(&r.bytes[r.read..])?;
        r.read += n;
        Ok(n)
    }

    fn write(&self, s: &Sleepable, uio: &mut dyn Uio, _: u64, _: bool) -> Result<usize, Errno> {
        let len = uio.resid();
        if len < HEADER {
            self.chip
                .say(format_args!("Requested transfer is too small"));
            return Err(Errno::EINVAL);
        }
        if len > MAX {
            self.chip
                .say(format_args!("Requested transfer is too large"));
            return Err(Errno::E2BIG);
        }
        let mut command = vec![0; len];
        let mut got = 0;
        while got < len {
            match uio.copy_in(&mut command[got..])? {
                0 => return Err(Errno::EFAULT),
                n => got += n,
            }
        }
        let mut r = self.response.lock(s);
        // One that fails leaves nothing to read.
        *r = Response::default();
        let interface = self.chip.interface.lock(s);
        r.bytes = self.chip.send(s, &interface, &command)?;
        Ok(len)
    }
}

/// An attached TPM: what both drivers do with it.
struct Tpm {
    chip: Arc<Chip>,
    gate: Arc<Gate>,
    entropy: bool,
}

impl Tpm {
    fn new(name: &'static str, unit: u32, interface: Interface, entropy: bool) -> Self {
        Self {
            chip: Arc::new(Chip {
                name,
                unit,
                interface: Mutex::new(&CHIP, interface),
            }),
            gate: Gate::shared(),
            entropy,
        }
    }

    fn start<D: Driver>(&self, cx: &mut StartCx<'_, D>) -> Result<(), AttachError> {
        // UID_ROOT, GID_WHEEL, 0600. The name is fixed: a second TPM
        // finds it taken and does not attach, as on FreeBSD.
        cx.publish_dev("tpm0", 0o600, 0, 0, Arc::new(Node(Arc::clone(&self.chip))))?;
        if self.entropy {
            *SOURCE.lock() = Some((Arc::clone(&self.gate), Arc::clone(&self.chip)));
        }
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, why: StopReason) {
        {
            let mut source = SOURCE.lock();
            if source
                .as_ref()
                .is_some_and(|(g, _)| Arc::ptr_eq(g, &self.gate))
            {
                *source = None;
            }
        }
        // Waits for a command that is running, as the node's end has.
        self.gate.revoke(cx.sleepable());
        if why == StopReason::Shutdown {
            self.chip.shutdown(cx.sleepable());
        }
    }
}

/// `tpmtisN`.
pub struct TpmTis(Tpm);

impl core::fmt::Debug for TpmTis {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TpmTis").finish_non_exhaustive()
    }
}

const TPM_IDS: Ids = Ids::Acpi(&[AcpiId::new("MSFT0101")]);

impl Driver for TpmTis {
    const NAME: &'static str = "tpmtis";
    const IDS: Ids = TPM_IDS;

    fn describe(_: &Ident) -> String {
        "Trusted Platform Module 2.0, FIFO mode".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        if Method::here() != Some(Method::Fifo) {
            return Err(AttachError::Decline);
        }
        // Firmware's methods for the TPM name its registers too. The
        // locality keeps the two apart.
        let regs = cx.mmio_bytes_shared(0)?;
        if regs.len() <= reg::FIFO {
            return Err(AttachError::Device("register window too small"));
        }
        if !tis::quiet(&Access(&regs, cx.sleepable())) {
            return Err(AttachError::Device("failed to quiesce TPM interrupts"));
        }
        let interface = Interface::Fifo(regs);
        Ok(Self(Tpm::new(Self::NAME, cx.unit(), interface, true)))
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        self.0.start(cx)
    }

    fn stop(&self, cx: &mut StopCx<'_>, why: StopReason) {
        self.0.stop(cx, why);
    }
}

/// `tpmcrbN`.
pub struct TpmCrb(Tpm);

impl core::fmt::Debug for TpmCrb {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TpmCrb").finish_non_exhaustive()
    }
}

impl Driver for TpmCrb {
    const NAME: &'static str = "tpmcrb";
    const IDS: Ids = TPM_IDS;
    /// The two never want the same TPM; one has to look first.
    const YIELDS: &'static [&'static str] = &["tpmtis"];

    fn describe(_: &Ident) -> String {
        match Method::here() {
            Some(Method::Acpi(_)) => "Trusted Platform Module 2.0, CRB mode (ACPI start)",
            _ => "Trusted Platform Module 2.0, CRB mode",
        }
        .into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let (area, acpi) = match Method::here() {
            Some(Method::Crb(area)) => (area, false),
            Some(Method::Acpi(area)) => (area, true),
            _ => return Err(AttachError::Decline),
        };
        let crb = window::Crb::attach(cx, area, acpi)?;
        let entropy = !(acpi && amd_processor());
        if !entropy {
            bus::manager().log(format_args!(
                "{}{}: Not used as an entropy source (AMD PA-410)",
                Self::NAME,
                cx.unit()
            ));
        }
        let interface = Interface::Buffer(crb);
        Ok(Self(Tpm::new(Self::NAME, cx.unit(), interface, entropy)))
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        self.0.start(cx)
    }

    fn stop(&self, cx: &mut StopCx<'_>, why: StopReason) {
        self.0.stop(cx, why);
    }
}

/// Whether the processor is AMD's, whose firmware TPM runs on it.
fn amd_processor() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        let id = core::arch::x86_64::__cpuid(0);
        [id.ebx, id.edx, id.ecx]
            .map(u32::to_le_bytes)
            .as_flattened()
            == b"AuthenticAMD"
    }
    #[cfg(not(target_arch = "x86_64"))]
    false
}

/// The declarations for the build's driver table.
pub const TIS: DriverDecl = DriverDecl::of::<TpmTis>();
/// See [`TIS`].
pub const CRB: DriverDecl = DriverDecl::of::<TpmCrb>();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_says_which_interface() {
        let dell = include_bytes!("../../../../tests/corpus/acpi/opt3060/tpm2.dat");
        assert_eq!(Method::of(dell), Some(Method::Fifo));
        // An AMD firmware TPM: a command buffer, started through ACPI.
        let amd = include_bytes!("../../../../tests/corpus/acpi/x870e/tpm2.dat");
        assert_eq!(Method::of(amd), Some(Method::Acpi(0xf721_0510)));
        let mut qemu = *amd;
        qemu[START_METHOD] = 7;
        assert_eq!(Method::of(&qemu), Some(Method::Crb(0xf721_0510)));
        qemu[START_METHOD] = 8;
        assert_eq!(Method::of(&qemu), None);
        assert_eq!(Method::of(&dell[..START_METHOD + 3]), None);
        assert_eq!(Method::of(&[]), None);
    }
}
