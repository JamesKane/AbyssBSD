#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Wrap sdk-aarch64 as a SwiftPM Swift SDK bundle, so `swift build --swift-sdk aarch64-freebsd15.2` builds the
# target for aarch64 and the host tools (macros) for the host. Output: $B/aarch64-freebsd.artifactbundle.
set -e
. "$(dirname "$0")/env.sh"
O=$B/aarch64-freebsd.artifactbundle
V=$O/aarch64-freebsd15.2
rm -rf $O; mkdir -p $V
ln -s $SDK $V/sdk
cat > $O/info.json <<JSON
{"schemaVersion":"1.0","artifacts":{"aarch64-freebsd15.2":{"type":"swiftSDK","version":"1.0.0","variants":[{"path":"aarch64-freebsd15.2"}]}}}
JSON
cat > $V/swift-sdk.json <<JSON
{"schemaVersion":"4.0","targetTriples":{"aarch64-unknown-freebsd15.2":{
 "sdkRootPath":"sdk","swiftResourcesPath":"sdk/usr/lib/swift","toolsetPaths":["toolset.json"]}}}
JSON
cat > $V/toolset.json <<JSON
{"schemaVersion":"1.0","rootPath":"/usr/local/swift6/usr/local/bin",
 "swiftCompiler":{"extraCLIOptions":["-Xlinker","-rpath-link=$B/pkgprefix/usr/local/lib"]},
 "linker":{"extraCLIOptions":["--sysroot=$SDK","-rpath-link=$B/pkgprefix/usr/local/lib"]}}
JSON
echo "$O"
