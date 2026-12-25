#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Writes contrib/openzfs: the portable OpenZFS sources and FreeBSD's ZFS platform headers of
# release/15.2.0, unchanged (docs/storage/zfs.md §2), and contrib/openzfs-abyss/files.txt, the C files of
# FreeBSD's zfs.ko build that are compiled here.
#
# include/os/freebsd/spl, include/os/linux and module/os/linux are never extracted: they hold
# files offered under the GNU General Public License only.
set -eu
top=$(cd "$(dirname "$0")/../.." && pwd)
src=${FREEBSD_SRC:-$HOME/Projects/OS/freebsd-src}
tag=release/15.2.0
z=sys/contrib/openzfs
tmp=$(mktemp -d "$top/build/openzfs.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

paths=""
for d in zfs zcommon icp nvpair avl unicode lua zstd; do paths="$paths $z/module/$d"; done
paths="$paths $z/include/sys $z/include/os/freebsd/zfs"
# Of FreeBSD's porting layer, what stands alone: the lists and the string wrappers.
spl="list.c spl_string.c spl_sunddi.c"
for f in $spl; do paths="$paths $z/module/os/freebsd/spl/$f"; done
# And of FreeBSD's ZFS layer, the files of the encryption's on-disk format, which use the platform
# only through freebsd_crypto.h (modules/zfs/src/os/crypto.rs is what stands under it). FreeBSD's
# hkdf.c replaces the portable one, which asks the illumos crypto framework.
zfsos="zio_crypt.c hkdf.c"
for f in $zfsos; do paths="$paths $z/module/os/freebsd/zfs/$f"; done
paths="$paths $z/COPYRIGHT $z/LICENSE $z/NOTICE $z/META $z/AUTHORS"
loose=$(git -C "$src" ls-tree "$tag" "$z/include/" | awk '$2 == "blob" {print $4}')
git -C "$src" archive "$tag" $paths $loose sys/modules/zfs/Makefile | tar -x -C "$tmp"

# A file whose only licence is the GPL must not be here.
bad=$(grep -rIl 'SPDX-License-Identifier:.*GPL' "$tmp" |
    while read -r f; do
        grep -m1 'SPDX-License-Identifier:' "$f" | grep -qE ' OR |CDDL|BSD|MIT' || echo "$f"
    done)
if [ -n "$bad" ]; then
    echo "files under the GPL only:" >&2
    echo "$bad" >&2
    exit 1
fi

# The list of files: the SRCS of FreeBSD's build, less its operating-system files, its assembly
# and its vectorized C.
python3 -I - "$tmp" >"$top/contrib/openzfs-abyss/files.txt" <<'PY'
import os, re, sys
top = sys.argv[1]
module = os.path.join(top, "sys/contrib/openzfs/module")
text = open(os.path.join(top, "sys/modules/zfs/Makefile")).read().replace("\\\n", " ")
paths = re.search(r"^\.PATH:(.*)$", text, re.M).group(1).split()
dirs = [p.replace("${SRCDIR}/", "") for p in paths]
depth, names = 0, []
for line in text.splitlines():
    if line.startswith(".if"):
        depth += 1
    elif line.startswith(".endif"):
        depth -= 1
    elif depth == 0 and line.startswith("SRCS"):
        names += line.split("=", 1)[1].split()
simd = re.compile(r"_(sse2|sse41|ssse3|avx2|avx512\w*|sse|intel)\.c$")
for n in names:
    if not n.endswith(".c") or simd.search(n) or n == "hkdf.c":
        continue
    found = [d for d in dirs if os.path.isfile(os.path.join(module, d, n))]
    found = [d for d in found if not d.startswith("os/")]
    if found:
        print(f"{found[0]}/{n}")
PY
for f in $spl; do echo "os/freebsd/spl/$f"; done >>"$top/contrib/openzfs-abyss/files.txt"
for f in $zfsos; do echo "os/freebsd/zfs/$f"; done >>"$top/contrib/openzfs-abyss/files.txt"

rm -rf "$top/contrib/openzfs"
mv "$tmp/$z" "$top/contrib/openzfs"
{
    echo "OpenZFS as FreeBSD $tag has it, unchanged: tools/openzfs/import.sh."
    echo "freebsd-src commit $(git -C "$src" rev-parse "$tag^{commit}")"
    grep -E '^(Version|License):' "$top/contrib/openzfs/META"
} >"$top/contrib/openzfs/IMPORT"
echo "$(wc -l <"$top/contrib/openzfs-abyss/files.txt") files to compile"
