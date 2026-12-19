#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Cross-build Swift's LLVM, clang and lld for an aarch64 FreeBSD host (D2a M3). Uses the host build's native
# tablegen tools (build-stdlib.sh leaves them in build/Ninja-Build/llvm-freebsd-x86_64/bin).
# Result: $B/tc-aarch64/usr/local (DESTDIR layout) and the build tree $B/b3-llvm.
set -e
. "$(dirname "$0")/env.sh"
NATIVE=$B/build/Ninja-Build/llvm-freebsd-x86_64/bin
rm -rf $B/b3-llvm
cmake -G Ninja -S $B/llvm-project/llvm -B $B/b3-llvm \
  -DCMAKE_BUILD_TYPE=Release -DLLVM_ENABLE_ASSERTIONS=OFF \
  -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ \
  -DCMAKE_SYSTEM_NAME=FreeBSD -DCMAKE_SYSTEM_PROCESSOR=aarch64 -DCMAKE_SYSROOT=$SDK \
  -DCMAKE_C_COMPILER_TARGET=$T -DCMAKE_CXX_COMPILER_TARGET=$T \
  -DCMAKE_C_FLAGS="--target=$T" -DCMAKE_CXX_FLAGS="--target=$T" \
  -DCMAKE_FIND_ROOT_PATH_MODE_PROGRAM=NEVER \
  -DLLVM_HOST_TRIPLE=$T -DLLVM_DEFAULT_TARGET_TRIPLE=$T -DLLVM_TARGET_ARCH=AArch64 \
  -DLLVM_TARGETS_TO_BUILD="AArch64" \
  -DLLVM_ENABLE_PROJECTS="clang;lld" \
  -DLLVM_NATIVE_TOOL_DIR=$NATIVE -DCLANG_TABLEGEN=$NATIVE/clang-tblgen -DLLVM_TABLEGEN=$NATIVE/llvm-tblgen \
  -DCLANG_DEFAULT_LINKER=lld -DLLVM_ENABLE_LLD=OFF \
  -DLLVM_ENABLE_ZLIB=ON -DLLVM_ENABLE_ZSTD=OFF -DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_TERMINFO=OFF \
  -DLLVM_ENABLE_LIBEDIT=OFF -DLLVM_ENABLE_LIBPFM=OFF \
  -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_DOCS=OFF \
  -DCLANG_INCLUDE_TESTS=OFF -DCLANG_ENABLE_ARCMT=OFF -DCLANG_ENABLE_STATIC_ANALYZER=OFF \
  -DLLVM_TOOL_SWIFT_BUILD=OFF -DLLVM_BUILD_LLVM_DYLIB=OFF \
  -DCMAKE_INSTALL_PREFIX=/usr/local "$@" > $B/b3-llvm.cfg.log 2>&1
ninja -C $B/b3-llvm > $B/b3-llvm.log 2>&1
DESTDIR=$B/tc-aarch64 ninja -C $B/b3-llvm install > $B/b3-llvm.install.log 2>&1
echo llvm done
