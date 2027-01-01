// SPDX-License-Identifier: BSD-2-Clause
//! The firmware calls drivers are granted (docs/drivers/model.md §8.7). Drivers cannot issue an SMC or
//! HVC themselves; each grant here makes one call, with the argument shape it takes.
//!
//! - `sky1_pd`: SiP function `0xC2000001`, the Sky1's SCMI power-domain agent in Trusted
//!   Firmware (Sky1 SoC specification 01 §1.3.2), with the shared memory's page number and
//!   offset. The firmware reads and writes only that 128-byte window, which the UEFI memory map
//!   reserves and the bus grants the driver.
//! - `qcom_scm`: Qualcomm's secure world ([`Qualcomm`]). Two questions, the opening of a
//!   context bank's table base of the graphics SMMU to the graphics processor, and the start of
//!   a processor with a signed image: the calls it takes are made here in their one order, with
//!   the metadata copied to memory of the kernel's own and the image's memory checked to be
//!   none of it.

#[cfg(target_arch = "aarch64")]
use sched::Sleepable;
#[cfg(target_arch = "aarch64")]
use sched::lock::{LockClass, Mutex};
#[cfg(target_arch = "aarch64")]
use vm::dma::DmaMemory as _;

#[cfg(target_arch = "aarch64")]
use crate::mm::dma::KernelDma;

/// Gives the drivers their grants, before drivers start.
pub(crate) fn grant() {
    #[cfg(target_arch = "aarch64")]
    {
        sky1_pd::set_conduit(&Sky1Scmi);
        qcom_scm::set_secure(&Qualcomm);
        qcom_adsp::set_files(&Files);
    }
}

#[cfg(target_arch = "aarch64")]
struct Sky1Scmi;

#[cfg(target_arch = "aarch64")]
impl sky1_pd::Conduit for Sky1Scmi {
    fn scmi_smc(&self, page: u64, offset: u64) -> i64 {
        const SCMI_SMC: u64 = 0xC200_0001;
        /// SMCCC's "invalid parameter".
        const INVALID_PARAMETER: i64 = -3;
        // The firmware reads and writes the 128 bytes the two values name. They are passed on
        // only when that window holds no memory the kernel uses: the agent's shared memory is
        // reserved by the UEFI map, not RAM.
        if !window_outside_ram(page, offset) {
            return INVALID_PARAMETER;
        }
        // SAFETY: a fast SiP call to Trusted Firmware through the PSCI conduit. Its only memory
        // effect is on the 128 bytes `page` and `offset` name, which overlap no RAM of the
        // memory map (checked above), so no memory the kernel uses is touched; registers are
        // as SMCCC says.
        unsafe {
            crate::arch::smp::psci_call(crate::smp::psci_conduit(), SCMI_SMC, page, offset, 0)
        }
    }
}

/// Whether the 128 bytes at `offset` in page `page` overlap no memory that is the kernel's to
/// use: free memory, the kernel's image, the loader's data, the log ring, reclaimable ACPI
/// tables, persistent memory. Memory the map gives to the firmware (reserved, its runtime
/// services', ACPI's non-volatile storage) may hold the window, and on the Orange Pi 6 Plus
/// does (a first form of this check refused everything the direct map covers, and the board's
/// power domains with it): the firmware writes such memory whenever it likes, and the kernel
/// never allocates from it.
#[cfg(target_arch = "aarch64")]
fn window_outside_ram(page: u64, offset: u64) -> bool {
    use bootproto::MemoryKind as K;
    const WINDOW: u64 = 128;
    if offset >= 4096 {
        return false;
    }
    let Some(start) = page.checked_mul(4096).and_then(|p| p.checked_add(offset)) else {
        return false;
    };
    let Some(end) = start.checked_add(WINDOW) else {
        return false;
    };
    let ours = crate::boot::memory_map().iter().find(|r| {
        let range = r.range();
        matches!(
            r.kind,
            K::Free | K::Kernel | K::BootData | K::LogRing | K::AcpiReclaimable | K::Persistent
        ) && range.start.get() < end
            && start < range.end.get()
    });
    if let Some(r) = ours {
        // Said once a call: a driver that gets "invalid parameter" has this to go by.
        kprintln!(
            "firmware call refused: the window at {start:#x} is in memory of the kernel's ({:?})",
            r.kind
        );
    }
    ours.is_none()
}

