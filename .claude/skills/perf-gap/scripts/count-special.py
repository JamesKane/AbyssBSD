#!/usr/bin/env python3
"""Costly instructions per operation, from a trace count-insns.py recorded: system register
accesses, barriers, TLB and cache maintenance, atomics, and entries to the kernel.

  count-special.py TRACE KERNEL SYMBOL PREFIX N

SYMBOL is entered once per operation (ours `kernel::syscall::proc::execve`, FreeBSD's `sys_execve`).
The N functions that ran most instructions starting with PREFIX ("tlbi", "msr DAIFSet") are listed.
Works on a stock FreeBSD kernel too (`/boot/kernel/kernel` keeps its symbols)."""
import sys,re,collections,subprocess,bisect
trace,kernel,sym=sys.argv[1:4]
nm=subprocess.run(["llvm-nm","-nC","--defined-only",kernel],capture_output=True,text=True).stdout.splitlines()
starts=[];names=[]
for l in nm:
    a,k,n=l.split(" ",2)
    if k in "tTwW" and not n.startswith("$") and (not starts or int(a,16)!=starts[-1]):
        starts.append(int(a,16));names.append(n)
entries=set(starts)
rx=re.compile(r"^Trace (\d+): \S+ \[[0-9a-f]+/([0-9a-f]{16})/")
by=collections.defaultdict(list)
for line in open(trace):
    m=rx.match(line)
    if m: by[m.group(1)].append(int(m.group(2),16))
pcs=max(by.values(),key=len)
samp={p for p in pcs[:3000000] if p>=1<<63}
slide=max((k<<21 for k in range(1024)),key=lambda b:sum(p-b in entries for p in samp))
pcs=[p-slide if p>=1<<63 else p for p in pcs]
begin=starts[names.index(sym)]
at=[i for i,p in enumerate(pcs) if p==begin]
pcs=pcs[at[1]:at[-1]];ops=len(at)-2
dis=subprocess.run(["llvm-objdump","-d","--no-show-raw-insn",kernel],capture_output=True,text=True).stdout
want=re.compile(r"^\s*([0-9a-f]+):\s+(tlbi\s+\w+|dc\s+\w+|ic\s+\w+|dsb|isb|eret|wfi|msr\s+\w+|mrs\s+\w+,\s*\w+|ldxr\w*|stxr\w*|ldaxr\w*|stlxr\w*|cas\w*|swp\w*|ldadd\w*|ldset\w*|ldclr\w*)")
kind={}
for l in dis.splitlines():
    m=want.match(l)
    if m:
        k=re.sub(r"\s+"," ",m.group(2)); k=re.sub(r"^mrs \w+, ?","mrs ",k)
        kind[int(m.group(1),16)]=k
c=collections.Counter();user=0;enter=0;prev_user=False;fn=collections.Counter()
for p in pcs:
    u=p<1<<63
    if u: user+=1
    elif prev_user: enter+=1
    prev_user=u
    k=kind.get(p)
    if k:
        c[k]+=1
        if k.startswith(sys.argv[4]): fn[k,names[bisect.bisect_right(starts,p)-1][:70]]+=1
print(f"{ops} ops; total {len(pcs)/ops:.0f}, user {user/ops:.0f}, kernel {(len(pcs)-user)/ops:.0f}, kernel entries {enter/ops:.1f}")
for k,v in sorted(c.items(),key=lambda x:-x[1]):
    if v/ops>=0.5: print(f"{v/ops:9.1f} {k}")
print("--- by function")
for (k,f),v in sorted(fn.items(),key=lambda x:-x[1])[:int(sys.argv[5])]: print(f"{v/ops:9.1f} {k:14} {f}")
