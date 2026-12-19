#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Cross-build the Swift compiler (swift-frontend and friends) for an aarch64 FreeBSD host (D2a M3).
# Needs build-stdlib.sh (native tools, aarch64 standard library) and build-llvm.sh done first.
# Result: $B/tc-aarch64/usr/local (DESTDIR layout), build tree $B/b3-swift.
set -e
. "$(dirname "$0")/env.sh"
NATIVE_LLVM=$B/build/Ninja-Build/llvm-freebsd-x86_64/bin
NATIVE_SWIFT=$B/build/Ninja-Build/swift-freebsd-x86_64/bin
# The native compiler's own libraries (the unsuffixed lib/swift/freebsd holds mixed architectures).
export LD_LIBRARY_PATH=$B/build/Ninja-Build/swift-freebsd-x86_64/lib/swift/freebsd/x86_64
# A resource directory for the aarch64 links: the native tree's, with the unsuffixed libraries of lib/swift/freebsd
# (which are the host's, x86_64) replaced by the aarch64 ones, because the driver searches that directory first.
NR=$B/build/Ninja-Build/swift-freebsd-x86_64/lib/swift
RC=$B/res-cross
rm -rf $RC; mkdir -p $RC
for d in $(ls $NR); do [ "$d" = freebsd ] || ln -s $NR/$d $RC/$d; done
mkdir -p $RC/freebsd
for f in $(ls $NR/freebsd); do case $f in *.so|*.a|aarch64|x86_64) ;; *) ln -s $NR/freebsd/$f $RC/freebsd/$f ;; esac; done
cp $NR/freebsd/aarch64/*.so $NR/freebsd/aarch64/*.a $RC/freebsd/
ln -s $NR/freebsd/aarch64 $RC/freebsd/aarch64
# cmark, which the compiler links
rm -rf $B/b3-cmark
cmake -G Ninja -S $B/cmark -B $B/b3-cmark -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ -DCMAKE_SYSTEM_NAME=FreeBSD -DCMAKE_SYSTEM_PROCESSOR=aarch64 \
  -DCMAKE_SYSROOT=$SDK -DCMAKE_C_COMPILER_TARGET=$T -DCMAKE_CXX_COMPILER_TARGET=$T \
  -DCMARK_TESTS=OFF -DCMARK_SHARED=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON > $B/b3-cmark.cfg.log 2>&1
ninja -C $B/b3-cmark > $B/b3-cmark.log 2>&1
rm -rf $B/b3-swift
cmake -G Ninja -S $B/swift -B $B/b3-swift -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ \
  -DCMAKE_Swift_COMPILER=$NATIVE_SWIFT/swiftc -DCMAKE_Swift_COMPILER_WORKS=TRUE \
  -DCMAKE_SYSTEM_NAME=FreeBSD -DCMAKE_SYSTEM_PROCESSOR=aarch64 -DCMAKE_SYSROOT=$SDK \
  -DCMAKE_C_COMPILER_TARGET=$T -DCMAKE_CXX_COMPILER_TARGET=$T -DCMAKE_Swift_COMPILER_TARGET=$T \
  "-DCMAKE_Swift_FLAGS=-sdk $SDK -resource-dir $RC" -DCMAKE_FIND_ROOT_PATH_MODE_PROGRAM=NEVER \
  -DUUID_LIBRARY=$B/pkgprefix/usr/local/lib/libuuid.so -DUUID_INCLUDE_DIR=$B/pkgprefix/usr/local/include \
  "-DCMAKE_EXE_LINKER_FLAGS=-L$RC/freebsd" "-DCMAKE_SHARED_LINKER_FLAGS=-L$RC/freebsd" "-DCMAKE_MODULE_LINKER_FLAGS=-L$RC/freebsd" \
  -DSWIFT_HOST_VARIANT=freebsd -DSWIFT_HOST_VARIANT_SDK=FREEBSD -DSWIFT_HOST_VARIANT_ARCH=aarch64 \
  -DSWIFT_SDKS=FREEBSD -DSWIFT_SDK_FREEBSD_ARCHITECTURES=aarch64 -DSWIFT_SDK_FREEBSD_ARCH_aarch64_PATH=$SDK \
  -DSWIFT_INCLUDE_TOOLS=TRUE -DSWIFT_BUILD_STDLIB=TRUE -DSWIFT_BUILD_DYNAMIC_STDLIB=TRUE \
  -DSWIFT_BUILD_DYNAMIC_SDK_OVERLAY=TRUE -DSWIFT_BUILD_REMOTE_MIRROR=TRUE -DSWIFT_BUILD_LIBEXEC=FALSE \
  -DSWIFT_ENABLE_EXPERIMENTAL_DIFFERENTIABLE_PROGRAMMING=TRUE -DSWIFT_ENABLE_EXPERIMENTAL_OBSERVATION=TRUE \
  -DSWIFT_ENABLE_SYNCHRONIZATION=TRUE -DSWIFT_ENABLE_VOLATILE=TRUE -DSWIFT_ENABLE_RUNTIME_MODULE=TRUE \
  -DSWIFT_ENABLE_BACKTRACING=TRUE -DSWIFT_BUILD_CLANG_OVERLAYS=TRUE -DSWIFT_STDLIB_BUILD_PRIVATE=TRUE \
  -DSWIFT_STDLIB_HAS_DLADDR=TRUE -DSWIFT_STDLIB_HAS_DLSYM=TRUE -DSWIFT_STDLIB_HAS_FILESYSTEM=TRUE \
  -DSWIFT_STDLIB_HAS_STDIN=TRUE -DSWIFT_STDLIB_HAS_ENVIRON=TRUE -DSWIFT_STDLIB_HAS_COMMANDLINE=TRUE \
  -DSWIFT_STDLIB_HAS_TYPE_PRINTING=TRUE -DSWIFT_STDLIB_ENABLE_VECTOR_TYPES=TRUE -DSWIFT_STDLIB_ENABLE_UNICODE_DATA=TRUE \
  -DSWIFT_STDLIB_OVERRIDABLE_RETAIN_RELEASE=TRUE -DSWIFT_STDLIB_SUPPORT_BACK_DEPLOYMENT=TRUE \
  -DSWIFT_ENABLE_DISPATCH=TRUE -DSWIFT_PATH_TO_LIBDISPATCH_SOURCE=$B/swift-corelibs-libdispatch \
  -DSWIFT_IMPLICIT_CONCURRENCY_IMPORT=TRUE -DSWIFT_ENABLE_CXX_INTEROP_SWIFT_BRIDGING_HEADER=TRUE \
  -DSWIFT_SHOULD_BUILD_EMBEDDED_STDLIB=FALSE \
  -DSWIFT_BUILD_PERF_TESTSUITE=FALSE -DSWIFT_BUILD_EXAMPLES=FALSE -DSWIFT_INCLUDE_TESTS=FALSE \
  -DSWIFT_INCLUDE_TEST_BINARIES=FALSE -DSWIFT_INCLUDE_DOCS=FALSE \
  -DLLVM_DIR=$B/b3-llvm/lib/cmake/llvm -DClang_DIR=$B/b3-llvm/lib/cmake/clang \
  -DLLVM_TABLEGEN=$NATIVE_LLVM/llvm-tblgen -DCLANG_TABLEGEN=$NATIVE_LLVM/clang-tblgen \
  -DSWIFT_NATIVE_LLVM_TOOLS_PATH=$NATIVE_LLVM -DSWIFT_NATIVE_CLANG_TOOLS_PATH=$NATIVE_LLVM \
  -DSWIFT_NATIVE_SWIFT_TOOLS_PATH=$NATIVE_SWIFT \
  -DSWIFT_PATH_TO_CMARK_SOURCE=$B/cmark -DSWIFT_PATH_TO_CMARK_BUILD=$B/b3-cmark \
  -DSWIFT_PATH_TO_SWIFT_SYNTAX_SOURCE=$B/swift-syntax -DSWIFT_BUILD_SWIFT_SYNTAX=TRUE \
  -DBOOTSTRAPPING_MODE=BOOTSTRAPPING -DSWIFT_EARLY_SWIFT_DRIVER_BUILD=$B/build/Ninja-Build/earlyswiftdriver-freebsd-x86_64/release/bin \
  -DSWIFT_USE_LINKER=lld -DCLANG_DEFAULT_LINKER=lld \
  -DSWIFT_ENABLE_EXPERIMENTAL_CXX_INTEROP=TRUE -DSWIFT_ENABLE_EXPERIMENTAL_CONCURRENCY=TRUE \
  -DSWIFT_ENABLE_EXPERIMENTAL_DISTRIBUTED=TRUE -DSWIFT_ENABLE_EXPERIMENTAL_STRING_PROCESSING=TRUE \
  -DSWIFT_PATH_TO_STRING_PROCESSING_SOURCE=$B/swift-experimental-string-processing \
  "-DSWIFT_COMPILER_SOURCES_SDK_FLAGS=-sdk;$SDK" -DCMAKE_SYSTEM_VERSION=15.2 \
  -DCMAKE_INSTALL_PREFIX=/usr/local "$@" > $B/b3-swift.cfg.log 2>&1 || { grep -B2 -A12 "CMake Error" $B/b3-swift.cfg.log | head -50; exit 1; }
# The wchar.h workaround in this tree's resource directory too.
mkdir -p $B/b3-swift/lib/swift
cp "$(dirname "$0")/extra-swift-wchar.h" $B/b3-swift/lib/swift/wchar.h
cp "$(dirname "$0")/extra-swift-wchar.h" $B/llvm-project/llvm/include/wchar.h
echo configured
# Building: run the native 6.4.4 compiler with its x86_64 libraries on the library path:
#   LD_LIBRARY_PATH=$B/build/Ninja-Build/swift-freebsd-x86_64/lib/swift/freebsd/x86_64 ninja -C $B/b3-swift