/// The secure monitor, for a thread that may sleep.
#[cfg(target_arch = "aarch64")]
struct Monitor<'a>(&'a Sleepable);

#[cfg(target_arch = "aarch64")]
impl qcom_scm::Monitor for Monitor<'_> {
    fn smc(&self, regs: &qcom_scm::Registers) -> qcom_scm::Registers {
        // SAFETY: only `Qualcomm` makes one of these, for `qcom_scm`'s calls: two questions,
        // which touch no memory; the opening of one register of the graphics SMMU to the
        // graphics processor, which names no memory either (its arguments are a bank's number
        // and masks); and `start`'s three. Of those the first reads and may write
        // the metadata, which `Qualcomm::start` keeps in a block of its own until the last call
        // made has returned; the others take over the image's memory, which it has checked is
        // set aside by the firmware map and in no mapping the kernel makes by itself, and
        // which the driver's `load` has unmapped. `start` names that memory before the call
        // that takes it. The machine has a secure monitor: its firmware lists `QCOM04DD`,
        // and only that device's driver and those it serves get here.
        unsafe { crate::arch::smp::secure_call(regs) }
    }

    fn pause(&self, ms: u64) {
        bus::manager().sleep_ms(self.0, ms);
    }
}

/// Qualcomm's secure world (`qcom_scm`).
#[cfg(target_arch = "aarch64")]
struct Qualcomm;

/// How far a processor got.
#[cfg(target_arch = "aarch64")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    /// Held, as at reset: it may be started.
    Held,
    /// The firmware was asked to let it run and did not say that it does. Its memory may be
    /// protected, so nothing is loaded there again.
    Asked,
    Runs,
}

/// How far each got: the audio DSP, the graphics processor's zap shader, and the video codec.
#[cfg(target_arch = "aarch64")]
struct Started {
    adsp: Progress,
    gpu: Progress,
    video: Progress,
}
/// One call at a time, and what was started.
#[cfg(target_arch = "aarch64")]
static STARTED: Mutex<Started> = Mutex::new(
    &SECURE_LOCK,
    Started {
        adsp: Progress::Held,
        gpu: Progress::Held,
        video: Progress::Held,
    },
);
#[cfg(target_arch = "aarch64")]
static SECURE_LOCK: LockClass = LockClass::new("secure world", 500);

#[cfg(target_arch = "aarch64")]
impl qcom_scm::Secure for Qualcomm {
    fn available(&self, s: &Sleepable, call: qcom_scm::Call) -> Result<bool, qcom_scm::Error> {
        let _turn = STARTED.lock(s);
        qcom_scm::start::available(&Monitor(s), call)
    }

    fn supported(&self, s: &Sleepable, p: qcom_scm::Peripheral) -> Result<bool, qcom_scm::Error> {
        let _turn = STARTED.lock(s);
        qcom_scm::start::supported(&Monitor(s), p)
    }

    fn start(
        &self,
        s: &Sleepable,
        p: qcom_scm::Peripheral,
        metadata: &[&[u8]],
        memory: (u64, u64),
        load: &mut dyn FnMut(),
    ) -> Result<(), qcom_scm::StartError> {
        use qcom_scm::{Peripheral, StartError};
        let mut started = STARTED.lock(s);
        let progress = match p {
            Peripheral::Adsp => &mut started.adsp,
            Peripheral::Gpu => &mut started.gpu,
            Peripheral::Video => &mut started.video,
        };
        match *progress {
            Progress::Held => {}
            Progress::Asked => return Err(StartError::Spent),
            Progress::Runs => return Err(StartError::Running),
        }
        if !set_aside(memory) {
            return Err(StartError::Memory);
        }
        let copy = Metadata::new(metadata).ok_or(StartError::Metadata)?;
        // `load` runs just before the last call, whose refusal is the one that cannot be tried
        // again.
        let mut load = || {
            load();
            *progress = Progress::Asked;
        };
        qcom_scm::start::start(&Monitor(s), p, copy.pa, memory, &mut load)?;
        *progress = Progress::Runs;
        // The metadata is freed here, after the last call.
        Ok(())
    }
    fn allow_table_switches(&self, s: &Sleepable, bank: u8) -> Result<(), qcom_scm::Error> {
        let _turn = STARTED.lock(s);
        qcom_scm::start::allow_table_switches(&Monitor(s), bank)
    }

