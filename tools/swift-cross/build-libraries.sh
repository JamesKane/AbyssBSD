#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Libraries after the standard library, cross-built for aarch64 FreeBSD (D2a M2).
# Run after build-stdlib.sh and assemble-sdk.sh. Needs the host swift6 package and its macro plugins.
set -e
. "$(dirname "$0")/env.sh"
mkdir -p $ST
PLUG=/usr/local/swift6/usr/local/lib/swift/host/plugins
xb2 xml2 $B/libxml2 -DLIBXML2_WITH_PYTHON=OFF -DLIBXML2_WITH_LZMA=OFF -DLIBXML2_WITH_ICONV=OFF \
  -DLIBXML2_WITH_TESTS=OFF -DLIBXML2_WITH_PROGRAMS=OFF -DLIBXML2_WITH_ZLIB=ON
xb2 curl $B/curl -DCURL_USE_OPENSSL=ON -DCURL_USE_LIBSSH2=OFF -DCURL_USE_LIBPSL=OFF -DUSE_NGHTTP2=OFF \
  -DCURL_BROTLI=OFF -DCURL_ZSTD=OFF -DBUILD_CURL_EXE=OFF -DBUILD_TESTING=OFF -DCURL_DISABLE_LDAP=ON \
  -DCURL_DISABLE_LDAPS=ON -DCURL_USE_LIBIDN2=OFF -DUSE_LIBIDN2=OFF -DENABLE_CURL_MANUAL=OFF \
  -DBUILD_LIBCURL_DOCS=OFF -DBUILD_MISC_DOCS=OFF
xb2 dispatch $B/swift-corelibs-libdispatch -DENABLE_SWIFT=ON -DBUILD_TESTING=OFF
xb2 foundation $B/swift-corelibs-foundation -D_SwiftFoundationICU_SourceDIR=$B/swift-foundation-icu \
  -D_SwiftFoundation_SourceDIR=$B/swift-foundation -D_SwiftCollections_SourceDIR=$B/swift-collections \
  -DSwiftFoundation_MACRO=$PLUG/libFoundationMacros.so -Ddispatch_DIR=$B/b2-dispatch/cmake/modules \
  -DFOUNDATION_BUILD_TOOLS=OFF -DLibXml2_DIR=$ST/lib/cmake/libxml2-2.11.5 -DCURL_DIR=$ST/lib/cmake/CURL
xb2 testing $B/swift-testing -DSwiftTesting_MACRO=$PLUG/libTestingMacros.so \
  -Ddispatch_DIR=$B/b2-dispatch/cmake/modules -DFoundation_DIR=$B/b2-foundation/cmake/modules
xb2 xctest $B/swift-corelibs-xctest -Ddispatch_DIR=$B/b2-dispatch/cmake/modules \
  -DFoundation_DIR=$B/b2-foundation/cmake/modules -DSwiftTesting_DIR=$B/b2-testing/cmake/modules
# Merge into the SDK (assemble-sdk.sh made it) and ship from there.
cp -R $ST/lib/swift/freebsd/. $SDK/usr/lib/swift/freebsd/
cp -R $ST/lib/swift/freebsd/. $SDK/usr/lib/swift/freebsd/aarch64/
for d in Block CoreFoundation _FoundationCShims _foundation_unicode dispatch os; do cp -R $ST/lib/swift/$d $SDK/usr/lib/swift/; done
cp -a $ST/lib/libxml2.so* $ST/lib/libcurl.so* $SDK/usr/lib/
mkdir -p $SDK/usr/include && cp -R $ST/include/libxml2 $SDK/usr/include/
