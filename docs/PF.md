# The packet filter: `pf`

Status: **accepted** (the owner, 2026-12-22, with §9 a and b as proposed). It works out item N1 of
[RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md) and stage S7 of [MODULES.md](MODULES.md) §10. Already decided: `pf`
is a loadable module ([ADR-0036](adr/0036-release-2-loadable-modules.md)), it calls the kernel's crates directly
([ADR-0037](adr/0037-symbol-linked-modules.md)), and it is Rust, since C is allowed for `zfs.ko` and nowhere else
([ADR-0038](adr/0038-openzfs.md), decision 4). The behavior reference is FreeBSD `release/15.2.0` (commit
188a8982), whose `pf` differs from `../freebsd-src`'s.

## 1. What it delivers

Stock 15.2 `pfctl`, `/etc/rc.d/pf` and `/etc/pf.conf`, unchanged, on both architectures:

- filtering with state (`pass`, `block`, `return`, `quick`, `match`), anchors, tables, macros, interface groups, `set skip`,
  limits, timeouts and counters, for IPv4 and IPv6;
- address translation: `nat`, `rdr`, `binat`, `nat-to`, `rdr-to`, `af-to`, port ranges and the pool types;
- `scrub`, fragment reassembly, `route-to`, `reply-to`, `synproxy`, SYN cookies, source tracking, operating system
  fingerprints, Ethernet rules, and `pflog`;
- a filter for each VNET, so a VNET jail has its own rules.

A machine without `pf_enable` loads none of it and pays one test of a pointer at each hook.

## 2. Size

FreeBSD's `pf.ko` is 13 C files, about 32,000 lines; `pf.c` is 11,500 and `pf_ioctl.c` 7,300. Its largest function is
the state check for ICMP errors (1,070 lines). `pfsync` (3,450) and `pflow` (1,850) are modules of their own.
This is the largest item of Release 2's networking.

## 3. What the kernel has, and what it lacks

| Needed | Today | Work |
|---|---|---|
| Hooks on the packet path (`pfil`) | None | New, §4 |
| Module that is not a driver, with load and unload | Yes, for `zfs.ko` | Hooks, a netlink family and `/dev/pf` join what it can register |
| Generic netlink families from a module | Only the controller, `nlctrl`, written as the one family | A registry; the controller lists what is registered |
| Name-value lists | `lib/data/nv` | Used for the requests that still need them |
| VNETs, `epair`, bridges | Yes | A per-VNET slot for the filter |
| Tags on a packet (`pf_mtag`) | None: `PktHdr` is a small copied structure | One optional boxed tag, `None` costing a word |
| `pflog0`, a cloned interface with a tap | The cloners and `bpf` | A cloner registered by the module |

## 4. The hooks

`sys/net/src/pfil.rs`, after FreeBSD's `pfil(9)`: for each VNET a head for IPv4, IPv6, their locally delivered
packets, and Ethernet frames, each holding at most a short list of filters, read inside the network epoch and replaced as a
whole by a writer. The answer is an enum: `Pass(Packet)`, `Dropped`, `Consumed` (the filter kept it or sent it on), or
`Refused(Errno, ...)`. The filter takes the packet by value, so nothing can go on using a dropped one.

Where they are called, as in FreeBSD:

| Point | In AbyssBSD | Remarks |
|---|---|---|
| IPv4 in | `ip::input`, after the length checks, before the destination is decided | The filter may change the destination: header and `classify` are read again |
| IPv4 out | `ip::output_full`, after the route and the source are chosen, before the delayed checksum and fragmenting | The destination may change: the route is chosen again |
| IPv4 forwarding | Both of the above | `forward` looks at the route before it sends: it must use the filter's answer |
| IPv6 in and out | `ip6::input`, `ip6::output_if` | §4.1 |
| Ethernet in and out | `sys/net/src/ether.rs` | For `ether` rules |
| Bridge members | `sys/net/src/bridge.rs` | Its `pfil_*` settings exist already and do nothing |

**The short cuts must know of the filter.** `ip::output_cached` sends a UDP datagram by a remembered way, past the whole of
`output_full`; TCP's receive offload and any later short cut are the same kind. With a hook present in that VNET they are not
taken. A test sends through each of them with a rule that blocks.

### 4.1 IPv6 output runs under the interfaces' lock

