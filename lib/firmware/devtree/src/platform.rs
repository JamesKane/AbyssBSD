// SPDX-License-Identifier: BSD-2-Clause
//! The platform description (docs/drivers/model.md §5.5): what a platform's
//! firmware says outside the standard ACPI objects, as typed entries.
//!
//! Entries come from vendor tables in AML (the Sky1's `CLKT`, `RSTL`,
//! `RSNL`, `DLKL`, and `RSVL`, which `sys/acpi` extracts at graph build)
//! and, where firmware is wrong or silent, from `const` data selected by
//! the firmware's identity. Either way a consumer sees the same types:
//! the clock and reset lines a device's driver asks for by name, the
//! names of its resources, its device links, and the memory firmware
//! reserves for it.
//!
//! `N` identifies a device: a namespace node at graph build, a path in
//! `const` data.

use alloc::string::String;
use alloc::vec::Vec;

/// A clock a device consumes, served by a clock provider.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClockLine<N> {
    /// The consuming device.
    pub consumer: N,
    /// The name its driver asks for (`"apb_pclk"`); `None` for the
    /// device's only, unnamed clock.
    pub name: Option<String>,
    /// The device serving it.
    pub provider: N,
    /// The provider's clock identifier (an SCMI clock ID on the Sky1).
    pub id: u32,
}

/// A reset line a device consumes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResetLine<N> {
    /// The consuming device.
    pub consumer: N,
    /// The name its driver asks for (`"i2c_reset"`), if any.
    pub name: Option<String>,
    /// The reset controller.
    pub controller: N,
    /// The line's index in the controller.
    pub index: u32,
}

/// A kind of `_CRS` resource a name refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceKind {
    /// A memory range.
    Memory,
    /// An interrupt.
    Interrupt,
}

/// A name for one of a device's resources (devicetree's `reg-names` and
/// `interrupt-names`): the `index`th resource of its kind in `_CRS`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResourceName<N> {
    /// The device whose `_CRS` it is.
    pub device: N,
    /// Which resources `index` counts.
    pub kind: ResourceKind,
    /// The position among the device's resources of that kind.
    pub index: u32,
    /// The name (`"rcsu"`, `"xhci"`).
    pub name: String,
}

/// A device link: the consumer may not attach before the supplier.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeviceLink<N> {
    /// The device depended on.
    pub supplier: N,
    /// The dependent device.
    pub consumer: N,
}

/// Memory firmware sets aside for one device (devicetree's
/// `memory-region`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReservedMemory<N> {
    /// The device it is for.
    pub device: N,
    /// The physical base.
    pub base: u64,
    /// The length in bytes.
    pub size: u64,
    /// Whether the kernel must not map it (`"no-map"`): only the device
    /// touches it.
    pub no_map: bool,
}

/// A device whose memory resources lie, on purpose, inside another
/// device's (docs/drivers/model.md §8.1): both may be granted the overlap. The
/// Sky1's SCMI shared memory is the first 128 bytes of its mailbox's
/// window: the mailbox's message registers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SharedRange<N> {
    /// The device whose memory resources are shared.
    pub device: N,
    /// Why the overlap is intended: the hardware fact it reflects.
    pub why: &'static str,
}

/// What the OS reaches through memory windows with no device in the namespace for it: a
/// firmware service (the Sky1's SCMI power-domain agent in Trusted Firmware, over SMC), or a
/// block of the chip (the SC8280XP's temperature sensors). The bus adds it as a child of class
/// `class` with the windows as its memory resources, in order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FirmwareAgent {
    /// The child's class (its driver matches it).
    pub class: &'static str,
    /// Its description.
    pub desc: &'static str,
    /// The windows: each one's physical base and its length in bytes.
    pub windows: &'static [(u64, u64)],
}

