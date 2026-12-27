# Writing and porting drivers

Status: reference

How to write a new AbyssBSD driver or port one from FreeBSD: the rules, the anatomy of a driver, the
core abstractions, the workflow and the clean-room protocol. The framework is described in the
[Driver model](model.md); workspace Rust standards are in [Engineering](../dev/engineering.md).

## 1. Golden rules for driver authors

1. **No `unsafe` in drivers.** Every crate under `drivers/` or `platform/` has `#![no_std]` and
   `#![forbid(unsafe_code)]`. Hardware access goes through typed grants (`sys/bus`,
   `lib/base/regs`, `sys/vm::dma`, `sys/irq`).
2. **No external crates**: only `core`, `alloc` and workspace crates.
3. **Both architectures.** Every driver compiles for `x86_64` and `aarch64`. Do not assume x86 port
   I/O, x86 memory ordering for DMA or lockless rings, or 4 KiB-only IOMMU pages.
4. **Device input is untrusted.** Registers and DMA-shared memory may hold corrupt, malicious or
   all-ones values (surprise removal). Validate every index and length; never panic, index out of
   bounds or spin forever.
5. **The framework owns the lifecycle.** Implement `attach`, `start` and `stop`. Handle revocation,
   draining and freeing are the framework's.
6. **FreeBSD's userland view.** Driver names, unit numbering, `%desc`, pnpinfo, location strings and
   `/dev` nodes match FreeBSD 15.2 byte for byte. Record a name for hardware FreeBSD does not
   support in [Deviations](../overview/deviations.md).
7. **Performance parity.** Nothing on the data path hops threads, takes the topology lock or
   allocates in steady state ([Performance](../dev/performance.md)).
8. **Clean provenance.** FreeBSD (`../freebsd-src`) is a behavioral reference, not C to
   transliterate. Never read GPL or LGPL code. For hardware documented only in GPL sources, follow §6.

## 2. From FreeBSD newbus to `sys/bus`

| FreeBSD | AbyssBSD | Difference |
|---|---|---|
| `device_probe` | `Driver::IDS` + `Driver::describe` | Matching is data evaluated without driver code. Ties fail the tests |
| `device_attach` | `Driver::attach` then `Driver::start` | `attach` claims and resets, and returns `Self`; `start` installs handlers, publishes, adds children |
| `device_detach` | `Driver::stop` + `Drop` | No detach callback. The framework detaches children, revokes gates, calls `stop`, removes handlers, drops `Self` and checks the ledger |
| `softc` | The `struct` implementing `Driver` | Owned by the binding. Never put it in an `Arc`. Callbacks get `&Self` |
| `BUS_READ_IVAR`, `pci_get_vendor` | `cx.ident()`, `cx.bus_data::<T>()` | Typed per-bus child data |
| `bus_alloc_resource_any(SYS_RES_MEMORY)` | `cx.mmio::<B>(i)` or `cx.mmio_bytes(i)` | An `MmioGrant` that unmaps on drop |
| `SYS_RES_IOPORT` | `cx.io_ports(i)` | An `IoGrant` (x86) |
| `pci_alloc_msix`/`msi` | `pci::bus::msix_lines(cx, n)`, `msi_line(cx)` | Returns lines and `pci::bus::Messages`; dropping `Messages` after the handlers go disables MSI |
| `bus_setup_intr` | `StartCx::interrupt(line, filter, thread, arg)` | Plain `fn`s, removed automatically at detach |
| `bus_dma_tag_create`, `bus_dmamem_alloc`, `bus_dmamap_load` | `cx.dma_tag(..)`, `tag.coherent::<T>(n)`, `tag.map(buf)` | A mapping moves the buffer while the device owns it |
| `make_dev`, `disk_alloc` | `StartCx::publish_dev`, class publication (`storage::publish`, `watchdog::register`) | User handles reach the driver through a revocable `Gate` |
| `EARLY_DRIVER_MODULE(BUS_PASS_*)` | The firmware dependency graph | Order is derived, not numbered |
| `DRIVER_MODULE` | `pub const DRIVER: DriverDecl = DriverDecl::of::<T>();` | Listed in `kernel/table` |

## 3. Anatomy of a driver

A driver lives in `drivers/<class>/<name>/`, or in `platform/<vendor>/<soc>/<name>/` if its block
exists only in that SoC or board ([modules.md](modules.md) §2). It has three parts:

1. Pure protocol and hardware logic, parameterized over a small register trait (or
   `regs::RegisterIo`), so host tests exercise it against a fake model. A large one goes in a pure
   crate beside the driver (`<name>/hw` and `<name>/driver`).
