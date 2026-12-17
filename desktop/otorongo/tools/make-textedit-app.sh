#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built TextEdit into its .app, which lsd indexes; its document types are how a double-clicked .rtf or .txt finds it (ADR-0006: the
# executable is in Contents/<platform>). A thin wrapper over `otorongo-bundle` (tools/lib-bundle.sh):
#
#   tools/make-textedit-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-textedit-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/lib-bundle.sh"
oto_bundle --executable "$1/TextEdit" --build-dir "$1" --output "$2" --print-executable \
    --name TextEdit --identifier com.otorongo.textedit \
    --info-plist "$HERE/bundles/TextEdit-Info.plist" \
    --document-type "name=Rich Text Format;ext=rtf;role=Editor;uti=public.rtf;mime=text/rtf" \
    --document-type "name=Plain Text;ext=txt,text;role=Editor;uti=public.plain-text;mime=text/plain"
