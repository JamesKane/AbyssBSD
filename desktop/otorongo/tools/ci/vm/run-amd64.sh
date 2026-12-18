#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Boot the Otorongo FreeBSD 15.1 amd64 VM headless (QEMU + KVM): a local
# stand-in for the otorongo-ci jail when abyss-build is unreachable.
# ssh: ./ssh-amd64.sh
set -eu
D=${VM_DIR:-$(cd "$(dirname "$0")" && pwd)}
exec qemu-system-x86_64 -enable-kvm -cpu host \
  -smp ${VM_CPUS:-8} -m ${VM_RAM:-16G} \
  -drive if=none,id=hd0,format=qcow2,file="$D/freebsd-15.1-amd64.qcow2" -device virtio-blk-pci,drive=hd0 \
  $([ -f "$D/seed.iso" ] && echo "-drive if=none,id=cd0,format=raw,readonly=on,file=$D/seed.iso -device virtio-blk-pci,drive=cd0") \
  -netdev user,id=n0,hostfwd=tcp:127.0.0.1:2224-:22 -device virtio-net-pci,netdev=n0 \
  -device virtio-rng-pci \
  -display none -serial file:"$D/console-amd64.log" \
  -pidfile "$D/qemu-amd64.pid" -daemonize
