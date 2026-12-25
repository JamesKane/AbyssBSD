# bhyve hypervisor (`vmm`)

Status: designed, not built

A kernel hypervisor with FreeBSD 15.1's `/dev/vmmctl` and `/dev/vmm/<name>` ABI, so unmodified `bhyve(8)`,
`bhyvectl(8)` and `libvmmapi` run on AbyssBSD on Intel VT-x, AMD-V and Arm EL2.

The design is a clean-room Rust `vmm`. A host-testable `sys/vmm` crate holds VM lifecycle, vCPU state and guest
memory. World-switch assembly and the virtualization backends live in `arch/*`. `sys/vm`, `lib/cpu/pt`,
`sys/iommu`, PCI, `sys/net` (`tap`, `bridge`), `sys/event` and `kernel/src/capsicum.rs` supply the rest. Behaviour
references: FreeBSD's `sys/dev/vmm/`, `sys/{amd64,arm64}/vmm/`, `lib/libvmmapi/`, `usr.sbin/bhyve/`.

---

## 1. Goals and non-goals

### 1.1 Goals

| # | Goal |
|---|---|
| G1 | Unmodified FreeBSD 15.1 `bhyve(8)` and `bhyvectl(8)` run as userspace VMMs ([ABI target](../overview/compatibility.md)). This brings `vm-bhyve`, UEFI guests, virtio-blk/net/console/input, NVMe, AHCI, fbuf/RFB and the GDB stub without new device models |
| G2 | Both Tier 1 ISAs and all reference CPUs: Intel VT-x (i7-12700KF), AMD-V SVM (Ryzen 7900X / 9700X), `aarch64` EL2 VHE (Orange Pi 6 Plus CIX Sky1, QEMU `virt` EL2). See [platforms](../hardware/platforms.md) |
| G3 | No overhead while no VM exists: host syscall, page-fault and interrupt hot paths are untouched. VM-exit latency and guest I/O throughput within 2% of FreeBSD 15.1 `vmm` ([performance](../dev/performance.md)) |
| G4 | Clean-room BSD-licensed Rust ([licence rule](../dev/engineering.md)). ABI definitions and instruction decoders are host-tested without `unsafe`. `unsafe` only for world-switch assembly, VMCS/VMCB/EL2 registers and physical memory pinning |
| G5 | Reuse kernel subsystems: guest memory on `sys/vm::VmObject`, second-stage tables in `lib/cpu/pt`, passthrough DMA through `sys/iommu`, networking over `sys/net` (`tap`, `if_bridge`), isolation by Capsicum and jail `allow.vmm` |
| G6 | Compile-time selectable: kernel Cargo feature `vmm`, reported as built in to `kldfind`/`modfind` ([module model](../drivers/modules.md)) |

### 1.2 Non-goals

| Excluded | Detail |
|---|---|
| x86 CPUs without EPT/NPT or Unrestricted Guest | The x86-64-v2+ floor ([platforms](../hardware/platforms.md)) guarantees EPT, Unrestricted Guest and VPID on Intel, NPT and ASID on AMD. No shadow paging, no real-mode emulation |
| Non-VHE split-world EL2 (`nvhe`) | The `aarch64` floor is Armv8.1-A with VHE. VHE needs no separate EL2 address space, trampolines or `HVC` stubs. Where firmware hands over at EL1 (Qualcomm SC8280XP), `vmm` reports unavailable |
| Nested virtualization | Not in the initial rollout |
| Live migration and snapshot (`BHYVE_SNAPSHOT`) | Not in v1: `VM_SNAPSHOT_REQ` returns `EOPNOTSUPP` |
| Rewriting `bhyve(8)` in Rust | Not needed. A Rust VMM could use the same ABI |
| `COMPAT_FREEBSD12` / `COMPAT_FREEBSD14` ioctls | Only the 15.1 ABI: `VMMCTL_VM_CREATE` on `/dev/vmmctl`, not the `hw.vmm.create` sysctl |

---

## 2. Principles

1. **Binary-compatible boundary, Rust inside.** Ioctl structs and command numbers for `/dev/vmmctl`,
   `/dev/vmm/<name>` and `/dev/vmm.io/<name>.<seg>` match FreeBSD 15.1 byte for byte (`lib/vmm-abi`, checked by
   `cargo xtask abi-check`). Inside, `Vm`, `Vcpu`, `VmMem` and backend traits are typed, return
   `Result<_, Errno>` and have explicit ownership.
