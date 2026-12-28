#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Names the thread each busy CPU of a running amd64 AbyssBSD runs, kernel threads included, and the
return addresses on its stack, from /dev/mem (RAM only, read only). Nothing stops or restarts.

    live_threads.py KERNEL PEEK -- SSH-COMMAND...

KERNEL is the running kernel's own file, with symbols (compare the SHA-256 with `/boot`'s). PEEK is the
path on the machine of live_peek.c, built with `cc -static` on the build server. Needs gdb and nm here.
"""
import bisect, struct, subprocess, sys

LINK, ADDR = 0xFFFFFFFF80000000, 0x000FFFFFFFFFF000
kernel, peek, ssh = sys.argv[1], sys.argv[2], sys.argv[4:]
io = subprocess.Popen(ssh + [peek], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)


def ask(line):
    io.stdin.write(line + "\n")
    io.stdin.flush()
    return io.stdout.readline().strip()


def phys(pa, n):
    r = ask("p %x %x" % (pa, n))
    return None if r in ("fault", "bad", "") else bytes.fromhex(r)


def u64(b, o):
    return struct.unpack_from("<Q", b, o)[0]


names, text = {}, []
for line in subprocess.run(["nm", "-C", kernel], capture_output=True, text=True).stdout.splitlines():
    f = line.split(None, 2)
    if len(f) == 3:
        names[f[2]] = int(f[0], 16)
        if f[1] in "tT":
            text.append((int(f[0], 16), f[2]))
text.sort()
starts = [a for a, _ in text]
# Field offsets, from the debug information.
script = "import gdb\n" + "".join(
    "for f in gdb.lookup_type('%s').fields(): print('OFF %s.%%s %%d' %% (f.name, f.bitpos//8))\n" % (t, t)
    for t in ("sched::PerCpu", "sched::thread::Thread", "sched::Stack")
)
out = subprocess.run(["gdb", "-batch", "-ex", "python exec(%r)" % script, kernel], capture_output=True, text=True)
off = {l.split()[1]: int(l.split()[2]) for l in out.stdout.splitlines() if l.startswith("OFF ")}
cpu, thr = "sched::PerCpu.", "sched::thread::Thread."

with open(kernel, "rb") as f:
    head = f.read(4096 + 40)[4096:]
at = ask("s " + head.hex()).split()
if len(at) != 1:
    sys.exit("the kernel is at %s: is this its file?" % (at or "no address"))
base = int(at[0], 16)
table = phys(names["kernel::mm::KERNEL_MAP"] - LINK + base, 64)
root = next(
    v for v in (u64(table, i) for i in range(0, 64, 8))
    if v and not v & 0xFFF and v < 1 << 40 and (phys(v + 511 * 8, 8) or b"\0")[0] & 1
)


def to_phys(va):
    t = root
    for shift in (39, 30, 21, 12):
        b = phys(t + (va >> shift & 511) * 8, 8)
        if b is None or not b[0] & 1:
            return None
        e = u64(b, 0)
        if shift == 12 or e & 0x80:
            low = (1 << shift) - 1
            return e & ADDR & ~low | va & low
        t = e & ADDR


def virt(va, n):
    got = b""
    while n:
        k, pa = min(n, 4096 - (va & 4095)), to_phys(va)
        b = None if pa is None else phys(pa, k)
        if b is None:
            return None
        got, va, n = got + b, va + k, n - k
    return got


slide = next(s for s in range(0, 1 << 30, 2 << 20) if to_phys(LINK + s) == base)
end = names.get("__text_end", starts[-1] + 4096)


def symbol(a):
    a -= slide
    if not LINK <= a < end:
        return None
    i = bisect.bisect_right(starts, a) - 1
    return "%s+%#x" % (text[i][1], a - starts[i])


print("kernel at %#x, slide %#x" % (base, slide))
blocks = phys(names["sched::CPUS"] - LINK + base, 256 * 8)
for n in range(256):
    block = u64(blocks, n * 8)
    if not block:
        continue
    b = virt(block, 1728)
    if b is None or u64(b, off[cpu + "current"]) == u64(b, off[cpu + "idle"]):
        continue
    t = virt(u64(b, off[cpu + "current"]), off[thr + "kstack_top"] + 8)
    if t is None:
        continue
    name = t[off[thr + "name"]:][:24].split(b"\0")[0].decode(errors="replace")
    print("cpu %d: tid %d %s" % (n, u64(t, off[thr + "tid"]), name))
    # The stack's bounds are among the words of `stack`; older frames' leftovers show too.
    words = [u64(t, off[thr + "stack"] + i) for i in range(0, 40, 8)]
    top = max((w for w in words if w >> 47 == 0x1FFFF and not w & 0xFFF), default=0)
    page = virt(top - 4096, 4096) if top else None
    for i in range(0, 4096 if page else 0, 8):
        s = symbol(u64(page, i))
        if s:
            print("    %s" % s[:160])
