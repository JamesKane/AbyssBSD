#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Build what tools/stage-sdk.sh ships (the devel/otorongo-devel port): AppKit and the kits below it with library evolution,
# so that every module has a .swiftinterface, and otorongo-bundle.
#
#   tools/build-sdk.sh [-c debug|release]
#
# The kits' own manifests ask for library evolution only for CoreGraphics, OtoRuntime and AppKit; `swift build
# --enable-parseable-module-interfaces` asks for it of every target, in a scratch path of its own
# (Packages/otorongo-appkit/.build-sdk), so the development builds are untouched. `-enable-testing` is there because
# `wc-runloop-probe`, a test helper in the same package, imports WaylandClient with @testable and the build covers it;
# `-no-verify-emitted-module-interface` because the verifier cannot see the C modules (stage-sdk.sh ships their module map).
# `--build-system native` because SwiftPM 6.4's default (swiftbuild) keeps the interfaces under Intermediates.noindex, not Modules/.
# OTO_SWIFT_BUILD names the command and its fixed options (the port passes its offline options); default `swift build`.
set -eu
CONFIG=debug
while getopts c: o; do case $o in c) CONFIG=$OPTARG;; *) exit 2;; esac; done
HERE=$(cd "$(dirname "$0")/.." && pwd)
SWIFT_BUILD=${OTO_SWIFT_BUILD:-swift build}
cd "$HERE/Packages/otorongo-appkit"
# shellcheck disable=SC2086
$SWIFT_BUILD -c "$CONFIG" --product OtoAppKit --build-system native --scratch-path .build-sdk --enable-parseable-module-interfaces \
    -Xswiftc -enable-library-evolution -Xswiftc -no-verify-emitted-module-interface -Xswiftc -enable-testing
cd "$HERE/Packages/otorongo-devtools"
# shellcheck disable=SC2086
$SWIFT_BUILD -c "$CONFIG" --product otorongo-bundle

# libAppKit.a: AppKit and every kit below it, objects of the C targets included. Some SwiftPM versions write the archive for
# the library product, some do not; make it from the targets' objects when it is missing (not the test helpers' or the
# macro tool's, whose objects must not be linked into an application).
B=$HERE/Packages/otorongo-appkit/.build-sdk/$CONFIG
if [ ! -f "$B/libAppKit.a" ]; then
    objs=$(for d in "$B"/*.build; do
        case ${d##*/} in *Tests.build|*-tool.build|wc-runloop-probe.build|AppKitMacros.build) continue;; esac
        find "$d" -name '*.o'
    done | sort)
    # shellcheck disable=SC2086
    ar crs "$B/libAppKit.a" $objs
fi
