# lagg(4) (docs/NET-INTERFACES.md): three epairs between two VNET jails as one interface: which carries what under each
# protocol, what a port gives up and is given back, and what the lagg and its ports tell each other. Hardware addresses
# vary.
kldload -n if_epair 2> /dev/null
kldload -n if_lagg 2> /dev/null
kldload -n if_vlan 2> /dev/null
masked() {
	sed -E -e 's/([0-9a-f]{2}:){5}[0-9a-f]{2}/<mac>/g' -e 's/fe80::[0-9a-f:]+/fe80::<iid>/g' \
	    -e 's/scopeid 0x[0-9a-f]+/scopeid <n>/' -e 's/^(ifconfig: .*: [A-Za-z ]+) \(.*\)$/\1/'
}
ifconfig -C | tr ' ' '\n' | grep lagg
show sysctl net.link.lagg.failover_rx_all net.link.lagg.default_use_flowid net.link.lagg.default_use_numa
show sysctl net.link.lagg.default_flowid_shift
jail -c name=l1 host.hostname=l1 path=/ vnet persist
jail -c name=l2 host.hostname=l2 path=/ vnet persist
for i in 0 1 2; do
	e=$(ifconfig epair create)
	ifconfig $e vnet l1
	ifconfig ${e%a}b vnet l2
	jexec l1 ifconfig $e name w$i > /dev/null
	jexec l2 ifconfig ${e%a}b name w$i > /dev/null
	jexec l1 ifconfig w$i ether 02:00:00:00:01:0$i up
	jexec l2 ifconfig w$i ether 02:00:00:00:02:0$i up
done
one() {
	show jexec l1 "$@" 2>&1 | masked
}
two() {
	show jexec l2 "$@" 2>&1 | masked
}
# ask ADDRESS: whether l2 has an answer from l1.
ask() {
	echo "($1: $(jexec l2 ping -q -n -c 1 -W 500 $1 2>&1 | grep -o '[01] packets received'))"
}
# out JAIL PORT: how many packets it has sent. count ADDRESS: how many each port sends for 6 pings.
out() {
	jexec $1 netstat -I $2 -n -b --libxo json | sed -E 's/.*"sent-packets":([0-9]+).*/\1/' | head -1
}
count() {
	a0=$(out l1 w0) a1=$(out l1 w1) a2=$(out l1 w2)
	jexec l1 ping -q -n -c 6 -i 0.05 -W 500 $1 | grep -o '[0-9]* packets received'
	echo "(sent: $(($(out l1 w0) - a0)) $(($(out l1 w1) - a1)) $(($(out l1 w2) - a2)))"
}

# Alone, then with ports: the first sets the MTU and the address.
one ifconfig lagg create
one ifconfig -v lagg0
one ifconfig lagg0 inet 10.1.0.1/24 up
one ping -q -n -c 1 -W 500 10.1.0.2
one ifconfig w0 mtu 1400
one ifconfig lagg0 laggport w0 laggport w2
show jexec l1 ifconfig -v lagg0
show jexec l1 ifconfig w0
show jexec l1 ifconfig w2
one ifconfig lagg0 laggport w1
show jexec l1 ifconfig lagg0
two ifconfig lagg0 create laggport w0 laggport w1 laggport w2 inet 10.1.0.2/24 up
two ifconfig lagg0
ask 10.1.0.1
one arp -an

# What cannot be.
one ifconfig lagg0 laggport w0
one ifconfig lagg0 laggport lagg0
one ifconfig lagg0 laggport lo0
one ifconfig lagg0 laggport nonesuch0
one ifconfig lagg0 -laggport lo0
one ifconfig lagg0 -laggport nonesuch0
one ifconfig lagg1 create
one ifconfig lagg1 laggport w0
one ifconfig lagg1 laggport lagg0
one ifconfig lagg0 -laggport lagg1
one ifconfig lagg1 destroy
one ifconfig w0 mtu 1300
one ifconfig w0 laggport w1
one ifconfig lagg0 rr_limit 5
one ifconfig lagg0 lacp_strict
one ifconfig lagg create laggtype nonesuch

# Failover.
count 10.1.0.2
one ifconfig w0 down
show jexec l1 ifconfig lagg0
count 10.1.0.2
one sysctl net.link.lagg.failover_rx_all=1
two sysctl net.link.lagg.failover_rx_all=1
count 10.1.0.2
one ifconfig w1 down
one ifconfig w2 down
one ifconfig lagg0
one ping -q -n -c 1 -W 500 10.1.0.2
one ifconfig lagg0 down
one ifconfig lagg0 up
show jexec l1 ifconfig lagg0
count 10.1.0.2
one ifconfig lagg0 down
show jexec l1 ifconfig w1
one ifconfig lagg0 up

