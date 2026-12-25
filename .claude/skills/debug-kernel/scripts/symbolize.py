#!/usr/bin/env python3
# SPDX-License-Identifier: BSD-2-Clause
"""Names the raw kernel addresses in a boot log.

    symbolize.py LOG KERNEL [--all]

LOG is a file, or - for standard input. KERNEL is the image that booted,
target/[ktest/]<target>/<profile>/out/kernel. Prints the lines that hold kernel
addresses with no name beside them, each followed by what the addresses are; --all
prints every line. The slide is taken from the log, and changes where the log has
another boot's.
"""

import os
import re
import subprocess
import sys

SLIDE = re.compile(r"slide (0x[0-9a-f]+)")
ADDRESS = re.compile(r"\b0x(ffffffff[89a-f][0-9a-f]{7})\b")
NAMED = re.compile(r"0xffffffff[89a-f][0-9a-f]{7} [A-Za-z_<]\S*.*\+0x[0-9a-f]+")


def text_ranges(kernel):
    """The executable segments, so data addresses are not given a function's name."""
    out = subprocess.run(
        ["llvm-readelf", "-lW", kernel], capture_output=True, text=True, check=True
    ).stdout
    ranges = []
    for line in out.splitlines():
        f = line.split()
        if f and f[0] == "LOAD" and "E" in f[6:-1]:
            start = int(f[2], 16)
            ranges.append((start, start + int(f[5], 16)))
    return ranges


def main():
    args = [a for a in sys.argv[1:] if a != "--all"]
    every = "--all" in sys.argv[1:]
    if len(args) != 2:
        sys.exit(__doc__)
    log, kernel = args
    if log == "-":
        data = sys.stdin.buffer.read()
    else:
        with open(log, "rb") as f:
            data = f.read()
        if os.path.getmtime(kernel) > os.path.getmtime(log):
            print(
                "symbolize: WARNING: the kernel is newer than the log. Unless it is the one that"
                " booted, these names are wrong, however right they look.",
                file=sys.stderr,
            )
    lines = data.decode(errors="replace").splitlines()

    ranges = text_ranges(kernel)
    slide = None
    found = []  # line, and its (address, link address) pairs
    for line in lines:
        pairs = []
        if m := SLIDE.search(line):
            slide = int(m[1], 16)
        elif slide is not None and not NAMED.search(line):
            for a in ADDRESS.findall(line):
                at = int(a, 16) - slide
                if any(lo <= at < hi for lo, hi in ranges):
                    pairs.append((a, at))
        found.append((line, pairs))
    if slide is None:
        sys.exit("symbolize: the log names no slide")

    wanted = sorted({at for _, pairs in found for _, at in pairs})
    names = {}
    if wanted:
        out = subprocess.run(
            ["llvm-addr2line", "-f", "-i", "-C", "-a", "-e", kernel],
            input="".join(f"{at:#x}\n" for at in wanted),
            capture_output=True,
            text=True,
            check=True,
        ).stdout
        at = None
        for line in out.splitlines():
            if re.fullmatch(r"0x[0-9a-f]+", line):
                at = int(line, 16)
                names[at] = []
            else:
                names[at].append(line)

    for line, pairs in found:
        if pairs or every:
            print(line)
        for a, at in pairs:
            frames = names.get(at, [])
            # Innermost first: a function, then its file and line.
            for i in range(0, len(frames) - 1, 2):
                lead = f"    0x{a}" if i == 0 else "    " + " " * 11 + "inlined"
                where = re.sub(r"^.*/lib/rustlib/src/rust/", "", frames[i + 1])
                print(f"{lead} {frames[i]} at {where}")


main()
