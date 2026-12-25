# The packet filter: `pf`

Status: built

`pf` as a loadable module (`pf.ko`, with `pflog.ko`), written in Rust: stock FreeBSD 15.2 `pfctl`, `/etc/rc.d/pf` and
`/etc/pf.conf` work unchanged on both architectures. The behavior reference is FreeBSD `release/15.2.0` (commit
188a8982), whose `pf` differs from the one in `../freebsd-src`. Module loading is in
[modules.md](../drivers/modules.md).

## 1. What it does

- Filtering with state (`pass`, `block`, `return`, `quick`, `match`), anchors, tables, macros, interface groups,
  `set skip`, limits, timeouts and counters, IPv4 and IPv6.
- Translation: `nat`, `rdr`, `binat`, `nat-to`, `rdr-to`, `binat-to`, `af-to` (NAT64 both ways), port ranges,
  `static-port`, every pool type, endpoint-independent mapping for UDP (also `map-e-portset`), lookups for proxies, and
  translation of ICMP errors.
- `scrub`, fragment reassembly, `modulate`, `route-to`, `reply-to`, `dup-to`, `synproxy`, SYN cookies, source tracking,
  operating system fingerprints, Ethernet rules (also on bridges) and `pflog`.
- Addresses of interfaces, `no-route`, `urpf-failed`, tags, users and groups, `prio`, `max-pkt-rate`, interface
  counters. IPv4 packets can go by an IPv6 router (RFC 5549, `prefer-ipv6-nexthop`).
- A filter per VNET, so a VNET jail has its own rules.

A machine without `pf_enable` loads none of it and pays one pointer test at each hook.

## 2. The hooks

`sys/net/src/pfil.rs`, after `pfil(9)`: per VNET, a head for IPv4, IPv6, their locally delivered packets, and Ethernet
frames, each with a short list of filters, read inside the network epoch and replaced as a whole by a writer. The filter
takes the packet by value and answers `Pass(Packet)`, `Dropped`, `Consumed` (kept or sent on) or `Refused(Errno, ...)`,
so nothing can go on using a dropped packet.

| Point | Called from | Note |
|---|---|---|
| IPv4 in | `ip::input`, after length checks, before the destination is decided | The filter may change the destination: header and `classify` are read again |
| IPv4 out | `ip::output_full`, after route and source, before delayed checksum and fragmenting | A changed destination chooses the route again |
| IPv4 forwarding | Both of the above | `forward` must use the filter's answer |
| IPv6 in and out | `ip6::input`, `ip6::output_if` | §2.1 |
| Ethernet in and out | `sys/net/src/ether.rs` | For `ether` rules |
| Bridge members | `sys/net/src/bridge.rs` | The bridge's `pfil_*` settings apply |

**Short cuts must know of the filter.** `ip::output_cached` sends a UDP datagram by a remembered way, past
`output_full`; TCP's receive offload and any later short cut are of the same kind. With a hook in the VNET they are not
taken, and a test sends through each of them with a blocking rule.

### 2.1 IPv6 output

A filter may send a reset or an ICMP error, or route a packet elsewhere, which takes the interfaces' lock; and it would
hold every sender while it evaluates rules. So IPv6 output takes route and source from the published view, runs the
filter with no lock held, then takes the lock for the neighbor alone. Callers that hold the lock while they send (`nd6`,
`mld6`, `icmp6`, `raw6`, `udp`) collect packets under it and send them after.

## 3. The module