2. The `Driver` implementation, joining `AttachCx`, `StartCx` and `StopCx` to the logic and a class.
3. Host unit tests.

### 3.1 Minimal template

```rust
// SPDX-License-Identifier: BSD-2-Clause
//! What the hardware is and how this driver runs it.
//!
//! Behavior reference: sys/dev/<foo>/<foo>.c; <hardware specification>.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use bus::{
    AttachCx, AttachError, Concurrency, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant,
    StartCx, StopCx, StopReason,
};
use devtree::ids::PciId;
use devtree::matching::Rank;
use irq::Filter;
use pci::bus::{Messages, PciChild};
use sched::{IrqCx, Sleepable};
use sync::SpinLock;

regs::register_block! {
    /// Register map from the specification.
    pub struct Regs: 0x100 {
        CTRL   @ 0x00 => u32, Rw;
        STATUS @ 0x04 => u32, Ro;
    }
}

const CTRL_EN: u32 = 1 << 0;
const CTRL_IRQ_EN: u32 = 1 << 1;
const STATUS_PENDING: u32 = 1 << 0;

pub struct MyDev {
    regs: MmioGrant<Regs>,
    irq: SpinLock<Option<IrqLine>>,
    _msi: Option<Messages>,
}

impl core::fmt::Debug for MyDev {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MyDev").finish_non_exhaustive()
    }
}

fn irq_filter(d: &MyDev, _arg: usize, _cx: &IrqCx) -> Filter {
    if d.regs.read(Regs::STATUS) & STATUS_PENDING == 0 {
        return Filter::Stray;
    }
    // Mask or acknowledge at the device, then wake the thread.
    Filter::Schedule
}

fn irq_thread(_d: &MyDev, _arg: usize, _s: &Sleepable) {
    // Process completions.
}

impl Driver for MyDev {
    const NAME: &'static str = "mydev";
    const IDS: Ids = Ids::Pci(&[PciId::device(0x1234, 0x5678).rank(Rank::DEFAULT)]);
    const CONCURRENCY: Concurrency = Concurrency::Serialized;

    fn describe(_ident: &Ident) -> String {
        "Example PCI Controller".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let pci = cx.bus_data::<PciChild>().ok_or(AttachError::Decline)?;
        pci.enable_decoding();

        let regs = cx.mmio::<Regs>(0)?;
        let (line, msi) = match pci::bus::msi_line(cx) {
            Ok((line, msi)) => (line, Some(msi)),
            Err(_) => (cx.irq(0)?, None),
        };

        // Reset before returning. A later `?` drops every grant; DMA memory
        // waits until the bus has made sure the device stopped.
        regs.write(Regs::CTRL, 0);
        // Only now: until its reset it may hold a former driver's addresses.
        pci.set_bus_master(true);

        Ok(Self { regs, irq: SpinLock::new(Some(line)), _msi: msi })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        // Take the line in its own statement: a SpinLock must not be held
        // across `cx.interrupt`, which may sleep.
        let line = self.irq.lock().take();
        if let Some(line) = line {
            cx.interrupt(line, Some(irq_filter), Some(irq_thread), 0)?;
        }
        self.regs.write(Regs::CTRL, CTRL_EN | CTRL_IRQ_EN);
        Ok(())
    }

    fn stop(&self, _cx: &mut StopCx<'_>, _why: StopReason) {
        // Stop DMA and mask device interrupts.
        self.regs.write(Regs::CTRL, 0);
    }
}

pub const DRIVER: DriverDecl = DriverDecl::of::<MyDev>();
```

### 3.2 Reference drivers in the tree

| Shape | Crates | Shows |
|---|---|---|
| Watchdog | [`ichwd`](../../drivers/watchdog/ichwd/src/lib.rs), [`amdsbwd`](../../drivers/watchdog/amdsbwd/src/lib.rs), [`sbsa-gwdt`](../../drivers/watchdog/sbsa-gwdt/src/lib.rs) | Registers behind a trait for host tests, `watchdog::register`, quirks |
| ACPI leaf | [`uart`](../../drivers/char/uart/src/lib.rs), [`timers`](../../drivers/time/timers/src/lib.rs) | `Ids::Acpi`, several `_HID`/`_CID`s, adopting early devices |
| Virtio leaf | [`virtio-random`](../../drivers/char/virtio-random/src/lib.rs), [`virtio-blk`](../../drivers/block/virtio-blk/src/lib.rs) | Feature negotiation, `DmaTag::map`, gate revocation, `storage::publish` |
| Multi-queue PCIe storage | [`nvme`](../../drivers/block/nvme/src/lib.rs) | MSI-X per CPU, polling during `attach`, `DmaCoherent`, `Concurrent`, `DiskQueues` |
| Controller with channel children | [`ahci`](../../drivers/block/ahci/src/lib.rs) | `add_child`, `add_disabled_child` |
| PCI and ACPI host controller | [`xhci/driver`](../../drivers/usb/xhci/driver/src/lib.rs), [`xhci/hw`](../../drivers/usb/xhci/hw/src/lib.rs) | Pure ring logic apart from the driver; two `DriverDecl`s |

