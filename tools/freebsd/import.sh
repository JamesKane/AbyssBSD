#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Writes contrib/freebsd: the self-contained C of FreeBSD release/15.1.0 that zfs.ko compiles,
# unchanged (ADR-0038 decision 7), and contrib/openzfs-abyss/freebsd-files.txt, its sources.
#
# Every file is named here, and each must carry a BSD, ISC or public domain grant. The XDR
# routines are the C library's, which Oracle relicensed in 2010: the kernel's copies in sys/xdr
# still carry Sun's licence, which limits redistribution. Their memory stream is derived, not
# imported (modules/zfs/c/xdr_mem.c): the kernel's header asks more of it.
set -eu
top=$(cd "$(dirname "$0")/../.." && pwd)
src=${FREEBSD_SRC:-$HOME/Projects/OS/freebsd-src}
tag=release/15.1.0

sources="
lib/libc/xdr/xdr.c
lib/libc/xdr/xdr_array.c
sys/crypto/skein/skein.c
sys/crypto/skein/skein_block.c
sys/kern/subr_sbuf.c
sys/kern/subr_scanf.c
sys/sys/sbuf.h
sys/libkern/explicit_bzero.c
sys/libkern/memchr.c
sys/libkern/qsort.c
sys/libkern/strcat.c
sys/libkern/strchr.c
sys/libkern/strcmp.c
sys/libkern/strcpy.c
sys/libkern/strcspn.c
sys/libkern/strlcat.c
sys/libkern/strlcpy.c
sys/libkern/strncmp.c
sys/libkern/strnlen.c
sys/libkern/strrchr.c
sys/libkern/strspn.c
sys/libkern/strstr.c
sys/libkern/strtol.c
sys/libkern/strtoq.c
sys/libkern/strtoul.c
sys/libkern/strtouq.c
"
headers="
sys/crypto/skein/skein.h
sys/crypto/skein/skein_debug.h
sys/crypto/skein/skein_freebsd.h
sys/crypto/skein/skein_iv.h
sys/crypto/skein/skein_port.h
sys/rpc/types.h
sys/rpc/xdr.h
"

rm -rf "$top/contrib/freebsd"
mkdir -p "$top/contrib/freebsd"
# shellcheck disable=SC2086
git -C "$src" archive "$tag" $sources $headers | tar -x -C "$top/contrib/freebsd"

for f in $sources $headers; do
    head=$(sed -n 1,60p "$top/contrib/freebsd/$f")
    case $f in
    # Its grant is in the file it is generated from.
    sys/crypto/skein/skein_iv.h) continue ;;
    esac
    if echo "$head" | grep -qE 'not authorized|GNU General|Common Development'; then
        echo "$f: not a licence to import" >&2
        exit 1
    fi
    echo "$head" | grep -qiE 'Redistribution and use|public domain|Permission to use, copy, modify' || {
        echo "$f: no licence grant found" >&2
        exit 1
    }
done

{
    echo "# FreeBSD's sources that zfs.ko compiles (tools/freebsd/import.sh)."
    for f in $sources; do case $f in *.c) echo "$f" ;; esac; done
} >"$top/contrib/openzfs-abyss/freebsd-files.txt"
{
    echo "Files of FreeBSD $tag, unchanged, each under its own licence: tools/freebsd/import.sh."
    echo "freebsd-src commit $(git -C "$src" rev-parse "$tag^{commit}")"
} >"$top/contrib/freebsd/IMPORT"
