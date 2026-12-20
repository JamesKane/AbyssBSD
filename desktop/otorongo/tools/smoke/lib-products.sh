# SPDX-License-Identifier: BSD-2-Clause
#
# Shared by the smokes (sourced after WT is set): where each program is, built in the tree or installed.
#
#   oto_product PACKAGE PRODUCT   prints the path of the program PRODUCT of package PACKAGE (otorongo-shell, ...)
#   oto_applications DIR          prints where the application bundles are (installed: PREFIX/Applications; else DIR)
#
# Built (the default): Packages/PACKAGE/.build/debug/PRODUCT, or OTO_SCRATCH/PACKAGE-build/debug/PRODUCT (a private
# --scratch-path per package, as dockbounce.sh and dockhide.sh always took it).
#
# Installed (OTO_PREFIX=/usr/local, say): the programs of the packages, as the ports put them: PREFIX/bin, then
# PREFIX/libexec/otorongo. The helpers the smokes drive the session with and that no package ships (oto-vkeyboard,
# oto-vpointer, oto-shellprobe, otomenu, oto-servicessmoke, oto-filechooser, the samples) are looked for last, in
# OTO_SMOKE_TOOLS (default PREFIX/libexec/otorongo-smoke), where tools/smoke/install-helpers.sh puts them. Nothing is read
# from a .build directory then, which is what "the installed system" means (D4).
#
# OTO_WS_BUILD, OTO_SHELL_BUILD, OTO_SVC_BUILD and OTO_APPS_BUILD, where set, still name a built package's directory.

oto_product() { # PACKAGE PRODUCT
    if [ -n "${OTO_PREFIX:-}" ]; then
        for d in "$OTO_PREFIX/bin" "$OTO_PREFIX/libexec/otorongo" "${OTO_SMOKE_TOOLS:-$OTO_PREFIX/libexec/otorongo-smoke}"; do
            [ -x "$d/$2" ] && { echo "$d/$2"; return 0; }
        done
        for e in "$OTO_PREFIX"/Applications/*.app/Contents/*/"$2"; do   # the applications: inside their bundles
            [ -x "$e" ] && { echo "$e"; return 0; }
        done
        echo "$OTO_PREFIX/bin/$2"
        return 0
    fi
    case $1 in
        otorongo-windowserver) [ -z "${OTO_WS_BUILD:-}" ] || { echo "$OTO_WS_BUILD/$2"; return 0; };;
        otorongo-shell) [ -z "${OTO_SHELL_BUILD:-}" ] || { echo "$OTO_SHELL_BUILD/$2"; return 0; };;
        otorongo-services) [ -z "${OTO_SVC_BUILD:-}${OTO_SERVICES_BUILD:-}" ] || { echo "${OTO_SVC_BUILD:-$OTO_SERVICES_BUILD}/$2"; return 0; };;
        otorongo-apps) [ -z "${OTO_APPS_BUILD:-}" ] || { echo "$OTO_APPS_BUILD/$2"; return 0; };;
    esac
    if [ -n "${OTO_SCRATCH:-}" ]; then
        echo "$OTO_SCRATCH/$1-build/debug/$2"
    else
        echo "$WT/Packages/$1/.build/debug/$2"
    fi
}

# oto_bundle_dir PACKAGE: the directory `tools/make-*-app.sh` takes (a build directory), or empty when installed.
oto_bundle_dir() {
    [ -z "${OTO_PREFIX:-}" ] || return 0
    dirname "$(oto_product "$1" x)"
}

# oto_app NAME OUTDIR MAKER PACKAGE: the executable inside the .app bundle of NAME (what loginwindow's --shell-service
# takes), made by tools/MAKER over PACKAGE's build into OUTDIR, or (installed) the one in PREFIX/Applications.
oto_app() {
    if [ -n "${OTO_PREFIX:-}" ]; then
        for e in "$OTO_PREFIX"/Applications/*.app/Contents/*/"$1" "$OTO_PREFIX"/Applications/Utilities/*.app/Contents/*/"$1"; do
            [ -x "$e" ] && { echo "$e"; return 0; }
        done
        return 1
    fi
    "$WT/tools/$3" "$(oto_bundle_dir "$4")" "$2"
}

# Where lsd looks for applications: the installed ones, or the directory the smoke made.
oto_apps_dir() { # BUILT-DIR
    if [ -n "${OTO_PREFIX:-}" ]; then echo "$OTO_PREFIX/Applications"; else echo "$1"; fi
}

# OTO_SMOKE_SLOW=N (a number, 2 or 3.5): every `sleep` of the smoke lasts N times as long, which also stretches the polling
# loops that count sleeps. For an emulated CPU (the aarch64 guest under QEMU's translator takes 3 to 10 times what a native
# one does); the scripts' own waits stay as the fast hosts want them. A function, so it also covers the `{ sleep ...; } | point`
# pipelines (subshells of the same shell).
if [ -n "${OTO_SMOKE_SLOW:-}" ]; then
    sleep() { command sleep "$(awk -v t="$1" -v f="$OTO_SMOKE_SLOW" 'BEGIN { printf "%.3f", t * f }')"; }
fi

# oto_scale N: N times OTO_SMOKE_SLOW (default 1), rounded, for the counts and time limits of a smoke that are not sleeps
# (a WindowServer frame count, `timeout SECONDS`).
oto_scale() { awk -v n="$1" -v f="${OTO_SMOKE_SLOW:-1}" 'BEGIN { printf "%d", n * f + 0.5 }'; }