## 4. Core abstractions

### 4.1 Register access (`lib/base/regs`)

Never cast addresses to pointers. Choose one:

1. `register_block!` with `cx.mmio::<B>(bar)` for fixed layouts: offsets, alignment and size are
   checked at compile time, and `Ro`/`Wo`/`Rw` are enforced. `Field<T>` and `Bits` handle
   bitfields.
2. `cx.mmio_bytes(bar)` (`MmioGrant<Bytes>`) where the hardware reports offsets (capability chains,
   doorbell strides). Each `read32`/`write32` is bounds- and alignment-checked.
3. `RegisterIo`, `StridedMmio` or `IoGrant` for byte registers wired either in I/O space or MMIO
   (16550).

### 4.2 DMA and shared memory

1. Create a tag in `attach`: `cx.dma_tag(DmaConstraints { addr_bits, align, boundary,
   max_segment, max_segments, coherency })`.
2. Rings and descriptors: `tag.coherent::<T>(n)`, with `T` declared by `regs::device_shared!`
   (`#[repr(C)]`, no implicit padding, only integers and arrays). Use `.read(i)`, `.write(i, v)`,
   `.read_at`, `.write_at`; give the hardware `.bus_addr()`.
3. Transfers: `tag.map::<dir::FromDevice, _>(buf)` or `ToDevice`. The buffer moves into the
   `Mapped`; use `.segments()`, and on completion `unmap()` to get it back before completing the
   bio. See [model.md](model.md) §8.4 for the rules when a device may not have stopped.

### 4.3 Interrupts, concurrency and locks

- Filters get `&IrqCx`: `SpinLock` and MMIO only; return `Stray`, `Handled` or `Schedule`.
- Threads, `attach`, `start`, `stop` and class callbacks have `&Sleepable`, which
  `sched::lock::Mutex` requires.
- Never hold a `SpinLock` across a call that takes `&Sleepable`: take the value out first.
- Every `Mutex` needs a static `LockClass` with a witness rank; driver locks use 450 or above (the
  binding serializer is 400).
- Leave `CONCURRENCY` at `Serialized` unless the driver is multi-queue and locks itself.

### 4.4 Suspend and resume

`Driver::suspend` and `Driver::resume` are optional; a driver without them refuses, and a reset of its
device then needs `devctl reset -d`. The framework's part is in [model.md](model.md) §6.3.

- When `suspend` returns, the device does no DMA, and nothing in the driver touches a register until
  `resume`: not a thread, a timer, a sysctl, or a request that comes meanwhile. Set a flag under the lock
  that guards the registers, and let each path look at it there. The framework keeps the interrupt
  handlers from running.
- Let what is under way finish, with a time limit, and refuse if it does not end. Requests that come
  meanwhile wait in their queue. After an error the device goes on as before.
- `resume` finds the device as after a reset, or as it was suspended. Set it up in full, and do not
  rely on what attach did once: a chip may need to be woken, and a ring must start where the device
  will.
- If the device does not come back, fail what waits, so that nobody hangs, and return the error. A driver
  with requests that wait does the same in `lost`, called instead of `resume` when the device or its
  parent does not answer: it must not touch a register.
- Add the device to the lists in `kernel/src/devctl.rs`'s tests if QEMU has it.

## 5. Workflow: porting a driver from FreeBSD

The `new-driver` skill (`.claude/skills/`) holds the procedure.

### Step 1: Study the specification and the FreeBSD driver

Find the hardware specification and the driver in `../freebsd-src/sys/dev/<name>/`. Note the
compatibility contract: the devclass name; IDs matched and their `BUS_PROBE_*` priority; the
`device_set_desc` string; child devices and `/dev` nodes; quirks and errata. Cite both at the top of
`lib.rs` (`//! Behavior reference: …`).

