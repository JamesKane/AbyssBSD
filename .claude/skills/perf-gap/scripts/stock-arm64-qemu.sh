#!/bin/sh
# Stock FreeBSD arm64 under QEMU on the build server, running a ubench binary from rc.local:
# its instruction counts to set beside ours (SKILL.md section 4).
#   stock-arm64-qemu.sh prep UBENCH      copy the multi-user image into $D and install UBENCH (doas)
#   stock-arm64-qemu.sh run LOG [QEMU arguments]
# Count: run LOG -icount shift=0,sleep=off. Trace: add -qmp unix:$D/q.sock,server=on,wait=off, set SMP=2,
# and run `python3.12 count-insns.py record $D/q.sock LOG TRACE` beside it. Without -icount a traced
# FreeBSD only spins in lock_delay: its timer ticks take all the time.
set -e
D=${D:-$HOME/abyss/icount-fbsd}
mkdir -p "$D/mnt"
case $1 in
prep)
	cp "$HOME"/abyss/perf/freebsd-15.2-RELEASE-aarch64-multiuser.img "$D/disk.img"
	md=$(doas mdconfig -a -t vnode -f "$D/disk.img")
	part=$(gpart show -p "$md" | awk '/freebsd-ufs/{print $3}')
	doas mount "/dev/$part" "$D/mnt"
	doas mkdir -p "$D/mnt/usr/bench"
	doas install -m 755 "$2" "$D/mnt/usr/bench/ubench"
	printf '#!/bin/sh\necho kbench begin\n/usr/bench/ubench p4\nshutdown -p now\n' > "$D/rc.local"
	doas cp "$D/rc.local" "$D/mnt/etc/rc.local"
	cp "$D/mnt/boot/kernel/kernel" "$D/kernel-fbsd"
	doas umount "$D/mnt"
	doas mdconfig -d -u "$md"
	cp /usr/local/share/qemu/edk2-arm-vars.fd "$D/vars.fd"
	;;
run)
	log=$2
	shift 2
	# As xtask starts ours (xtask/src/qemu.rs).
	exec timeout 3000 qemu-system-aarch64 -machine virt,gic-version=3,acpi=on -accel tcg -cpu max \
	    -smp "${SMP:-8}" -m 2G \
	    -drive if=pflash,unit=0,format=raw,readonly=on,file=/usr/local/share/qemu/edk2-aarch64-code.fd \
	    -drive if=pflash,unit=1,format=raw,file="$D/vars.fd" \
	    -drive if=none,id=disk0,format=raw,file="$D/disk.img" -device virtio-blk-pci,drive=disk0,bootindex=0 \
	    -device pcie-root-port,id=rp0,chassis=1,slot=1 -device virtio-rng-pci,bus=rp0 \
	    -nic none -no-reboot -display none -serial "file:$log" "$@"
	;;
esac
