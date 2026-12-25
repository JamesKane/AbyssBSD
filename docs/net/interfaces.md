# Interfaces on other interfaces: `vlan`, `wg`, `lagg`, `gif`, `bridge`

Status: built

Cloned interfaces that send what they are given through something else: another interface (`vlan`, `lagg`, `bridge`), or
a packet of their own (`gif`, `wg`). The stack under them is in [networking.md](networking.md). All of them have been run
on x86_64 in virtual machines only (`wg` also against a FreeBSD machine).

| Interface | What is under it | Reference (FreeBSD 15.2) |
|---|---|---|
| `vlan` | An Ethernet interface, a bridge or a `vlan` | `sys/net/if_vlan.c` |
| `wg` | UDP, to peers found by key | `sys/dev/wg/` (ISC and MIT) |
| `lagg` | Several Ethernet interfaces | `sys/net/if_lagg.c`, `ieee8023ad_lacp.c` |
| `gif` | IPv4 or IPv6, protocols 4 and 41, 97 for Ethernet | `sys/net/if_gif.c`, `in_gif.c`, `in6_gif.c` |
| `bridge` | Ethernet interfaces | `sys/net/if_bridge.c` |

## 1. What interfaces on interfaces share

- **An interface is an `Ifnet` with a `Link`.** A new kind is a `Link`; addresses, routes, `bpf`, `pf` and netlink need
  to know nothing about it.
- **The packet paths take no interface lock.** They see the VNET's view, a copy made when something changes. What an
  interface has on it (a parent's VLANs, a port's `lagg`) is part of that copy.
- **Two VNETs' locks are never held together.** An interface can be in a jail while what is under it is outside. So
  neither end changes the other under its own lock: it leaves a *job* (`jobs.rs`), done as the lock is released, which
  takes the other's. Jobs run one at a time, by whoever is at it; jobs a job leads to wait their turn, which keeps the
  stack flat however many interfaces are stacked. A caller finds its change made on return, unless another CPU was
  running jobs at that moment: then it happens just after.
- **What one asks of another is counted.** Promiscuous mode, all-multicast and each multicast group are references. The
  upper interface remembers which it holds, and a job makes the lower one match; running it twice changes nothing.
- **Depth is bounded by the remaining stack.** A received frame goes on through `netisr` once a quarter of the stack is
  used (`is_stack_low`), which every send from a system call is past. A sent one is dropped and counted only with three
  quarters used (`is_stack_ending`). `vlan`s stacked 8 deep carry a ping, 16 deep do not; 60 deep nothing worse happens.

`wg` and `gif` are on a UDP socket or an IP protocol rather than on an interface. They need the first two points, a hook
in IP input, and a guard against sending their own packets into themselves (`if_tunnel_check_nesting`).

## 2. `vlan`

`sys/net/src/vlan.rs`. The parent's `Ifnet` has a `Trunk`: its VLANs by number, never changed but replaced. A tagged
frame (tag moved into the packet header by the device or by `ether::input`) goes from `ether::demux` to `vlan::input`,
which finds the interface in the trunk and hands it the frame as `ether::input` had it from a device; the next tag of a
stacked VLAN is then first in the frame. On send the tag goes in the packet header if the parent's device inserts tags,
else (and always for 802.1ad) in the frame. A bridge member with a trunk keeps its tagged frames; those for the bridge's
own host go to the bridge's trunk. A `vlan` cannot be put on itself or on one that is on it (`EINVAL`).

Not built: `IFCAP_TOE`, `TXRTLMT`, `TXTLS` on the device (no driver has them), and hardware VLAN filters
(`IFCAP_VLAN_HWFILTER`), which no driver turns on.

## 3. `wg`

WireGuard, after FreeBSD's kernel sources, whose licences (ISC, MIT) allow it; files that follow them keep their
notices. `wg(8)` and the rest of `contrib/wireguard-tools` are GPL and are not consulted.

- **Crates.** `lib/data/crypto` has BLAKE2s, X25519 and XChaCha20-Poly1305. `sys/wg` has the handshake, key pairs and
  nonce window (`noise.rs`), cookies and the handshake rate limit (`cookie.rs`), allowed addresses, timers and the
  interface (`SIOCSWG`, `SIOCGWG`).