### Step 2: Scaffold the crate

`Cargo.toml` inherits `version`, `edition`, `license`, `publish` from the workspace and has
`[lints] workspace = true`; dependencies are `path =` only. Start `lib.rs` with the SPDX line,
`#![no_std]`, `#![forbid(unsafe_code)]`. Add the directory to `members` and `default-members` in the
root `Cargo.toml`.

### Step 3: Write host-testable logic first

Model the registers or command rings behind a trait (such as `TcoRegs` in `ichwd` or `Frame` in
`sbsa-gwdt`), or for complex rings as a pure crate, and test edge cases, boundaries and error paths
with `cargo test -p <name>`.

### Step 4: Implement `Driver` and register it

Export `pub const DRIVER`, add the crate to `kernel/table/Cargo.toml` and add `<name>::DRIVER` to the
right table in `kernel/table/src/lib.rs` ([modules.md](modules.md) §3). Run
`cargo test -p driver-table`: a tie at equal rank fails `the_driver_table_has_no_ties`; fix the rank
or declare `YIELDS`. A large or rarely present driver may belong in a module
([modules.md](modules.md) §5.1).

### Step 5: Verify

```sh
cargo xtask check                 # fmt, clippy (host and both targets), SPDX and dependency policy
cargo xtask test --tier unit
cargo xtask test --tier boot
cargo xtask run --arch x86_64 --cmdline "abyss.verifier abyss.verifier.faults=8"
```

Verifier mode and fault injection ([model.md](model.md) §13.1) show that unwinding resets the
hardware and leaks nothing. See [Build and test](../dev/build-and-test.md).

## 6. Clean-room reverse engineering for GPL-only hardware

AbyssBSD is BSD-2-Clause. Some hardware (ARM64 SoC blocks, some NICs) has no public manual and only a
GPL Linux driver. **Never read GPL or LGPL code and then write AbyssBSD code**, even rewritten in
Rust. Existing clean-room specifications are in `~/Projects/OS/chinese-wall/specs/`. The clean room
is a last resort.

### 6.1 Source hierarchy

1. Published specifications and standards (PCIe, NVMe, AHCI, xHCI, VirtIO, UEFI, ACPI, Arm, Intel,
   AMD, datasheets).
2. Permissively licensed code: FreeBSD, OpenBSD, NetBSD, illumos, Fuchsia, EDK2, BSD or MIT vendor
   HALs (check each file's SPDX header first). MIT and ISC sources may be used as BSD ones are;
   derived files carry their `SPDX-License-Identifier` and keep the original copyright notice, with
   the AbyssBSD Project's after it.
3. Captured ground truth in `tests/corpus/`: ACPI tables, PCI configuration dumps, register dumps.
4. Two-team clean room, only when nothing else exists.

### 6.2 The two-team protocol

```
 GPL source ──read by──► Analyst ──writes──► hardware specification (facts only)
                                                   │ read by
 public standards, captures ───────────────────────┤
                                                   ▼
                              Implementer (has never seen the GPL source)
```

**Analyst.** May read the GPL source, vendor device trees and commit logs to learn how the hardware
works. Writes the specification and never writes, edits or reviews the AbyssBSD driver for that
device.

- May include: PCI IDs, `_HID`s, BAR indices; register offsets, widths, reset values and access
  semantics; bit positions and meanings; descriptor and ring layouts; required state transitions and
  timing; errata.
- Must not include: code, macros or comments; software structure, helpers, locking or control flow;
  Linux struct, function or identifier names (name registers by function or datasheet name, or by
  offset).

**Implementer.** Has no exposure to the GPL source. Works only from the specification, public
standards and captures, and AbyssBSD's own design.

### 6.3 Black-box observation

- The machine's own ACPI AML (`_INI`, `_PS0`, `_DSM`, operation regions) often holds the register
  offsets and initialization sequence. Captured tables are in `tests/corpus/`.
- Most of QEMU is GPL: treat it as the Analyst's material. Prefer standards such as OASIS VIRTIO.
- Configuration space, BAR layouts and register snapshots, captured into `tests/corpus/` before a
  board is reimaged, establish hardware state without any driver source.

### 6.4 Provenance in every driver

1. Line 1: `// SPDX-License-Identifier: BSD-2-Clause` (or `MIT`/`ISC` as above).
2. The `//!` doc names the behavior reference: FreeBSD files, the specification with version and
   sections, or the clean-room document.
3. Run `cargo xtask policy` to check SPDX headers and dependency rules.
