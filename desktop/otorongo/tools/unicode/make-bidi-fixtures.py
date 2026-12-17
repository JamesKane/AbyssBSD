#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
#
# Samples Unicode's conformance files into the small fixtures the bidi tests
# read (every case runs in well under a second). Deterministic: the same UCD
# gives the same bytes.
#
#   tools/unicode/make-bidi-fixtures.py /usr/share/unicode/ucd Packages/otorongo-text/Tests/OtoTextModelTests/Fixtures/bidi
#
# BidiTest.txt and BidiCharacterTest.txt are © Unicode, Inc., under the Unicode
# License v3 (https://www.unicode.org/terms_of_use.html); the samples keep that
# notice. The full files are run by hand (docs/PHASE6.md, S5 bidi).
import os, re, sys

ucd, out = sys.argv[1], sys.argv[2]
NOTICE = ("# A sample of %s (Unicode %s).\n"
          "# © Unicode, Inc. Used under the Unicode License v3: https://www.unicode.org/terms_of_use.html\n")

def version(path):
    return re.search(r"-([0-9.]+)\.txt", open(path).readline()).group(1)

# BidiCharacterTest: the hand-written cases at the top (the first 250 data
# lines) and every 50th after that.
p = os.path.join(ucd, "BidiCharacterTest.txt")
lines = [l for l in open(p, encoding="utf-8").read().splitlines() if l and not l.startswith("#")]
with open(os.path.join(out, "BidiCharacterTest.sample.txt"), "w", encoding="utf-8") as f:
    f.write(NOTICE % ("BidiCharacterTest.txt", version(p)))
    for i, l in enumerate(lines):
        if i < 250 or i % 50 == 0: f.write(l + "\n")

# BidiTest: every 400th data line, each with the @Levels and @Reorder lines
# that govern it; the first 100 data lines (the shortest) all.
p = os.path.join(ucd, "BidiTest.txt")
with open(os.path.join(out, "BidiTest.sample.txt"), "w", encoding="utf-8") as f:
    f.write(NOTICE % ("BidiTest.txt", version(p)))
    n = 0
    lev = reo = ""
    emitted = (None, None)
    for l in open(p, encoding="utf-8").read().splitlines():
        if l.startswith("@Levels:"): lev = l; continue
        if l.startswith("@Reorder:"): reo = l; continue
        if not l or l.startswith("#") or l.startswith("@"): continue
        if n < 100 or n % 400 == 0:
            if emitted != (lev, reo):
                f.write(lev + "\n" + reo + "\n"); emitted = (lev, reo)
            f.write(l + "\n")
        n += 1
