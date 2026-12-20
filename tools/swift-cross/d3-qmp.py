#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
# QEMU monitor helper for the D3 guest runs (docs/d3/AARCH64.md): screendump of a display device, keys, absolute pointer, click.
# QDEV=video0 sends input to the virtio keyboard and tablet; without it, to the USB ones. The socket path is S below.
# usage: qmp.py screendump FILE [DEVICE]   |  qmp.py key KEY... | qmp.py move X Y | qmp.py click | qmp.py raw JSON
import json, socket, sys, time
S = "/run/user/1000/d3a.qmp"
def conn():
    s = socket.socket(socket.AF_UNIX); s.connect(S); f = s.makefile("rw")
    f.readline(); f.write('{"execute":"qmp_capabilities"}\n'); f.flush(); f.readline()
    return f
def cmd(f, name, args=None):
    f.write(json.dumps({"execute": name, "arguments": args or {}}) + "\n"); f.flush()
    while True:
        r = json.loads(f.readline())
        if "return" in r or "error" in r: return r
import os
def ev(f, events, dev=os.environ.get("QDEV")):
    a = {"events": events}
    if dev: a["device"] = dev
    return cmd(f, "input-send-event", a)
f = conn(); a = sys.argv[1:]
if a[0] == "screendump":
    args = {"filename": a[1]}
    if len(a) > 2: args["device"] = a[2]
    print(cmd(f, "screendump", args))
elif a[0] == "key":
    keys = [{"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": k}}} for k in a[1:]]
    print(ev(f, keys)); time.sleep(0.15)
    print(ev(f, [dict(e, data=dict(e["data"], down=False)) for e in reversed(keys)]))
elif a[0] == "move":  # absolute, 0..32767
    x, y = int(a[1]), int(a[2])
    print(ev(f, [{"type": "abs", "data": {"axis": "x", "value": x}}, {"type": "abs", "data": {"axis": "y", "value": y}}]))
elif a[0] == "click":
    b = a[1] if len(a) > 1 else "left"
    print(ev(f, [{"type": "btn", "data": {"down": True, "button": b}}])); time.sleep(0.1)
    print(ev(f, [{"type": "btn", "data": {"down": False, "button": b}}]))
elif a[0] == "raw":
    print(cmd(f, a[1], json.loads(a[2]) if len(a) > 2 else None))
