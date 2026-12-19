#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Collect the cross-built test bundles of every Otorongo package (built by build-package.sh into
# $B/otopk/nn-<package>) and the shared libraries they need, into otorongo-aarch64.tar for the guest.
# Libraries: the closure of DT_NEEDED over the Swift runtime and the aarch64 package prefix.
set -e
. "$(dirname "$0")/env.sh"
cd $B
PK=$B/pkgprefix/usr/local/lib; SW=$SDK/usr/lib/swift/freebsd/aarch64; SYS=$SDK/usr/lib
needed() { readelf -d "$1" 2>/dev/null | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'; }
rm -rf otopk/stage libs-need pk2; mkdir -p otopk/stage libs-need pk2/opt
for p in ${PKGS:-platform ipc coregraphics text appearance services appkit apps shell integration devtools windowserver samples}; do
  d=otopk/nn-$p/aarch64-unknown-freebsd/debug; mkdir -p otopk/stage/$p
  (cd $d && for f in *; do case $f in *.build|*.product|*.derived|ModuleCache|Modules|index|description.json|*.txt|*.swiftmodule|*.swiftdoc|*.json|*.o) ;; *) cp -R $f $B/otopk/stage/$p/ ;; esac; done)
done
: > todo; : > seen
for f in $(find otopk/stage -type f -perm -u+x); do file $f | grep -q 'ELF.*aarch64' && echo $f >> todo; done
while [ -s todo ]; do
  f=$(head -1 todo); sed -i '' 1d todo
  for n in $(needed $f); do
    grep -qx "$n" seen && continue; echo $n >> seen
    for dir in $SW $PK $B/stage2/lib $B/stage2/lib/swift/freebsd; do
      if [ -e $dir/$n ]; then p=$(readlink -f $dir/$n); cp -n $p libs-need/$n; echo $p >> todo; break; fi
    done
  done
done
sort seen | while read n; do [ -e libs-need/$n ] || [ -e $SYS/$n ] || echo "not found (the guest's base should have it): $n"; done
cp -R otopk/stage pk2/opt/otorongo; cp -R libs-need pk2/opt/otorongo-libs
tar -C pk2 -cf otorongo-aarch64.tar opt
