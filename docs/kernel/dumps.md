# Kernel text dumps

Status: built

After a panic the kernel writes FreeBSD's textdump (a few text files in a tar archive, not a memory
image) to a disk partition, and FreeBSD's unmodified `savecore(8)` collects it at a later boot.

## 1. Scope

Textdump only, one dump device, no memory image. A disk is used because on the Orange Pi 6 Plus the
log ring in RAM reads as zeros after a reset (the ring stays, for QEMU and other machines), firmware
variables hold little, and calling firmware from a broken kernel is unsafe. On the Orange Pi the dump
partition is 1 GiB, type `freebsd-swap`, GPT label `abyssdump`, on AbyssBSD's Samsung disk.

## 2. Code

| Part | Where |
|---|---|
| Format (headers, ustar, reverse layout, write order) | `lib/base/textdump` |
| `DumpTarget`, the window and its checks | `sys/storage/src/dump.rs` |
| NVMe dump queue | `drivers/block/nvme` |
| Panic path | `kernel/src/panic.rs` |

## 3. What userland sees

| Interface | Behavior |
|---|---|
| `DIOCSKERNELDUMP` | Sets or removes the dump device (`PRIV_SETDUMPER`), one at a time. Encryption or compression is refused as on a kernel without them (`EOPNOTSUPP`, `EINVAL`; `dumpon` retries). `/dev/netdump` does not exist. Sector size must be 512 |
| `DIOCGKERNELDUMP`, `kern.shutdown.dumpdevname` | What `dumpon -l` reads |
| `debug.minidump` = 1 | `dumpon` refuses a device smaller than RAM unless it is 1 |
| `/dev/dumpdev` | The link `rc.d/dumpon` makes and `rc.d/savecore` follows |

`rc.conf` sets `dumpdev="/dev/gpt/abyssdump"`, or `AUTO` takes the first swap line of `fstab`.

## 4. On disk

FreeBSD's layout (`sys/ddb/db_textdump.c`, `sys/sys/kerneldump.h`):

- 512-byte blocks aligned to the **end** of the partition. From the top down: the last header, the
  ustar stream with blocks in reverse order, the first header. `savecore` reads the last sector and
  walks backwards.
