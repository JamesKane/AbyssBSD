# SPDX-License-Identifier: BSD-2-Clause
#
# Sourced by tools/make-*-app.sh (or stage-install.sh): find (and, when its sources are newer, build) the `otorongo-bundle` tool.
#   OTO_BUNDLE_TOOL              use this binary as it is (stage-install.sh sets it to its configuration's)
#   OTO_LINK_RESOURCES_INTO=DIR  link the resource bundles to one copy in DIR instead of copying them
# Then `oto_bundle ARGS...` runs it; the make-*-app.sh scripts add --build-dir, --output and their app's flags.

oto_bundle_tool() {
    : "${OTO_ROOT:=$(cd "$(dirname "$0")/.." && pwd)}"
    if [ -n "${OTO_BUNDLE_TOOL:-}" ]; then echo "$OTO_BUNDLE_TOOL"; return; fi
    _dt=$OTO_ROOT/Packages/otorongo-devtools
    _tool=$_dt/.build/debug/otorongo-bundle
    if [ ! -x "$_tool" ] || [ -n "$(find "$_dt/Sources/BundleCore" "$_dt/Sources/otorongo-bundle" -newer "$_tool" -type f 2>/dev/null | head -1)" ]; then
        (cd "$_dt" && swift build --product otorongo-bundle >&2) || return 1
    fi
    echo "$_tool"
}

oto_bundle() {
    _tool=$(oto_bundle_tool) || { echo "make-app: cannot build otorongo-bundle" >&2; return 1; }
    # OTO_BUNDLE_ARCHITECTURE: the executables' instruction set when it is not the tool's (bundling a cross build).
    if [ -n "${OTO_BUNDLE_ARCHITECTURE:-}" ]; then set -- --architecture "$OTO_BUNDLE_ARCHITECTURE" "$@"; fi
    if [ -n "${OTO_LINK_RESOURCES_INTO:-}" ]; then
        "$_tool" --link-resources-into "$OTO_LINK_RESOURCES_INTO" "$@"
    else
        "$_tool" "$@"
    fi
}