2. **Inline assembly only in `arch/*`.** `VMXON`/`VMLAUNCH`/`VMRESUME`, `VMRUN`, `ERET` loops and
   VMCS/VMCB/EL2 access live in `arch/x86_64/src/vmm/` and `arch/aarch64/src/vmm/`. `sys/vmm` is `no_std` and
   host-testable.
3. **A malicious guest cannot corrupt the host.** Every guest-controlled exit value (GPA, register index, MMIO
   width, instruction bytes, hypercall arguments) is bounds-checked and decoded without panic. Kernel access to
   guest memory goes through checked `VmMem` lookups on pinned pages.
4. **Only CPU-coupled devices are in the kernel**, as in FreeBSD: `vlapic`, `vioapic`, `vatpic`, `vatpit`,
   `vhpet`, `vpmtmr`, `vrtc` (x86); `vgic_v3`, `vtimer`, PSCI (arm64). PCIe fabric, VirtIO, NVMe, AHCI, xHCI,
   framebuffer, UART and ACPI/SMBIOS generation stay in `bhyve(8)` in capability mode.
5. **Both ISAs share the machine-independent core.** `sys/vmm` owns the VM registry, vCPU states, memory
   segments and maps, rendezvous, statistics and jail/Capsicum checks. Each ISA implements a `VmmArch` trait and
   its own ioctl table.

---

## 3. Overview & Crates

```
 userland      bhyve(8) · bhyvectl(8) · libvmmapi.so (Capsicum)
 boundary      /dev/vmmctl · /dev/vmm/<name> · mmap · tap(4) · nmdm(4) · kqueue
 kernel/src/vmm  devfs, ioctl dispatch, jail/Capsicum checks, VM_RUN loop, FPU/preemption, sysctls, ppt
 sys/vmm         Vm/Vcpu · VmMem · rendezvous · decoders │ x86 and arm64 in-kernel devices
 arch/*          VMX + SVM world switch │ EL2 VHE world switch, VTTBR_EL2/VMID, ICH_LR<n>_EL2
 shared          lib/cpu/pt · sys/vm · sys/iommu · sys/pci
 lib/vmm-abi     #[repr(C)] ioctl structs, VM_EXITCODE_*, VM_REG_*, VM_CAP_*, command numbers
```

| Crate / module | Contents | Tested | `unsafe` |
|---|---|---|---|
| `lib/vmm-abi` | FreeBSD 15.1 UAPI structs (`vmmctl_vm_create`, `vm_run`, `vm_exit`, `vm_memseg`, `vm_memmap`, `vm_register`, `vm_capability`, `vm_vgic_descr`, `vm_pptdev_*`) and `_IO*` numbers for both ISAs | host, `abi-check` | forbidden |
| `lib/cpu/pt` (extended) | Second-stage formats: Intel EPT (4-level), AMD NPT (4-level), Arm Stage-2 (`VTCR_EL2`/`VTTBR_EL2`, 4-level, 4 KiB / 2 MiB / 1 GiB) | host | forbidden |
| `sys/vmm` | `Vm`, `Vcpu` states, `VmMem`, rendezvous, `vmm_stat` counters, instruction decoders, in-kernel virtual devices | host, `#[ktest]` | forbidden |
| `arch/x86_64/src/vmm/` | VMX (`vmx.rs`, `vmcs.rs`, `ept.rs`, `vmx_asm.rs`) and SVM (`svm.rs`, `vmcb.rs`, `npt.rs`, `svm_asm.rs`) | QEMU, Intel and AMD hardware | arch boundary |
| `arch/aarch64/src/vmm/` | VHE boot (`entry.rs`), `HypCtx` switch (`hyp.rs`, `hyp_asm.rs`), Stage-2 TLB/VMID, `ICH_*_EL2` | QEMU `virt` EL2, Orange Pi 6 Plus | arch boundary |
| `kernel/src/vmm/` | cdevs, ioctl preconditions, `sys/vm` backing, `ppt` driver and `sys/iommu` hookup, `hw.vmm.*`, `allow.vmm` | `#[ktest]`, QEMU, hardware | minimal (uaccess, DMA) |

---

## 4. Device Model, Lifecycle & FreeBSD `vmm` ABI

### 4.1 `/dev/vmmctl` and `/dev/vmm/<name>`

VMs are created through a control device, which fits jails, permissions and cleanup after a crash.

**`/dev/vmmctl`**