/// A power domain a consumer needs on before its registers may be touched (docs/drivers/model.md
/// §8.5), served by a [`FirmwareAgent`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PowerDomainLine<N> {
    /// The device that needs it.
    pub consumer: N,
    /// The name its driver asks for it by.
    pub name: Option<String>,
    /// What switches it.
    pub supplier: DomainSupplier<N>,
    /// The domain, in the supplier's numbering.
    pub id: u32,
}

/// What switches a power domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DomainSupplier<N> {
    /// A firmware agent, by its class.
    Agent(&'static str),
    /// A device, whose driver publishes it.
    Device(N),
}

/// One step of bringing a device's supplies up, by the names its driver would
/// ask for them by. On the way down the steps are undone in reverse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerStep {
    /// A power domain on; off on the way down.
    Domain(&'static str),
    /// A clock enabled; disabled on the way down.
    Clock {
        /// Its name.
        name: &'static str,
        /// Some firmware leaves it out: then there is no such step.
        optional: bool,
    },
    /// A reset line held for `hold_us` microseconds and released; nothing on
    /// the way down.
    Pulse {
        /// Its name.
        name: &'static str,
        /// How long, in microseconds.
        hold_us: u32,
        /// As for a clock.
        optional: bool,
    },
    /// Time to settle, in microseconds; nothing on the way down.
    Settle(u32),
}

/// The order a device's supplies come up in, where firmware does not see to
/// it (docs/drivers/model.md §8.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerSequence<N> {
    /// The device.
    pub consumer: N,
    /// From off to on.
    pub steps: &'static [PowerStep],
    /// Where the order is from: the document, or the machine it was seen on.
    pub why: &'static str,
}

/// A memory range a device's driver needs that its `_CRS` leaves out (the
/// Sky1's audio clock controller writes the audio subsystem's RCSU, which no
/// device lists). The bus appends it to the device's resources, after its
/// `_CRS` ranges, so the driver maps it as any other.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExtraMemory<N> {
    /// The device that is given it.
    pub device: N,
    /// The physical base.
    pub base: u64,
    /// The length in bytes.
    pub len: u64,
    /// Why firmware's description lacks it: the hardware fact it reflects.
    pub why: &'static str,
}

/// An interrupt a driver needs that the device's own firmware description leaves out (a wake-up line
/// of the SC8280XP's sound hardware). The bus appends it to the device's resources, after those of
/// its `_CRS`. It is taken on its rising edge.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExtraInterrupt<N> {
    /// The device that is given it.
    pub device: N,
    /// Its global system interrupt.
    pub gsi: u32,
    /// Why firmware's description lacks it: the hardware fact it reflects.
    pub why: &'static str,
}

/// The streams of a device's DMA on an IOMMU, where firmware's own description of them must not
/// be taken as it stands (the SC8280XP's IORT, whose list of streams the hypervisor refuses).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DmaStreams<N> {
    /// The device. Those below it use the same streams.
    pub device: N,
    /// The IOMMU, by the base of its registers.
    pub unit: u64,
    /// The streams. For an SMMUv2 each is as a stream match register has it: the stream in the
    /// low half and, in the high half, the mask of the bits that are not compared.
    pub streams: &'static [u32],
    /// Bus addresses the device cannot use, as (base, length): its memory is never mapped there.
    pub reserved: &'static [(u64, u64)],
    /// Whether the device's accesses snoop the CPUs' caches.
    pub coherent: bool,
    /// Why they are stated here.
    pub why: &'static str,
}

/// A pin a device's driver drives, which its `_CRS` leaves out (the SC8280XP's sound chip, whose
/// reset the namespace does not mention). Its driver claims it as any other GPIO line, after those
/// of the `_CRS`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GpioLine<N> {
    /// The device that is given it.
    pub consumer: N,
    /// The pin controller. The consumer waits until it has settled, and attaches without it.
    pub controller: N,
    /// The pin, by the controller's numbering.
    pub pin: u32,
    /// Why firmware's description lacks it.
    pub why: &'static str,
}

