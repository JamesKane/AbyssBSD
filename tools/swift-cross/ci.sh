#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# The aarch64 Swift toolchain's CI job (docs/SWIFT-AARCH64.md "Continuous integration"): build it with build-all.sh,
# prove it in an aarch64 guest with smoke-qemu.sh, keep the tar. Run from the repository root on the build server;
# tools/ci/post-receive does it for a pushed tag `swift/<name>`.
#   SWIFT_CI_CLEAN=1   rebuild from nothing (drop the step stamps); default resumes (a source or script change
#                      reruns from the step it touches: delete that step's stamp, see build-all.sh)
#   SWIFT_CI_SMOKE=0   skip the guest test (the result then says so; it is not a pass of the toolchain)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
B=$HOME/swift-build
[ -z "${SWIFT_CI_CLEAN:-}" ] || rm -rf "$B/stamps"
# The step stamps stand for the inputs they were made from: pinned sources, sysroot checksum, patch, and the build
# scripts. When any of them changed since, start from nothing (a changed pin must not be skipped as "done already").
inputs=$(cd "$here" && cat sources.lock base.sha256 0001-freebsd-cross-arch.patch 0002-libdispatch-freebsd-timers.patch extra-swift-wchar.h env.sh \
	prepare-sources.sh build-stdlib.sh assemble-sdk.sh build-libraries.sh fetch-packages.sh build-llvm.sh \
	build-swift-compiler.sh build-driver.sh assemble-toolchain.sh build-all.sh | sha256 -q)
mkdir -p "$B/stamps"
# (A build made before this check existed has no record: adopt it as it stands.)
if [ ! -e "$B/stamps/.inputs" ]; then
	echo "$inputs" > "$B/stamps/.inputs"
elif [ "$(cat "$B/stamps/.inputs")" != "$inputs" ]; then
	echo "ci: build inputs changed since the last run: rebuilding from the first step"
	rm -f "$B"/stamps/*
	echo "$inputs" > "$B/stamps/.inputs"
fi
sh "$here/build-all.sh"
tar_=$B/swift-aarch64-freebsd15.2.tar
sh "$here/make-pkg.sh" "$B/pkgout"
pkg_=$B/pkgout/swift-aarch64-6.4.4.pkg
# The runtime-only packages (D8a), one per architecture: aarch64 from the tar, amd64 from the installed lang/swift6.
sh "$here/make-runtime-pkg.sh" aarch64 "$B/pkgout-runtime-aarch64"
rt_=$B/pkgout-runtime-aarch64/swift-runtime-6.4.4.pkg
sh "$here/make-runtime-pkg.sh" amd64 "$B/pkgout-runtime-amd64"
rtamd_=$(ls "$B"/pkgout-runtime-amd64/swift-runtime-*.pkg)
# Otorongo's kits for aarch64 (D8a): cross-build the shell package in release (it links all six kit libraries), pack the
# libraries as otorongo-kits, and make the program that proves them in the guest.
otodir=$here/../../desktop/otorongo/Packages/otorongo-shell
rel=$B/otopk/ci-shell/aarch64-unknown-freebsd/release
sh "$here/build-package.sh" "$otodir" "$B/otopk/ci-shell" -c release
sh "$here/make-kits-pkg.sh" "$rel" "$B/pkgout-kits"
sh "$here/stage-kitproof.sh" "$rel" "$B/kitproof-aarch64.tar"
kits_=$B/pkgout-kits/otorongo-kits-0.7.0.pkg
if [ "${SWIFT_CI_SMOKE:-1}" = 1 ]; then
	sh "$here/smoke-qemu.sh" "$tar_" "$pkg_" "$rt_" "$kits_" "$B/kitproof-aarch64.tar"
else
	echo "ci: guest smoke test skipped (SWIFT_CI_SMOKE=0): the tar is built but not proven, so it is not kept"
	exit 0
fi
# Keep the three latest tars, named by the commit they were built from.
dir=${SWIFT_CI_DIR:-$HOME/abyss/ci/swift}/artifacts
mkdir -p "$dir"
rev=$(git -C "$here" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)
cp "$tar_" "$dir/swift-aarch64-freebsd15.2-$rev.tar"
( cd "$dir" && sha256 "swift-aarch64-freebsd15.2-$rev.tar" > "swift-aarch64-freebsd15.2-$rev.tar.sha256" )
cp "$pkg_" "$dir/swift-aarch64-6.4.4-$rev.pkg"
( cd "$dir" && sha256 "swift-aarch64-6.4.4-$rev.pkg" > "swift-aarch64-6.4.4-$rev.pkg.sha256" )
cp "$rt_" "$dir/swift-runtime-aarch64-6.4.4-$rev.pkg"
cp "$kits_" "$dir/otorongo-kits-aarch64-0.7.0-$rev.pkg"
cp "$rtamd_" "$dir/swift-runtime-amd64-$(basename "$rtamd_" .pkg | sed 's/^swift-runtime-//')-$rev.pkg"
( cd "$dir" && for f in swift-runtime-*-$rev.pkg otorongo-kits-*-$rev.pkg; do sha256 "$f" > "$f.sha256"; done )
# Three latest of each kind (the names before the revision differ per kind).
for kind in swift-aarch64-freebsd15.2 swift-aarch64-6.4.4 swift-runtime-aarch64 swift-runtime-amd64 otorongo-kits-aarch64; do
	ls -t "$dir/$kind"-* 2>/dev/null | grep -v '\.sha256$' | tail -n +4 | while read -r old; do rm -f "$old" "$old.sha256"; done
done
cat "$dir"/*-$rev.*.sha256
echo "ci: swift toolchain PASS ($rev)"