| Request | Behaviour |
|---|---|
| `VMMCTL_VM_CREATE` | Checks `name` (`VM_MAX_NAMELEN`), the per-user `hw.vmm.maxvmms` quota and `allow.vmm`; allocates a `Vm`; creates `/dev/vmm/<name>` with the creator's `ucred`, so `cr_cansee` hides it across jails and users |
| `VMMCTL_CREATE_DESTROY_ON_CLOSE` | Ties the VM to this descriptor. Closing it, or a `bhyve(8)` crash, destroys the VM and releases RAM and passthrough devices |
| `VMMCTL_VM_DESTROY` | Removes `/dev/vmm/<name>` and devmem nodes; frees the `Vm` once descriptors drain |

**`/dev/vmm/<name>`**

| Operation | Behaviour |
|---|---|
| `ioctl`, generic | `VM_RUN`, `VM_ALLOC_MEMSEG`, `VM_MMAP_MEMSEG`, `VM_MUNMAP_MEMSEG`, `VM_GET_MEMSEG`, `VM_MMAP_GETNEXT`, `VM_SET_REGISTER`, `VM_GET_REGISTER`, `VM_SET_REGISTER_SET`, `VM_GET_REGISTER_SET`, `VM_SET_CAPABILITY`, `VM_GET_CAPABILITY`, `VM_SUSPEND`, `VM_REINIT`, `VM_ACTIVATE_CPU`, `VM_GET_CPUS`, `VM_SET_TOPOLOGY`, `VM_GET_TOPOLOGY`, `VM_STATS`, `VM_STAT_DESC`, `VM_GLA2GPA_NOFAULT` |
| `ioctl`, x86 | `VM_LAPIC_*`, `VM_IOAPIC_*`, `VM_ISA_*`, `VM_PPTDEV_*`, `VM_RTC_*`, `VM_HPET_*`, `VM_SET_DESC`/`VM_GET_DESC`, `VM_SET_X2APIC_STATE`, `VM_INJECT_EXCEPTION`, `VM_INJECT_NMI` |
| `ioctl`, arm64 | `VM_ATTACH_VGIC`, `VM_ASSERT_IRQ`, `VM_DEASSERT_IRQ`, `VM_RAISE_MSI`, `VM_INJECT_EXCEPTION` |
| `read`/`write` | Guest physical memory; zeroes for holes below `vmm_sysmem_maxaddr` |
| `mmap` | Maps `VM_SYSMEM` into `bhyve(8)`, so device models reach guest RAM with no copies |

**`/dev/vmm.io/<name>.<segname>`** is created when `VM_ALLOC_MEMSEG` gives a non-empty name (`VM_BOOTROM`,
`VM_FRAMEBUFFER`, `VM_PCIROM`). `bhyve(8)` maps device memory through it, separately from guest RAM.

### 4.2 Ioctl Precondition Enforcement

As FreeBSD's `struct vmmdev_ioctl` flags (`sys/dev/vmm/vmm_dev.h`), the dispatch table declares each ioctl's
locks, so a handler cannot forget to freeze vCPUs or lock segments:

```rust
bitflags! {
    pub struct IoctlPrecond: u8 {
        const SLOCK_MEMSEGS    = 0x01; // shared lock on VmMem
        const XLOCK_MEMSEGS    = 0x02; // exclusive lock on VmMem
        const LOCK_ONE_VCPU    = 0x04; // allocate if needed, freeze target vCPU
        const LOCK_ALL_VCPUS   = 0x08; // serialize & freeze every vCPU in VM
        const ALLOC_VCPU       = 0x10; // allocate vCPU on first reference
        const MAYBE_ALLOC_VCPU = 0x20; // allocate unless vcpuid == -1
        const PPT              = 0x40; // require PRIV_DRIVER / allow.vmm_ppt
    }
}
```

RAII guards (`VcpuFreezeGuard`, `AllVcpusFreezeGuard`, `MemSegReadGuard`, `MemSegWriteGuard`) release on every
error return.

### 4.3 Jails, Capsicum & Sysctls

| Area | Design |
|---|---|
| Jails (`kernel/src/prison.rs`) | Flags `allow.vmm` and `allow.vmm_ppt`. Without `allow.vmm`, `/dev/vmmctl` gives `EPERM`; passthrough ioctls need `allow.vmm_ppt` |
| Capsicum (`kernel/src/capsicum.rs`) | `bhyve(8)` calls `cap_enter` after device setup and limits the VM descriptor with `cap_ioctls_limit`. The existing ioctl allowlist supports this |
| Sysctls | `hw.vmm.maxcpu`, `hw.vmm.maxvmms`, `hw.vmm.ipinum`, `hw.vmm.vmx.*`, `hw.vmm.svm.*`, `hw.vmm.ppt.*` |