/// A platform's description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description<N> {
    /// Clock lines by consumer.
    pub clocks: Vec<ClockLine<N>>,
    /// Reset lines by consumer.
    pub resets: Vec<ResetLine<N>>,
    /// Resource names.
    pub resource_names: Vec<ResourceName<N>>,
    /// Device links.
    pub links: Vec<DeviceLink<N>>,
    /// Reserved memory.
    pub reserved: Vec<ReservedMemory<N>>,
    /// Devices whose ranges overlap another's on purpose.
    pub shared: Vec<SharedRange<N>>,
    /// Firmware services the bus adds as children.
    pub agents: Vec<FirmwareAgent>,
    /// Power-domain lines by consumer.
    pub power_domains: Vec<PowerDomainLine<N>>,
    /// The order devices' supplies come up in.
    pub power_sequences: Vec<PowerSequence<N>>,
    /// Memory ranges added to devices' resources.
    pub extra_memory: Vec<ExtraMemory<N>>,
    /// Interrupts added to devices' resources.
    pub extra_interrupts: Vec<ExtraInterrupt<N>>,
    /// Streams of devices' DMA.
    pub dma_streams: Vec<DmaStreams<N>>,
    /// Pins added to devices' lines.
    pub gpio_lines: Vec<GpioLine<N>>,
}

impl<N> Default for Description<N> {
    fn default() -> Self {
        Self {
            clocks: Vec::new(),
            resets: Vec::new(),
            resource_names: Vec::new(),
            links: Vec::new(),
            reserved: Vec::new(),
            shared: Vec::new(),
            agents: Vec::new(),
            power_domains: Vec::new(),
            power_sequences: Vec::new(),
            extra_memory: Vec::new(),
            extra_interrupts: Vec::new(),
            dma_streams: Vec::new(),
            gpio_lines: Vec::new(),
        }
    }
}

impl<N: PartialEq> Description<N> {
    /// Whether nothing is described.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.clocks.is_empty()
            && self.resets.is_empty()
            && self.resource_names.is_empty()
            && self.links.is_empty()
            && self.reserved.is_empty()
            && self.shared.is_empty()
            && self.agents.is_empty()
            && self.power_domains.is_empty()
            && self.power_sequences.is_empty()
            && self.extra_memory.is_empty()
            && self.extra_interrupts.is_empty()
            && self.dma_streams.is_empty()
            && self.gpio_lines.is_empty()
    }

    /// The clock `consumer`'s driver asks for by `name` (`None`: its
    /// unnamed clock, or its only one).
    pub fn clock(&self, consumer: &N, name: Option<&str>) -> Option<&ClockLine<N>> {
        let mut mine = self.clocks.iter().filter(|c| &c.consumer == consumer);
        match name {
            Some(n) => mine.find(|c| c.name.as_deref() == Some(n)),
            None => mine
                .clone()
                .find(|c| c.name.is_none())
                .or_else(|| only(mine)),
        }
    }

    /// The reset line `consumer`'s driver asks for by `name` (`None`: its
    /// only one).
    pub fn reset(&self, consumer: &N, name: Option<&str>) -> Option<&ResetLine<N>> {
        let mut mine = self.resets.iter().filter(|r| &r.consumer == consumer);
        match name {
            Some(n) => mine.find(|r| r.name.as_deref() == Some(n)),
            None => only(mine),
        }
    }

    /// The position among `device`'s resources of `kind` that `name`
    /// names.
    pub fn resource(&self, device: &N, kind: ResourceKind, name: &str) -> Option<u32> {
        self.resource_names
            .iter()
            .find(|r| &r.device == device && r.kind == kind && r.name == name)
            .map(|r| r.index)
    }
}

/// The single item of `it`, if it has exactly one.
fn only<T>(mut it: impl Iterator<Item = T>) -> Option<T> {
    let first = it.next()?;
    it.next().is_none().then_some(first)
}