`ip6::output_if` is given the locked tables and does everything under that lock: the route, the source, multicast copies,
fragments, neighbor resolution. A filter cannot run there. It may send a reset or an ICMP error of its own, or a packet by
another route, which takes the same lock; and it would hold every sender up while it evaluates rules. IPv4 does not have the
problem: its output reads a view inside the epoch.

So IPv6 output is first put in IPv4's form: route and source from the view, the filter with no lock held, then the lock for
the neighbor alone. Its callers that hold the lock while they send (`nd6`, `mld6`, `icmp6`, `raw6`, `udp`) change to collect
packets under it and send them after. This comes before any of `pf`, and it stands on its own: IPv6 senders
stop waiting for one another.

## 5. The module

| Place | Holds |
|---|---|
| `sys/net/src/pfil.rs` | The hooks, in the kernel |
| `modules/pf/engine` | Everything that decides: packets described, rules, tables, states, translation, normalising. No kernel calls: time, random numbers, interfaces and sending come through one trait, so it runs under host tests |
| `modules/pf/src` | Load and unload, the hooks, `/dev/pf`, the netlink family `pfctl`, sysctls, the purge thread, `pflog` |
| `lib/base/abi` | The structures of `pfvar.h` and the `PFNL_*` numbers, checked against FreeBSD's headers by `abi-check` |

**Types, not flags, where FreeBSD relies on care.** An address is an enum by family. A state holds its key as seen on the wire and as seen
by the stack, and the two are different types, because mixing them up is translation's classic mistake. A rule's action is an enum
carrying what that action needs.

**Rules** are immutable once committed. `DIOCXBEGIN` gives a ticket and an inactive set, rules are added to it, and
`DIOCXCOMMIT` publishes the whole set at once; readers are inside the epoch. FreeBSD holds a read-mostly lock over each packet instead.
Skip steps are computed at commit, as FreeBSD's are. Counters are per CPU.

**States** are in one hash table by key, 131,072 rows as FreeBSD's, one lock to a row, made when the filter is
first enabled and not at load. The hash is SipHash under a random key: strangers choose the addresses and ports. A state has a
lock of its own, taken after its row's. FreeBSD has a second table by identity; only `pfctl` looks a state up so, and here goes
over them all. A purge thread goes over a part of the table each pass, by `PFTM_INTERVAL`.

**Tables** need the longest matching prefix. Each holds a binary tree of prefixes that shares what did not change with its
copies, so a new version of a large table costs only the paths to what is new. What packets go by (the rules laid out, and what each table they
name holds) is one object, published whole: rules and tables of one transaction come into force together, and packets take no lock.
FreeBSD uses its radix tree (`radix.c`) under the rules' lock.

**Changes take turns.** Whoever changes rules or tables takes a number and sleeps until it is due (`turn.rs`); packets, and requests
that only look, take none. The long part, as merging two tables of many thousands, is done in that turn but without the lock that masks interrupts.

**Untrusted input** comes from two sides. Packets: every header is read through bounds-checked parsing, and a packet that does not parse is
dropped with `PFRES_SHORT` or `PFRES_NORM`. The control device: root only, but every count and length is limited before anything is allocated.

## 6. The control side

15.2's `pfctl` uses **33 netlink commands** of the family `pfctl` for rules, states, tables, timeouts, limits, status and
start and stop, and about **50 ioctls** on `/dev/pf` for the rest: the transactions, most table address requests, fingerprints, interface
flags, SYN cookies, Ethernet rules, source nodes. Five of the largest take name-value lists.

Requests that only older `pfctl` binaries make (`DIOCADDRULE` with its raw structure, `DIOCGETSTATES`, the `V0` forms)
are left out and answer `ENODEV`, as FreeBSD's `pfioctl` does a request it lacks; the ABI target is 15.x ([ADR-0004](adr/0004-abi-target.md)). Programs from packages that use them would be
the reason to add one.

## 7. Stages

Each ends green on both architectures, committed, with host tests and one boot case.

