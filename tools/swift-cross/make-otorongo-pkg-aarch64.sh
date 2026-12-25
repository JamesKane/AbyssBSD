#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Make the aarch64 package of the Otorongo desktop (the installer's medium, docs/system/installer.md I.4d), the counterpart
# of the amd64 x11/otorongo port's package, on the amd64 build server: aarch64 has no ports build yet (D8a).
#
#   make-otorongo-pkg-aarch64.sh AMD64_PKG [STAGE_TAR] [OUTDIR]
#       -> OUTDIR/otorongo-<version>.pkg   (defaults: $B/d4-aarch64/otorongo-stage-aarch64.tar, $B/pkgout-otorongo-aarch64)
#
# - The files are the stage tar's (make-otorongo-stage-aarch64.sh: cross-built release builds), with the application
#   bundles made here: otorongo-bundle only copies files and writes Info.plist, so the host's build of it does that
#   for aarch64 executables, told their architecture (--architecture). The tar's build inputs (share/otorongo/stage)
#   the smoke helpers (libexec/otorongo-smoke) and otorongo-bundle (otorongo-devel's) are not part of the package, as
#   they are not of the port's; its licences and bill of materials are the amd64 package's.
# - The manifest is the amd64 package's (AMD64_PKG, from Otorongo's tools/ci/build-ports.sh -p): its dependencies,
#   ldconfig scripts and the PAM file's @sample, with the ABI, files and size of this one; swift-runtime is the
#   aarch64 runtime's version.
set -e
. "$(dirname "$0")/env.sh"
amd64=${1:?the amd64 otorongo package, whose manifest this one follows}
tar=${2:-$B/d4-aarch64/otorongo-stage-aarch64.tar}
out=${3:-$B/pkgout-otorongo-aarch64}
OTO=$(dirname "$0")/../../desktop/otorongo
[ -d "$OTO/tools" ] || OTO=$B/d4-aarch64/otopk-src   # on the build server the sources are rsynced there
OTO=$(cd "$OTO" && pwd)
runtime=$(ls -t "$B"/pkgout-runtime-aarch64/swift-runtime-*.pkg | head -1)
rtver=$(pkg query -F "$runtime" '%v')
w=$B/pkgwork-otorongo
rm -rf "$w"; mkdir -p "$w/root" "$out"
tar -xpf "$tar" -C "$w/root"
P=$w/root/usr/local
S=$P/share/otorongo/stage

# The bundles, with the host's otorongo-bundle.
(cd "$OTO/Packages/otorongo-devtools" && /usr/local/swift6/usr/local/bin/swift build -c release --product otorongo-bundle >/dev/null)
tool=$(cd "$OTO/Packages/otorongo-devtools" && /usr/local/swift6/usr/local/bin/swift build -c release --show-bin-path)/otorongo-bundle
export OTO_BUNDLE_TOOL=$tool OTO_BUNDLE_ARCHITECTURE=aarch64 OTO_LINK_RESOURCES_INTO=$P/libexec/otorongo OTO_ROOT=$S
sh "$S/tools/make-finder-app.sh" "$S/build/shell" "$P/Applications" >/dev/null
for a in textedit terminal systempreferences preview activitymonitor systemprofiler; do
	sh "$S/tools/make-$a-app.sh" "$S/build/apps" "$P/Applications" >/dev/null
done
rm -rf "$S" "$P/libexec/otorongo-smoke" "$P/bin/otorongo-bundle"
# The licences and the bill of materials the port's package carries; they don't depend on the architecture.
tar -xpf "$amd64" -C "$w/root" /usr/local/share/licenses /usr/local/share/sbom 2>/dev/null ||
	tar -xpf "$amd64" -C "$w/root" usr/local/share/licenses usr/local/share/sbom
find "$P/Applications" -type f -perm -u+x | while read -r f; do
	file "$f" | grep -q 'ELF.*aarch64' || { echo "make-otorongo-pkg: $f is not an aarch64 program"; exit 1; }
done

# The manifest: the amd64 package's, without its file lists, ABI and size; swift-runtime at the aarch64 version.
pkg info -R --raw-format ucl -F "$amd64" | awk '
	/^(files|directories) \{/ { skip = 1; next }
	skip && /^\}/ { skip = 0; next }
	skip { next }
	/^(abi|arch|flatsize) = / { next }
	{ print }' > "$w/+MANIFEST"
grep -q '^deps {' "$w/+MANIFEST" || { echo "make-otorongo-pkg: no dependencies in the amd64 manifest"; exit 1; }
cat >> "$w/+MANIFEST" <<M
abi = "FreeBSD:15:aarch64";
arch = "freebsd:15:aarch64:64";
M
# The runtime dependency's version (the block is: swift-runtime { origin = ...; version = "..."; }).
awk -v v="$rtver" '
	/^    swift-runtime \{/ { inrt = 1 }
	inrt && /version = / { sub(/version = "[^"]*"/, "version = \"" v "\""); inrt = 0 }
	{ print }' "$w/+MANIFEST" > "$w/+MANIFEST.new" && mv "$w/+MANIFEST.new" "$w/+MANIFEST"
( cd "$w/root" && find ./usr ./etc \( -type f -o -type l \) 2>/dev/null | sed 's|^\./|/|' | sort ) > "$w/plist"
pkg create -M "$w/+MANIFEST" -r "$w/root" -p "$w/plist" -o "$out" 2>&1 | tail -5
pkg info -F "$out"/otorongo-*.pkg | grep -E 'Name|Version|Architecture|Flat size'
pkg query -F "$out"/otorongo-*.pkg '%dn-%dv' | grep swift-runtime