| Place | Holds |
|---|---|
| `sys/net/src/pfil.rs` | The hooks, in the kernel |
| `modules/pf/engine` | Everything that decides: packets, rules, tables, states, translation, normalizing. No kernel calls: time, randomness, interfaces and sending come through one trait, so it runs under host tests |
| `modules/pf/src` | Load and unload, hooks, `/dev/pf`, the netlink family `pfctl`, sysctls, the purge thread, `pflog` |
| `modules/pflog` | Makes the `pflog` interfaces appear (the interfaces are the kernel's, `net::pflog`) |
| `lib/base/abi` | `pfvar.h`'s structures and the `PFNL_*` numbers, checked by `abi-check` |

- **Types, not flags.** An address is an enum by family. A state's key as seen on the wire and as seen by the stack are
  two different types, because mixing them up is translation's classic mistake. A rule's action is an enum carrying
  what it needs.
- **Rules are immutable once committed.** `DIOCXBEGIN` gives a ticket and an inactive set, rules are added to it, and
  `DIOCXCOMMIT` publishes the whole set; packets read it inside the epoch. Skip steps are computed at commit. Counters
  are per CPU. Ethernet rule tickets are real tickets (FreeBSD's are always 1).
- **States** are in one hash table by key, 131,072 rows with a lock per row, made when the filter is first enabled. The
  hash is SipHash under a random key, because strangers choose the addresses and ports. A state has its own lock, taken
  **after** its row's. There is no second table by identity: only `pfctl` looks states up that way and it scans. A purge
  thread covers part of the table each pass, by `PFTM_INTERVAL`.
- **Tables** are binary prefix trees for longest match that share unchanged parts with their copies, so a new version of
  a large table costs only the new paths. The laid-out rules and the tables they name form one object published whole,
  so rules and tables of one transaction take effect together and packets take no lock.
- **Changes take turns** (`turn.rs`): whoever changes rules or tables takes a number and sleeps until due. Packets and
  read-only requests take none. Long work, such as merging two large tables, is done in that turn but without the
  interrupt-masking lock.
- **Untrusted input.** Every packet header is parsed with bounds checks; what does not parse is dropped with
  `PFRES_SHORT` or `PFRES_NORM`. On `/dev/pf` (root only) every count and length is limited before allocation.
- **Unloading.** Hooks are removed, the epoch is waited for, then states go.
- **Checksums left to hardware.** Translation changes headers whose checksum the device will finish; every rewrite is
  tested with finished and unfinished checksums.
- **TCP window tracking** follows FreeBSD's rules with their reasons; a deviation needs a test.

## 4. The control interface

15.2's `pfctl` uses 33 netlink commands of the family `pfctl` (rules, states, tables, timeouts, limits, status, start,
stop) and about 50 ioctls on `/dev/pf` (transactions, most table address requests, fingerprints, interface flags, SYN
cookies, Ethernet rules, source nodes); five of the largest carry name-value lists (`lib/data/nv`).

Requests only older `pfctl` binaries make (raw `DIOCADDRULE`, `DIOCGETSTATES`, the `V0` forms) answer `ENODEV`, as
`pfioctl` does for a request it lacks. `DIOCGETSRCNODES` reports none; 15.2's `pfctl` asks by netlink.

## 5. Differences from FreeBSD

Deliberate (see [deviations.md](../overview/deviations.md)):

- **Errors about packets sent another way** (`route-to`, `af-to`) describe the packet as sent, before translation. An
  IPv6 one arriving in pieces whose data is too long for `route-to` is answered too.
- **`af-to`:** two hosts using the same port to the same place both get through (FreeBSD drops the second); answers to
  an IPv4 ping sent on as IPv6 are found; errors about a connection started inside reach the right end; congestion marks
  are kept.
- **SYN cookies:** `synproxy` works after one, and the cookie carries the client's largest segment. A segment that only
  happens to match a cookie in an open connection gets no challenge. `max-src-conn` holds after a cookie.
- **Source tracking:** a state over a limit is removed at once, and `sticky-address` sources are kept by rule.
- **`scrub`:** without the option, the largest segment is 536 bytes (FreeBSD: 64). Reassembled pieces count one hop.
- **Fingerprints** with a window scale match.
- **A refused segment whose checksum was left to the interface is answered**; FreeBSD treats the checksum as wrong and
  so answers nobody on the same host or across an `epair`.
- A rule out of force releases its tables at once when it has no states (FreeBSD: within twenty seconds).
- `kldload pflog` does not load `pf`.
- **Depth.** A kernel stack is 16 KB and one pass through the filter takes up to half. A packet is sent on only after
  the filter's frames are gone, and a neighbor solicitation it causes is left to the network thread when more than a
  quarter is in use.

## 6. Tests

- **Host:** the engine against built packets. TCP window tracking, checksum updates under translation and skip steps
  are compared with a plain, slow version over generated input.
- **FreeBSD's `tests/sys/netpfil/pf`** (54 shell files, 352 cases, with Python helpers, many needing `scapy`): every
  case that passes on FreeBSD 15.2 passes except the listed ones (§8, and one that expects a FreeBSD defect);
  `tests/kyua/unsupported.txt` lists them.
- **Differential scenarios:** `tests/diff/scenarios/pf*.sh`, each running its filters in VNET jails.
- **Not a lockout:** a boot case enables `block all` over the test's own connection and checks that the console still
  disables it.

## 7. Performance

The network component must pass with `pf` absent, loaded and disabled, and with a short rule set that keeps state (the
last against stock FreeBSD with the same rules). Gate: 1.02 (lower is faster). Measured in bhyve on the build server:

| Suite | `sendfile` | `tcp` | `udp` | All |
|---|---|---|---|---|
| `p7`: no `pf` | 0.937 | 0.923 | 0.934 | 0.927 |
| `p7.pfoff`: loaded, disabled | 0.955 | 0.924 | 0.945 | 0.931 |
| `p7.pf`: stateful rule set | 1.002 | 0.950 | 0.976 | 0.960 |

Slower with `pf` on, within a passing component: TCP over loopback (1.38 one stream, 1.67 four), loopback connect (1.39),
bulk UDP receive (1.13). A loopback segment is filtered leaving and arriving, with no device to wait for.

Rules that keep this true:

- **A datagram whose connection asks nothing is only counted** (`Pf::in_short`). A state knows at creation whether
  anything translates, limits, logs or edits its packets; a test compares this path with the full one.
- **A sender must stay ahead of its device.** Once slower, the device sleeps after each packet, each packet costs a
  notification (a VM exit), which keeps the sender slow: 10% more work made sending four times slower.
- **A full ring is reported to the sender** (`ENOBUFS`, as `ether_output`), or UDP loses datagrams silently.

## 8. Not built

- `pfsync` and `pflow` (modules of their own).
- `divert-to` and the `dummynet` limits (no `divert` sockets or `dummynet`).
- SCTP: a rule that keeps state drops it, and `block return` sends no abort.
- ALTQ (stock `GENERIC` lacks it too, so `pfctl` prints the same message).
