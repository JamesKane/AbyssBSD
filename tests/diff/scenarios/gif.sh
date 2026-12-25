# gif(4) (docs/net/interfaces.md): tunnels between two VNET jails joined by an epair, over IPv4 and IPv6; what is refused;
# when one runs; what goes over the wire; options, link flags, a tunnel in a tunnel, a routing table of its own, bridges
# joined by EtherIP; moved and destroyed.
kldload -n if_gif 2> /dev/null
kldload -n if_epair 2> /dev/null
kldload -n if_bridge 2> /dev/null
ifconfig -C | tr ' ' '\n' | grep gif
kldstat -q -m if_gif && echo there
jail -c name=g1 host.hostname=g1 path=/ vnet persist
jail -c name=g2 host.hostname=g2 path=/ vnet persist
e=$(ifconfig epair create)
ifconfig $e vnet g1
ifconfig ${e%a}b vnet g2
jexec g1 ifconfig $e name wire > /dev/null
jexec g2 ifconfig ${e%a}b name wire > /dev/null
masked() {
	sed -E -e 's/([0-9a-f]{2}:){5}[0-9a-f]{2}/<mac>/g' -e 's/fe80::[0-9a-f:]+/fe80::<iid>/g' \
	    -e 's/scopeid 0x[0-9a-f]+/scopeid <n>/' -e 's/^(ifconfig: .*: [A-Za-z ]+) \(.*\)$/\1/'
}
one() {
	show jexec g1 "$@" 2>&1 | masked
}
two() {
	show jexec g2 "$@" 2>&1 | masked
}
# ask ADDRESS: whether g2 has an answer from g1.
ask() {
	echo "($1: $(jexec g2 ping -q -n -c 1 -t 3 $1 2>&1 | grep -o '[01] packets received'))"
}
for j in 1 2; do
	jexec g$j ifconfig lo0 inet 127.0.0.1/8 up
	jexec g$j ifconfig wire inet 192.0.2.$j/24 up
	jexec g$j ifconfig wire inet6 2001:db8::$j/64 no_dad
done
one sysctl net.link.gif net.inet.ip.gifttl net.inet6.ip6.gifhlim

# New, given ends, addresses.
one ifconfig gif create
one ifconfig gif0
one ifconfig gif0 up
one ifconfig gif0 tunnel 192.0.2.1 192.0.2.2
one ifconfig gif0
one ifconfig gif0 inet 10.0.0.1/24
one ifconfig gif0 inet 10.0.0.1/32 10.0.0.2
one ifconfig gif0 inet6 fd00::1/64 no_dad
one ifconfig gif0
one ifconfig -g gif
two ifconfig gif0 create
two ifconfig gif0 tunnel 192.0.2.2 192.0.2.1
two ifconfig gif0 inet 10.0.0.2/32 10.0.0.1
two ifconfig gif0 inet6 fd00::2/64 no_dad
two netstat -rn -f inet | grep gif
ask 10.0.0.1
ask fd00::1

# What cannot be.
one ifconfig gif1 create
one ifconfig gif1 tunnel 192.0.2.1 192.0.2.2
one ifconfig gif1 tunnel 0.0.0.0 192.0.2.2
one ifconfig gif1 inet6 tunnel 2001:db8::1 ::
one ifconfig gif1 inet6 tunnel fe80::1%nosuch fe80::2%nosuch
one ifconfig gif0 tunnel 192.0.2.1 192.0.2.2
one ifconfig wire tunnel 192.0.2.1 192.0.2.2
one ifconfig lo0 deletetunnel
one ifconfig gif0 mtu 1279
one ifconfig gif0 mtu 8193
one ifconfig gif0 mtu 8192
one ifconfig gif0 mtu 1280
one ifconfig gif0 ether 02:00:00:00:00:01
one ifconfig gif0 tunnelfib 99
one ifconfig gif0 tunnelfib 0
one ifconfig gif1 destroy

# It runs while its near end is an address of this host.
one ifconfig wire inet 192.0.2.1 delete
one ifconfig gif0
one ping -q -n -c 1 -t 1 10.0.0.2
one ifconfig wire inet 192.0.2.1/24
one ifconfig gif0
ask 10.0.0.1
one ifconfig gif0 down
ask 10.0.0.1
one ifconfig gif0 up
ask 10.0.0.1
one ifconfig gif0 deletetunnel
one ifconfig gif0
one ping -q -n -c 1 -t 1 10.0.0.2

