# FreeBSD's formats at the kernel's edge

Status: built

FreeBSD's record formats (`kinfo_proc`, the `sysctl` encodings) are functions over the kernel's state: made when
someone asks, by code nothing else in the kernel depends on.

Behavior reference: FreeBSD's `sys/kern/kern_proc.c` (`fill_kinfo_*`, `pgrp_calc_jobc`).

## 1. Where each is made

| Part | Where |
|---|---|
| Process, file, memory and stack records | `kernel/src/kinfo/`, filled from a `&Process` when asked |
| Network `sysctl` tree | `kernel/src/net/sysctl.rs`, over state in `sys/net` and `sys/inet`. Connection lists are made in `sys/inet/src/export.rs`, from a copy taken under the table's lock |
| Other `sysctl` nodes | Each beside the state it shows, as `SYSCTL_PROC` is in FreeBSD |
| Record layouts | `lib/base/abi`, checked against FreeBSD's headers by `abi-check` |

`Process` holds nothing that exists only to be printed, but for the program's name (`image`), which `ps` and core dumps
show.

## 2. What is state, and not a report

| What | Where |
|---|---|
| What threads and processes have used (`p_ru`, `p_cru`), which `wait6` and `getrusage` read as `kinfo` does | `kernel/src/usage.rs`; the sums and the conversion to `rusage` are rules, in `sys/process/src/usage.rs` |
| Which file or shared memory object a memory object belongs to | `kernel/src/mm/owner.rs`, noted when a file is first mapped |
| How many members of a group have a parent in another group of the session (`ki_jobc`, `pgrp_calc_jobc`) | `Family::job_count` in `sys/process` |

`ki_swrss` is always zero, as on FreeBSD 15.2, where nothing sets `vm_swrss`. [Deviations](../overview/deviations.md) lists
`ki_cow`; the kernel addresses are left out on purpose.

## 3. Records as bytes

A record may be copied to a program only if it has no hidden padding, which would carry kernel memory out, and may be filled
from one only if any bytes are a value of it. `Plain` (`lib/base/plain`) is that promise. A record type gets it by being
declared in `plain::plain!`, and the compiler then checks that each field's type is `Plain` too and that the fields' sizes add
up to the struct's. So what padding C leaves is a field with a name, and forgetting one does not build. No crate that declares
or copies a record writes the `unsafe impl` itself.

## 4. No crate for the fillers

They read some 20 modules of `kernel/`, so a crate would need a trait for each, and what can go wrong in them is a wrong
field, which a run beside FreeBSD finds and a unit test does not. The same holds for the `sysctl` registrations.