    fn protect_video(
        &self,
        s: &Sleepable,
        p: qcom_scm::VideoProtection,
    ) -> Result<u64, qcom_scm::Error> {
        let _turn = STARTED.lock(s);
        qcom_scm::start::protect_video(&Monitor(s), p)
    }
}

/// An image's metadata for the secure world: whole pages below 4 GiB, written back from the
/// caches, which it does not look into. They stay in the direct map: the firmware reads them
/// and does not keep the CPU from them (the FreeBSD port's driver, whose pages are mapped too,
/// starts this board's processors so).
#[cfg(target_arch = "aarch64")]
struct Metadata {
    pa: u64,
    bytes: u64,
}

#[cfg(target_arch = "aarch64")]
impl Metadata {
    /// More than any image's (the audio DSP's is under 9 KiB).
    const MAX: usize = 256 << 10;

    fn new(parts: &[&[u8]]) -> Option<Self> {
        let len = parts
            .iter()
            .try_fold(0usize, |n, p| n.checked_add(p.len()))?;
        if len == 0 || len > Self::MAX {
            return None;
        }
        let bytes = (len as u64).next_multiple_of(vm::PAGE_SIZE);
        let pa = KernelDma.alloc(bytes, vm::PAGE_SIZE, 1 << 32)?;
        let copy = Self { pa, bytes };
        let va = KernelDma.virt(pa);
        let size = usize::try_from(bytes).ok()?;
        // SAFETY: `alloc` gave these `size` bytes to this function alone, and `virt` their
        // address in the direct map, which maps them read-write. They are bytes, and set here
        // before the reference to them is used.
        let to = unsafe {
            va.write_bytes(0, size);
            core::slice::from_raw_parts_mut(va.as_ptr(), size)
        };
        let mut rest = &mut *to;
        for p in parts {
            let (here, after) = rest.split_at_mut(p.len());
            here.copy_from_slice(p);
            rest = after;
        }
        KernelDma.clean(va.as_ptr(), size);
        Some(copy)
    }
}

#[cfg(target_arch = "aarch64")]
impl Drop for Metadata {
    fn drop(&mut self) {
        // SAFETY: from `alloc` with this size, and freed once. The secure world is done with
        // it: `Qualcomm::start` drops it after the last call it made has returned, refused or
        // not, and an interrupted call is gone on with until it does.
        unsafe { KernelDma.free(self.pa, self.bytes) }
    }
}

/// Whether `memory` (base and length) is whole pages that the firmware map sets aside, all of
/// them, and that hold nothing the kernel maps for itself: a processor that is started takes
/// them over, and from then on even a read the CPU makes ahead of time is an error. The direct
/// map leaves reserved memory out; a framebuffer or a console may be in it.
#[cfg(target_arch = "aarch64")]
fn set_aside((base, len): (u64, u64)) -> bool {
    let Some(end) = base.checked_add(len) else {
        return false;
    };
    if len == 0 || !base.is_multiple_of(vm::PAGE_SIZE) || !len.is_multiple_of(vm::PAGE_SIZE) {
        return false;
    }
    // Each step goes on from the end of the region that holds `at`.
    let mut at = base;
    while at < end {
        let region = crate::boot::memory_map().iter().find(|r| {
            let range = r.range();
            r.kind == bootproto::MemoryKind::Reserved
                && range.start.get() <= at
                && at < range.end.get()
        });
        let Some(r) = region else {
            kprintln!("firmware call refused: {base:#x}+{len:#x} is not reserved at {at:#x}");
            return false;
        };
        at = r.range().end.get();
    }
    !crate::devices::is_sensitive(base, len)
}