- **`sys/wg` knows no socket, clock or random source.** Time and randomness come with each call (`Env`), so two sides
  are tested against each other on the host.
- **Diffie-Hellman runs with no lock held**, and counts only if the handshake it was for is still there. (FreeBSD holds
  the peer's lock meanwhile, which its timers and `wg show` also need.)
- **What a peer shares with this side's key is computed when first needed**, not for every peer as the key is set.
- **Indexes are in 64 parts by their low bits**, each with a lock held for a lookup.
- Keys are overwritten when dropped.
- **Threads.** One per CPU seals, opens and handshakes (`wg_tqg`), and one more runs the timers; they start when `if_wg`
  is loaded. A peer's packets leave and arrive in order whichever thread finished them.
- **Compatibility.** A guest and a FreeBSD 15.2 machine each initiate a handshake with the other and exchange pings,
  whole and fragmented; the packets match two FreeBSD machines' (`tests/net/scenarios/wg.scn`), and `wg(8)` and
  `ifconfig(8)` show the same (`tests/diff/scenarios/wg.sh`). 8 of FreeBSD's 10 `if_wg` tests pass; the others need
  `netmap(4)` and a `fail(9)` point. `ifconfig wg0 tunnelfib` is kept and shown but not used: kernel sockets have no
  routing table of their own.

Speed (suite `p7.wg` in bhyve, both ends in jails of one guest; time ratio to FreeBSD's):

| Measure | Ratio |
|---|---|
| TCP through the tunnel, 1 stream and 4 | 1.04, 1.04 |
| UDP of 64 bytes, as fast as it goes | 0.15 |
| UDP of 1392 bytes, as fast as it goes | 26 |
| TCP over the `epair` alone | 2.47 |

At a steady rate UDP is as good or better: 1392 bytes at up to 2 Gbit/s with at most 0.02% lost (FreeBSD: none), 200
bytes at 1 Gbit/s with 0.1% lost (FreeBSD: 42%). The arithmetic for 1440 bytes without vector instructions takes 1870 ns
(FreeBSD's C: 1820 ns).

Open:

- **Overload.** Sent far more than can be opened, the threads fill every CPU at kernel-thread priority and open twice as
  many packets as FreeBSD's, leaving the reader no time, so its socket buffer overflows. FreeBSD's threads, one bound to
  each CPU, rest between packets. Lowering their priority while busy brought the ratio to 2.3 and cost TCP 10%; choosing
  a CPU by priority as well as load did not help.
- **`epair`.** Its thread needs 2.8 times FreeBSD's time for a 1500-byte packet, spread over the whole TCP path; 12% is
  checksums, which FreeBSD omits between the ends (`if_hwassist`).

## 4. `lagg`

`sys/net/src/lagg.rs`, with `lacp.rs` for LACP. A port's `Ifnet` has a `Port` and another type (`IFT_IEEE8023ADLAG`), so
nothing else takes it for an Ethernet interface: it is on no bridge and sends nothing of its own. A frame it receives
goes on in `ether::input` as the `lagg`'s, if the protocol takes frames from that port. What a `lagg` sends goes to the
device of the port the protocol chooses. Packet paths read a replaced copy (`Config`).

Ports take the `lagg`'s address and MTU (the first port's), the capabilities all have, and what it is to receive
(`jobs.rs`: `Held`). A port that leaves gets back its type, address and capabilities.

LACP is a machine that does nothing itself: it is told of seconds, port links and received frames, and says what to send
and which ports send and receive, so host tests wire two together. As in FreeBSD two sides agree after about 8 seconds,
and nothing is sent for up to 3 seconds after a port comes or goes, until a marker returns from each port.

Differences from FreeBSD:

- A `lagg` on a `vlan` on the same `lagg`, and longer circles, are refused (`EINVAL`).
- A port added after `lacp_fast_timeout` asks for the short timeout too.
- A port that leaves while waiting for others to join does not hold them up.
- After LACP, another protocol sets link state at once, not at the next port link change.

Not built: InfiniBand, `net.link.lagg.lacp.debug`, choosing ports by memory domain (`use_numa` is only remembered). Not
run on hardware.

## 5. `gif`

`sys/inet/src/gif.rs`, in the crate of the protocols that carry it. IPv4 and IPv6 input give it protocols 4, 41 and 97
(EtherIP). It looks for the VNET's tunnel between the two addresses, then one that takes packets from any source, and
checks that a route back to the source goes out the interface the packet came by (not with `link2`). What no tunnel
takes is a raw socket's. It sends through `ip::output` or `ip6::output` with a header prepended, and tells the sender
when there is no route (`Link::admit`).

A tunnel runs only while its near end is an address of this host (`Net::settle_tunnels`, on every address change). As a
bridge member it is not promiscuous and may have addresses: only Ethernet frames go to the bridge, not the packets it
sends itself.

A packet in a packet is taken in at once if it came straight from an Ethernet interface, else through `netisr`'s queue.
One sent with half the stack used is left to the `netisr` thread, so tunnels in tunnels do not add up on one stack.

Differences from FreeBSD:

- With `link1`, a congestion-marked packet leaving a tunnel also has its IPv4 checksum updated (FreeBSD's source leaves
  it unchanged).
- A checksum a device verified is not taken to be the inner packet's.

Not built: `ng_gif`. Not run on hardware.

## 6. `bridge`

As `if_bridge.c` (`sys/net/src/bridge.rs`, `kernel/src/net/bridge.rs`).

- **Members** are Ethernet interfaces of the bridge's VNET, put in promiscuous mode with offloads cut to those all
  share. The first sets the bridge's MTU; later ones take it.
- **Forwarding.** A received frame teaches the bridge where its source is. It is then this host's if it is for the
  bridge's address (or a member's, with `member_ifaddrs`); else it goes out of the member its destination was learned
  on, or of every other member (`DISCOVER` ones for unknown unicast, all for broadcast and multicast, the reserved
  802.1D groups never; private members do not talk to each other). A broadcast also arrives on the bridge interface and
  on the member. What the host sends from the bridge, or from a member with an address (`bridge_output`), is bridged the
  same way.
- **Table.** FreeBSD's size (2000) and timeout (1200 s, pruned every 300 s), static and sticky entries, per-member
  limits, VLANs, VLAN filtering (`vlanfilter`, untagged and tagged VLANs, Q-in-Q) and span ports.
- **Requests.** Every `BRDG*` request `ifconfig` sends (`SIOCGDRVSPEC`, `SIOCSDRVSPEC`) is answered, with
  `bridge_ioctl`'s size and privilege checks. `net.link.bridge.*` is per VNET.
- **Spanning tree**, rapid or legacy (`ifconfig bridge0 stp em0`). `stp.rs` is the protocol alone (like `lacp.rs`): told
  of seconds, links and messages, it says what to do. It runs under the bridge's lock; messages to send and interfaces
  to look at wait until the locks are released (`Bridge::stp_work`). A discarding member carries only what is for this
  host.
- **Cost on the packet path** is one test of the receiving interface's bridge in Ethernet input and one of the sending
  interface's at the frame queue's flush; neither locks nor allocates when there is none.

## 7. Tests

Each interface has host tests beside it (`vlan_tests.rs` and the like), a scenario whose output is compared with
FreeBSD's (`tests/diff/scenarios/vlan.sh`, `wg.sh`, `lagg.sh`, `gif.sh`, `stp.sh`, `tunbridge.sh`) and FreeBSD's own
tests (`tests/sys/net/if_vlan.sh`, `if_wg.sh`, `if_lagg_test.sh`, `if_gif.sh`). `wg` also talks to a FreeBSD machine
(`cargo xtask --remote netdiff --scenario wg`). The four `vlan`, `wg`, `lagg` and `gif` scenarios give what FreeBSD's
give, and all of FreeBSD's `lagg` and `gif` cases pass in bhyve, concurrent create, use and destroy included.
`ifdown.sh` compares what every interface shares: IPv4 routes and ARP entries that go and return as one goes down and
up. aarch64 has not been booted with these.
