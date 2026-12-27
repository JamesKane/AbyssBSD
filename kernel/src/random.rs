// SPDX-License-Identifier: BSD-2-Clause
//! Feeding the random number generator (`sys/random`): the loader's
//! EFI_RNG bytes and the CPU's RNG seed it at boot, and a harvester thread
//! keeps mixing in the CPU's RNG, entropy devices (virtio-rng), and timing.

use core::sync::atomic::{AtomicU32, Ordering};

use abi::errno::Errno;
use bootproto::EntropySource;

/// How often the harvester runs.
const HARVEST_MS: u64 = 1000;
/// Every how many of its runs it asks the TPM, which is slow and may have
/// other work (FreeBSD's `TPM_HARVEST_INTERVAL`, 10 s), and for how much
/// (`TPM_HARVEST_SIZE`).
const TPM_RUNS: u32 = 10;
const TPM_BYTES: usize = 16;

/// FreeBSD's `enum random_entropy_source` names, by bit
/// (`random_source_descr`).
const SOURCES: [&str; 29] = [
    "CACHED",
    "ATTACH",
    "KEYBOARD",
    "MOUSE",
    "NET_TUN",
    "NET_ETHER",
    "NET_NG",
    "INTERRUPT",
    "SWI",
    "FS_ATIME",
    "UMA",
    "CALLOUT",
    "RANDOMDEV",
    "PURE_TPM",
    "PURE_RDRAND",
    "PURE_RDSEED",
    "PURE_NEHEMIAH",
    "PURE_RNDTEST",
    "PURE_VIRTIO",
    "PURE_BROADCOM",
    "PURE_CCP",
    "PURE_DARN",
    "PURE_VMGENID",
    "PURE_QUALCOMM",
    "PURE_ARMV8",
    "PURE_ARM_TRNG",
    "PURE_SAFE",
    "PURE_GLXSB",
    "PURE_HIFN",
];
/// `ENTROPYSOURCE`.
const ENTROPYSOURCE: u32 = 29;
/// `RANDOM_PURE_START`.
const PURE_START: u32 = 13;
const PURE_TPM: u32 = 13;
/// `RANDOM_NET_ETHER` and `RANDOM_UMA`, off by default and fixed.
const ETHER_UMA_OFF: u32 = (1 << 5) | (1 << 10);
#[cfg(target_arch = "x86_64")]
const PURE_RDRAND: u32 = 14;
#[cfg(target_arch = "x86_64")]
const PURE_RDSEED: u32 = 15;
const PURE_VIRTIO: u32 = 18;
#[cfg(target_arch = "aarch64")]
const PURE_ARMV8: u32 = 24;

/// `hc_source_mask`: the environmental sources harvested (all but the
/// Ethernet and UMA ones, `almost_everything_mask`), and the pure sources
/// registered: the CPU's RNG and an entropy device once found.
static MASK: AtomicU32 = AtomicU32::new(((1 << PURE_START) - 1) & !ETHER_UMA_OFF);

/// [`MASK`], and the TPM while one is attached.
fn mask() -> u32 {
    MASK.load(Ordering::Relaxed) | u32::from(tpm::present()) << PURE_TPM
}