- `struct kerneldumpheader`, magic `FreeBSD Text Dump`, version 4, with parity.
- Files `msgbuf.txt` (this boot's messages with the panic report and backtrace), `panic.txt`,
  `version.txt`.
- Nothing is written in the partition's first 64 KiB.
- Header fields need no lock in a panic: the host name is copied at configure time (and on change), the
  version is fixed, the time comes from the counter, the panic string goes into preallocated memory.

The write order differs from FreeBSD: (1) zero the last sector and flush, so an old dump cannot be
read half overwritten; (2) write the first header and stream, flush; (3) write the last header,
flush. A dump cut short is no dump.

## 5. The write path in a panic

FreeBSD's `ndadump` uses the normal queues because its mutexes succeed once the scheduler stops.
Ours do not: an NVMe I/O queue is a sleeping mutex, submission maps buffers through the IOMMU, and a
stopped CPU may hold any of it mid-update. So the dump uses nothing the running kernel uses.

### 5.1 A queue of its own

- At attach the NVMe driver asks for one queue pair more than I/O needs and reserves it only if
  granted beyond them, so the I/O path is unchanged. With no spare that disk cannot dump (`ENODEV`).
- At `dumpon` time (may sleep) the driver creates the pair (completion interrupts off) and allocates
  everything: rings, a 64 KiB coherent bounce buffer and its PRP list. Coherent memory is IOMMU-mapped
  once, so a panic maps nothing.
- In the panic it copies into the bounce buffer, submits one command and polls its own completion
  queue.

```rust
/// A disk's way to be written in a panic. No method takes `&Sleepable`,
/// so none can take a sleeping lock.
pub trait DumpTarget: Send + Sync {
    fn write(&self, lba: u64, data: &[u8]) -> Result<(), DumpError>;
    fn flush(&self) -> Result<(), DumpError>;   // NVMe Flush
}
```

### 5.2 Rules

| Rule | How it is held |
|---|---|
| No sleeping | By type: no `&Sleepable` below the entry point. This rules out sleeping locks only |
| No allocation (a stopped CPU may hold the heap) | All memory comes at `dumpon`; test kernels' allocator panics if called during a dump |
| No waiting for a lock | `try_lock` only; a held lock skips the dump |
| Every wait ends | A deadline per command and for the whole dump, by the raw platform counter (which on hardware counts from power-on, so the deadline must be taken from it too), with a spin bound if the clock is not up |
| A failure still reboots | A panic, fault or timeout during a dump goes straight to reset |
| Once | A flag set before the first register access |
| Watchdog | Armed before the dump for its whole deadline plus the reboot wait, patted between commands, under `try_lock` |

A failed write reports the operation, the controller's status and the sector.

### 5.3 When it cannot work

Skipped, with a line saying why: no device; controller failed, fatal status, not ready, or all ones;
a reset under way; a needed lock held. A panic **does not reset the controller** to rescue a dump.
A controller reset deletes every queue, so the dump queue is marked gone until recreated. It is best
effort when the panic is in the NVMe driver, IOMMU code or their memory.

### 5.4 Where in the panic

In `panic` and `fatal_trap`: stop other CPUs, print the report, **dump**, then stop as usual. The
message ring is read without `CONSOLE`'s lock through a read-only view in `lib/base/logring`; a CPU
that did not stop may still add lines.

## 6. Panics while shutting down

Device shutdown detaches drivers in dependency order, so **the dump controller and what it depends on
(bridges, IOMMU) go last** (`sys/bus/src/manager.rs`). Its disks are withdrawn then; a panic inside
that last step is not dumped. This order is tested on the dependency graph only.

## 7. Keeping a raw write safe

The path writes around the file systems and GEOM's checks, so:

- **One bounds check**, FreeBSD's `dump_check_bounds`: every write is inside the configured range, past
  its first 64 KiB, in whole sectors. It is the only place a partition offset becomes a disk address.
- **A mounted disk is refused** and a configured one cannot be mounted (`Disk::claim_for_mount`).
  FreeBSD does not check this.
- **Swap may share the device**, in either order, as on FreeBSD (`dumpdev="AUTO"` runs `dumpon` and
  then `swapon` on the same partition).
- **It holds nothing against opens**: `savecore` opens the device for writing to clear the header.
- **A partition that goes or changes takes its dumper with it**, when withdrawn or resized, before the
  new table is published, with a line saying so.
- **A corrupted descriptor** is checked: range, namespace and bus addresses carry a checksum taken at
  configure time and verified before the first command.

## 8. Tests

| Level | What |
|---|---|
| Host | Header, parity, ustar, reverse layout, write order, bounds at every edge |
| `abi-check` | `struct kerneldumpheader`, `struct diocskerneldump_arg` |
| Boot, both architectures, NVMe behind the SMMU | `*-panic-reset` (a panic dumps, the second boot reads it back); `*-dump-lock`, `-panic`, `-timeout`, `-failed`, `-alloc` (each fault ends in a reboot with no dump); `x86_64-dump-savecore` (on a FreeBSD host, real `savecore` extracts it) |
| Multi-user boot | runs FreeBSD's `dumpon` |
| Hardware | QEMU cannot prove a board. On the Orange Pi: panic, then check with stock FreeBSD's `savecore -C` |

## 9. Not built

- Hangs: nothing runs, so nothing is written. A spin-lock timeout panics and is covered; a watchdog
  reset is not.
- Messages of a clean reboot after `syslogd` stops. Designed: a tunable, off by default (an extension),
  that writes the same textdump after file systems are unmounted and before devices detach.
- Memory dumps, compression, encryption, network dumps, more than one device.
- Panics before `rc.d/dumpon` runs.
- Disks other than NVMe; AHCI and virtio-blk can add a `DumpTarget`.
