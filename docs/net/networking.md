# Networking

Status: built

The network stack: packet buffers, interfaces, IPv4 and IPv6, UDP and TCP, routes and the control plane, `bpf`,
`sendfile` and kernel TLS. It lets an unmodified FreeBSD 15.2 userland configure itself with `dhclient` and SLAAC, take
`ssh` logins and run `fetch` and `pkg`, on x86_64 and aarch64. Interfaces on other interfaces (`vlan`, `wg`, `lagg`,
`gif`, `bridge`) are in [interfaces.md](interfaces.md); the packet filter is in [pf.md](pf.md).

Behavior reference: FreeBSD's sys/kern (kern_mbuf.c, uipc_mbuf.c, uipc_mbuf2.c, uipc_sockbuf.c, kern_sendfile.c,
uipc_ktls.c, subr_epoch.c), sys/net (if.c, if_ethersubr.c, if_loop.c, if_epair.c, if_clone.c, bpf.c, bpf_filter.c,
netisr.c, vnet.c, rtsock.c, route/*.c), sys/netlink, sys/netinet, sys/netinet6, sys/dev/virtio/network/if_vtnet.c,
sbin/dhclient, usr.sbin/rtsold, sbin/ifconfig, sbin/route, sbin/ping. FreeBSD specifies what programs and peers see,
not the source of the code. The RFCs are cited where FreeBSD follows them; where it departs, FreeBSD is the target.

## 1. Goals and scope

- **A networked base system, unmodified.** A root with `ifconfig_vtnet0="DHCP"` and
  `ifconfig_vtnet0_ipv6="inet6 accept_rtadv"` boots, gets IPv4 from `dhclient` and IPv6 by SLAAC (`rtsold` soliciting),
  and resolves names. `sshd` accepts logins, `scp` copies both ways, `fetch` and `pkg` work against the package
  mirrors. `ifconfig`, `route`, `netstat`, `sockstat`, `ping`, `ping6`, `traceroute` and `tcpdump` print what they
  print on FreeBSD.
- **FreeBSD on the wire.** A peer sees what FreeBSD sends: TCP options, window and acknowledgement behavior,
  retransmission and congestion response, and the same ARP, ND and ICMP answers. Packet captures check it (§16.3).
- **Socket semantics** (bind and connect rules, lookups, states, options, errors) are those described for sockets in
  [processes.md](../kernel/processes.md).
- **Conformance.** kyua's network suites (§16.2). Most build their topologies from VNET jails and `epair`, so both are
  part of the stack (§10).
- **Performance parity** for the components of §17.

Not built is listed in §19.

## 2. Principles

1. **The wire is the specification.** Protocol behavior is checked by running one scenario against AbyssBSD and FreeBSD,
   normalizing the captures (addresses, ports, initial sequence numbers, timestamps) and comparing segment by segment.
2. **All network state is per VNET.** Interfaces, addresses, routes, neighbor caches, PCB tables, statistics and the
   `net.*` sysctls that FreeBSD marks `VNET` live in a `Vnet` reached through an explicit context, never a global.
   A global that slips in is a bug which the jail tests catch only if a test exercises it.
3. **Protocols are host-tested crates.** Parsers, the TCP state machine, congestion control, reassembly, the BPF
   interpreter and the ciphers have no kernel dependencies and run under `cargo test`. The kernel supplies time, timers
   and packet I/O through traits.
4. **Untrusted input never panics.** Every header, filter program, `sockaddr` and option is parsed into a typed value or
   rejected.
5. **One packet type, owned.** A packet moves by value from driver to socket and back. A transmit packet is completed
   exactly once. Data is copied between user memory and buffers, not between protocol layers.
6. **Read-mostly state is read without locks**, inside a network epoch (§6). Writers take a lock per table.
7. **Run to completion.** A received packet goes from the driver's queue to the socket in the receiving thread, as
   `net.isr.dispatch=direct`. `netisr` queues are used only where FreeBSD defers (loopback output, ARP and ND hold
   queues) and to bound stack depth ([interfaces.md §1](interfaces.md#1-what-interfaces-on-interfaces-share)).
8. **First-use telemetry.** An unimplemented socket option, ioctl, sysctl, routing message or netlink message logs once
   per program, and the network boot cases fail on any such line.

## 3. Crates

| Crate | Holds |
|---|---|
| `sys/mbuf` | `Packet`, buffer segments, cluster and page-backed buffers, zones, checksum and TSO metadata, `m_*`-style operations (prepend, pull up, split, copy by reference) |
| `sys/epoch` | The preemptible network epoch: enter, exit, deferred reclamation |
| `sys/net` | `Vnet`, `ifnet`, the net class (`netif`), Ethernet, `lo`, `epair`, cloners, `bpf` and its filter interpreter, routes, next hops and FIBs, `lltable` and ARP, the routing socket, netlink, LRO, `pfil`, the interfaces of [interfaces.md](interfaces.md), `tun` and `tap` |
| `sys/inet` | PCBs and the socket layer, IPv4, ICMP, IGMP, raw IP, UDP, IPv6, ICMPv6, ND and SLAAC, MLD, fragmentation, reassembly, forwarding, `gif` |
| `sys/tcp` | Segments, state machine, timers, SACK, reassembly, syncache and cookies, hostcache, congestion control (NewReno, CUBIC), ECN, and the simulated network used by its tests |
| `sys/crypto`, `lib/data/crypto` | Kernel ciphers: CPU instructions (`sys/crypto`) over constant-time software (`lib/data/crypto`) |
| `sys/ktls` | TLS 1.0–1.3 record framing, sealing on send, opening on receive |
| `sys/socket` | Protocol-neutral sockets; socket buffers hold `sys/mbuf` chains, UNIX-domain ones included |
| `drivers/net/*` | NIC drivers (§18) |
| `kernel/src/net/` | System calls, ioctls, sysctls, `/dev/bpf`, `/dev/tun` and `/dev/tap`, `sendfile`, glue between the crates |

## 4. Packet buffers

FreeBSD's mbufs are the model for what a packet carries and costs; the representation is Rust's.

- **`Packet`.** The packet header (`m_pkthdr`): total length, receiving interface, flow ID and hash type, checksum flags
  (`CSUM_IP`, `CSUM_*_VALID`, `CSUM_DATA_VALID`, the transmit requests), TSO segment size, VLAN tag, the
  `M_BCAST`/`M_MCAST`/`M_EOR`-style flags and the VNET. Then a chain of segments, each a reference to a buffer with an
  offset and length.
- **Buffers.** Inline small buffers (`MLEN`, `MHLEN`), clusters of 2 KiB, 4 KiB, 9 KiB and 16 KiB from per-CPU cached
  zones, and page-backed buffers (`M_EXTPG`) that reference page-cache pages for `sendfile` and TLS. Clusters are
  reference counted, so a TCP send buffer and the segment built from it share data.
- **Headroom.** An output packet reserves `max_linkhdr + max_protohdr`, so headers are prepended without copying.
  `m_pullup`'s contract (the first segment holds at least *n* contiguous bytes) is a typed operation that returns the
  header view or fails.
- **Accounting.** Socket buffers charge `MSIZE` and the cluster size per segment against `sb_mbmax`, so buffers fill
  when FreeBSD's would.
- **Zones and limits.** `kern.ipc.nmbclusters` and its siblings bound the zones; `netstat -m` reads their counts.

## 5. Interfaces and drivers

### 5.1 `ifnet`

An interface is an `Ifnet` in a VNET's list: name and unit, index, flags, capabilities available and enabled
(`IFCAP_*`), MTU, link-layer address, link state, media, groups, counters (`if_data`), addresses, multicast filter and
its device. Link-state changes go to `devd` as `IFNET` events and to routing-socket and netlink listeners.

`ifconfig` clones `lo`, `epair`, `tun`, `tap`, `vmnet` and the interfaces of [interfaces.md](interfaces.md);
`ifconfig -C` lists the cloners.

### 5.2 The net class

`sys/net/src/link.rs` and `netif.rs`. Every interface's device implements the `Link` trait: `transmit`, media, link
state, flag, multicast and capability changes, MTU limits and counters. `flags_changed`, `multicast_changed` and
`caps_changed` are called under the interfaces' lock, so a driver that must sleep defers.

A hardware or virtio driver makes a `netif::Port`, attaches it as an Ethernet interface with its `Link`, hands received
frames to `Port::input` and reports its link with `Port::link_state`. The port follows its interface from VNET to VNET.
Each driver owns its rings and interrupt handling. Software LRO is shared (`sys/net/src/lro.rs`, after `tcp_lro.c`): a
driver that polls in short rounds keeps the `Lro` across them and flushes by age (`flush_round`, `flush_all`). Drivers
never see sockets or protocol state.

### 5.3 virtio-net

`drivers/net/virtio-net` publishes `vtnetN`, after `if_vtnet.c`: `MAC`, `STATUS`, `MRG_RXBUF`, `CSUM`, `GUEST_CSUM`,
`HOST_TSO4`/`6`, `GUEST_TSO4`/`6`, `CTRL_VQ`, `CTRL_RX`, `MQ`, `EVENT_IDX`, with the media and options `ifconfig` shows
on FreeBSD. Queue pairs: receive `2i`, transmit `2i + 1`, then the control queue; as many pairs as the device allows and
the CPUs use, a packet going out on the pair its flow hashes to. Receive and transmit data is copied between mbufs and
fixed DMA slots. Everything the device writes is untrusted. On QEMU's `q35` and `virt` and on bhyve it is a PCI
function.

### 5.4 Loopback and `epair`

`lo0` output queues the packet to input through `netisr` (`if_simloop`), so a send never recurses into a receive.
`lo0` is attached at boot and configured as `rc.d/netif` leaves it
(`127.0.0.1/8`; bringing it up adds `::1/128` and `fe80::1%lo0/64`), with a host route to `127.0.0.1`; `rc`'s own
`ifconfig` changes the address in place. `epair` pairs deliver each other's frames, through their own queues and thread; either end can move into a VNET jail.

### 5.5 `tun` and `tap`

As FreeBSD's `if_tuntap.c` (`sys/net/src/tuntap.rs`, `kernel/src/net/tuntap.rs`).

- **Creation.** `tun`, `tap` and `vmnet` are cloners (`ifconfig tun create`) and also devfs-cloned: looking up
  `/dev/tun`, `/dev/tap`, `/dev/vmnet`, or one with a unit that has no node, makes the device and interface, for the
  privileged and with `net.link.{tun,tap}.devfs_cloning` (`tap` for anyone with `net.link.tap.user_open`). Nodes are
  `crw------- uucp:dialer`; a renamed interface's device gets an alias by the new name.
- **I/O.** One open at a time. A read takes one packet, sleeping unless non-blocking; a write is one packet (`EIO` past
  the MRU, ignored while down). `poll`, `kevent` (read: packets waiting; write: always, with the MTU), `FIOASYNC` and
  `FIOSETOWN` with `SIGIO`. The queue holds 50 (`IFQ_MAXLEN`).
- **`tun`** is `IFT_PPP`, point-to-point, `DLT_NULL`. Plain mode carries IPv4 only; `TUNSIFHEAD` puts the family before
  each packet, `TUNSLMODE` the destination. Output while closed is `EHOSTDOWN`.
- **`tap`** is Ethernet with gigabit media, active while open; writes are received only if addressed to it (or
  promiscuous). `TAPSVNETHDR` puts a virtio-net header before each frame.
- **Last close** takes the interface down and removes its addresses (not a `vmnet`'s, nor a `tap`'s with `link0`), and
  destroys it if it was made transient (`TUNSTRANSIENT`).
- Sysctls: `net.link.tun.*`, `net.link.tap.*`, `debug.if_tun_debug`.

Related interface behavior: `SIOCSIFNAME` renames (announced as departure and arrival, and to `devd` as `RENAME`);
`SIOCGIFSTATUS` comes from the driver; point-to-point addresses get a host route to the other end and reach the address
through `lo0`, with `EDESTADDRREQ` if there is no other end; IPv6 interface identifiers are 64 bits on bridges and PPP
links too.

## 6. Concurrency

- **Receive.** A receive queue runs in its interrupt thread with a budget per pass; packets go up to the socket buffer
  without changing thread. Flows hash to queues, so one connection's segments arrive on one CPU.
- **Transmit.** A sender builds the packet in its own thread and queues it on the transmit queue its flow hashes to.
- **Epoch.** Interfaces, addresses, routes, next hops and PCBs are looked up inside a network epoch section
  (`sys/epoch`), from a published view (`sys/net/src/view.rs`). Removed objects are freed after every CPU has left.
  Nothing sleeps inside a section.
- **PCB lookup.** Connected PCBs are in a fixed hash read inside the epoch (`sys/inet/src/pcbhash.rs`), as
  `in_pcblookup_hash_smr`. A found connection may be closing; the caller checks it under its own lock.
- **Locks.** One per table for writers, one per connection (FreeBSD's INP lock), one per socket buffer, taken in
  FreeBSD's order: INP, then socket buffer. Timers run under their connection's lock.
- **Timers.** TCP's retransmission, persist, keepalive, delayed-ACK and 2MSL timers are one callout per connection,
  set to the earliest deadline. ARP and ND entries expire through their table's callouts.
- **IPIs are expensive under virtualization** (about 1 µs each under bhyve), so queue and wakeup design avoids
  cross-CPU wakeups per packet.

## 7. The link layer

- **Ethernet.** Input applies the destination filter, strips VLAN tags when not offloaded, taps `bpf` and
  demultiplexes by EtherType. Output resolves the next hop's link-layer address and prepends the header.
- **ARP** (`if_ether.c`): the `lltable`, requests with FreeBSD's retransmission and hold-queue limits, replies,
  gratuitous ARP when an address is added, expiry (`net.link.ether.inet.max_age`), `arp -a` through `NET_RT_FLAGS`.
- **ND.** Solicitation and advertisement, unreachability detection, duplicate address detection, redirects, the neighbor
  cache (`ndp -a`).
- **Multicast.** Interface filters, IGMPv3 and MLDv2 as far as joining groups requires (ND's solicited-node groups,
  `IP_ADD_MEMBERSHIP`, `IPV6_JOIN_GROUP`).

## 8. IPv4 and IPv6

### 8.1 Behavior

- **Input** validates lengths, header checksum (unless offloaded) and options, then delivers or forwards
  (`net.inet.ip.forwarding`, `net.inet6.ip6.forwarding`, off by default).
- **Output** chooses the route and source address (IPv6 by the RFC 6724 policy), fragments where allowed, honors path
  MTU and leaves to software the checksum work the interface does not take.
- **Reassembly** has FreeBSD's limits (`maxfragpackets`, `maxfragsperpacket`, the `frag6` limits) and timeouts.
- **ICMP and ICMPv6.** Echo; errors with FreeBSD's rate limit (`net.inet.icmp.icmplim`); unreachable for closed UDP
  ports; fragmentation-needed and packet-too-big feed path MTU; ND and MLD.
- **SLAAC.** With `accept_rtadv` (`rtsold` sends the solicitations), prefixes and default routers are recorded and
  addresses formed as FreeBSD's defaults form them, with DAD and the valid and preferred lifetimes.
- **Raw sockets.** `SOCK_RAW` with `IP_HDRINCL`, so `ping`, `ping6`, `traceroute` and `rtsold` run unchanged.

### 8.2 IPv4

`sys/inet`'s `ip`, `icmp`, `reass`, `raw`, `igmp` and `udp`, with each VNET's protocol state (statistics, `VNET`
settings, reassembly queues, ICMP rate limits, group memberships) in the slot `Vnet::inet`. Output runs under the
interfaces' lock where it decides route, ARP and frame; frames and looped copies (simplex broadcast, multicast loopback)
are queued on the lock and leave when it is released, so nothing below re-enters it. `lo0` takes the checksum work as
FreeBSD's does (`LO_CSUM_FEATURES` on output, `LO_CSUM_SET` on input), so its UDP checksums carry only the
pseudo-header.

Header options are `sys/inet/src/ipopt.rs`, which works on the option bytes alone and never indexes without a check.
Input processes them before it decides whose the packet is, as `ip_dooptions` does: a route is recorded, a timestamp
added, and a source route followed under `net.inet.ip.sourceroute` and `accept_sourceroute` (both off, as on FreeBSD),
with `net.inet.ip.process_options` to ignore options or refuse their packets. A malformed option is answered with a
parameter problem that points at it. UDP and TCP receive the packet without its options; an ICMP reply carries the
request's recorded route and timestamps back. A socket's `IP_OPTIONS` go into every packet it sends, a source route's
first stop becoming the packet's destination, and a TCP socket's take their room out of each segment and turn
segmentation offload off.

### 8.3 IPv6

`ip6` (extension headers, `in6_selectroute`'s choices, scope zones, multicast loopback, fragmentation, forwarding),
`frag6`, `icmp6`, `nd6` (NUD states and timers in the `lltable`'s IPv6 entries, hold queue, DAD with enhanced DAD's
nonces, redirects, path MTUs), `nd6_rtr`, `mld6` (MLDv2 reports with MLDv1 fallback), `raw6`, `in6` (source selection by
`in6_selectsrc`'s rules and the policy table) and UDP.

- A link-local address carries its zone (an interface index) beside it, where FreeBSD embeds it in the address. A route
  to a link-local prefix longer than 16 bits belongs to its interface's zone.
- The interface layer reaches IPv6 through `net::In6Hooks` (resolution, an address or interface coming or going),
  called under the interfaces' lock. ND and MLD state is locked **after** that lock, never before it.
- Output takes route and source from the published view inside the epoch and takes the interfaces' lock only for the
  neighbor, so a packet filter can run without it ([pf.md §2.1](pf.md#21-ipv6-output)). What ND and MLD send while
  holding the lock is queued (`Net::later6`) and sent after release.
- One kernel thread runs IPv6's timers (neighbors, DAD, MLD fast ticks, `nd6_timer`, reassembly), sleeping to the next
  deadline.
- The node information group an address joins is named by the MD5 of the jail's host name.

## 9. Transport

### 9.1 UDP

Checksums (offloaded where possible), the socket receive control messages, broadcast and multicast delivery, and
`ICMP port unreachable` both ways. A datagram goes to the PCB its destination finds (exact, then the bound address,
then the wildcard; an IPv4 PCB before a mapped one), with the control messages the receiver asked for:
`IP_RECVDSTADDR`, `IP_RECVTTL`, `IP_RECVTOS`, `IP_RECVIF`, `IP_ORIGDSTADDR`, `IPV6_RECVPKTINFO`,
`IPV6_RECVHOPLIMIT`, `IPV6_RECVTCLASS`, `SO_TIMESTAMP`, `SO_BINTIME`. With none bound the sender gets a port
unreachable, which a connected socket sees as `ECONNREFUSED`. A datagram to a remembered destination takes a short output path
(`ip::output_cached`), which packet filter hooks disable.

### 9.2 TCP

FreeBSD's default `freebsd` stack with its `net.inet.tcp.*` defaults:

- The RFC 9293 state machine, `TIME_WAIT`, half-close, resets, urgent data, keepalives (`TCP_KEEP*`), Nagle and
  `TCP_NODELAY`.
- MSS (`mssdflt` 536), window scaling and timestamps (`rfc1323`), SACK with FreeBSD's scoreboard and loss recovery, ECN
  in server mode (`ecn.enable` 2).
- RTT and RTO as `tcp_timer.c`, with FreeBSD's minimum and slop; persist; proportional rate reduction; limited transmit.
- CUBIC (default) and NewReno behind the `cc` interface, initial window 10 segments, `net.inet.tcp.cc.*`.
- SYN cache with SYN cookies, host cache (`net.inet.tcp.hostcache.list`), path MTU discovery, delayed ACKs.
- Socket buffer autotuning (send 32 KiB, receive 64 KiB initially), TSO sized to the interface's limit, software LRO.
- `TCP_INFO`, `net.inet.tcp.stats`, the `xtcpcb` export, `tcp_functions` names, `sockstat` states.

TCP socket behavior:

- A listener's queue has `sonewconn`'s limit (half again the backlog); past it `sonewconn` refuses. `TCP_KEEPINIT`
  bounds an unfinished connect. A closed port gives `ECONNREFUSED`; a non-blocking connect returns `EINPROGRESS`.
- Half-close; `SO_LINGER` 0 resets, and any other time makes the last close wait until the peer has acknowledged
  everything (`EWOULDBLOCK` when it runs out, `EINTR` for a signal; the descriptor is gone all the same); data
  arriving after the peer closed draws a reset (then `EPIPE`); `TIME_WAIT` holds the active closer's port
  (`2 * net.inet.tcp.msl_local` on loopback); urgent data with `SIOCATMARK`.

## 10. VNET

A VNET jail (`jail -c vnet ...`) has its own `Vnet`: its own `lo0`, interfaces moved into it (`ifconfig epair0b vnet
j1`, returned to the parent when the jail goes), routes, neighbor caches, PCB tables, statistics and `VNET` sysctls.
`sys/prison` has the `vnet` parameter. FreeBSD's network tests build hosts and routers in one machine this way
(`vnet_mkjail`, `vnet_mkepair`).

## 11. Control plane

- **Routes.** Per-VNET FIBs (`net.fibs`, default 1; `setfib`, `SO_SETFIB`), shared next-hop objects, longest-prefix
  lookup in the epoch, interface, gateway, reject and blackhole routes. `net.route` dumps as `sysctl_rtsock`:
  `NET_RT_DUMP`, and `NET_RT_FLAGS` with a flag (`RTF_GATEWAY` finds the default route with its interface's
  `sockaddr_dl` as `RTAX_IFP` and source as `RTAX_IFA`) or with `RTF_LLINFO` (ARP and ND tables).
- **Routing socket.** `RTM_ADD`, `RTM_DELETE`, `RTM_CHANGE`, `RTM_GET` and the announcements (`RTM_IFINFO`,
  `RTM_NEWADDR`, `RTM_DELADDR`, `RTM_IFANNOUNCE`, route changes).
  A write is one request; its reply goes to every routing socket.
- **Netlink.** Per-VNET `NETLINK_ROUTE`: `RTM_GETLINK`, `NEWLINK`, `DELLINK`, `GETADDR`, `NEWADDR`, `DELADDR`,
  `GETROUTE` (lookup or dump), `NEWROUTE`, `DELROUTE`, `GETNEIGH`, `NEWNEIGH`, `DELNEIGH`; other types are
  `EOPNOTSUPP`. Changes need their privilege. A request is answered when written, acknowledged as `nlmsg_ack` does, with
  extended acknowledgements. Link, address and route notifications go to the groups a socket joins. `NETLINK_GENERIC`
  has its controller and the families modules add (`sys/net/src/genl.rs`).
- **Interface ioctls** (on any socket): flags, MTU, index, `SIOCGIFCONF`, groups, description, metric, FIB, media
  (`SIOCGIFMEDIA`, `SIOCGIFXMEDIA`), capabilities (`SIOCSIFCAP`), link-layer address (`SIOCSIFLLADDR`), multicast
  (`SIOCADDMULTI`), rename, VNET moves, cloning; the address ones (`SIOCAIFADDR`, `SIOCGIFADDR`, `SIOCAIFADDR_IN6`,
  `SIOCGIFAFLAG_IN6`, `SIOCGIFINFO_IN6` and their kin).
- **What programs read:** `net.routetable` also gives `NET_RT_IFLIST` and `NET_RT_IFLISTL` (for `getifaddrs(3)`);
  `net.inet.tcp.pcblist` and `net.inet.udp.pcblist` (`xinpgen`, `xinpcb`, `xtcpcb`); `kern.features.inet` and `inet6`.
- **Sysctls:** the `net.*` nodes `rc`, `netstat` and `sysctl -a` read, the statistics nodes and `netstat -m`'s counts.

## 12. `bpf` and configuration daemons

`/dev/bpf` is a cloning device with the `BIOC*` ioctls `dhclient`, `tcpdump` and `rtsold` use: buffer sizes, the
double-buffer read, immediate mode, direction filters, timestamps, data-link types. Filter programs are validated as
`bpf_validate` does and run by a host-tested classic BPF interpreter. `dhclient` and `rtsold` run unmodified; the kernel
does SLAAC.

## 13. `sendfile` and kernel TLS

- **`sendfile`** sends page-cache pages as page-backed buffers without copying, with headers and trailers,
  `SF_NODISKIO` and read-ahead, waiting for pages being read as `kern_sendfile.c` does.
- **Kernel TLS.** `TCP_TXTLS_ENABLE` and `TCP_RXTLS_ENABLE`, TLS 1.0–1.3: AES-CBC with HMAC-SHA1/256/384, AES-GCM,
  ChaCha20-Poly1305. A record is one buffer `[header][payload][trailer]`, sealed and opened in place, so a file's pages
  lent to a socket are never written; `sendfile` over TLS encrypts into new buffers. Sending seals in the sender's
  context under a per-socket lock, which keeps sequence numbers in stream order; no cipher runs under the socket's lock.
  Receiving holds ciphertext apart from the stream until a record is whole, and one `ktls` thread per CPU opens it.
  `rcv.cc` counts only readable data (like `sbavail`); TCP's window counts the rest too. `kern.ipc.tls.*` as FreeBSD.
- **Ciphers.** AES-GCM, AES-CBC and AES-XTS use AES-NI and PCLMULQDQ or the ARMv8 AES and PMULL instructions inside a
  kernel SIMD section, with constant-time software otherwise; ChaCha20-Poly1305 and the hashes are software. Host tests
  use published vectors (NIST CAVP, RFC 8439, RFC 4231); `ktls_test` is the end-to-end check.

## 14. The socket API

INET and INET6 options follow FreeBSD, including multicast options, `IP_BINDANY` (privileged), `IP_RECVIF` and
`SO_SETFIB`. See [compatibility.md](../overview/compatibility.md).

- **Accept filters** (`SO_ACCEPTFILTER`, `inet::accf`) keep a finished connection on the listener's second queue until
  enough has arrived: anything (`dataready`), the headers of a `GET` or `HEAD` (`httpready`), a whole DNS request
  (`dnsready`) or TLS record (`tlsready`). The filter is looked at when the connection is made and each time it wakes its
  readers; a full buffer ends the wait, and so does the end of the stream, except for `dnsready`. One connection more than
  the backlog may wait; then the oldest is reset. Taking the filter away does not release those that wait. Each is
  available while its module (`accf_data`, `accf_http`, `accf_dns`, `accf_tls`) is loaded; the code is the kernel's, so a
  module that goes (`net.accf.unloadable`) leaves nothing behind.
- **Sockets.** `AF_INET` and `AF_INET6`, `SOCK_DGRAM` (UDP), `SOCK_STREAM` (TCP) and `SOCK_RAW` (§8.1).
- **Bind and connect** follow `in_pcbbind_avail`, `in_pcb_lport_dest`, `in_pcbconnect` and their IPv6 twins: a wildcard
  or local address (`EADDRNOTAVAIL` otherwise); ephemeral ports from `net.inet.ip.portrange.*`, randomized, chosen by
  `IP_PORTRANGE`; reserved ports need `PRIV_NETINET_RESERVEDPORT` (`EACCES`); `EADDRINUSE` as `SO_REUSEADDR` and
  `SO_REUSEPORT` decide in FreeBSD; another user's port is refused. `IPV6_V6ONLY` (`net.inet6.ip6.v6only`, 1) decides
  whether an `AF_INET6` socket takes IPv4 as mapped addresses. The routing table decides reachability and the source.
- **Load balancing** (`SO_REUSEPORT_LB`, `sys/inet/src/lbgroup.rs`). Sockets with the option on one address, port and
  jail make a group of up to 256. The sender's address and port pick the member that a datagram or a new connection
  goes to; a TCP socket is picked once it listens, and a UDP socket leaves the group when it connects. A listener with
  the option cannot connect (`EOPNOTSUPP`). When a member closes, the others finish the handshakes it began.
  `TCP_REUSPORT_LB_NUMA` knows one memory domain.
- **Options and readiness.** `poll` and kqueue are the socket layer's generic ones. The levels are the socket's,
  `IPPROTO_IP` on `AF_INET`, `IPPROTO_IPV6` on `AF_INET6` (the other level is `EINVAL`) and `IPPROTO_TCP`; also
  `FIONREAD`, `FIONWRITE`, `FIONSPACE`.

## 15. The test network

- **QEMU** (both architectures): user-mode networking provides DHCPv4, router advertisements, DNS and outbound NAT.
- **bhyve** (the build server): a bridge `abyssnet0` with a tap per guest, dnsmasq for DHCPv4 and DNS, base's `rtadvd`,
  outbound IPv4 NAT through `pf`, IPv6 kept on the link. `tools/netlab/setup-server.sh` sets it up under `doas`
  (see [build-and-test.md](../dev/build-and-test.md)). AbyssBSD and FreeBSD guests share the bridge for
  interoperability and captures, which `tcpdump` on the host's tap records.
- **The performance peer** is the build server, over each guest's virtio-net, the same for both kernels.

## 16. Testing

### 16.1 Host

Parsers (Ethernet, ARP, IPv4, IPv6 and extension headers, ICMP, UDP, TCP and ND options, routing and netlink messages,
BPF programs) with unit and fuzz tests. TCP runs on a simulated network (`sys/tcp/src/sim.rs`): two endpoints and a link
with configurable delay, bandwidth, loss, reordering, duplication and MTU under a virtual clock, so a scenario replays
exactly. Ciphers run against published vectors.

### 16.2 kyua

`sys/net`, `sys/netinet`, `sys/netinet6`, `sys/netlink`, `sbin/ifconfig`, `sbin/route`, `sbin/ping` and
`sys/kern/ktls_test`, compared with FreeBSD's results in the same VM. Target: 95% of what passes on FreeBSD, every other
failure listed with its reason (`tests/kyua/`). Tests that skip without `scapy` are compared as FreeBSD runs them.

### 16.3 Differential captures and scenarios

`tests/net/scenarios/*.scn` holds scripted exchanges (handshake and transfer, loss and SACK, zero window, refused
connection, path MTU change, DHCP, SLAAC, ARP, ND with DAD, ICMP errors, IPv4 header options, `wg`). `cargo xtask --remote netdiff
[--freebsd] [--scenario NAME,...]` runs them against AbyssBSD and FreeBSD guests from the same peer, normalizes and
compares the captures field by field (`xtask/src/netdiff.rs`). An accepted difference is recorded with its reason.
`tests/diff/scenarios/*.sh` compare the output of the network tools on both systems.

### 16.4 Boot cases and soak

`<arch>-net` (QEMU) and `<arch>-bhyve-net` boot the reference root with networking: `dhclient` and SLAAC configure
`vtnet0`, `ping` and `ping6` reach the router, `fetch` downloads, `ssh` logs in from the host, `scp` copies a file both
ways and compares it. `cargo xtask --remote net-soak [--duration SECONDS]` runs `iperf3` over the bridge (an hour by
default) and compares what the kernel holds before and after. It is a milestone check, not a boot case.

## 17. Performance

Components, each gated on its geometric mean (within 2% of FreeBSD 15.2 on the same machine), over loopback and
virtio-net in bhyve:

| Component | Benchmarks |
|---|---|
| `tcp` | `iperf3` one stream and four, each direction; request/response latency (p50, p99) and connection rate (`ubench`); CPU time per gigabit at a fixed rate |
| `udp` | `iperf3` UDP at a fixed packet size; small-datagram rate |
| `sendfile` | A cached file over TCP, plain and over kernel TLS (AES-GCM) |

`iperf3` is FreeBSD's package, the same binary on both systems, installed in the test overlay, not in base. Both systems
negotiate the same TCP options and offloads, checked from a capture of each run. Workloads: `tests/perf/README.md`,
suite `p7`.

Current result (ratio of time to FreeBSD's, lower is better): `sendfile` 0.937, `tcp` 0.923, `udp` 0.934, all 0.927.
Figures with `pf` are in [pf.md §7](pf.md#7-performance). See also [performance.md](../dev/performance.md).

## 18. Hardware NICs

| Driver | Hardware |
|---|---|
| `virtio-net` | virtio (§5.3) |
| `igc` | Intel I225 and I226 2.5 GbE |
| `tcx` | Toshiba TC956x 2.5 GbE |
| `rge` | Realtek RTL8125, RTL8126, RTL8127 |
| `re` | Realtek RTL8168H/8111H |
| `bge` | Broadcom BCM57765 family (BCM57762) |

See [platforms.md](../hardware/platforms.md) for which machine has which.

## 19. Not built

- `ipfw`, `ipf`, `divert`, IPsec, SCTP (`sctp_*` return `ENOSYS`), CARP, `pfsync`, MAC.
- Cloned interfaces `gre`, `stf`, `ovpn`, `geneve`.
- TCP stacks other than `freebsd` (RACK, BBR), TCP offload engines, TCP Fast Open, `tcp_log`.
- `netmap`, Wi-Fi (`net80211`), InfiniBand, netgraph, multipath routing beyond `net.fibs` tables.
