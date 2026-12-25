# Interfaces on other interfaces: `vlan`, `wg`, `lagg`, `gif`

Backlog item N2 (`RELEASE2-BACKLOG.md`): the cloned interfaces that FreeBSD has and AbyssBSD had not. Each sends what
it is given through something else: another interface (`vlan`, `lagg`), or a packet of its own (`gif`, `wg`). The
network stack they stand on is described in `NETWORKING.md`; bridges, `epair`, `tun` and `tap` are in its §5.

| Interface | What is under it | Reference (FreeBSD 15.2) | State |
|---|---|---|---|
| `vlan` | an Ethernet interface, a bridge, or a `vlan` | `sys/net/if_vlan.c` | done (§2) |
| `wg` | UDP, to peers that are found by key | `sys/dev/wg/` (ISC and MIT) | done, speed open under overload (§3) |
| `lagg` | several Ethernet interfaces | `sys/net/if_lagg.c`, `ieee8023ad_lacp.c` | done, with LACP; not yet on hardware (§4) |
| `gif` | IPv4 or IPv6, protocols 4 and 41, 97 for Ethernet | `sys/net/if_gif.c`, `in_gif.c`, `in6_gif.c` | done; not yet on hardware (§5) |

## 1. What they share

- **An interface is an `Ifnet` with a `Link`.** The new kind is a `Link`; everything else that has to do with
  interfaces (addresses, routes, `bpf`, `pf`, netlink) needs to know nothing about it.
- **The packet paths take no interface lock.** They see interfaces in the VNET's view, a copy made when something
  changes. What an interface has on it (a parent's VLANs, a `lagg` port's `lagg`) is part of that copy.
- **Two VNETs' locks are never held together.** An interface can be given to a jail while what is under it stays
  outside. So neither end changes the other under its own lock: it leaves a *job*, done as the lock is let go, that
  takes the other's (`jobs.rs`). FreeBSD has one lock for all `vlan`s, and tasks, for the same purpose. Jobs are done
  one at a time, by whoever is at it; those that a job leads to wait their turn. That keeps the stack flat for
  interfaces on interfaces, however many. A caller finds its change made when it returns, unless another CPU was at
  the jobs in that moment: then it is made just after.
- **What one asks of another is counted.** Promiscuous mode, all multicast frames, and each multicast group are
  references. The upper interface remembers which it holds, and a job makes the lower one's match what the upper one
  now wants. Run twice, it changes nothing.
- **Depth is bounded by the stack that is left.** A frame that arrives goes on by way of `netisr` once a quarter of the
  stack is used (`is_stack_low`), which every send from a system call is past. So one that is sent goes on, and is
  dropped and counted only with three quarters used (`is_stack_ending`). `vlan`s on `vlan`s carry a ping 8 deep, and not
  16 deep; 60 deep, nothing worse happens (bhyve, 2026-12-24).

`wg` and `gif` are not on an interface but on a socket's worth of UDP or an IP protocol. They need the first two
points, a hook in IP's input, and a guard against sending their own packets into themselves (`if_tunnel_check_nesting`).

## 2. `vlan`

`sys/net/src/vlan.rs`. The parent's `Ifnet` has a `Trunk`: its VLANs by number, never changed but replaced. A tagged
frame, its tag taken into the packet header by the device or by `ether::input`, goes from `ether::demux` to
`vlan::input`, which finds the interface in the trunk and hands it the frame as `ether::input` had from a device. The
next tag, of a VLAN on that VLAN, is then the first in the frame. Sending, the tag goes in the packet header if the
parent's device inserts tags, else (and always for 802.1ad) in the frame.

A bridge's member with a trunk keeps its tagged frames; those for the bridge's own host go to the bridge's trunk.

A `vlan` cannot be put on itself, or on one that is on it: `EINVAL`.

Not there: TCP offload engines, rate limits and kernel TLS on the device (`IFCAP_TOE`, `TXRTLMT`, `TXTLS`), which no
driver here has; and hardware filters by VLAN (`IFCAP_VLAN_HWFILTER`), which none turns on.

