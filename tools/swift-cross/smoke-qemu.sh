#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Boot an aarch64 AbyssBSD guest in QEMU on this host (the build server), run smoke-guest.sh on the toolchain tar in it,
# and stop the guest. Run from the repository root (needs `cargo xtask image`, so build/dist for FreeBSD 15.2 and QEMU 11+).
# usage: smoke-qemu.sh TAR     exit status 0 only if "smoke test passed" was printed in the guest.
set -eu
tar_=${1:?tar}
pkg_=${2:-}   # optional: the .pkg of the same toolchain, installed and used in the guest too
rt_=${3:-}    # optional: the swift-runtime .pkg, installed alone (no toolchain) to run what the toolchain built
kits_=${4:-}  # optional: the otorongo-kits .pkg, and
proof_=${5:-} # the tar of the program that draws through the kits (stage-kitproof.sh): run with only rt_ and kits_ installed
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
work=${SWIFT_CI_DIR:-$HOME/abyss/ci/swift}
mkdir -p "$work"; cd "$root"
[ -e "$work/key" ] || ssh-keygen -q -t ed25519 -N '' -C swift-ci -f "$work/key"
export PATH=$HOME/.cargo/bin:$PATH
cargo xtask image --arch aarch64 --release --root board --authorized-key "$(cat "$work/key.pub")"
# A private copy: the guest writes to its disk, and the name identifies this run's QEMU below.
img="$work/guest-$$.img"
cp "$root/build/aarch64/disk-board.img" "$img"
port=$((20000 + $$ % 20000))
ssh_="ssh -i $work/key -p $port -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o IdentitiesOnly=yes -o BatchMode=yes -o LogLevel=ERROR -o ConnectTimeout=5 root@127.0.0.1"
cargo xtask run --arch aarch64 --release --smp 4 --mem 6G --disk "$img" --forward "$port:22" >"$work/guest-$$.log" 2>&1 </dev/null &
runner=$!
stop() {
	kill $runner 2>/dev/null || true
	# QEMU, found by this run's own disk image path (never by name alone: other runs share the host).
	for p in $(pgrep -f "$img" 2>/dev/null || true); do kill "$p" 2>/dev/null || true; done
	sleep 2
	for p in $(pgrep -f "$img" 2>/dev/null || true); do kill -9 "$p" 2>/dev/null || true; done
	rm -f "$img"
}
trap stop EXIT
up=0
for i in $(seq 1 120); do
	if $ssh_ 'uname -m' >/dev/null 2>&1; then up=1; break; fi
	sleep 5
done
[ $up = 1 ] || { echo "smoke-qemu: the guest did not come up (see $work/guest-$$.log)"; exit 1; }
must() { # description, command...: say which step failed, since set -e would exit silently
	d=$1; shift
	"$@" || { echo "smoke-qemu: FAILED: $d"; tail -5 "$work/guest-$$.log" 2>/dev/null; exit 1; }
}
must "make /opt a tmpfs" $ssh_ 'mkdir -p /opt && mount -t tmpfs -o size=4g tmpfs /opt'
must "copy the toolchain tar" sh -c "$ssh_ 'cat > /opt/tc.tar' < '$tar_'"
[ -z "$pkg_" ] || must "copy the package" sh -c "$ssh_ 'cat > /opt/tc.pkg' < '$pkg_'"
[ -z "$rt_" ] || must "copy the runtime package" sh -c "$ssh_ 'cat > /opt/rt.pkg' < '$rt_'"
must "copy smoke-guest.sh" sh -c "$ssh_ 'cat > /root/smoke.sh' < '$here/smoke-guest.sh'"
rc=0
out=$($ssh_ "sh /root/smoke.sh /opt/tc.tar ${pkg_:+/opt/tc.pkg} ${rt_:+/opt/rt.pkg} 2>&1" 2>&1) || rc=$?
echo "smoke-qemu: the guest's smoke test ended with status $rc"
printf '%s\n' "$out" | grep -v libSwiftScan || true
printf '%s\n' "$out" | grep -q '^smoke test passed$' || { echo "smoke-qemu: FAILED: the guest did not print 'smoke test passed'"; exit 1; }
[ -z "$pkg_" ] || printf '%s\n' "$out" | grep -q '^package smoke test passed$' || { echo "smoke-qemu: FAILED: the package did not install and work in the guest"; exit 1; }
[ -z "$rt_" ] || printf '%s\n' "$out" | grep -q '^runtime package smoke test passed$' || { echo "smoke-qemu: FAILED: the runtime package did not run the program alone"; exit 1; }
if [ -n "$kits_" ]; then
	must "copy the kits package" sh -c "$ssh_ 'cat > /opt/kits.pkg' < '$kits_'"
	must "copy the kits proof program" sh -c "$ssh_ 'cat > /opt/proof.tar' < '$proof_'"
	must "copy kits-guest.sh" sh -c "$ssh_ 'cat > /root/kits.sh' < '$here/kits-guest.sh'"
	rc=0; out=$($ssh_ "sh /root/kits.sh /opt/rt.pkg /opt/kits.pkg /opt/proof.tar 2>&1" 2>&1) || rc=$?
	printf '%s\n' "$out"
	printf '%s\n' "$out" | grep -q '^kits package smoke test passed$' || { echo "smoke-qemu: FAILED: the kits package did not work in the guest (status $rc)"; exit 1; }
fi
echo "smoke-qemu: PASS"
