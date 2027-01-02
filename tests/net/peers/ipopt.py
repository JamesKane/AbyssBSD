# SPDX-License-Identifier: BSD-2-Clause
"""ip-options: packets with IPv4 header options, one at a time. The guest
starts with an echo of its own that asks for the route to be recorded,
which this machine's kernel answers, and which tells the script where the
guest is. Each probe after it is sent once the guest has been quiet.
"""

import struct

from scapy.all import IP, Ether, Raw, conf, get_if_hwaddr, sniff

from peer import IFACE, ME, cksum, fail

QUIET = 0.5
PORT = 7010
NOP, RR, TS, LSRR = 1, 7, 68, 131

conf.verb = 0
mac = get_if_hwaddr(IFACE)
sock = conf.L2socket(iface=IFACE, filter=f"ip and dst host {ME}")
print("peer: ready", flush=True)

got = sniff(
    opened_socket=sock,
    count=1,
    timeout=20,
    lfilter=lambda p: IP in p and p[IP].proto == 1 and bytes(p[IP].payload)[0] == 8,
)
if not got:
    fail("no echo request from the guest")
guest_mac, guest = got[0][Ether].src, got[0][IP].src


def addr(a):
    return bytes(int(x) for x in a.split("."))


def quiet():
    while sniff(opened_socket=sock, count=1, timeout=QUIET):
        pass


def send(proto, options, payload):
    """One packet to the guest with `options` (a multiple of four bytes)."""
    assert len(options) % 4 == 0
    hl = 20 + len(options)
    head = struct.pack(
        "!BBHHHBBH4s4s",
        0x40 | hl // 4,
        0,
        hl + len(payload),
        0x1234,
        0,
        64,
        proto,
        0,
        addr(ME),
        addr(guest),
    )
    head += options
    head = head[:10] + struct.pack("!H", cksum(head)) + head[12:]
    sock.send(Ether(src=mac, dst=guest_mac, type=0x0800) / Raw(head + payload))
    quiet()


def echo(seq):
    body = struct.pack("!HH", 0x4242, seq) + bytes(range(16))
    return struct.pack("!BBH", 8, 0, cksum(struct.pack("!BBH", 8, 0, 0) + body)) + body


def pseudo(proto, segment):
    return addr(ME) + addr(guest) + struct.pack("!BBH", 0, proto, len(segment))


quiet()
# A route to record, with room for two addresses.
send(1, bytes([NOP, RR, 11, 4]) + bytes(8), echo(1))
# A full one.
send(1, bytes([NOP, RR, 7, 8]) + addr(ME), echo(2))
# Timestamps: one asked of another host, and a full list.
send(1, bytes([TS, 12, 5, 3]) + addr("10.77.0.99") + bytes(4), echo(3))
send(1, bytes([TS, 8, 9, 0x20, 0, 0, 0, 1]), echo(4))
# A timestamp with the guest's address.
send(1, bytes([TS, 12, 5, 1]) + bytes(8), echo(5))
# A source route that ends at the guest.
send(1, bytes([NOP, LSRR, 7, 8]) + addr("10.77.0.99"), echo(6))
# One that goes on through it.
send(1, bytes([NOP, LSRR, 7, 4]) + addr("10.77.0.1"), echo(7))
# An option longer than the header.
send(1, bytes([RR, 12, 4, 0]), echo(8))
# An option the guest does not know.
send(1, bytes([30, 4, 9, 9]), echo(9))
# UDP and TCP to a closed port, a route recorded in each.
rr = bytes([NOP, RR, 7, 4]) + bytes(4)
udp = struct.pack("!HHHH", PORT, PORT, 12, 0) + b"opts"
udp = udp[:6] + struct.pack("!H", cksum(pseudo(17, udp) + udp)) + udp[8:]
send(17, rr, udp)
tcp = struct.pack("!HHIIBBHHH", PORT, PORT, 0x10000000, 0, 0x50, 0x02, 65535, 0, 0)
tcp = tcp[:16] + struct.pack("!H", cksum(pseudo(6, tcp) + tcp)) + tcp[18:]
send(6, rr, tcp)
print("peer: done", flush=True)