---

## 5. vCPU State Machine, Scheduling & Rendezvous

### 5.1 vCPU State Machine

Each vCPU has a `bhyve(8)` thread calling `VM_RUN`. Each `Vcpu` has a spin-protected state with FreeBSD's
semantics:

```
   Idle ◄──ioctl──► Frozen ◄──enter / exit──► Running (hostcpu)
                      │ ▲
             HLT/WFI  ▼ │  IRQ, event, reqidle
                    Sleeping
```

- Only `Idle ↔ Frozen`, `Frozen ↔ Running` and `Frozen ↔ Sleeping` are valid; others return `EBUSY`.
- To freeze a busy vCPU (`LOCK_ALL_VCPUS`, `VM_SUSPEND`, `bhyvectl` inspection), a thread sets `reqidle` and
  kicks it. A `Running` vCPU gets the `vmm_ipinum` IPI, which forces an exit. A `Sleeping` one is woken.
- Before re-entering the guest, the `VM_RUN` loop checks `vcpu_should_yield()` (pending AST, preemption or
  signal). On a signal or `VM_SUSPEND`, `VM_RUN` returns to userspace.

### 5.2 SMP Rendezvous

Some guest operations (x86 TSC/MTRR updates, memory-map changes) need all active vCPUs to stop and run a short
non-blocking callback (`vm_smp_rendezvous`). Freezing all vCPUs during a rendezvous can deadlock, so:

- Lock order, under one VM-wide `RendezvousState` mutex: `vcpus_init_lock` → `rendezvous_mtx` → `vcpu.mtx` (in
  ascending `vcpuid`).
- `lock_all_vcpus` checks for an active rendezvous before blocking, runs the callback for `Idle` vCPUs and kicks
  `Running` and `Sleeping` ones, so no circular wait is possible.

### 5.3 Host FPU / SIMD / SVE State

- Entry: with interrupts off, save the host thread's FPU/AVX/SVE state if dirty and load the vCPU's
  `GuestFpuState` (plus `XCR0`, or `FPCR`/`FPSR`/NEON/SVE).
- Exit: save guest state; restore host state lazily through `arch/{x86_64,aarch64}/src/fpu.rs`.

---

## 6. Guest Memory & Second-Stage Translation

### 6.1 `VmMem` Segments and Mappings

The two-level model of `sys/dev/vmm/vmm_mem.h`:

1. **Segments** (`mem_segs[VM_MAX_MEMSEGS]`): `VM_SYSMEM` (`0..VM_MAXSYSMEM`, up to 8 NUMA domains),
   `VM_BOOTROM`, `VM_FRAMEBUFFER`, `VM_PCIROM`. Each is a `VmObject` of zero-filled anonymous pages, wired for
   `VM_MEMMAP_F_WIRED` or passthrough. The same pages can be mapped into the guest (`VM_MMAP_MEMSEG`) and into
   `bhyve(8)` (`mmap`).
2. **Guest mappings** (`mem_maps[VM_MAX_MEMMAPS]`): `(gpa, len)` to `(segid, segoff, prot, flags)`. `VM_REINIT`
   clears device mappings and keeps `VM_SYSMEM` ones, as `vm_mem_cleanup()` does.

### 6.2 Second-Stage Page Tables (`lib/cpu/pt`)

`lib/cpu/pt` (which already has `x86_64`, `aarch64` and `smmu` formatters) gains three formats:

| Format | Used by | Differences from host tables |
|---|---|---|
| Intel EPT (`ept.rs`) | VMX | R/W/X in bits 0–2, memory type (WB/UC/WC) in bits 3–5, `EPTP` with 4-level walk and accessed/dirty, `INVEPT` |
| AMD NPT (`npt.rs`) | SVM | x86-64 PTEs with `USER` always set, `PAT` combined with guest PAT, `INVLPGA` / ASID flush |
| Arm Stage-2 (`stage2.rs`) | arm64 VHE | `S2AP[1:0]`, `MemAttr[3:0]` (Normal WB / Device-nGnRE), `XN[1:0]`, `VTTBR_EL2` + `VTCR_EL2`, `TLBI IPAS2E1IS` + `TLBI VMALLE1IS` |

- **Demand faults.** A second-stage fault looks up the GPA in `VmMem`. In a mapped segment, the kernel faults
  and pins the page (2 MiB or 1 GiB when aligned and contiguous) and installs the entry without leaving the
  kernel. Otherwise the exit goes to an in-kernel MMIO device, or to `bhyve(8)` as `VM_EXITCODE_INST_EMUL`.