## 3. `wg`

WireGuard, from FreeBSD's kernel sources, whose licences (ISC, MIT) allow it; the files here that follow them keep their
notices. `wg(8)` and what else is in `contrib/wireguard-tools` is under the GPL and is not consulted.

| Stage | What | State |
|---|---|---|
| 1 | `lib/data/crypto`: BLAKE2s, X25519, XChaCha20-Poly1305 | done 2026-12-24 |
| 2 | `sys/wg`: the handshake, pairs of keys, the window of nonces (`noise.rs`), cookies and the limit on handshakes (`cookie.rs`) | done 2026-12-24 |
| 3 | The interface: messages, peers, their allowed addresses, timers, the UDP sockets, `SIOCSWG` and `SIOCGWG` | done 2026-12-24 |
| 4 | Against FreeBSD 15.2 in a VM, both ways; FreeBSD's tests; speed | done 2026-12-24; what is open is below |

- **`sys/wg` knows no socket, clock or source of random bytes.** Time and randomness come with each call (`Env`), so
  two sides can be tested against each other on the host.
- **Diffie-Hellman steps run with no lock held**, and count only if the handshake they were for is still there. FreeBSD
  holds the peer's lock meanwhile, which the packet paths do not need, but its timers and `wg show` do.
- **What a peer shares with this side's key is worked out when first needed**, not for every peer as the key is set.
- **Indexes are in 64 parts by their low bits**, each with a lock held for a lookup. FreeBSD's table is read in the
  network epoch; either way the pair's reference count is written for each packet.
- Keys are overwritten when dropped.

- **A thread for each CPU seals, opens and shakes hands** (`wg_tqg`), and one more has the timers; they start when
  `if_wg` is loaded. A peer's packets leave and arrive in order, whichever thread finished them.

**Compatibility.** The guest and a FreeBSD 15.2 machine each begin a handshake with the other and exchange pings, whole
and in fragments; the packets are those that two FreeBSD machines send (`tests/net/scenarios/wg.scn`). What `wg(8)` and
`ifconfig(8)` show is the same (`tests/diff/scenarios/wg.sh`). 8 of FreeBSD's 10 `if_wg` tests pass; the others need
`netmap(4)` and a `fail(9)` point. `ifconfig wg0 tunnelfib` is kept and shown, and not used: sockets of the kernel's
have no routing table of their own yet.

**Speed**, suite `p7.wg` in bhyve, both ends in jails of one guest, 2026-12-24 (three runs a side for the
first line, one for the others): time against FreeBSD's.

| | Ratio |
|---|---|
| TCP through the tunnel, before `epair` had its own queue | 1.19 (1 stream), 1.09 (4) |
| TCP through the tunnel, since | 1.04, 1.04 |
| UDP of 64 bytes, as fast as it goes | 0.15 |
| UDP of 1392 bytes, as fast as it goes | 26 |
| TCP over the `epair` alone | 2.47 |

- At a steady rate UDP is as good or better: 1392 bytes at up to 2 Gbit/s with at most 0.02% lost (FreeBSD: none), and
  200 bytes at 1 Gbit/s with 0.1% lost (FreeBSD: 42%).
- **Open: overload.** Sent far more than can be opened, the threads fill every CPU at a kernel thread's priority, open
  twice as many packets as FreeBSD's, and leave the program that is to read them no time, so its socket's buffer
  overflows. FreeBSD's threads, each on its CPU, rest between packets. Lowering the threads' priority while they are
  busy brought it to 2.3 and cost TCP 10%; choosing a CPU by priority as well as load did not help.
- **Open: `epair`.** Its thread needs 2.8 times FreeBSD's time for a packet of 1500 bytes, spread over the whole TCP
  path. 12% of it is checksums, which FreeBSD leaves out between the ends (`if_hwassist`). Backlog N10.