# Over the wire: IPv4 and IPv6 in IPv4, in IPv6; the class of service and hops outside; pieces.
# seen FILTER COMMAND...: the first packet that g1's wire sees.
seen() {
	f=$1
	shift
	{ sleep 1; "$@" > /dev/null 2>&1; } &
	jexec g1 timeout 5 tcpdump -n -v -c 1 -i wire "$f" 2> /dev/null |
	    sed -E -e 's/^[0-9:.]+ //' -e 's/id [0-9]+/id <n>/g' -e 's/flowlabel 0x[0-9a-f]+/flowlabel <n>/g'
	wait
}
one ifconfig gif0 tunnel 192.0.2.1 192.0.2.2
seen 'ip proto 4' jexec g2 ping -n -c 1 -t 2 -z 3 10.0.0.1
seen 'ip proto 41' jexec g2 ping -n -c 1 -t 2 fd00::1
two ifconfig gif0 link1
seen 'ip proto 4' jexec g2 ping -n -c 1 -t 2 -z 3 10.0.0.1
two ifconfig gif0 -link1
jexec g2 sysctl net.inet.ip.gifttl=7 net.inet6.ip6.gifhlim=8
seen 'ip proto 4' jexec g2 ping -n -c 1 -t 2 10.0.0.1
jexec g2 ping -q -n -c 1 -s 8000 -t 3 10.0.0.1 | grep received
one ifconfig gif0 inet6 tunnel 2001:db8::1 2001:db8::2
one ifconfig gif0
two ifconfig gif0 inet6 tunnel 2001:db8::2 2001:db8::1
seen 'ip6 proto 4' jexec g2 ping -n -c 1 -t 2 10.0.0.1
seen 'ip6 proto 41' jexec g2 ping -n -c 1 -t 2 fd00::1
seen 'ip6 proto 44' jexec g2 ping -n -c 1 -s 1240 -t 2 10.0.0.1
two ifconfig gif0 noclamp
two ifconfig gif0
seen 'ip6 proto 4' jexec g2 ping -n -c 1 -s 1240 -t 2 10.0.0.1
two ifconfig gif0 -noclamp
ask 10.0.0.1
ask fd00::1

# Packets from another than the far end.
one ifconfig gif0 tunnel 192.0.2.1 192.0.2.2
two ifconfig gif0 tunnel 192.0.2.2 192.0.2.1
jexec g2 ifconfig wire inet 192.0.2.3/32 alias
two ifconfig gif0 tunnel 192.0.2.3 192.0.2.1
ask 10.0.0.1
one ifconfig gif0 ignore_source
one ifconfig gif0
two netstat -s -p ip | grep -i tunnel
ask 10.0.0.1
one ifconfig gif0 noclamp
one ifconfig gif0 -ignore_source
one ifconfig gif0
two ifconfig gif0 tunnel 192.0.2.2 192.0.2.1
ask 10.0.0.1

# What a listener on it sees.
{ sleep 1; jexec g2 ping -q -n -c 1 -t 2 10.0.0.1 > /dev/null; } &
jexec g1 timeout 10 tcpdump -n -c 1 -i gif0 icmp 2> /dev/null | sed -E -e 's/^[0-9:.]+ //' -e 's/id [0-9]+, seq/id <n>, seq/'
wait

# A tunnel in it: one more than there may be.
for j in 1 2; do
	jexec g$j ifconfig gif1 create > /dev/null
	jexec g$j ifconfig gif1 tunnel 10.0.0.$j 10.0.0.$((3 - j))
	jexec g$j ifconfig gif1 inet 10.0.1.$j/32 10.0.1.$((3 - j))
done
two ping -q -n -c 1 -t 1 10.0.1.1
jexec g1 sysctl net.link.gif.max_nesting=2
jexec g2 sysctl net.link.gif.max_nesting=2
ask 10.0.1.1
one ifconfig gif1 destroy
two ifconfig gif1 destroy

# Bridges, joined by frames in it, which packets pass too.
for j in 1 2; do
	jexec g$j ifconfig bridge0 create > /dev/null
	show jexec g$j ifconfig bridge0 addm gif0
	jexec g$j ifconfig bridge0 ether 02:00:00:00:09:0$j
	jexec g$j ifconfig bridge0 inet 10.9.0.$j/24 up
done
one ifconfig bridge0 | grep -v -e groups -e nd6
ask 10.9.0.1
ask 10.0.0.1
seen 'ip proto 97' jexec g2 ping -n -c 1 -t 2 10.9.0.1
one ifconfig bridge0 deletem gif0
ask 10.9.0.1

# In another jail, where it has no ends.
jail -c name=g3 host.hostname=g3 path=/ vnet persist
ifconfig gif7 create
ifconfig gif7 tunnel 127.0.0.1 127.0.0.2
ifconfig gif7 vnet g3
show jexec g3 ifconfig gif7
one ifconfig gif0 destroy
two ifconfig gif0 destroy
two ifconfig gif0
# A jail that goes gives its interfaces back, and the next scenario's would get other names.
jexec g1 ifconfig wire destroy
home g3 gif7
ifconfig gif7 destroy
jail -r g1 g2 g3