/// The firmware files, for `qcom_adsp`.
#[cfg(target_arch = "aarch64")]
struct Files;

#[cfg(target_arch = "aarch64")]
impl qcom_adsp::Files for Files {
    fn mounted(&self) -> bool {
        crate::fs::ready()
    }

    fn read(&self, s: &Sleepable, name: &str) -> Result<alloc::vec::Vec<u8>, abi::errno::Errno> {
        crate::firmware_files::read(s, name)
    }
}

#[cfg(all(feature = "ktest", target_arch = "aarch64"))]
mod ktests {
    use bootproto::MemoryKind as K;
    use ktest::ktest;

    ktest! {
        /// The window may lie in memory the map gives the firmware (where the Orange Pi 6
        /// Plus has it), and not in memory that is the kernel's.
        fn the_scmi_window_may_be_the_firmwares_memory_but_not_ours() {
            let map = crate::boot::memory_map();
            let first = |k: K| map.iter().find(|r| r.kind == k).map(|r| r.range().start.get());
            for ours in [K::Free, K::Kernel, K::BootData] {
                let at = first(ours).expect("the map has one");
                assert!(!super::window_outside_ram(at >> 12, 0), "{ours:?} at {at:#x}");
            }
            let mut seen = 0;
            for theirs in [K::RuntimeData, K::RuntimeCode, K::AcpiNvs, K::Reserved, K::Mmio] {
                if let Some(at) = first(theirs) {
                    assert!(super::window_outside_ram(at >> 12, 0), "{theirs:?} at {at:#x}");
                    seen += 1;
                }
            }
            assert!(seen > 0, "no firmware memory in the map");
            // Not a window: an offset outside the page, an address that wraps.
            assert!(!super::window_outside_ram(0, 4096));
            assert!(!super::window_outside_ram(u64::MAX, 0));
        }
    }

    ktest! {
        /// A processor may be given only whole pages the firmware map reserves.
        fn a_processors_memory_is_set_aside() {
            let map = crate::boot::memory_map();
            for r in map.iter() {
                let (start, end) = (r.range().start.get(), r.range().end.get());
                if r.kind == K::Reserved {
                    let whole = (start, end - start);
                    assert_ne!(
                        super::set_aside(whole),
                        crate::devices::is_sensitive(whole.0, whole.1)
                    );
                } else {
                    // All of it, its last page, and one that only reaches into it.
                    assert!(!super::set_aside((start, end - start)), "{:?}", r.kind);
                    assert!(!super::set_aside((end - 4096, 4096)));
                    assert!(!super::set_aside((start.saturating_sub(4096), 8192)));
                }
            }
            // In no region, as most devices' registers.
            let top = map.iter().map(|r| r.range().end.get()).max().expect("a map");
            assert!(!super::set_aside((top + (1 << 30), 4096)));
            for bad in [(0x1000, 0), (0x1001, 0x1000), (0x1000, 0x1001), (u64::MAX - 4095, 8192)] {
                assert!(!super::set_aside(bad), "{bad:x?}");
            }
        }
    }

    ktest! {
        /// The metadata's copy is its pieces in order, in low memory, padded with zeros.
        fn metadata_is_copied_whole() {
            use vm::dma::DmaMemory as _;
            let (a, b) = ([1u8; 884], [2u8; 7664]);
            let m = super::Metadata::new(&[&a, &b]).expect("low memory");
            assert!(m.pa.is_multiple_of(4096) && m.pa + m.bytes <= 1 << 32);
            assert_eq!(m.bytes, 12288);
            let va = super::KernelDma.virt(m.pa);
            // SAFETY: the block `m` owns, written whole when it was made.
            let got = unsafe { core::slice::from_raw_parts(va.as_ptr(), 12288) };
            assert!(got[..884] == a && got[884..8548] == b);
            assert!(got[8548..].iter().all(|&v| v == 0));
            assert!(super::Metadata::new(&[]).is_none());
            assert!(super::Metadata::new(&[&[]]).is_none());
        }
    }
}
