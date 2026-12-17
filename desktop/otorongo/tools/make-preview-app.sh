#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built Preview into its .app, which lsd indexes; its document types are how a double-clicked .png, .jpg, .gif or .tif finds it (ADR-0006: the
# executable is in Contents/<platform>). A thin wrapper over `otorongo-bundle` (tools/lib-bundle.sh):
#
#   tools/make-preview-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-preview-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/lib-bundle.sh"
oto_bundle --executable "$1/Preview" --build-dir "$1" --output "$2" --print-executable \
    --name Preview --identifier com.otorongo.preview \
    --document-type "name=PNG image;ext=png;role=Viewer;uti=public.png;mime=image/png" \
    --document-type "name=JPEG image;ext=jpg,jpeg;role=Viewer;uti=public.jpeg;mime=image/jpeg" \
    --document-type "name=GIF image;ext=gif;role=Viewer;uti=com.compuserve.gif;mime=image/gif" \
    --document-type "name=TIFF image;ext=tif,tiff;role=Viewer;uti=public.tiff;mime=image/tiff"
