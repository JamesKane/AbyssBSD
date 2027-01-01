// SPDX-License-Identifier: BSD-2-Clause
//! Arm's second System Memory Management Unit architecture, as its MMU-500 implements it
//! (docs/drivers/iommu.md §8.2).
//!
//! The unit stays as firmware configured it: enabled, with the streams of firmware's devices
//! going to context banks that do not translate. The one such unit in use, the Qualcomm
//! SC8280XP's, is policed by a hypervisor that resets the machine for a write it does not allow
//! (docs/hardware/radxa-dragon-q8b/lessons.md §1), so the driver adds to that and changes none
//! of it: a device the platform description gives a stream gets a free context bank, with a
//! `sys/iommu` domain, when its driver first asks for DMA. [`context`] holds every write.
//!
//! Attaching reads the identification registers only. `dev.smmuv2.N.state` shows the streams and
//! their banks, faults included; there is no interrupt handler.
//!
//! Behavior reference: Arm IHI 0062 (SMMUv2); OpenBSD's sys/arch/arm64/dev/smmu.c for what an
//! MMU-500 needs. FreeBSD has no driver for it.

#![no_std]
// The translation tests' shared memory implements an unsafe trait; the crate itself has no
// unsafe code.
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

extern crate alloc;

pub mod context;
pub mod hw;

use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use acpi_tables::iort::SmmuV2;
use bus::iommu::{Context, ContextRequest, Iommu, IommuError, Want};
use bus::{
    AttachCx, AttachError, Busy, Driver, DriverDecl, Ident, Ids, MmioGrant, StartCx, StopCx,
    StopReason,
};
use iommu_framework::domain::{Domain, DomainError, Invalidate, Params, Unconfirmed};
use regs::Bytes;
use sync::SpinLock;
use sysctl::Number;
use vm::dma::{DmaConstraints, DmaMemory};

use crate::context::{Bank, Refused, Tables, Write};
use crate::hw::{Features, Registers};

struct Window(MmioGrant<Bytes>);

impl Registers for Window {
    fn read(&self, at: usize) -> u32 {
        self.0.read32(at)
    }
    fn span(&self) -> usize {
        self.0.len()
    }
    fn write(&self, w: Write) {
        self.0.write32(w.at(), w.value());
    }
    fn barrier(&self) {
        hal::dma::doorbell_barrier();
    }
    fn now_ns(&self) -> u64 {
        sched::now_ns()
    }
}

/// A device's streams, translated: each as a match register has it, the mask of the bits not
/// compared in the high half.
struct Stream {
    ids: Vec<u32>,
    bank: Bank,
    domain: Arc<Domain>,
}

/// The unit, as its domains and the devices behind it reach it.
struct Shared<R> {
    regs: R,
    features: Features,
    unit: u32,
    /// Memory for the domains' tables, if the unit may translate (`hw.iommu.dma`).
    tables: Option<&'static dyn DmaMemory>,
    streams: SpinLock<Vec<Stream>>,
    /// Held during an invalidation.
    invalidating: SpinLock<()>,
    me: Weak<Self>,
}

impl<R: Registers + Send + Sync + 'static> Shared<R> {
    fn new(
        regs: R,
        features: Features,
        unit: u32,
        tables: Option<&'static dyn DmaMemory>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            regs,
            features,
            unit,
            tables,
            streams: SpinLock::new(Vec::new()),
            invalidating: SpinLock::new(()),
            me: me.clone(),
        })
    }

    /// Whether a device can be given a context.
    fn translates(&self) -> bool {
        let f = &self.features;
        self.tables.is_some() && f.stage1 && f.small_pages && f.matches > 0
    }

    /// Gives the streams `ids` one bank and one domain. They fault until this is done; if it
    /// fails, those before the one that failed go to the bank, and the tables stay.
    fn translate(
        &self,
        ids: &[u32],
        coherent: bool,
        taken: &[u16],
    ) -> Result<Stream, Result<Refused, DomainError>> {
        let (r, f) = (&self.regs, &self.features);
        let mem = self.tables.filter(|_| self.translates() && hw::enabled(r));
        let mem = mem.ok_or(Ok(Refused::Unit))?;
        let slots = context::free_slots(r, f, ids).map_err(Ok)?;
        let bank = context::free_bank(r, f, taken).map_err(Ok)?;
        let me: Weak<dyn Invalidate> = self.me.clone();
        let input_bits = f.input_bits.min(pt::smmu::INPUT_BITS);
        let domain = Domain::new(
            mem,
            me,
            Params {
                asid: bank.index(),
                input_bits,
                reach: 1 << f.output_bits,
                walk_coherent: f.coherent_walk,
                device_coherent: coherent,
            },
        )
        .map_err(Err)?;
        let t = Tables {
            root: domain.walk_start(),
            input_bits,
            mair: pt::smmu::MAIR,
        };
        let done = bank.set_up(r, f, &t).and_then(|()| {
            slots
                .iter()
                .try_for_each(|slot| context::connect(r, slot, &bank))
        });
        if let Err(e) = done {
            // The bank may walk the tables, or the stream may go to it: they stay.
            core::mem::forget(domain);
            return Err(Ok(e));
        }
        Ok(Stream {
            ids: ids.to_vec(),
            bank,
            domain,
        })
    }
}

