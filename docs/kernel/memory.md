# Memory

Status: partly built

The kernel heap and its zones, the page allocator, reclaim, swap, out-of-memory handling and
reservations. The address-space model is summarized in
[architecture.md §5.2](../overview/architecture.md#52-memory). Behavior reference: `sys/vm`.

## 1. Allocators

### 1.1 Physical pages

A buddy allocator over two domains:

| Domain | Contents |
|---|---|
| User zone | Most of RAM: object pages and single pages come from here first |
| Kernel zone | An eighth of RAM (at least 32 MiB): the kernel's blocks of pages in a row come from here first |

The zones are a **preference**, as FreeBSD's free pools (`vm_phys`) are: whoever finds their own used
up takes from the other, and one count of free pages, with one set of thresholds, covers both. While
the user zone has pages, a kernel-zone page taken as a single returns to its block, not to a CPU's
cache, so blocks stay whole as long as may be. Reservations (superpages) come from the user zone alone:
they are a gain, not a need.

**A device's block to keep** (`DmaTag::coherent`, `DmaPool`) needs pages in a row and cannot be mapped
from single ones. With none free, memory is reclaimed and it is tried again, three times at most, each
time freeing four times as many of the oldest clean pages, up to an eighth of memory. A transfer's
bounce pages are not reclaimed for: whoever starts it may be what the page daemon waits for.

`vm.phys_free` shows the free blocks of each zone by size; `vm.block_failures` counts requests that
found no block with memory to spare, by who asked and the size.

### 1.2 The heap

One heap backs `alloc::GlobalAlloc`: size classes up to 4096 bytes with per-CPU magazines and a
depot, critical sections instead of interrupt masking (interrupt code bypasses the caches).

- **Large blocks.** A request over 8 KiB is single pages mapped one after another in kernel virtual
  memory (FreeBSD's `kmem_malloc`), in `kernel/src/mm/kmem.rs`. So are slabs of several pages and
  requests of 4 to 8 KiB when there is no contiguous block.
- **A free of a mapped block only links it** and wakes the `kmem` thread, which unmaps and shoots down:
  frees arrive with interrupts off or locks held.
- **So a heap object may lie outside the direct map**, and past 512 bytes may cross into a page
  elsewhere. Translate its address page by page (`vm::dma::heap_range`); devices get one range per
  page through the mapped alias (`vm::dma::set_mapped_alias`).
- **Code under the kernel map's lock must not allocate** (`unmap_and_free`, `free_module` note their
  frames on the stack).
- Allocation is fallible ([engineering.md §3.6](../dev/engineering.md#36-allocation-is-fallible)).
  Panic and NMI dumps print both domains and the heap's statistics (mapped pages, large blocks by
  order).

### 1.3 Zones

A **zone** is a heap class for one exact layout (FreeBSD's `uma` zones: `Files`, `pipe`, `KNOTE`), so
that a hot type's objects lie together whatever else of their size comes and goes. Without them,
churn from the file systems scattered files and pipes and made `poll`, `select` and `kevent` over
many descriptors slower until reboot.

- A zone names a size (rounded to 16 bytes) and alignment. An allocation whose `Layout` matches is
  served from it; `dealloc` makes the same choice. A zone has its own slabs, depot and magazines.
- **Declared at build time** in a table in `kernel/src/mm/heap.rs`, under FreeBSD's names, with
  layouts computed from the types. No registration at run time: an object allocated before its zone
  existed would be freed into it.
- **No call site changes.** `Arc::new(File{..})` lands in `Files` by its layout, computed as
  `[usize; 2]` followed by the value (the standard library's `ArcInner`, not guaranteed). A kernel
  test allocates one of each zone's type and fails if it did not come from the zone.
- Two declared types with the same size and alignment share a zone; this is checked at build time. A
  type that must be alone takes its own alignment.
- Add a zone only when many objects are alive at once and walked together, FreeBSD has a zone for it,
  and a measurement shows the gain.
- An object always reached through another belongs inside it: a pipe's `Notify` is in the pipe, as
  FreeBSD's `pipe_sel` is in `struct pipe`.
- `vmstat -z` lists zones (`vm.zone_stats`).
- Not taken from `uma`: constructors and destructors, type-stable memory, per-zone limits, per-domain
  kegs and coloring. Zones do not order a class's free objects, so a zone whose own objects churn
  still scatters.
- There is no `Zone<T>` or `ZBox<T>`: stable Rust has no allocator API and no `CoerceUnsized`, so
  such types could not be `Arc`, `Weak` or `dyn`.

## 2. Instruction cache

On arm64 a page is synced (clean to the point of unification unless `CTR_EL0.IDC`, then invalidate
unless `CTR_EL0.DIC`) before it is mapped executable. A fault syncs its page and prefaulted
neighbors as one batch; past 32 KiB it invalidates the whole instruction cache once (`IC IALLUIS`),
as FreeBSD does.

Every `exec` maps the same text pages again, so a bit per page of a **vnode object** records that the
instruction cache holds nothing older than the page (FreeBSD's `PGA_ICACHE_SYNCED`, kept per object
because there are no `pv` lists):

- **Set** after syncing for an executable mapping, with the object locked, if the page is not dirty
  and the object has no writable shared mapping (`writemappings == 0`).
- **Skip** the sync only if the bit is set and `writemappings == 0`.
- **Clear** wherever the contents can change: writers' page lookups (`page_for_write`,
  `page_for_overwrite`, `page_filled`'s held page), when a page is marked dirty, truncation,
  `deallocate` and tail zeroing, and for every page when `writemappings` goes from 0 to 1. A page that
  leaves takes its bit; a refilled page has none.
- Anonymous memory (including tmpfs files) and copy-on-write copies have no bit and are always synced.
- Stricter than FreeBSD: a `write(2)` to a text page that stays mapped makes the next executable
  mapping sync again. `ptrace` writes go to a private copy and sync it themselves.

Tests: `vm`'s `icache_synced_bit_follows_the_contents`, `tests/user/icache.c`.

## 3. Free pages and reclaim

In `sys/vm/src/pageout.rs` and `kernel/src/mm/pageout.rs`.

### 3.1 Thresholds and classes

FreeBSD's thresholds (`v_free_reserved`, `v_free_min`, `v_free_severe`, `v_free_target`, and the
wakeup mark), each raised by the **write-out margin**: a sixteenth of memory, 16 MiB at most. FreeBSD
writes from buffers set aside at boot; our file systems allocate as they write, and with no margin they
could not clean the pages that fill memory.

| Class | Stops at |
|---|---|
| `Normal`: object pages (page cache, anonymous), and refilling a CPU's page cache | `v_free_reserved` |
| `Waiting`: the heap, at first | `v_free_reserved` less the margin |
| `System`: the kernel where it cannot wait, or has in vain (heap, page tables, stacks, DMA) | `v_pageout_free_min` |
| `Pageout`: the page daemon | `v_interrupt_free_min` |
| `Interrupt`: interrupt handlers | nothing |

So however much the page cache grows, the kernel keeps the pages it needs to give it back, and the
daemon, which allocates, keeps some of its own. Free counts are the buddy allocator's, without CPU
caches.

### 3.2 The page daemon and laundry

- Woken when an object-page allocation leaves fewer than the wakeup mark, else every 100 ms. It frees
  clean file pages, oldest objects first, until `v_free_target`. While short it trims heap caches
  every 10 s and drains them below `v_free_severe`. `v_pdwakeups`, `v_pdpages`, `v_dfree`,
  `v_pdshortfalls` count its work.
- The daemon starts a file's writes (**launder**) but never waits for one. Dirty pages whose pager
  starts none (ZFS) or that a writable shared mapping maps go to the laundry thread, which removes
  write access, writes, and frees.
- There are **no active/inactive/laundry queue lists**: an object's pages are the queue, with a cursor
  per object and the global object list.
- **Mapped pages** take two looks: pages whose referenced bits were cleared on an earlier pass and
  have not been used since are taken; others are aged now. amd64 has referenced bits
  (`TRACKS_REFERENCES`); arm64 does not (the access flag has no hardware update enabled), so the
  second look takes its aged pages as unused. A page is taken out of its object before its mappings
  are removed, so a fault cannot remap it.
- Never taken: written pages (until laundered), pages of an object a transfer is using, pages a
  writable shared mapping maps.
- There is no `pv` list. `vm::object::take_mapped_clean` and the swap path take pages from objects
  held by entries or shadows, and `AddressSpace::revoke_all` finds mappings by walking every space's
  entries down their object chains (a weak list of all spaces), then clears and flushes before the
  frames are freed.

### 3.3 Waiting for memory

- A heap allocation that finds no block drains the heap's depots, then reclaims clean pages in rounds
  (at least 256 pages or four times the block), returning this CPU's page cache to the buddy
  allocator so pages can merge. Reclaim never takes a lock it would wait for, so it is safe anywhere;
  interrupt handlers never reclaim. A heap allocation that may sleep then waits for the daemon (except
  the daemon itself), and only then takes the pages below `Waiting`'s mark. One of 64 KiB or less that
  finds nothing even there pauses and goes round again until memory comes, as `malloc(M_WAITOK)` does:
  the daemon waits for no lock its caller could hold, and kills a process every ten seconds while
  nothing else frees memory. After half a minute it reclaims for itself once a round only, and the
  console reports the wait (`vm: a kernel allocation of ... has waited ... for memory`), at most every
  half minute. A larger one fails. One that may not sleep (`sched::no_wait`, or preemption or
  interrupts off) takes the kept pages at once and does not wait.
- A large block keeps the pages it has while it waits for the rest (`kmem_back_domain`). One that gives
  up leaves its pages to the `kmem` thread, which unmaps them on every CPU.
- A fault or program loader that finds no page waits, holding no lock, and fails only after several
  passes free nothing. A pass that starts write-back counts as progress; a wait with no progress
  pauses 50 ms.
- A writer short of memory frees the clean pages behind it (`drop_clean_behind`), then waits for the
  daemon; below `v_free_min` it holds back, so `exec` still finds pages.
- A writer finding more than a tenth of memory dirty writes its own file back
  ([vfs.md](../storage/vfs.md)); the syncer writes the rest.
- A write nobody waits for holds only the pages it writes, and a waiting writer holds only those it
  still needs, so the daemon can take the rest of a busy file. Clean pages refused as busy count as on
  their way. This is coarser than FreeBSD: an active reader or writer holds its whole file.

### 3.4 Used and written pages

A leaf has two marks, referenced and written (`pt::Marks`), which `mincore` reports for this process's
mappings. The page daemon looks at the first only; whether a file's page is dirty is kept by its object.

- A page is mapped for a write, for a read, or ahead of its use (`pt::Used`). Only the first counts as
  written, and on amd64 the last is not referenced, as on FreeBSD.
- On amd64 the CPU sets both (`Format::MARKS`). On arm64 and riscv64 the first write to a page that was
  mapped writable to be read faults, and `AddressSpace::fault` marks it (`PageTable::mark_written`)
  without looking at the map. arm64 keeps such a leaf read-only with the DBM bit set.
- A 2 MiB leaf has one pair of marks: referenced if all its pages were, written if any was.
- `mlock` and `mlockall` map each page for all that its mapping allows, so it is there and counts as
  written where it may be (`AddressSpace::wire`).

Tests: `pt`'s `marks_every_format`, `tests/user/mincore.c`.

### 3.5 Runs of 64 KiB on arm64

Between 4 KiB and 2 MiB, arm64 maps user memory in runs: 16 leaves of the last level with the contiguous
bit, for which the CPU may keep one translation (FreeBSD's `L3C`; `Format::RUNS`, `PageSize::Size64K`).
Reservations put the frames in a row, so memory touched in order comes to be mapped so without 2 MiB of it.
On arm64 a mapping that holds one whole run is enough for a reservation (`PageOps::least_run`); elsewhere it
must hold the whole 2 MiB. Its pages beside the runs come from the same block. The frames it has no page for go back when memory is short.

- **The rule:** the leaves of a run differ in nothing but their frames, which follow each other from one
  aligned to 64 KiB. No code changes one of them alone: `pt` takes the run apart first
  (`demote_run`), or changes all 16.
- A run is made or taken apart through 16 invalid entries, flushed on every CPU before the new ones are
  in, all under the tables' lock with interrupts masked. An access that comes between faults and is
  tried again.
- Pages become a run when a fault or a first write completes one (`promote_run`), or at once when all 16
  are mapped together where nothing was (`set_run_for`). A 2 MiB leaf comes apart into runs.
- A run that is writable was written, all of it: memory that was only read stays in single leaves until then,
  so `mincore` still tells its pages apart. FreeBSD makes such a run read-only instead.
- A page replaced in a run (a write after `fork`) goes in as the run comes apart, under the one flush. A fault looks
  for a run to make only where page and frame are at the same place in 64 KiB.
- Flushes of more than a page use the CPUs' range instructions (`FEAT_TLBIRANGE`) where all have them.
- Counters: `vm.pmap.l3c`. `getpagesizes(3)` lists 64 KiB, and `mincore` gives it as size 1.

Tests: `pt`'s `runs` module, `user_memory_is_mapped_in_runs`. QEMU does not cache a run as one translation, so
only hardware shows a mistake in the flushes.

## 4. Swap

### 4.1 Devices

`swapon(2)` takes a disk or `freebsd-swap` partition, claimed against mounting, with a slot bitmap per
device (`kernel/src/swap.rs`). `swapoff` marks it closing, reads back every page with a slot there,
and removes it (`ENOMEM` if they cannot all be read, `EBUSY` if a write is in flight). `vm.swap_info`,
`vm.swap_total`, `vm.nswapdev` and `swapinfo(8)` are real. The same partition may also be the dump
device ([dumps.md §7](dumps.md#7-keeping-a-raw-write-safe)).

### 4.2 What is swapped

Anonymous memory that processes map and their shadows hold, tmpfs files, POSIX shared memory and
System V segments. The kernel's own anonymous objects and graphics buffers are not: the kernel reaches
them by pointer or hands them to devices. `md(4)` swap disks stay in kernel memory.

### 4.3 Page out and in

- Out: the two-look aging, then mark, unmap everywhere, write to slots in runs of up to 32 pages (one
  page at a time when free memory is under `v_free_min`), free.
- In: a fault on a swapped page reads neighbors whose slots follow in one transfer: 16 aligned pages
  for a random fault, 7 ahead growing to 255 for sequential ones (window per object).
- A page read back keeps its slot until written: it is mapped read-only, the first write gives the
  slot back, and unwritten it leaves memory again without a write. Held slots are released when swap is
  full and at `swapoff`.
- Lookups that find a page swapped or on its way are a fill. **A swapped copy in a shadow hides the
  page below it** (`resident_page` and `code_page` must stop there, else a process sees the file's
  original page over its relocated data).
- `v_swapin`, `v_swappgsin`, `v_swapout`, `v_swappgsout` count.

## 5. Out of memory

- A pass that frees less than an eighth of what it needs, with no free swap slot and free pages under
  `v_free_severe`, twice running (`OOM_PASSES`), kills the largest process: resident plus swapped
  plus pages its files hold. Init and `procctl(PROC_SPROTECT)`-protected processes are passed over.
  It gets `SIGKILL` and FreeBSD's console message.
- One at a time: the next is not killed while the last one's memory is still coming back.
- A process waiting in a fault ends its wait when killed.

## 6. Reservations and per-user limits

- **Swap reservation** (`vm.overcommit`, `vm.swap_reserved`, `RLIMIT_SWAP`): private memory is paid
  for by the mapping thread's real user (root, for what the kernel maps itself, as for init) when it
  is mapped writable or made so by `mprotect`, and when a stack grows; shared file mappings never; a
  POSIX shared object by its size; a System V segment from `shmget` to `IPC_RMID` and last detach. A
  refused `mmap` is `EINVAL`, a refused `fork` `ENOMEM`. FreeBSD 15 keeps `ui_vmsize` in pages and
  compares it with the limit's raw value, so the limit is in pages here too.
- Where the payment is kept follows FreeBSD: with the entry while its memory has no object
  (`entry->cred`), and with the object from then on, for the object's whole size (`object->cred`).
  The objects that hold the pages here are not made, split and folded exactly when FreeBSD's are,
  so `sys/vm/src/map/charge.rs` keeps a model of FreeBSD's object beside each entry (`Anon`: size,
  payer, holders, shadows), which is all that `vm.swap_reserved` depends on:
  - The object takes over the entry's payment at the first touch, when the entry is clipped
    (`munmap`, `mprotect` or `minherit` of a part), and when a write copies it.
  - Unmapping gives back an entry's own payment. An object gives back what is unmapped from its end
    while one mapping is all it has, and the rest when its last holder goes: a hole punched in a
    mapping gives nothing back, and shared memory is paid for until its last mapper is gone.
  - Anonymous memory mapped right after other anonymous memory joins that one's object, which pays
    for it if it is paid for at all, even read-only (`vm_object_coalesce`); with equal rights, and no
    page that a `fork` has shared, the two are one entry.
  - Memory made writable in part has been clipped, so its whole object is paid for.
  - `fork` pays for the child's copy of what the parent paid for. Where an object the parent has
    written becomes copy-on-write, the parent pays once more for the copy it may have to make, and
    gets that back when it next writes there with no child left; with a child left, its copy keeps
    it, and takes in the old object once the child is gone. A piece of a clipped mapping gets its
    part of the object as one of its own, paid again (`vm_object_split`). A child's private view of
    a file is paid for when the child first writes there. A `fork` refused for want of swap leaves
    the parent's memory copy-on-write and its second payments in place, as `vmspace_fork` does.
- `kernel/src/uidinfo.rs` keeps `ui_sbsize`, `ui_pipecnt`, `ui_umtxcnt` and `ui_vmsize` per real user.
  Socket buffers charge through `sync::meter::Meter`; socket creation can fail with `ENOBUFS`.

## 7. Open

- Some I/O paths still allocate data-sized heap buffers (for example `Disk::start_read_parts`,
  `Disk::write_parts`); they could use lent pages, as FreeBSD does I/O on pages.
- Callers still keep bounded retry counts for memory waits; FreeBSD sleeps with no give-up and leaves
  the exit to the out-of-memory kill. Writers should sleep on the dirty count, woken by write
  completion (`bwillwrite`).
- `mlock` of a file mapping is not honoured by the daemon; a page wired after aging is not held.
- arm64 has no referenced bits (above).
- `SHM_LARGEPAGE`; swap-backed `md(4)`.
- The unit test `anonymous_pages_swap_out_and_come_back` fails about one run in five (parallel tests
  share the global swap registries).
