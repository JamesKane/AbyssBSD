# SPDX-License-Identifier: BSD-2-Clause
"""FreeBSD's own wg(4) at the other end of the guest's: answers its handshake,
then, once the guest asks for it over TCP port 7009, begins one itself."""

import socket
import subprocess
import sys

KEY = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI="
GUEST_KEY = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="


def run(*args, **more):
    return subprocess.run(args, check=True, text=True, **more)


def pings(*args):
    r = subprocess.run(["ping", "-q", "-n", "-t", "10", *args, "10.9.0.2"], capture_output=True, text=True)
    print("peer:", args, r.stdout)
    return r.returncode == 0


guest = run("wg", "pubkey", input=GUEST_KEY + "\n", stdout=subprocess.PIPE).stdout.strip()
subprocess.run(["kldload", "-n", "if_wg"], check=False)
run("ifconfig", "wg0", "create")
run("wg", "set", "wg0", "listen-port", "1002", "private-key", "/dev/stdin", "peer", guest,
    "allowed-ips", "10.9.0.2/32", input=KEY + "\n")
run("ifconfig", "wg0", "inet", "10.9.0.1/24", "up")
server = socket.create_server(("10.77.0.2", 7009))
server.settimeout(50)
print("peer: ready", flush=True)
ok = False
try:
    conn, (addr, _) = server.accept()
    run("ifconfig", "wg0", "down")
    run("wg", "set", "wg0", "peer", guest, "endpoint", addr + ":1001")
    run("ifconfig", "wg0", "up")
    ok = pings("-c", "2", "-s", "1000") and pings("-c", "1", "-s", "3000")
    conn.close()
except OSError as e:
    print("peer:", e)
finally:
    run("ifconfig", "wg0", "destroy")
sys.exit(0 if ok else 1)