/// The bit of the CPU's RNG: `RDSEED` where the CPU has it, else
/// `RDRAND` (as `hardware_random` picks), or arm64's `RNDR`.
fn cpu_source() -> u32 {
    #[cfg(target_arch = "x86_64")]
    {
        if core::arch::x86_64::__cpuid_count(7, 0).ebx & (1 << 18) != 0 {
            PURE_RDSEED
        } else {
            PURE_RDRAND
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        PURE_ARMV8
    }
    // S-mode has no instruction for it, and `cpu_bytes` nothing to give.
    #[cfg(target_arch = "riscv64")]
    {
        31
    }
}

/// `kern.random.harvest.mask`, `mask_bin`, and `mask_symbolic`
/// (`random_harvestq.c`).
/// The most `kern.arandom` gives at once.
pub(crate) const ARND_MAX: usize = 256;

pub(crate) fn sysctl_init(s: &sched::Sleepable) {
    use alloc::boxed::Box;
    use sysctl::{Number, Value};
    if cpu_bytes().is_some() {
        MASK.fetch_or(1 << cpu_source(), Ordering::Relaxed);
    }
    crate::sysctl::with(s, |t| {
        let kern = t.child(t.root(), "kern").expect("kern node");
        // `kern.arandom` (`sysctl_kern_arnd`): random bytes, as many as
        // asked up to 256 (the system call trims the answer to the room).
        t.add_value(
            kern,
            Number::Fixed(abi::sysctl::kern::ARND),
            "arandom",
            "arc4rand",
            Value::Opaque {
                format: "",
                read: Box::new(|out| {
                    let mut b = [0u8; ARND_MAX];
                    if fill(&mut b).is_ok() {
                        out.extend_from_slice(&b);
                    }
                }),
            },
        )
        .expect("kern.arandom");
        let random = t
            .child(kern, "random")
            .or_else(|| {
                t.add_node(
                    kern,
                    Number::Auto,
                    "random",
                    "Cryptographically Secure Random Number Generator",
                )
                .ok()
            })
            .expect("kern.random");
        t.add_value(
            random,
            Number::Auto,
            "random_sources",
            "List of active fast entropy sources.",
            Value::Str(Box::new(|out| {
                let m = mask();
                // Devices came last, and the newest is first.
                let idents = [
                    (PURE_TPM, "TPM"),
                    (PURE_VIRTIO, "VirtIO Entropy Adapter"),
                    #[cfg(target_arch = "x86_64")]
                    (PURE_RDSEED, "Intel Secure Key Seed"),
                    #[cfg(target_arch = "x86_64")]
                    (PURE_RDRAND, "Intel Secure Key RNG"),
                    #[cfg(target_arch = "aarch64")]
                    (PURE_ARMV8, "Armv8 rndr RNG"),
                ];
                for (_, name) in idents.iter().filter(|(bit, _)| m & (1 << bit) != 0) {
                    if !out.is_empty() {
                        out.push(',');
                    }
                    out.push('\'');
                    out.push_str(name);
                    out.push('\'');
                }
            })),
        )
        .expect("kern.random.random_sources");
        let harvest = t
            .add_node(random, Number::Auto, "harvest", "Entropy Device Parameters")
            .expect("kern.random.harvest");
        t.add_writable(
            harvest,
            Number::Auto,
            "mask",
            "Entropy harvesting mask",
            0,
            Value::Uint(Box::new(mask)),
            // `random_check_uint_harvestmask`: the pure sources and the
            // fixed-off ones are not the user's to change.
            sysctl::int_writer(|v| {
                let v = v.cast_unsigned();
                if 32 - v.leading_zeros() > ENTROPYSOURCE {
                    return Err(Errno::EINVAL);
                }
                let fixed =
                    (((1u32 << ENTROPYSOURCE) - 1) & (u32::MAX << PURE_START)) | ETHER_UMA_OFF;
                let old = MASK.load(Ordering::Relaxed);
                MASK.store((v & !fixed) | (old & fixed), Ordering::Relaxed);
                Ok(())
            }),
        )
        .expect("kern.random.harvest.mask");
        t.add_value(
            harvest,
            Number::Auto,
            "mask_bin",
            "Entropy harvesting mask (printable)",
            Value::Str(Box::new(|out| {
                let m = mask();
                for i in (0..ENTROPYSOURCE).rev() {
                    out.push(if m & (1 << i) != 0 { '1' } else { '0' });
                }
            })),
        )
        .expect("kern.random.harvest.mask_bin");
        t.add_value(
            harvest,
            Number::Auto,
            "mask_symbolic",
            "Entropy harvesting mask (symbolic)",
            Value::Str(Box::new(|out| {
                let m = mask();
                let mut first = true;
                for i in (0..ENTROPYSOURCE).rev() {
                    let present = m & (1 << i) != 0;
                    if i >= PURE_START && !present {
                        continue;
                    }
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    let name = SOURCES[i as usize];
                    if present {
                        out.push_str(name);
                    } else {
                        out.push('[');
                        out.push_str(name);
                        out.push(']');
                    }
                }
            })),
        )
        .expect("kern.random.harvest.mask_symbolic");
    });
}

/// 32 bytes from the CPU's RNG, if it has one.
fn cpu_bytes() -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    for chunk in out.chunks_mut(8) {
        chunk.copy_from_slice(&crate::arch::cpu::hardware_random()?.to_le_bytes());
    }
    Some(out)
}

/// Seeds the generator from first-time sources. Call once, early.
pub(crate) fn init() {
    let e = &crate::boot::info().entropy;
    let mut first = false;
    // Timer jitter alone is not good enough to seed from.
    if matches!(e.source, EntropySource::UefiRng | EntropySource::Cpu) {
        first |= random::seed(&e.bytes);
    }
    if let Some(b) = cpu_bytes() {
        first |= random::seed(&b);
    }
    random::harvest(
        random::Source::Timing,
        &crate::time::counter().to_le_bytes(),
    );
    if first {
        kprintln!("random: unblocking device.");
    } else if !random::seeded() {
        kprintln!("random: no seed source yet; waiting for an entropy device");
    }
}

/// Mixes in what an entropy device gave, or seeds the generator from it if
/// nothing has.
fn from_device(bytes: &[u8]) {
    if !random::seeded() && random::seed(bytes) {
        kprintln!("random: unblocking device.");
    } else {
        random::harvest(random::Source::Device, bytes);
    }
}

/// Starts the harvester. Call once devices are up.
pub(crate) fn start_harvester() {
    let _ = sched::spawn("random", sched::Priority::KERNEL, |s| {
        for run in (0..TPM_RUNS).cycle() {
            if let Some(b) = cpu_bytes() {
                random::harvest(random::Source::Cpu, &b);
            }
            let mut dev = [0u8; 32];
            if let Some(n) = virtio_random::read(s, &mut dev)
                && n > 0
            {
                MASK.fetch_or(1 << PURE_VIRTIO, Ordering::Relaxed);
                from_device(&dev[..n]);
            }
            if run == 0 {
                let mut b = [0u8; TPM_BYTES];
                let n = tpm::read(s, &mut b);
                if n > 0 {
                    from_device(&b[..n]);
                }
            }
            random::harvest(
                random::Source::Timing,
                &crate::time::counter().to_le_bytes(),
            );
            crate::time::sleep_ns(s, HARVEST_MS * 1_000_000);
        }
    });
}

/// Fills `out` with random bytes, once the generator is seeded.
pub(crate) fn fill(out: &mut [u8]) -> Result<(), random::Unseeded> {
    random::fill(sched::this_cpu().id(), out)
}