- **Kernel access.** `vm_gpa_hold`/`vm_gpa_release` pin a page for emulation and `read`/`write`.
  `vm_gla2gpa_nofault` walks guest stage-1 tables (x86 4-level, PAE, 32-bit; Arm `TTBR0`/`TTBR1`) without
  changing guest state.

---

## 7. `x86_64` Hypervisor Backend (Intel VT-x & AMD-V)

### 7.1 Backend Selection

At init, `arch/x86_64/src/vmm/mod.rs` picks one backend by `CPUID`; both implement `VmmArch`.

| Backend | Requires |
|---|---|
| `VmxBackend` | `CPUID.1:ECX[5]`, `IA32_FEATURE_CONTROL`, EPT, Unrestricted Guest, VPID |
| `SvmBackend` | `CPUID.80000001h:ECX[2]`, `VM_CR.SVMDIS == 0`, NPT |

### 7.2 Intel VT-x (`arch/x86_64/src/vmm/vmx/`)

- **Per CPU:** a 4 KiB `VMXON` region; `CR4.VMXE`; `VMXON` on first VM creation and `VMXOFF` after the last
  (keeps idle hosts clean and allows suspend).
- **Per vCPU:** a 4 KiB VMCS plus guest GPRs, `CR2`, `DR0`–`DR3`/`DR6`, `XCR0` and MSR save/load areas.
  `last_hostcpu` is tracked: migration does `VMCLEAR` on the old CPU (by IPI) and `VMPTRLD` on the new one.
- **Acceleration:**

| Feature | Use |
|---|---|
| VPID | 16-bit per-vCPU allocator, so exits need no TLB flush |
| Unrestricted Guest + EPT | Guests boot from the 16-bit reset vector with no emulation |
| APICv and posted interrupts (e.g. Alder Lake) | Virtual-APIC page, APIC-access page, EOI-exit bitmap, posted-interrupt descriptor: virtual IPIs and timer/MSI interrupts without exits |
| MSR and I/O bitmaps | Pass through `FS_BASE`, `GS_BASE`, `KERNEL_GS_BASE`, `SYSCALL` MSRs and `TSC` (with `TSC_OFFSET`); trap the rest and PIO |

- **World switch (`vmx_asm.rs`):** save host callee-saved registers, load guest GPRs, `VMLAUNCH` (first entry
  after `VMCLEAR`) or `VMRESUME`; on exit (`HOST_RIP` is the exit stub) save guest GPRs and restore the host.

### 7.3 AMD-V / SVM (`arch/x86_64/src/vmm/svm/`)

- **Per CPU:** `EFER.SVME`, and `VM_HSAVE_PA` set to a 4 KiB host-save page.
- **Per vCPU:** 4 KiB VMCB, guest GPRs, `MSRPM` (8 KiB), `IOPM` (12 KiB).
- **Acceleration:**