- The arithmetic itself, 1440 bytes without vector instructions: 1870 ns, FreeBSD's C 1820 ns.

## 4. `lagg`

`sys/net/src/lagg.rs`, and `lacp.rs` for LACP. A port's `Ifnet` has a `Port`, and another type (`IFT_IEEE8023ADLAG`), so
that nothing else takes it for an Ethernet interface: it is on no bridge and sends no packet of its own. A frame it
receives goes on in `ether::input` as the `lagg`'s, if the protocol takes frames from that port. What a `lagg` sends goes
straight to the device of the port that the protocol chooses. The packet paths read the `lagg` as they do the VNET's
view: a copy that is replaced (`Config`).

The ports take the address and MTU of the `lagg` (which are the first port's), the capabilities that all have, and what it
is to receive (`jobs.rs`: `Held`). A port that leaves gets back its type, address and capabilities.

LACP is a machine that does nothing itself. It is told of time once a second, of its ports' links, and of the frames they
receive; it says what is to be sent, and which ports are sent out of and received from. That lets the host tests wire two
of them together. As in FreeBSD two sides agree after about 8 seconds, and nothing is sent for up to 3 seconds after a
port comes or goes, until a marker is back from each port.

What differs from FreeBSD:

- A `lagg` on a `vlan` on the same `lagg`, and longer circles, are refused with `EINVAL`.
- A port added after `lacp_fast_timeout` asks for the short timeout too.
- A port that leaves while it waits for others to join does not hold those up.
- After LACP, another protocol sets the link state at once, not at the next change of a port's link.
- Not there: InfiniBand, `net.link.lagg.lacp.debug`, and choosing ports by memory domain (`use_numa` is remembered only).

## 5. `gif`

`sys/inet/src/gif.rs`, in the crate of the protocols that it is sent by. IPv4's and IPv6's input give it what comes with
protocol 4, 41 or 97 (EtherIP). It looks among the VNET's `gif`s for the tunnel between the two addresses, then for one
that takes packets from any source, and checks that a route goes back to the source by the interface that the packet
came by (not with `link2`). What no tunnel takes is a raw socket's, as before. What it sends, it gives to `ip::output` or
`ip6::output` with a header before it, and has the sender told if there is no route for it (`Link::admit`).

A tunnel runs only while its near end is an address of this host. `Net::settle_tunnels` sees to that whenever an address
comes or goes. On a bridge it is a member like others, but not promiscuous, and may have addresses: only Ethernet frames
go to the bridge, and the packets it is sent by itself do not.

A packet that is in a packet is taken in at once if it came straight from an Ethernet interface, else by way of
`netisr`'s queue. One that is sent with half of the stack used is left to the `netisr` thread too. So tunnels in tunnels,
however many, do not add up on one stack.

What differs from FreeBSD:

- With `link1`, a packet that is marked for congestion on the way out of a tunnel has its IPv4 checksum changed too.
  FreeBSD (from its source) leaves the checksum as it was.
- A checksum that a device verified is not taken to be of the packet inside.
- Not there: `ng_gif`.

## 6. Tests

Each has host tests beside it (`vlan_tests.rs`), a scenario whose output is compared with FreeBSD 15.2's
(`tests/diff/scenarios/vlan.sh`, `wg.sh`, `lagg.sh`, `gif.sh`), and FreeBSD's own (`tests/sys/net/if_vlan.sh`,
`if_wg.sh`, `if_lagg_test.sh`, `if_gif.sh`). `wg` also talks to a FreeBSD machine (`cargo xtask --remote netdiff
--scenario wg`). On 2026-12-24 the four scenarios gave what FreeBSD 15.2's gave, and all of FreeBSD's cases for `lagg` and
`gif` passed in bhyve, those that make, use and destroy a `lagg` from many processes at once included.

`ifdown.sh` compares what every interface shares: the IPv4 routes and ARP entries that go and come back as one goes down
and up. All of it has run on x86_64 only, and in virtual machines.
