#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built SystemProfiler into its .app, which lsd indexes (ADR-0006: the
# executable is in Contents/<platform>). A thin wrapper over `otorongo-bundle` (tools/lib-bundle.sh). It goes in
# Applications/Utilities, where Jaguar keeps Apple System Profiler:
#
#   tools/make-systemprofiler-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-systemprofiler-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/lib-bundle.sh"
mkdir -p "$2/Utilities"
oto_bundle --executable "$1/SystemProfiler" --build-dir "$1" --output "$2/Utilities" --print-executable \
    --name "System Profiler" --identifier com.otorongo.systemprofiler
