#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Captures how FreeBSD sees a machine, for tests/corpus/<machine>/freebsd and
# tests/corpus/acpi/<machine>. Run it as root on the machine, one stage at a
# time, and copy each stage's output off before the next:
#
#   sh freebsd-ground-truth.sh system DIR   listing tools only, no /dev/mem
#   sh freebsd-ground-truth.sh acpi DIR     the binary tables (ACPICA's acpidump)
#   sh freebsd-ground-truth.sh firmware DIR dmidecode and acpidump -dt
#
# The last two read /dev/mem, which has reset FreeBSD machines here; do not
# run them on the Orange Pi 6 Plus. Needs the acpica-tools and dmidecode
# packages. For a complete boot log, boot with boot_verbose="YES" and
# kern.msgbufsize="1048576" in loader.conf.
#
# Read-only: it loads no module and writes only under DIR. The output is RAW:
# it holds serial numbers, the system UUID and network addresses, which must
# be removed before anything is committed. The MSDM and SLIC tables (the
# Windows licence) are never kept, nor is VFCT (AMD's video BIOS).

set -u

stage=${1:?usage: freebsd-ground-truth.sh system|acpi|firmware DIR}
dir=${2:?usage: freebsd-ground-truth.sh system|acpi|firmware DIR}
if [ "$(id -u)" -ne 0 ]; then
	echo "run it as root" >&2
	exit 1
fi
umask 077
mkdir -p "$dir/freebsd" "$dir/acpi" || exit 1
dir=$(realpath "$dir") || exit 1
out=$dir/freebsd

# run FILE COMMAND: COMMAND's output (and errors) into $out/FILE.
run() {
	echo "== $1"
	sh -c "$2" >"$out/$1" 2>&1 </dev/null || echo "(exit $?)" >>"$out/$1"
}

case $stage in
system)
	run uname.txt 'uname -a; freebsd-version -kru'
	run loader.conf.txt 'cat /boot/loader.conf'
	run dmesg.boot.txt 'cat /var/run/dmesg.boot'
	run devinfo.txt 'devinfo'
	run devinfo-rv.txt 'devinfo -rv'
	run devinfo-u.txt 'devinfo -u'
	run pciconf-lvbc.txt 'pciconf -lvbc'
	run usbconfig.txt 'usbconfig; usbconfig dump_device_desc; usbconfig dump_curr_config_desc'
	run kldstat.txt 'kldstat -v'
	run vmstat-i.txt 'vmstat -ia'
	run kenv.txt 'kenv'
	run ifconfig-a.txt 'ifconfig -a; ifconfig -m'
	run storage.txt 'camcontrol devlist -v; for d in $(sysctl -n kern.disks); do
		echo "== $d"; diskinfo -v $d; camcontrol identify $d; done;
		nvmecontrol devlist; geom disk list; gpart show -p'
	run efi.txt 'efibootmgr -v; efivar -l'
	run memory-map.txt 'sysctl machdep.efi_map machdep.smap'
	run sound.txt 'cat /dev/sndstat; mixer -a; sysctl dev.hdac dev.hdacc dev.hdaa dev.pcm'
	run cpu.txt 'sysctl hw.model hw.ncpu hw.physmem dev.cpu kern.sched.topology_spec kern.timecounter kern.eventtimer'
	run sysctl-a.txt 'sysctl -a'
	;;
acpi)
	cd "$dir/acpi" || exit 1
	/usr/local/bin/acpidump -b || exit 1
	rm -f msdm*.dat slic*.dat vfct*.dat
	ls -l
	;;
firmware)
	run dmidecode.txt 'dmidecode'
	export TMPDIR="$dir"
	run acpidump-dt.txt '/usr/sbin/acpidump -dt'
	;;
*)
	echo "unknown stage: $stage" >&2
	exit 1
	;;
esac
