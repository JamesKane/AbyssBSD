#!/usr/bin/env python3
# usage: qmp.py shot FILE.png | key DEV KEYNAME... | move DEV X Y (absolute 0..32767) | click DEV [left|right]
import socket, json, sys, subprocess, os, time
S = "/run/user/1000/d3-amd64.qmp"
def conn():
    s = socket.socket(socket.AF_UNIX); s.connect(S); f = s.makefile("rw")
    f.readline(); return s, f
def cmd(f, name, **a):
    f.write(json.dumps({"execute": name, "arguments": a}) + "\n"); f.flush()
    while True:
        r = json.loads(f.readline())
        if "return" in r or "error" in r: return r
def hold(f, dev, evs):
    return cmd(f, "input-send-event", device=dev, events=evs)
s, f = conn(); cmd(f, "qmp_capabilities")
a = sys.argv[1:]
if a[0] == "shot":
    ppm = a[1] + ".ppm"; print(cmd(f, "screendump", filename=ppm, format="ppm") if False else cmd(f, "screendump", filename=os.path.abspath(ppm)))
    subprocess.check_call(["magick", ppm, a[1]]); os.unlink(ppm)
elif a[0] == "key":
    dev = a[1]
    for k in a[2:]:
        keys = [{"type":"qcode","data":x} for x in k.split("+")]
        print(hold(f, dev, [{"type":"key","data":{"down":True,"key":x}} for x in keys])); time.sleep(0.1)
        print(hold(f, dev, [{"type":"key","data":{"down":False,"key":x}} for x in reversed(keys)])); time.sleep(0.2)
elif a[0] == "move":
    dev = a[1]; x, y = int(a[2]), int(a[3])
    print(hold(f, dev, [{"type":"abs","data":{"axis":"x","value":x}},{"type":"abs","data":{"axis":"y","value":y}}]))
elif a[0] == "click":
    dev = a[1]; b = a[2] if len(a) > 2 else "left"
    print(hold(f, dev, [{"type":"btn","data":{"down":True,"button":b}}])); time.sleep(0.1)
    print(hold(f, dev, [{"type":"btn","data":{"down":False,"button":b}}]))
if a[0] == "rel":
    dev = a[1]; dx, dy = int(a[2]), int(a[3])
    print(hold(f, dev, [{"type":"rel","data":{"axis":"x","value":dx}},{"type":"rel","data":{"axis":"y","value":dy}}]))
