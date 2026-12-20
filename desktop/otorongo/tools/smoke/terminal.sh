#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE5 T5: Terminal's `vi` and `top` draw correctly. oto-terminalsmoke runs
# them on a pty through the real session and emulator and checks the screen:
# no window server is needed. On Linux and in the FreeBSD jail the programs
# differ (nvi and FreeBSD's top), which is why this runs in both.
#
#   tools/smoke/terminal.sh [tree]
set -eu
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
if [ -z "${OTO_PREFIX:-}" ] && [ -z "${OTO_APPS_BUILD:-}" ]; then
    cd "$WT/Packages/otorongo-apps"
    swift build --product oto-terminalsmoke >/dev/null
fi
exec "$(oto_product otorongo-apps oto-terminalsmoke)"
