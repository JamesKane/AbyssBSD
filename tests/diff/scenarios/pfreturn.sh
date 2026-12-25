# pf(4) answering what it refuses (docs/net/pf.md F2): resets and unreachables, for connections that come in and that go
# out, and what a connecting program sees. Two VNET jails, the filter in the second.
kldload -n if_epair 2> /dev/null
kldload pf
a=$(ifconfig epair create)
b=${a%a}b
jail -c name=pt1 host.hostname=pt1 path=/ vnet persist vnet.interface=$a
jail -c name=pt2 host.hostname=pt2 path=/ vnet persist vnet.interface=$b
jexec pt1 ifconfig $a name ext1 > /dev/null
jexec pt2 ifconfig $b name ext2 > /dev/null
jexec pt1 ifconfig ext1 inet 10.96.0.1/24 up
jexec pt2 ifconfig ext2 inet 10.96.0.2/24 up
jexec pt1 ifconfig ext1 inet6 2001:db8:96::1/64 no_dad
jexec pt2 ifconfig ext2 inet6 2001:db8:96::2/64 no_dad
jexec pt1 ifconfig ext1 inet6 -ifdisabled
jexec pt2 ifconfig ext2 inet6 -ifdisabled
# An epair and lo0 leave checksums unmade, and FreeBSD's pf answers no segment whose checksum is wrong.
jexec pt1 ifconfig ext1 -txcsum -txcsum6 2> /dev/null
jexec pt2 ifconfig ext2 -txcsum -txcsum6 2> /dev/null
jexec pt2 ifconfig lo0 -txcsum -txcsum6 2> /dev/null
jexec pt2 ifconfig lo0 inet 127.0.0.1/8 up
w=$PWD
in2() {
	show jexec pt2 "$@"
}
load() {
	cat > $w/pf.conf
	in2 pfctl -f $w/pf.conf
}
# What a TCP connection that nobody lets in ends with, and how soon.
try() {
	_j=$1
	shift
	_t=$(date +%s)
	jexec $_j nc -v -N -w 3 "$@" < /dev/null 2>&1 | sed -E -e 's/port ([0-9]+) \(tcp\) failed/port \1 failed/'
	_t=$(($(date +%s) - _t))
	[ $_t -lt 2 ] && echo "(at once)" || echo "(after a while)"
}
# What came to the first jail while it sent a datagram: errors, by kind.
unreach() {
	jexec pt1 netstat -s -p icmp | grep -E 'destination unreachable: ' > before
	jexec pt1 netstat -s -p icmp6 | grep -E 'port unreachable|unreach: ' >> before
	echo x | jexec pt1 nc -u -w 1 "$@" > /dev/null 2>&1
	jexec pt1 netstat -s -p icmp | grep -E 'destination unreachable: ' > after
	jexec pt1 netstat -s -p icmp6 | grep -E 'port unreachable|unreach: ' >> after
	cmp -s before after && echo "(udp $*: nothing said)" || echo "(udp $*: told)"
}
in2 pfctl -e
load << EOF
block return in all
pass in proto { icmp, icmp6 }
pass out all
EOF
in2 pfctl -s rules
try pt1 10.96.0.2 7101
try pt1 2001:db8:96::2 7101
# From the host to itself.
try pt2 127.0.0.1 7108
unreach 10.96.0.2 7102
unreach 2001:db8:96::2 7102
load << EOF
block drop in all
pass in proto { icmp, icmp6 }
EOF
try pt1 10.96.0.2 7101
unreach 10.96.0.2 7102
load << EOF
set block-policy return
block in all
block return-icmp (host-prohib) in proto udp to port 7103
block return-rst (ttl 7) in proto tcp to port 7104
block drop in proto tcp to port 7105
block return out proto tcp to port 7106
pass in proto { icmp, icmp6 }
EOF
in2 pfctl -s rules
unreach 10.96.0.2 7103
try pt1 10.96.0.2 7104
try pt1 10.96.0.2 7105
try pt2 10.96.0.1 7106
home pt1 ext1
home pt2 ext2
jail -r pt1
jail -r pt2
ifconfig ext1 destroy 2> /dev/null || ifconfig $a destroy
kldunload pf
echo "(kldunload $?)"