| Stage | Contents | Exit |
|---|---|---|
| **F0** | IPv6 output without the interfaces' lock (§4.1). **Done 2026-12-22** | The IPv6 cases pass as before: 8 packet comparisons and 80 of 80 `netinet6` cases as on FreeBSD |
| **F1** | `pfil` hooks (**done 2026-12-22** for IPv4 and IPv6, 2026-12-23 for Ethernet and bridges), the netlink registry, `pf.ko` that loads, unloads and answers `pfctl -s info`, `-e`, `-d`, limits and timeouts, and loads a file without rules. **Done 2026-12-22**: `tests/diff/scenarios/pf.sh` and `pfload.sh` as on FreeBSD, `rc.d/pf` included | `service pf onestart` with an empty rule file; a hook that blocks everything stops every path, short cuts included |
| **F2** | Rules, anchors, tables, states for TCP, UDP, ICMP and others, `return`, `set skip`, counters. **Done 2026-12-23**: rules, anchors, `set skip`, rule counters, and states with their limits, expiry, listing and killing, `block return`, and tables (`tests/diff/scenarios/pfrules.sh`, `pfstate.sh`, `pfreturn.sh` and `pftable.sh` as on FreeBSD); addresses of interfaces, `no-route` and `urpf-failed`, tags, users and groups, `prio`, `max-pkt-rate`, and what interfaces count (`pfmatch.sh` as on FreeBSD). A rule out of force lets go of its tables at once when it has no states left; FreeBSD's does within twenty seconds. A rule that keeps state drops SCTP (§9). A refused segment whose checksum its sender left to the interface is answered; FreeBSD's `pf` takes the checksum for a wrong one, and so answers nobody on this host or across an `epair`. | `pass_block`, `anchor`, `table`, `match`, `icmp`, `icmp6`, `set_skip`, `killstate`, `counters` |
| **F3** | Translation, for IPv4 and IPv6, with ICMP errors translated, port allocation and pools. **Done 2026-12-23**; two QEMU guests, one behind the other's NAT, reached the Internet by it (DNS, HTTP, HTTPS): `nat`, `rdr` and `binat` rules, `nat-to`, `rdr-to` and `binat-to`, every kind of pool, port ranges and `static-port`, endpoint-independent mapping for UDP (`map-e-portset` too), and lookups for proxies (`tests/diff/scenarios/pfnat.sh` as on FreeBSD); `af-to` both ways, ICMP errors included (`pfaf.sh` as on FreeBSD). `af-to` does better than FreeBSD's in this: two hosts that use the same port to the same place both get through (FreeBSD drops the second); answers to an IPv4 ping sent on as IPv6 are found; errors about a connection that started inside reach the end they are for; congestion marks are kept. | `nat`, `rdr`, `nat64`; a VM behind AbyssBSD reaches the network |
| **F4** | `scrub`, reassembly, `modulate`, `synproxy`, SYN cookies, `route-to`, `reply-to`, source tracking, fingerprints. **Done 2026-12-23** (`pfscrub.sh`, `pfroute.sh` as on FreeBSD; §7.1). IPv4 packets can go by an IPv6 router (RFC 5549), as `prefer-ipv6-nexthop` wants | `scrub*`, `fragmentation*`, `route_to`, `syncookie`, `synproxy`, `src_track` |
| **F5** | `pflog`, Ethernet rules, bridges, `dup-to`, `pf` in VNET jails. **Done 2026-12-23** (`pflog.sh`, `pfether.sh` as on FreeBSD; every scenario runs its filters in VNET jails). An interface's Ethernet address can be set | `pflog`, `ether`, `mbuf` |
| **F6** | FreeBSD's whole `tests/sys/netpfil/pf`, each case passing or listed with a reason; speed. **The suite 2026-12-23**: all that pass on FreeBSD 15.2 do but the listed ones (§9 a; one that expects a defect; `prio` passes since `vlan` came, 2026-12-24). **Speed, the same day**: every component passes with `pf` absent, disabled, and keeping state (§8). **Done** | §8 |

F3 is where `pf` becomes useful for what most people want: a firewall that shares one connection.

### 7.1 Where it does otherwise than FreeBSD's on purpose

- **Errors about packets sent another way** (`route-to`, `af-to`) tell about the packet as it was sent, before translation.
  An IPv6 one that comes in pieces of which even the data is too long for a `route-to` is answered too; FreeBSD's is not.
- **SYN cookies**: `synproxy` works after one, and it carries the largest segment the client takes. A segment that only happens to match a
  cookie, in an open connection, gets no challenge. `max-src-conn` holds after a cookie too.
