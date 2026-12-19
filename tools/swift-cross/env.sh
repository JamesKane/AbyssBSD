# SPDX-License-Identifier: BSD-2-Clause
# Settings for the aarch64 cross build of Foundation and the libraries after it (D2a M2).
B=$HOME/swift-build
export PATH=$B/bin:/usr/local/swift6/usr/local/bin:$PATH
T=aarch64-unknown-freebsd15.2
SDK=$B/sdk-aarch64
ST=$B/stage2
C2="-G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ \
 -DCMAKE_Swift_COMPILER=swiftc -DCMAKE_Swift_COMPILER_WORKS=TRUE -DCMAKE_C_COMPILER_WORKS=TRUE -DCMAKE_CXX_COMPILER_WORKS=TRUE \
 -DCMAKE_SYSTEM_NAME=FreeBSD -DCMAKE_SYSTEM_PROCESSOR=aarch64 -DCMAKE_SYSROOT=$SDK \
 -DCMAKE_C_COMPILER_TARGET=$T -DCMAKE_CXX_COMPILER_TARGET=$T -DCMAKE_Swift_COMPILER_TARGET=$T \
 -DCMAKE_INSTALL_PREFIX=$ST -DCMAKE_PREFIX_PATH=$ST -DBUILD_SHARED_LIBS=YES \
 -DCMAKE_FIND_ROOT_PATH=$ST -DCMAKE_FIND_ROOT_PATH_MODE_PROGRAM=NEVER"
SWF="-sdk $SDK -resource-dir $SDK/usr/lib/swift -I $SDK/usr/lib/swift"
xb2() {
  name=$1; src=$2; shift 2
  rm -rf $B/b2-$name
  cmake -S $src -B $B/b2-$name $C2 "-DCMAKE_Swift_FLAGS=$SWF" "$@" > $B/b2-$name.cfg.log 2>&1 || { echo "configure $name failed"; grep -A8 "CMake Error" $B/b2-$name.cfg.log | head -24; return 1; }
  ninja -C $B/b2-$name > $B/b2-$name.log 2>&1 || { echo "build $name failed"; grep -m6 "error" $B/b2-$name.log | cut -c1-300; return 1; }
  ninja -C $B/b2-$name install > $B/b2-$name.install.log 2>&1 || { echo "install $name failed"; tail -3 $B/b2-$name.install.log; return 1; }
  echo "$name ok"
}