impl<R: Registers + Send + Sync + 'static> Invalidate for Shared<R> {
    /// Everything the domain has cached goes, whatever the range: its devices map their buffers
    /// once.
    fn invalidate(&self, asid: u16, _: u64, _: u64) -> Result<(), Unconfirmed> {
        let bank = {
            let streams = self.streams.lock();
            let mut all = streams.iter().map(|s| s.bank);
            all.find(|b| b.index() == asid).ok_or(Unconfirmed)?
        };
        let _one = self.invalidating.lock();
        if bank.invalidate(&self.regs) {
            Ok(())
        } else {
            Err(Unconfirmed)
        }
    }
}

/// The unit as the broker sees it.
struct Provider<R>(Arc<Shared<R>>);

impl<R: Registers + Send + Sync + 'static> Iommu for Provider<R> {
    fn context(&self, stream: u32, req: &ContextRequest<'_>) -> Result<Context, IommuError> {
        self.group_context(&[stream], req, &[])
    }

    /// Of a device's streams, translated by one bank: each stream as a match register has it,
    /// with the mask of the bits that are not compared in its high half.
    ///
    /// No stream is made to pass untranslated: a match for it would have to say so, and those
    /// the hypervisor polices. A request for physical addresses gets them with nothing
    /// written, so the streams fault as before: that is for the part of a device whose memory
    /// does not go through this unit (the graphics processor, which has a unit of its own,
    /// beside the video codec in one firmware device).
    fn group_context(
        &self,
        streams: &[u32],
        req: &ContextRequest<'_>,
        identity: &[(u64, u64)],
    ) -> Result<Context, IommuError> {
        let (ids @ [_, ..], []) = (streams, identity) else {
            return Err(IommuError::NoStream);
        };
        if req.want == Want::PassThrough {
            return Ok(Context::PassThrough);
        }
        let sh = &self.0;
        let made = {
            let mut all = sh.streams.lock();
            if let Some(s) = all.iter().find(|s| s.ids == ids) {
                return Ok(Context::Translated(Arc::clone(&s.domain) as _));
            }
            let taken: Vec<u16> = all.iter().map(|s| s.bank.index()).collect();
            sh.translate(ids, req.coherent, &taken).map(|s| {
                let given = (s.bank.index(), Arc::clone(&s.domain));
                all.push(s);
                given
            })
        };
        let say = |what: core::fmt::Arguments<'_>| {
            #[cfg(not(test))]
            bus::manager().log(format_args!("smmuv2{}: {}: {what}", sh.unit, req.name));
            #[cfg(test)]
            let _ = (what, sh.unit);
        };
        match made {
            Ok((bank, domain)) => {
                say(format_args!("streams {ids:x?} translated by bank {bank}"));
                for &(start, len) in req.reserved {
                    domain
                        .reserve(start, start.saturating_add(len))
                        .map_err(|_| IommuError::NoMemory)?;
                }
                Ok(Context::Translated(domain))
            }
            Err(e) => {
                say(format_args!("streams {ids:x?} are not translated: {e:?}"));
                Err(match e {
                    Ok(Refused::NotKept(_) | Refused::Stuck) => IommuError::Hardware,
                    Ok(_) => IommuError::NoStream,
                    Err(_) => IommuError::NoMemory,
                })
            }
        }
    }
}

/// `smmuv2N`.
pub struct Unit(Arc<Shared<Window>>);

impl core::fmt::Debug for Unit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Unit")
            .field("features", &self.0.features)
            .finish_non_exhaustive()
    }
}

impl Driver for Unit {
    const NAME: &'static str = "smmuv2";
    const IDS: Ids = Ids::Nexus(&["smmuv2"]);

    fn describe(_: &Ident) -> String {
        "ARM MMU-500 System Memory Management Unit".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let model = cx.bus_data::<SmmuV2>().ok_or(AttachError::Decline)?.model;
        if model != SmmuV2::MODEL_MMU500 {
            return Err(AttachError::Decline);
        }
        let regs = Window(cx.mmio_bytes(0)?);
        let features = Features::read(&regs).map_err(AttachError::Device)?;
        let tables = if iommu_framework::dma() {
            Some(cx.dma_tag(DmaConstraints::UNLIMITED)?.memory())
        } else {
            None
        };
        Ok(Self(Shared::new(regs, features, cx.unit(), tables)))
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let sh = &self.0;
        let (unit, f) = (sh.unit, sh.features);
        let m = bus::manager();
        m.log(format_args!(
            "smmuv2{unit}: {} context banks, {} stream matches, {}-bit input, {}-bit output{}",
            f.banks,
            f.matches,
            f.input_bits,
            f.output_bits,
            if sh.translates() {
                ""
            } else {
                "; not translating"
            }
        ));
        cx.provide_iommu(Arc::new(Provider(Arc::clone(sh))) as Arc<dyn Iommu>);
        m.sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let sh = Arc::clone(sh);
            let _ = t.add_query(
                node,
                Number::Auto,
                "state",
                "The unit's streams and the context banks they use",
                ctltype::STRING | ctlflag::RD | ctlflag::MPSAFE,
                "A",
                Arc::new(move |written, out| {
                    if written.is_some() {
                        return Err(Errno::EPERM);
                    }
                    out.extend_from_slice(hw::state(&sh.regs, &sh.features).as_bytes());
                    out.push(0);
                    Ok(())
                }),
            );
        });
        Ok(())
    }

    /// The devices it translates need it.
    fn may_detach(&self) -> Result<(), Busy> {
        if self.0.streams.lock().is_empty() {
            Ok(())
        } else {
            Err(Busy)
        }
    }

    /// The streams it translates stay so: their devices, processors of their own, may run on.
    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Unit>();

#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unsafe_code)]
mod tests_dma;
