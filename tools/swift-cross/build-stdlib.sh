#!/bin/sh
# Classic build-script run: amd64 host compiler, standard library for amd64 and aarch64 FreeBSD.
B=$HOME/swift-build; export PATH=$B/bin:$PATH
H=/usr/local/swift6/usr/local
# The wchar.h workaround must also sit in the build tree's resource directory (clang 21 with libc++).
mkdir -p $B/build/Ninja-Build/swift-freebsd-x86_64/lib/swift
cp "$(dirname "$0")/extra-swift-wchar.h" $B/build/Ninja-Build/swift-freebsd-x86_64/lib/swift/wchar.h
cd $B/swift
exec ./utils/build-script --build-subdir Ninja-Build --install-prefix /usr/local --install-all true \
  --install-destdir $B/out-classic --jobs 20 --host-cc /usr/bin/clang --host-cxx /usr/bin/clang++ \
  --extra-cmake-options="-DCLANG_DEFAULT_LINKER=lld" --extra-cmake-options="-DLLVM_ENABLE_LLD=ON" \
  --extra-cmake-options="-DSWIFT_USE_LINKER=lld" --llvm-targets-to-build "AArch64;X86" \
  --release --no-assertions --bootstrapping hosttools \
  --native-clang-tools-path $H/bin --native-llvm-tools-path $H/bin --native-swift-tools-path $H/bin \
  --extra-cmake-options="-DCMAKE_Swift_COMPILER=$H/bin/swiftc" \
  --extra-cmake-options="-DSWIFT_SDK_FREEBSD_ARCHITECTURES=x86_64;aarch64" \
  --stdlib-deployment-targets "freebsd-x86_64 freebsd-aarch64" \
  --extra-cmake-options="-DSWIFT_SDK_FREEBSD_ARCH_aarch64_PATH=$B/sysroot-aarch64" \
  --skip-test-freebsd --skip-test-swift "$@"
