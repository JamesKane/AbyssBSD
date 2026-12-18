#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Fetch, verify, boot and provision the amd64 VM, then run Otorongo's tests in it.
set -eu
D=$(cd "$(dirname "$0")" && pwd); cd "$D"
REPO=${REPO:-$(cd "$D/../../.." && pwd)}   # desktop/otorongo, wherever the repository is
BASE=https://download.freebsd.org/releases/VM-IMAGES/15.1-RELEASE/amd64/Latest
IMG=FreeBSD-15.1-RELEASE-amd64-BASIC-CLOUDINIT-ufs.qcow2.xz
if [ ! -f freebsd-15.1-amd64.qcow2 ]; then
  [ -f CHECKSUM.SHA512-amd64 ] || curl -sSfL -A "otorongo-build/0.1" -o CHECKSUM.SHA512-amd64 $BASE/CHECKSUM.SHA512
  [ -f $IMG ] || curl -sSfL -C - -A "otorongo-build/0.1" -o $IMG $BASE/$IMG
  want=$(grep "($IMG)" CHECKSUM.SHA512-amd64 | awk '{print $NF}')
  got=$(sha512sum $IMG | awk '{print $1}')
  [ "$want" = "$got" ] || { echo "checksum mismatch"; exit 1; }
  xz -dkc $IMG > freebsd-15.1-amd64.qcow2
  qemu-img resize freebsd-15.1-amd64.qcow2 60G
fi
[ -f qemu-amd64.pid ] && kill -0 "$(cat qemu-amd64.pid)" 2>/dev/null || ./run-amd64.sh
for i in $(seq 1 60); do ./ssh-amd64.sh test -f /home/jkane/.cloud-init-done 2>/dev/null && break; sleep 10; done
./ssh-amd64.sh 'sudo growfs -y / >/dev/null 2>&1 || true; df -h / | tail -1'
PKGS=$(grep -v '^[[:space:]]*#' "$REPO/tools/ci/packages.txt" | grep -v '^[[:space:]]*$' | tr '\n' ' ')
for n in 1 2 3 4; do ./ssh-amd64.sh "sudo env ASSUME_ALWAYS_YES=yes pkg install -y $PKGS" >/dev/null && break; echo "pkg retry $n"; done
./ssh-amd64.sh '/usr/local/swift6/usr/local/bin/swift --version' 
rsync -a --delete --exclude .build --exclude .git --exclude /import/ -e "$D/ssh-amd64.sh" "$REPO/" :otorongo/ 2>/dev/null || \
  rsync -a --delete --exclude .build --exclude .git --exclude /import/ -e "ssh -i $D/id_ed25519 -p 2224 -o StrictHostKeyChecking=no -o UserKnownHostsFile=$D/known_hosts-amd64" "$REPO/" jkane@127.0.0.1:otorongo/
./ssh-amd64.sh 'cd ~/otorongo && PATH=/usr/local/swift6/usr/local/bin:$PATH tools/dev test' 2>&1 | grep -E "^==>|error:|✘|Test run with|Executed [0-9]+ tests, with" | sort -u
./ssh-amd64.sh 'cd ~/otorongo && PATH=/usr/local/swift6/usr/local/bin:$PATH tools/check-library-evolution.sh 2>&1 | grep -E "client:|library evolution"'

# Power the guest off cleanly. Killing QEMU outright lost guest writes
# once (an installed swift6 vanished); after the guest syncs, QEMU may linger.
./ssh-amd64.sh "sudo shutdown -p now" >/dev/null 2>&1 || true
