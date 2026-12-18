#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Print the static evidence for spike (c) from a build.sh output directory.
set -eu
OUT=$1
for ARCH in x86_64 arm64; do
  O=$OUT/$ARCH
  echo "===== $ARCH"
  echo "-- ObjC classes exported by libAppKitSlice.dylib"
  llvm-nm -gU "$O/libAppKitSlice.dylib" | grep -E 'OBJC_(META)?CLASS' | awk '{print $3}'
  echo "-- selectors in __objc_methname"
  llvm-objcopy --dump-section=__TEXT,__objc_methname="$O/methname.bin" "$O/libAppKitSlice.dylib" /dev/null
  tr '\0' '\n' < "$O/methname.bin" | grep -vE '^$|^[@v:Bcq0-9{T.]' | tr '\n' ' '; echo
  echo "-- dylibs libAppKitSlice links"
  llvm-objdump --macho --dylibs-used "$O/libAppKitSlice.dylib" | tail -n +3
  echo "-- undefined symbols libAppKitSlice imports"
  llvm-nm -u --format=just-symbols "$O/libAppKitSlice.dylib" | grep -vE '^_\$s' | tr '\n' ' '; echo
  echo "   + $(llvm-nm -u --format=just-symbols "$O/libAppKitSlice.dylib" | grep -cE '^_\$s') Swift-mangled stdlib/runtime symbols (libswiftCore, libswift_Concurrency)"
  echo "-- the ObjC caller's class imports and where they bind"
  llvm-objdump --macho --chained-fixups "$O/caller" | grep -E 'lib_ordinal|name_offset' | paste - - \
    | sed -E 's/.*\(([^)]*)\).*\(([^)]*)\).*/\2 -> \1/' | grep -E 'OBJC_|objc_'
done