| Feature | Use |
|---|---|
| ASID | Per-CPU generation counter (`asid_gen`, as FreeBSD's `svm.c`); flush only on wraparound (`TLB_CONTROL_FLUSH_ALL_ASIDS`) |
| NPT | `N_CR3` points to the VM's NPT root |
| AVIC / x2AVIC (Zen 4/5) | Virtual APIC backing page, APIC ID tables, doorbell register |
| TSC ratio and offset | `TSC_OFFSET` in the VMCB; `VMLOAD`/`VMSAVE` for `FS`, `GS`, `TR`, `LDTR`, `STAR`, `LSTAR`, `CSTAR`, `SFMASK`, `SYSENTER_*` |

- **World switch (`svm_asm.rs`):** `CLGI`, load GPRs, `VMLOAD`, `VMRUN`, `VMSAVE`, save GPRs, `STGI`.

### 7.4 In-Kernel x86 Devices & Instruction Emulation

In `sys/vmm/src/x86/` (safe Rust, host-testable):

| Device | Role |
|---|---|
| `vlapic` | Per-vCPU local APIC (MMIO `0xFEE0_0000`, x2APIC MSRs `0x800..=0x83F`), IRR/ISR/TMR, TPR/PPR, LVT, ICR (INIT/SIPI/IPI), one-shot/periodic/TSC-deadline timer on host callouts |
| `vioapic` | 24/32-pin I/O APIC at `0xFEC0_0000`, routes GSIs and `VM_IOAPIC_*` to `vlapic` |
| `vatpic` | Dual 8259A (`0x20`/`0xA0`) |
| `vatpit` | 8254 PIT (`0x40..=0x43`) |
| `vhpet` | HPET at `0xFED0_0000` |
| `vpmtmr` | 24-bit ACPI PM timer (3.579545 MHz) |
| `vrtc` | MC146818 (`0x70`/`0x71`) and `VM_RTC_*` |
| `emul` | MMIO/PIO instruction decoder (`MOV`, `MOVZX`, `MOVSX`, `MOVS`, `STOS`, `CMP`, `TEST`, `AND`, `OR`, `ADD`, `SUB`, `BT`, `XCHG`, `CMPXCHG`, `IN`, `OUT`, `INS`, `OUTS`) for in-kernel devices and `VM_EXITCODE_INST_EMUL` / `VM_EXITCODE_INOUT` |

`CPUID` exits hide `VMX`/`SVM`, advertise hypervisor leaf `0x4000_0000` `"bhyve bhyve "` and the topology from
`VM_SET_TOPOLOGY`, and clamp `XCR0` and physical address bits.

---

## 8. `aarch64` Hypervisor Backend (EL2 VHE, vGICv3 & vTimer)

### 8.1 Running AbyssBSD at EL2 with VHE

Today `arch/aarch64/src/entry.rs` detects `CurrentEL == EL2`, installs `abyss_el2_vectors`, drops to EL1 and
records `booted_at_el2()`. The design changes this:

- If `CurrentEL == EL2` and `ID_AA64MMFR1_EL1.VH != 0` (CIX Sky1; QEMU `virt` with `virtualization=on`),
  `_start` and `abyss_ap_start` set `HCR_EL2.E2H` and `TGE`, and the host kernel stays at EL2.
- Under VHE, `*_EL1` accesses alias to `*_EL2`, so VM, trap and syscall code is unchanged at no cost, and guests
  are entered by `ERET` with no `HVC` trampoline or EL2 page table.
- If firmware hands over at EL1 (SC8280XP, or QEMU without `virtualization=on`), boot continues at EL1 and
  `vmm` returns `ENXIO`.

### 8.2 World Switch & Stage-2 Context (`arch/aarch64/src/vmm/`)

- **Per VM (`ArmVm`):** stage-2 root, 8- or 16-bit VMID with generation rollover, `VTCR_EL2`, in-kernel MMIO and
  special-register trap tables (FreeBSD's `mmio_region[]`, `special_reg[]`).
- **Per vCPU (`HypCtx`):** `x0`–`x30`, `sp_el0`, `elr_el2`, `spsr_el2`; EL1 registers through the `_EL12`/`_EL02`
  aliases (`SCTLR`, `TTBR0`, `TTBR1`, `TCR`, `MAIR`, `VBAR`, `ESR`, `FAR`, `ELR`, `SPSR`, `CNTKCTL`,
  `CONTEXTIDR`, `AFSR0/1`, `AMAIR`, `CPACR`), plus `SP_EL1`, `TPIDR_EL1`, `TPIDR_EL0`, `TPIDRRO_EL0`, `PAR_EL1`;
  virtual `VPIDR_EL2`/`VMPIDR_EL2`.
- **World switch (`hyp_asm.rs`):**
  1. Mask IRQs, save host callee-saved registers, point `VBAR_EL2` at the guest exit vectors.
  2. Set `VTTBR_EL2`; set `HCR_EL2` (clear `TGE`; set `VM`, `SWIO`, `FMO`, `IMO`, `AMO`, `RW`, `TWE`, `TWI`,
     `TSC`, `TACR`, `TIDCP`, `TSW`); restore guest `_EL12`, `ICH_*_EL2` and vTimer registers.
  3. Load guest GPRs, `ELR_EL2`, `SPSR_EL2`; `ERET`.
  4. On exit (stage-2 abort, `WFI`/`WFE`, `HVC`/`SMC`, trapped `MRS`/`MSR`, IRQ/FIQ/SError): save GPRs and
     `ESR_EL2`/`FAR_EL2`/`HPFAR_EL2`, set `TGE`, restore host `VBAR_EL2` and context, dispatch in Rust.
- **Exit decoding:**

| Exit | Handling |
|---|---|
| Data abort (`EC 0x24`) with `ISV=1` | Size, sign extension, direction and register (`SRT`) come from `ESR_EL2`, no instruction fetch. To `vgic_v3` or `VM_EXITCODE_INST_EMUL` |
| Trapped `MRS`/`MSR` (`EC 0x18`) | `vmm_special_reg` handlers (`ICC_SGI1R_EL1`, `ICC_ASGI1R_EL1`, debug/PMU) or `VM_EXITCODE_REG_EMUL` |

### 8.3 In-Kernel vGICv3 & vTimer (`sys/vmm/src/arm64/`)

**vGICv3 (`vgic_v3.rs`):**

- Attached by `VM_ATTACH_VGIC` with guest ranges for distributor and redistributors (in-kernel MMIO).
- Emulates `GICD_*` (control, `TYPER`, `IIDR`, enable, pending, active, priority, config, router) and per-vCPU
  `GICR_*` (`RD_base`, `SGI_base`, `WAKER`, `TYPER`).
- Interrupts: SGIs 0–15 (trapped `ICC_SGI1R_EL1`), PPIs 16–31 (virtual timer is 27), SPIs 32–1019
  (`VM_ASSERT_IRQ`/`VM_DEASSERT_IRQ`), MSIs (`VM_RAISE_MSI`, to SPIs or virtual ITS LPIs).
- On entry, pending interrupts go to `ICH_LR0_EL2`–`ICH_LR15_EL2` with `ICH_VMCR_EL2`/`ICH_AP*R_EL2`;
  `ICH_HCR_EL2` maintenance interrupts handle overflow.

**Virtual timer (`vtimer.rs`):** guests use `CNTV_*` in hardware with a per-VM `CNTVOFF_EL2`, so no exits while
running. When a vCPU sleeps in `WFI`, a host timer (`kernel/src/timers.rs`) is armed from `CNTV_CTL_EL02` and
`CNTV_CVAL_EL02` to inject the PPI and wake it.

### 8.4 PSCI & SMCCC

PSCI v0.2/v1.0 calls by `HVC`/`SMC` (`EC 0x16`/`0x17`) are handled in the kernel, or forwarded as
`VM_EXITCODE_HVC` where userspace must coordinate.

| Call | Effect |
|---|---|
| `PSCI_VERSION`, `PSCI_FEATURES`, `PSCI_AFFINITY_INFO` | Queries |
| `PSCI_CPU_ON` | Sets the target's `PC` and `x0` context ID, marks it active |
| `PSCI_CPU_OFF` | Stops the vCPU |
| `PSCI_SYSTEM_OFF`, `PSCI_SYSTEM_RESET` | `VM_SUSPEND_POWEROFF`, `VM_SUSPEND_RESET` |

---

## 9. Userspace VMM Integration (`bhyve(8)` & Host Subsystems)

| `bhyve(8)` part | Kernel dependency | State |
|---|---|---|
| `mevent` loop | `kqueue` (`READ`, `WRITE`, `TIMER`, `SIGNAL`, `USER` filters) | Exists (`sys/event`, `kernel/src/event.rs`) |
| vCPU threads and pinning | `thr_*`, `cpuset_setaffinity` | Exists (`kernel/src/uthread.rs`, `cpuset.rs`) |
| `virtio-net`, `e82545` | `tap`, `if_bridge` | Exists (`sys/net/src/{tuntap,bridge}.rs`) |
| `virtio-blk`, `nvme`, `ahci` | `preadv`/`pwritev`, `fsync`, `DIOCGMEDIASIZE`, raw disks and UFS files | Exists (`sys/vfs`, `kernel/src/geom_kern.rs`) |
| Serial console | PTYs, `nmdm(4)` | PTYs exist; `nmdm` is a small new char device |
| `fbuf` (VNC), `xhci,tablet` | Userspace over `VM_FRAMEBUFFER` and TCP | Needs devmem `mmap` |
| UEFI bootrom (`BHYVE_UEFI.fd`) | Read-only `VM_BOOTROM` at the top of 4 GiB (x86) or `0x0` (arm64) | `VmMem` (§6.1) |
| Capsicum sandbox | `cap_enter`, `cap_rights_limit`, `cap_ioctls_limit` | Exists (`kernel/src/capsicum.rs`) |

---

## 10. PCI Passthrough (`ppt`) & IOMMU Integration

Passthrough uses `sys/iommu` with `drivers/iommu/smmu`. Intel VT-d and AMD-Vi drivers are not built
([IOMMU](../drivers/iommu.md)).

- **Reservation.** A stub driver (`kernel/src/vmm/ppt.rs`) claims the devices in the `pptdevs` loader tunable
  (e.g. `"1/0/0 2/0/0"`) before normal drivers attach.
- **Ioctls** (gated by `IoctlPrecond::PPT`): `VM_BIND_PPTDEV`, `VM_UNBIND_PPTDEV`, `VM_MAP_PPTDEV_MMIO`,
  `VM_UNMAP_PPTDEV_MMIO`, `VM_SETUP_PPTDEV_MSI`, `VM_SETUP_PPTDEV_MSIX`, `VM_DISABLE_PPTDEV_MSI`,
  `VM_DISABLE_PPTDEV_MSIX`, `VM_PPTDEV_RESET`.
- **Domain per VM.** The first bound device creates a `sys/iommu::Domain` mapping every `VM_SYSMEM` segment with
  `VM_MEMMAP_F_IOMMU`; the pages are wired so DMA targets never move. The device's requester ID
  (`sys/pci/src/requester.rs`), and any others in its isolation group, join the domain.
- **Teardown order:** function-level reset, tear down host interrupts, detach from the domain, then release guest
  RAM.
- **BARs** are mapped into the guest's second-stage tables as uncached/device memory, so accesses do not exit.
  A BAR holding the MSI-X table is split around that page (as `sys/amd64/vmm/io/ppt.c`), so table writes trap and
  routing is set by `VM_SETUP_PPTDEV_MSIX`.
- **Interrupts.** Host MSI/MSI-X handlers inject the virtual MSI into `vlapic` or `vgic_v3` from interrupt
  context. Posted interrupts (VT-d with APICv, GICv4) can be added without an ABI change.

---

## 11. Verification, Testing & Performance

| Layer | Method |
|---|---|
| ABI layout | `cargo xtask abi-check`: sizes, offsets and command numbers against FreeBSD 15.1 `sys/{dev,amd64,arm64}/vmm`, both ISAs |
| Core and devices | Host tests in `lib/cpu/pt` (walks, superpage split/merge), `lib/vmm-abi`, `sys/vmm` (states, rendezvous order, virtual devices, decoder fuzzing) |
| `#[ktest]` | VM create/destroy, segments and `mmap`, minimal guests (x86 real and long mode, arm64 EL1) making MMIO/PIO/HVC exits |
| QEMU | `aarch64` `virt,virtualization=on` and `x86_64` with nested VMX/SVM: an AbyssBSD host boots a guest with `bhyve(8)` |
| Hardware | FreeBSD 15.1 and Linux UEFI guests on AMD SVM (X870E), Intel VMX (Z690) and Arm VHE (Orange Pi 6 Plus) |
| Performance | VM-exit latency (`CPUID`, `HVC`, MMIO), guest `iperf3` on virtio-net over `tap`/`bridge`, guest `fio` on virtio-blk, within 2% of FreeBSD 15.1 on the same machine ([performance](../dev/performance.md)) |

---

## 12. Phasing & Open Questions

### 12.1 Rollout

| Stage | Work | Exit criterion |
|---|---|---|
| V1 | `lib/vmm-abi` and `abi-check`, second-stage tables, `sys/vmm` core, the cdevs | Host tests pass; `#[ktest]` creates a VM, maps segments, checks state changes |
| V2 | VMX and SVM, x86 virtual devices, instruction emulator | Stock `bhyve(8)` boots a multi-vCPU UEFI FreeBSD guest (serial, virtio-blk, virtio-net over `tap`) on both |
| V3 | VHE boot, `HypCtx` switch, `vgic_v3`, `vtimer`, PSCI | Stock `bhyve(8)` boots a multi-vCPU UEFI FreeBSD/Linux guest on QEMU `virt` EL2 and Orange Pi 6 Plus |
| V4 | `ppt` (SMMUv3, VT-d, AMD-Vi), APICv/AVIC posted interrupts, `nmdm`, performance audit | Passthrough NVMe or NIC works in a guest; exit and virtio I/O within 2% |

### 12.2 Open questions

1. Should the VHE boot change land before V3? It helps the host without `vmm`, matches FreeBSD's arm64 boot and
   simplifies `FEAT_HCX` / `SCTLR_EL2` handling.
2. Should V4 ship arm64 passthrough on SMMUv3 first, adding x86 when VT-d and AMD-Vi exist?
3. Add `nmdm(4)` in V2? `vm-bhyve` and many scripts expect `/dev/nmdm*`.
4. Is `vmm` on by default after V2/V3, or opt-in (compare [linuxulator.md](linuxulator.md) §13.2)?
5. RISC-V H-extension (V5, later): FreeBSD has `sys/riscv/vmm/` (`vs*` CSRs, `hgatp`, AIA IMSIC guest files).
   Keep `VmmArch` and `lib/vmm-abi` split by architecture from V1 so RV64 fits.
