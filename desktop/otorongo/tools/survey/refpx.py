#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
#
# refpx: measure pixels in the reference screenshots (docs/PHASE1.md P1.18).
# A dependency-free PNG decoder (8-bit grey, RGB, RGBA, palette; all five
# filters; no interlace) plus a few measuring commands. Reads images as data
# only. Run with `python3 -I` on downloaded files.
#
#   refpx.py info  IMG
#   refpx.py px    IMG X Y                 one pixel, as #rrggbb
#   refpx.py row   IMG Y X0 X1             pixels along a row
#   refpx.py col   IMG X Y0 Y1             pixels down a column
#   refpx.py runs  IMG col|row N A0 A1     runs of identical colour along a line
#   refpx.py crop  IMG X Y W H OUT.png     write a crop (for viewing), scaled ×SCALE (env, default 4)
#   refpx.py period IMG X Y0 Y1            smallest repeat period of a column's colours
import struct
import sys
import zlib


def load(path):
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"{path}: not a PNG")
    pos, idat, plte, trns = 8, b"", None, None
    w = h = depth = ctype = interlace = None
    while pos < len(data):
        n, kind = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + n]
        pos += 12 + n
        if kind == b"IHDR":
            w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            plte = body
        elif kind == b"tRNS":
            trns = body
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
    if depth != 8 or interlace:
        raise SystemExit(f"{path}: unsupported (depth {depth}, interlace {interlace})")
    bpp = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]
    raw = zlib.decompress(idat)
    stride = w * bpp
    rows, prev, i = [], bytearray(stride), 0
    for _ in range(h):
        f = raw[i]
        line = bytearray(raw[i + 1:i + 1 + stride])
        i += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = prev[x]
            c = prev[x - bpp] if x >= bpp else 0
            if f == 1:
                line[x] = (line[x] + a) & 255
            elif f == 2:
                line[x] = (line[x] + b) & 255
            elif f == 3:
                line[x] = (line[x] + ((a + b) >> 1)) & 255
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[x] = (line[x] + pr) & 255
        rows.append(bytes(line))
        prev = line

    def rgb(x, y):
        r = rows[y]
        if ctype == 2:
            return tuple(r[x * 3:x * 3 + 3])
        if ctype == 6:
            return tuple(r[x * 4:x * 4 + 3])
        if ctype == 0:
            g = r[x]
            return (g, g, g)
        if ctype == 4:
            g = r[x * 2]
            return (g, g, g)
        k = r[x]
        return tuple(plte[k * 3:k * 3 + 3])

    return w, h, ctype, rgb


def hexc(c):
    return "#%02x%02x%02x" % c


def write_png(path, w, h, pix, scale):
    out = bytearray()
    for y in range(h * scale):
        out.append(0)
        for x in range(w * scale):
            out += bytes(pix(x // scale, y // scale))
    chunk = lambda k, b: struct.pack(">I", len(b)) + k + b + struct.pack(">I", zlib.crc32(k + b) & 0xffffffff)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w * scale, h * scale, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(out), 9)) + chunk(b"IEND", b"")
    open(path, "wb").write(png)


def main(a):
    import os
    cmd, img = a[0], a[1]
    w, h, ctype, rgb = load(img)
    if cmd == "info":
        print(f"{w}x{h} colour-type {ctype}")
    elif cmd == "px":
        print(hexc(rgb(int(a[2]), int(a[3]))))
    elif cmd == "row":
        y, x0, x1 = map(int, a[2:5])
        print(" ".join(f"{x}:{hexc(rgb(x, y))}" for x in range(x0, x1 + 1)))
    elif cmd == "col":
        x, y0, y1 = map(int, a[2:5])
        print("\n".join(f"{y}:{hexc(rgb(x, y))}" for y in range(y0, y1 + 1)))
    elif cmd == "runs":
        kind, n, a0, a1 = a[2], int(a[3]), int(a[4]), int(a[5])
        at = (lambda t: rgb(n, t)) if kind == "col" else (lambda t: rgb(t, n))
        start, cur = a0, at(a0)
        for t in range(a0 + 1, a1 + 2):
            c = at(t) if t <= a1 else None
            if c != cur:
                print(f"{start}..{t - 1} ({t - start}) {hexc(cur)}")
                start, cur = t, c
    elif cmd == "crop":
        x, y, cw, ch = map(int, a[2:6])
        scale = int(os.environ.get("SCALE", "4"))
        write_png(a[6], cw, ch, lambda px, py: rgb(x + px, y + py), scale)
        print(f"wrote {a[6]} ({cw}x{ch} ×{scale})")
    elif cmd == "period":
        x, y0, y1 = map(int, a[2:5])
        seq = [rgb(x, y) for y in range(y0, y1 + 1)]
        for p in range(1, len(seq) // 2 + 1):
            if all(seq[i] == seq[i + p] for i in range(len(seq) - p)):
                print(f"period {p}: " + " ".join(hexc(c) for c in seq[:p]))
                return
        print("no exact period")
    else:
        raise SystemExit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
