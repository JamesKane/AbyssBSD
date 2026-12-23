#!/bin/sh
# UDP to the peer without pf, with it loaded and off, and with rules that keep
# state: what the sender sent, what the peer got, and who dropped the rest. With
# `--prof` the `kbench` lines end each run's profile.
peer=$1
cp /mnt/iperf3 /mnt/libiperf.so.0 /tmp/ && umount /mnt
for irq in $(vmstat -ai | awk '/virtio_pci|vtnet|nvme/ { sub(/^irq/, "", $1); sub(/:$/, "", $1); print $1 }'); do
	cpuset -l 0 -x "$irq"
done
for i in $(jot 120); do
	ifconfig vtnet0 | grep -q 'inet 10\.77\.0\.' && break
	sleep 1
done
export LD_LIBRARY_PATH=/tmp
counts() {
	netstat -s -p udp | awk '/datagrams output/ { printf "udpout %s ", $1 }'
	netstat -s -p ip | awk '/packets sent from this host/ { printf "ipout %s ", $1 } /output packets dropped/ { printf "ipdrop %s ", $1 }'
	netstat -I vtnet0 -bdn | awk 'NR == 2 { printf "if %s", $0 }'
	echo
}
run() {
	for l in 64 512 1448; do
		echo "probe $1 l=$l before $(counts)"
		echo "kprof resume"
		/tmp/iperf3 -f k -c "$peer" -t 4 -O 1 -u -b 0 -l $l 2>&1 | grep 'sender\|receiver\|error' | sed "s/^/probe $1 l=$l /"
		echo "kbench $1.$l 1 ns/op"
		echo "kprof pause"
		echo "probe $1 l=$l after  $(counts)"
	done
}
echo "kprof pause"
run nopf
kldload pf
run off
pfctl -ef - << END 2> /dev/null
set limit states 2000000
block in
pass out
pass in on lo0
pass in on vtnet0 inet proto icmp
pass in on vtnet0 proto { tcp udp } from 10.77.0.1
END
run on
pfctl -s info | sed 's/^/probe info /'
shutdown -p now
