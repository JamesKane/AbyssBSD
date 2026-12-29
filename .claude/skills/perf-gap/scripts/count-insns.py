#!/usr/bin/env python3
"""Where a benchmark's instructions go, exactly, from a guest under QEMU's TCG.

  count-insns.py record SOCK CONSOLE_LOG TRACE     trace 600 MB once the benchmark has begun, then quit
  count-insns.py count TRACE KERNEL SYMBOL OUT     per function and per call of SYMBOL (one per operation)
  count-insns.py compare OLD NEW                   two OUTs, the largest differences first

SKILL.md (section 4) says how to start the guest."""
import bisect, collections, json, os, pickle, re, socket, subprocess, sys, time


def record(sock, console, out):
    for _ in range(1200):
        try:
            s = socket.socket(socket.AF_UNIX)
            s.connect(sock)
            break
        except OSError:
            time.sleep(0.5)
    else:
        sys.exit("no QMP socket")
    f = s.makefile("rw")

    def ask(name, **arguments):
        f.write(json.dumps({"execute": name, "arguments": arguments}) + "\n")
        f.flush()
        for line in f:
            if '"return"' in line or '"error"' in line:
                return

    def hmp(line):
        ask("human-monitor-command", **{"command-line": line})

    f.readline()
    ask("qmp_capabilities")
    while "kbench begin" not in open(console, errors="replace").read():
        time.sleep(0.3)
    time.sleep(4)
    for line in ("one-insn-per-tb on", "logfile " + out, "log exec,nochain"):
        hmp(line)
    until = time.time() + 200
    while time.time() < until and not (os.path.exists(out) and os.path.getsize(out) > 600e6):
        time.sleep(0.05)
    hmp("log none")
    hmp("quit")


def count(trace, kernel, symbol, out):
    starts, names = [], []
    nm = subprocess.run(["llvm-nm", "-nC", "--defined-only", kernel], capture_output=True, text=True, check=True)
    for line in nm.stdout.splitlines():
        a, kind, name = line.split(" ", 2)
        if kind in "tTwW" and not name.startswith("$") and (not starts or int(a, 16) != starts[-1]):
            starts.append(int(a, 16))
            names.append(name)
    line_of = re.compile(r"^Trace (\d+): \S+ \[[0-9a-f]+/([0-9a-f]{16})/")
    by_cpu = collections.defaultdict(list)
    for line in open(trace):
        m = line_of.match(line)
        if m:
            by_cpu[m.group(1)].append(int(m.group(2), 16))
    pcs = max(by_cpu.values(), key=len)
    # The kernel's random slide, a multiple of 2 MiB: with it, most functions seen running start at a symbol.
    entries, seen = set(starts), {p for p in pcs if p >= 1 << 63}
    slide = max((n << 21 for n in range(1024)), key=lambda by: sum(p - by in entries for p in seen))
    pcs = [p - slide if p >= 1 << 63 else p for p in pcs]
    begin = starts[names.index(symbol)]
    calls_at = [i for i, p in enumerate(pcs) if p == begin]
    if len(calls_at) < 3:
        sys.exit(f"{symbol} ran {len(calls_at)} times: another benchmark, or not this kernel's trace")
    pcs, ops = pcs[calls_at[1]:calls_at[-1]], len(calls_at) - 2
    own, within, calls, edges = (collections.Counter() for _ in range(4))
    where, stack = {}, []
    for p in pcs:
        # -1 is user mode.
        f = -1 if p < 1 << 63 else where.setdefault(p, bisect.bisect_right(starts, p) - 1)
        if f == -1:
            stack = [-1]
        elif not stack or stack[-1] != f:
            if p in entries:
                calls[f] += 1
                if stack:
                    edges[stack[-1], f] += 1
                stack.append(f)
            elif f in stack:
                while stack[-1] != f:
                    stack.pop()
            else:
                stack.append(f)
        own[f] += 1
        for g in set(stack):
            within[g] += 1
    name = lambda i: "USER" if i == -1 else names[i]
    per = lambda c: {name(i): v / ops for i, v in c.items()}
    result = {"total": len(pcs) / ops, "own": per(own), "within": per(within), "calls": per(calls),
              "edges": {(name(a), name(b)): v / ops for (a, b), v in edges.items()}}
    pickle.dump(result, open(out, "wb"))
    print(f"{ops} operations of {result['total']:.0f} instructions")


def compare(old, new):
    o, n = (pickle.load(open(f, "rb")) for f in (old, new))
    print(f"{o['total']:.0f} -> {n['total']:.0f} instructions")
    for kind in ("own", "within"):
        print(f"--- {kind}: old -> new (calls)")
        a, b = o[kind], n[kind]
        for k in sorted(a.keys() | b.keys(), key=lambda k: -abs(b.get(k, 0) - a.get(k, 0)))[:40]:
            print(f"{b.get(k, 0) - a.get(k, 0):+8.0f} {a.get(k, 0):8.0f} -> {b.get(k, 0):8.0f} "
                  f"({o['calls'].get(k, 0):5.1f} -> {n['calls'].get(k, 0):5.1f}) {k[:105]}")


{"record": record, "count": count, "compare": compare}[sys.argv[1]](*sys.argv[2:])
