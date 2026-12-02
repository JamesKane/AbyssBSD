#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# The test that needs two file systems, on FreeBSD: a folder moved from the
# VM's UFS to a tmpfs beside it (AcrossVolumesTests). The jail has one file
# system, where it skips; this boots the local VM, runs it, requires that it
# PASSED and was not skipped, and powers the guest off from inside (killing
# QEMU loses writes).
#
#   VM_DIR=~/Projects/desktop/otorongo-vm tools/ci/vm/cross-volume.sh
#
# The VM directory is the one README.md describes (image, key, known_hosts).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
export VM_DIR=${VM_DIR:-$HOME/Projects/desktop/otorongo-vm}
SSH="$HERE/ssh-amd64.sh"
[ -f "$VM_DIR/qemu-amd64.pid" ] && kill -0 "$(cat "$VM_DIR/qemu-amd64.pid")" 2>/dev/null || \
    VM_CPUS=${VM_CPUS:-6} VM_RAM=${VM_RAM:-12G} "$HERE/run-amd64.sh"
for i in $(seq 1 60); do "$SSH" true 2>/dev/null && break; sleep 5; done
"$SSH" true
rsync -a --delete --exclude .build --exclude .git --exclude .claude --exclude /import/ \
    -e "ssh -i $VM_DIR/id_ed25519 -p 2224 -o StrictHostKeyChecking=no -o UserKnownHostsFile=$VM_DIR/known_hosts-amd64" \
    "$ROOT/" jkane@127.0.0.1:otorongo/
status=0
"$SSH" 'mkdir -p ~/tmp /tmp/across && (mount | grep -q /mnt/t || (sudo mkdir -p /mnt/t && sudo mount -t tmpfs tmpfs /mnt/t)) && sudo chown "$(id -un)" /mnt/t
cd ~/otorongo/Packages/otorongo-shell && export PATH=/usr/local/swift6/usr/local/bin:$PATH
swift build --build-tests > ~/build-shell.log 2>&1 || { echo "build failed"; tail -20 ~/build-shell.log; exit 1; }
XDG_RUNTIME_DIR=/mnt/t TMPDIR=$HOME/tmp swift test --skip-build --filter AcrossVolumesTests 2>&1' > "${TMPDIR:-$HOME}/cross-volume.out" || status=1
cat "${TMPDIR:-$HOME}/cross-volume.out"
"$SSH" "sudo shutdown -p now" >/dev/null 2>&1 || true
if ! grep -q 'aFolderMovedAcrossArrivesWholeAndLeavesNothing() passed' "${TMPDIR:-$HOME}/cross-volume.out"; then
    echo "cross-volume: the test did not pass (skipped, or failed)" >&2
    status=1
fi
[ $status -eq 0 ] && echo "cross-volume: ok (UFS to tmpfs)"
exit $status