# The others.
for j in l1 l2; do jexec $j ifconfig lagg0 laggproto roundrobin; done
one ifconfig -v lagg0
count 10.1.0.2
one ifconfig lagg0 rr_limit 3
one ifconfig -v lagg0
count 10.1.0.2
for j in l1 l2; do jexec $j ifconfig lagg0 laggproto broadcast; done
one ifconfig lagg0
count 10.1.0.2
for j in l1 l2; do jexec $j ifconfig lagg0 laggproto loadbalance; done
one ifconfig lagg0 lagghash l2,l4
one ifconfig lagg0 use_flowid flowid_shift 8
one ifconfig -v lagg0
one ifconfig lagg0 -use_flowid
one ifconfig -v lagg0
one ifconfig lagg0 use_numa lagghash l3
one ifconfig -v lagg0
ask 10.1.0.1
for j in l1 l2; do jexec $j ifconfig lagg0 laggproto none; done
one ifconfig lagg0
ask 10.1.0.1
for j in l1 l2; do jexec $j ifconfig lagg0 laggproto failover; done
ask 10.1.0.1

# LACP, until both sides agree; then with a link gone, and back. Keys and port numbers are of interfaces' indexes.
lacp() {
	show jexec $1 ifconfig -v lagg0 2>&1 | masked | sed -E -e 's/([0-9A-F]{2}-){5}[0-9A-F]{2}/<mac>/g' \
	    -e 's/\(8000,<mac>,[0-9A-F]{4},8000,[0-9A-F]{4}\)/(8000,<mac>,<key>,8000,<port>)/g' \
	    -e 's/\(8000,<mac>,[0-9A-F]{4},0000,0000\)/(8000,<mac>,<key>,0000,0000)/g' -e 's/flapping: [0-9]+/flapping: <n>/'
}
show sysctl net.link.lagg.lacp.default_strict_mode
one ifconfig lagg0 laggproto lacp
lacp l1
one ifconfig w0
one ping -q -n -c 1 -W 500 10.1.0.2
two ifconfig lagg0 laggproto lacp
sleep 20
lacp l1
lacp l2
ask 10.1.0.1
one ifconfig lagg0 lacp_fast_timeout -lacp_strict
lacp l1
one ifconfig lagg0 -lacp_fast_timeout lacp_strict lacp_txtest lacp_rxtest
lacp l1
one ifconfig lagg0 -lacp_txtest -lacp_rxtest
one ifconfig lagg0 -laggport w2
sleep 5
lacp l1
ask 10.1.0.1
one ifconfig lagg0 laggport w2
sleep 45
lacp l1
ask 10.1.0.1
for j in l1 l2; do jexec $j ifconfig lagg0 laggproto failover; done
one ifconfig w0
ask 10.1.0.1

# Address, MTU, what is received, and a VLAN on it.
one ifconfig lagg0 ether 02:00:00:00:01:99
show jexec l1 ifconfig w1
show jexec l1 ifconfig lagg0
one ifconfig lagg0 mtu 1300
show jexec l1 ifconfig w2
one ifconfig lagg0 promisc
one ifconfig w1
one ifconfig lagg0 -promisc
one ifconfig w1
one ifconfig lagg0 -txcsum
one ifconfig w1
one ifconfig lagg0 txcsum
one ifconfig lagg0.5 create inet 10.1.5.1/24 up
two ifconfig lagg0.5 create inet 10.1.5.2/24 up
one ifconfig lagg0.5
ask 10.1.5.1

# Ports leave: the first, one that is moved, and all with the lagg.
one ifconfig lagg0 -laggport w0
show jexec l1 ifconfig w0
show jexec l1 ifconfig lagg0
one ifconfig lagg0 laggport w0
show jexec l1 ifconfig lagg0
ifconfig w1 -vnet l1
ifconfig w1 | masked
show jexec l1 ifconfig lagg0
ifconfig w1 destroy
two ifconfig lagg0
one ifconfig lagg0.5 destroy
two ifconfig lagg0.5 destroy
one ifconfig lagg0 destroy
show jexec l1 ifconfig w0
show jexec l1 ifconfig w2

# A port with IPv6 loses it.
one ifconfig w0 inet6 -ifdisabled up
one ifconfig lagg0 create laggport w0
one ifconfig w0
one ifconfig lagg0 destroy

# In a jail, its ports outside.
one ifconfig lagg0 create laggport w0 laggport w2 up
jail -c name=l3 host.hostname=l3 path=/ vnet persist
ifconfig lagg0 -vnet l1
ifconfig lagg0 | masked
ifconfig lagg0 vnet l3
jexec l3 ifconfig lagg0 inet 10.1.0.1/24 up
ask 10.1.0.1
jexec l3 ifconfig lagg0 destroy
one ifconfig w0
jail -r l3
two ifconfig lagg0 destroy
for i in 0 2; do jexec l1 ifconfig w$i destroy; done
jail -r l1 l2
