#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Assemble the aarch64 install tree of Otorongo's desktop (D3) from cross-built release builds, as one tar to unpack
# at / in an aarch64 AbyssBSD guest. It is what desktop/otorongo/tools/stage-install.sh stages, except for the
# application bundles: stage-install.sh runs otorongo-bundle to make them, and an aarch64 program cannot run on this
# amd64 host. So the tar carries the pieces (the built applications and their resource bundles, and the make-*-app.sh
# wrappers) under share/otorongo/stage/, and finish-stage-guest.sh, run once in the guest, runs the installed
# otorongo-bundle to make Applications/*.app. The Swift runtime comes from the swift-runtime package, the third-party
# libraries (wayland, wlroots, cairo, ...) from the guest's pkg repository (pkg install; the tar needs none of them).
#   make-otorongo-stage-aarch64.sh [OUT.tar]       default $B/d3-aarch64/otorongo-stage-aarch64.tar
# Needs the five release builds made by build-package.sh into $D/{windowserver,shell,services,devtools,apps}
# (D=$B/d3-aarch64, override with OTO_STAGE_BUILDS).
set -eu
. "$(dirname "$0")/env.sh"
here=$(cd "$(dirname "$0")" && pwd)
OTO=$here/../../desktop/otorongo
[ -d "$OTO/tools" ] || OTO=$B/otopk-src   # on the build server the sources are rsynced to otopk-src
D=${OTO_STAGE_BUILDS:-$B/d3-aarch64}
out=${1:-$D/otorongo-stage-aarch64.tar}
PREFIX=/usr/local
rel() { echo "$D/$1/aarch64-unknown-freebsd/release"; }
w=$D/stage-work
rm -rf "$w"; R=$w$PREFIX
mkdir -p "$R/bin" "$R/lib/otorongo" "$R/libexec/otorongo" "$R/share/otorongo/LaunchAgents" "$R/share/otorongo/stage" "$R/Applications" "$R/libdata/ldconfig"
put() { # put DIR PACKAGE PRODUCT...
	dir=$1 pkg=$2; shift 2
	for p in "$@"; do
		[ -x "$(rel "$pkg")/$p" ] || { echo "make-otorongo-stage: $(rel "$pkg")/$p is not built"; exit 1; }
		file "$(rel "$pkg")/$p" | grep -q 'ELF.*aarch64' || { echo "make-otorongo-stage: $p is not an aarch64 program"; exit 1; }
		install -m 755 "$(rel "$pkg")/$p" "$R/$dir/$p"
	done
}
# The kits: one set, from the shell's build (all of them are the same sources and flags; stage-install.sh does the same).
for l in "$(rel shell)"/lib*.so; do install -m 755 "$l" "$R/lib/otorongo/"; done
echo /usr/local/lib/otorongo > "$R/libdata/ldconfig/otorongo"
put bin shell loginwindow
put bin windowserver WindowServer
put bin services open
put bin devtools otorongo-bundle defaults
put libexec/otorongo shell SystemUIServer Dock NotificationBanner oto-lock oto-greeter oto-menuextra-clock oto-menuextra-volume
put libexec/otorongo services bootstrapd lsd pbs notifyd dbus-bridge settings-helper
for pkg in shell services windowserver devtools; do
	for r in "$(rel $pkg)"/*_*.bundle "$(rel $pkg)"/*_*.resources; do
		[ -d "$r" ] || continue; n=${r##*/}
		[ -d "$R/libexec/otorongo/$n" ] || cp -R "$r" "$R/libexec/otorongo/$n"
		[ -e "$R/bin/$n" ] || ln -s "../libexec/otorongo/$n" "$R/bin/$n"
	done
done
sed "s|@PREFIX@|$PREFIX|g" "$OTO/tools/install/otorongo-session.in" > "$R/bin/otorongo-session"; chmod 755 "$R/bin/otorongo-session"
sed "s|@PREFIX@|$PREFIX|g" "$OTO/tools/install/org.otorongo.lsd.plist.in" > "$R/share/otorongo/LaunchAgents/org.otorongo.lsd.plist"
# The rc scripts (what the port installs): the session on a virtual terminal, and the root settings helper.
mkdir -p "$R/etc/rc.d"
for n in otorongo_session otorongo_settings_helper; do
	sed "s|%%PREFIX%%|$PREFIX|g" "$OTO/ports/x11/otorongo/files/$n.in" > "$R/etc/rc.d/$n"; chmod 755 "$R/etc/rc.d/$n"
done
# The application bundles are made in the guest: their inputs (executables and resource bundles) and the wrappers.
S=$R/share/otorongo/stage
mkdir -p "$S/build/shell" "$S/build/apps" "$S/tools"
install -m 755 "$(rel shell)/Finder" "$S/build/shell/"
for r in "$(rel shell)"/*_*.bundle "$(rel shell)"/*_*.resources; do [ -d "$r" ] && cp -R "$r" "$S/build/shell/"; done || true
for a in TextEdit Terminal SystemPreferences Preview ActivityMonitor; do install -m 755 "$(rel apps)/$a" "$S/build/apps/"; done
for r in "$(rel apps)"/*_*.bundle "$(rel apps)"/*_*.resources; do [ -d "$r" ] && cp -R "$r" "$S/build/apps/"; done || true
cp "$OTO"/tools/make-*-app.sh "$OTO/tools/lib-bundle.sh" "$S/tools/"
cp -R "$OTO/tools/bundles" "$S/tools/bundles"
cat > "$R/share/otorongo/stage/finish-stage-guest.sh" <<'F'
#!/bin/sh
# Run once in the guest after unpacking the stage tar at /: make Applications/*.app with the installed otorongo-bundle
# (what tools/stage-install.sh does on the host). usage: finish-stage-guest.sh [PREFIX]
set -eu
P=${1:-/usr/local}; S=$P/share/otorongo/stage
export OTO_BUNDLE_TOOL=$P/bin/otorongo-bundle OTO_LINK_RESOURCES_INTO=$P/libexec/otorongo OTO_ROOT=$S
sh $S/tools/make-finder-app.sh $S/build/shell $P/Applications >/dev/null
for a in textedit terminal systempreferences preview activitymonitor; do sh $S/tools/make-$a-app.sh $S/build/apps $P/Applications >/dev/null; done
# On aarch64 (Foundation 6.4.4) SwiftPM's resource accessor looks for a resource bundle beside the .app, not in
# Contents/Resources, where otorongo-bundle puts it (to be reported); link each one there as well.
for app in $P/Applications/*.app; do
	for r in "$app"/Contents/Resources/*_*.resources "$app"/Contents/Resources/*_*.bundle; do
		[ -e "$r" ] && ln -sf "Contents/Resources/${r##*/}" "$app/${r##*/}"
	done
done
ls $P/Applications
F
chmod 755 "$R/share/otorongo/stage/finish-stage-guest.sh"
tar -C "$w" --uid 0 --gid 0 --uname root --gname wheel -cf "$out" usr
ls -la "$out"
