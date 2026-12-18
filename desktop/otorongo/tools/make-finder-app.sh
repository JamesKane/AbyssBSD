#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built Finder into its .app, which lsd indexes; loginwindow starts it from there (ADR-0006: the
# executable is in Contents/<platform>). A thin wrapper over `otorongo-bundle` (tools/lib-bundle.sh):
#
#   tools/make-finder-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-finder-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/lib-bundle.sh"
oto_bundle --executable "$1/Finder" --build-dir "$1" --output "$2" --print-executable \
    --name Finder --identifier com.otorongo.finder
