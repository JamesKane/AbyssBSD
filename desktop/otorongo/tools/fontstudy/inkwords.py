#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE1 P1.10 font study: find dark text in a region of a reference image
# and report each word's ink box and each glyph blob's rows.
#   inkwords.py IMG X0 Y0 X1 Y1 [THRESH=170] [WORDGAP=4]
# Ink = luminance below THRESH (dark text on a light ground).
import os
import sys
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "survey"))
import refpx  # noqa: E402


def lum(p):
    return 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]


def main(a):
    img, x0, y0, x1, y1 = a[0], *map(int, a[1:5])
    th = float(a[5]) if len(a) > 5 else 170
    gap = int(a[6]) if len(a) > 6 else 4
    w, h, _, rgb = refpx.load(img)
    cache = {}
    def ink(x, y):
        k = (x, y)
        if k not in cache:
            cache[k] = lum(rgb(x, y)) < th
        return cache[k]
    cols = [x for x in range(x0, x1) if any(ink(x, y) for y in range(y0, y1))]
    words, cur = [], []
    for x in cols:
        if cur and x - cur[-1] > gap:
            words.append(cur); cur = []
        cur.append(x)
    if cur: words.append(cur)
    for wc in words:
        rows = [y for y in range(y0, y1) if any(ink(x, y) for x in wc)]
        # glyph blobs: runs of ink columns
        blobs, b = [], []
        for x in range(wc[0], wc[-1] + 1):
            if any(ink(x, y) for y in range(y0, y1)):
                b.append(x)
            elif b:
                blobs.append(b); b = []
        if b: blobs.append(b)
        bl = []
        for bb in blobs:
            r = [y for y in range(y0, y1) if any(ink(x, y) for x in bb)]
            bl.append(f"{bb[0]}-{bb[-1]}:y{r[0]}-{r[-1]}")
        print(f"word x{wc[0]}-{wc[-1]} (w{wc[-1]-wc[0]+1}) y{rows[0]}-{rows[-1]} blobs {' '.join(bl)}")


if __name__ == "__main__":
    main(sys.argv[1:])
