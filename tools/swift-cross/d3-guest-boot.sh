#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Boot the aarch64 AbyssBSD guest of the D3 run (docs/d3/AARCH64.md): virtio-gpu card (id gpu0, card1), ramfb (card0), USB and virtio keyboard and tablet, ssh on 2233, QMP in /run/user/1000/d3a.qmp.
cd "$(dirname "$0")/../.."
exec cargo xtask run --arch aarch64 --release --smp 4 --mem 4G --disk ${D3_DISK:-$HOME/.cache/d3-aarch64/disk-board.img} --forward 2233:22 --qmp /run/user/1000/d3a.qmp --usb --virtio-gpu