- **Source tracking**: a state over a limit is removed at once, and the sources of `sticky-address` are kept by rule.
  `DIOCGETSRCNODES` says that there are none; 15.2's `pfctl` asks by netlink.
- **`scrub`**: without the option that says it, the largest segment is 536 bytes (the standard's; FreeBSD's `pf` takes 64). Pieces made
  again count one hop, not two.
- **Fingerprints** with a window scale match.
- **Tickets of Ethernet rules** count. FreeBSD's are always 1, and `pfctl` relies on that where it loads an inline anchor by the
  ticket of the set around it; here that ticket is taken for what it is.
- `kldload pflog` does not load `pf`.
- **Depth.** A kernel stack is 16 KB, and one way through the filter takes up to half of it. A packet is sent on only after the filter's
  own frames are gone, and a neighbor solicitation that this asks for is left to the network thread when more than a quarter is in use.

## 8. Tests and speed

- **Host**: the engine against packets built in tests. The TCP window tracking, translation with checksum updates, and the skip
  steps each get a comparison with a plain, slow version over generated input.
- **FreeBSD's cases**: 54 shell files (352 cases) with their Python helpers, many needing `scapy`. They build routers from
  VNET jails and `epair`, which work here.
- **Not a lockout**: a boot case enables `block all` over the test's own connection and checks that the console still disables it.
- **Speed**: the network component passes with `pf` absent, with it loaded and disabled, and with a short rule set that
  keeps state, the last against stock FreeBSD with the same rules
  ([ADR-0014](adr/0014-performance-parity-per-component.md)).

Measured 2026-12-23 in bhyve on the build server, three runs a side against FreeBSD 15.2; the gate is 1.02, less is faster:

| Suite | `sendfile` | `tcp` | `udp` | All |
|---|---|---|---|---|
| `p7`: no `pf` | 0.937 | 0.923 | 0.934 | 0.927 |
| `p7.pfoff`: loaded, disabled | 0.955 | 0.924 | 0.945 | 0.931 |
| `p7.pf`: a short rule set that keeps state | 1.002 | 0.950 | 0.976 | 0.960 |

Slower with `pf` on, inside a component that passes: TCP over loopback (1.38 with one stream, 1.67 with four), connecting over
loopback (1.39) and receiving UDP in bulk (1.13). A loopback segment is filtered as it leaves and as it arrives, with no device to
wait for, so all that `pf` costs shows there.

What made the difference:

- **A datagram whose connection asks nothing is only counted** (`Pf::in_short`). A state knows when it is made whether anything
  translates, limits, logs or edits its packets. A test sends the same packets by this way and by the whole one and compares all that
  is left behind.
- **A sender must stay ahead of its device.** Once it is slower than that, the device sleeps after each packet, each packet costs a
  notification (an exit from the virtual machine), and that keeps the sender slow: some 10% more work made sending four times slower.
- **A full ring is the sender's to know** (`ENOBUFS`, as `ether_output`): UDP lost up to a third of its datagrams in silence.

## 9. Decided by the owner (2026-12-22, both as proposed)

**a. Left out of Release 2.** Proposed: `pfsync` and `pflow` (failover pairs of firewalls and flow export; modules of their own);
`divert-to` and the `dummynet` limits (they need `divert` sockets and `dummynet`, which we do not have); SCTP; and ALTQ, which stock
`GENERIC` does not have either, so `pfctl` prints the same message as there. The test cases for them are listed as absent.

**b. The order.** Proposed: F0 to F3, then the other networking items (`vlan`, `lagg`, `gif`, `wg`, spanning tree), then F4 to F6.
That gives a working firewall with address translation early and does not leave the smaller items waiting for the rarer half
of `pf`. The other way is to finish `pf` first.

## 10. Risks

- **The state check is where the subtlety is.** FreeBSD's TCP window rules have twenty years of exceptions in them. They are taken over with their
  reasons, and a deviation needs a test.
- **Checksums left to the hardware.** Translation changes headers whose checksum the device will finish. Both cases, finished and
  unfinished, are tested for every rewrite.
- **Unloading.** A packet may be inside a hook while the module goes. The hooks are removed, the epoch is waited for, then the states go
  ([MODULES.md](MODULES.md) §7).
