# vlan(4) (docs/net/interfaces.md): VLANs of an epair between two VNET jails, by parameters, by name and set later;
# VLANs on VLANs and on a bridge; what is refused; priorities, MTUs, and what a parent and its VLANs tell each other.
# Hardware addresses vary. A failed request's extended error is not shown, AbyssBSD keeping none.
kldload -n if_epair 2> /dev/null
kldload -n if_bridge 2> /dev/null
kldload -n if_vlan 2> /dev/null
masked() {
	sed -E -e 's/([0-9a-f]{2}:){5}[0-9a-f]{2}/<mac>/g' -e 's/fe80::[0-9a-f:]+/fe80::<iid>/g' \
	    -e 's/scopeid 0x[0-9a-f]+/scopeid <n>/' -e 's/^(ifconfig: .*: [A-Za-z ]+) \(.*\)$/\1/'
}
ifconfig -C | tr ' ' '\n' | grep -v -e pflog -e gif -e lagg -e usbus -e wlan
show sysctl net.link.vlan
jail -c name=v1 host.hostname=v1 path=/ vnet persist
jail -c name=v2 host.hostname=v2 path=/ vnet persist
e=$(ifconfig epair create)
ifconfig $e vnet v1
ifconfig ${e%a}b vnet v2
jexec v1 ifconfig $e name wire > /dev/null
jexec v2 ifconfig ${e%a}b name wire > /dev/null
one() {
	show jexec v1 "$@" 2>&1 | masked
}
two() {
	show jexec v2 "$@" 2>&1 | masked
}
# ask ADDRESS: whether v2 has an answer from v1.
ask() {
	echo "($1: $(jexec v2 ping -q -n -c 1 -W 500 $1 2>&1 | grep -o '[01] packets received'))"
}
one ifconfig wire up
two ifconfig wire up

# By parameters, and set later.
one ifconfig vlan create vlandev wire vlan 42
one ifconfig vlan0
one ifconfig vlan0 inet 10.0.0.1/24 up
two ifconfig vlan create
two ifconfig vlan0
two ifconfig vlan0 mtu 1400
two ifconfig vlan0 inet 10.0.0.2/24 up
ask 10.0.0.1
two ifconfig vlan0 vlan 42 vlandev wire
two ifconfig vlan0
ask 10.0.0.1
two ifconfig vlan0 vlan 43 vlandev wire
ask 10.0.0.1
two ifconfig vlan0 vlan 42 vlandev wire
ask 10.0.0.1
two ifconfig -g vlan

# By name.
one ifconfig wire.7 create
one ifconfig wire.7 inet 10.0.7.1/24 up
two ifconfig wire.7 create inet 10.0.7.2/24 up
ask 10.0.7.1
two ifconfig wire.7

# On another VLAN: 802.1Q in 802.1ad, three deep.
for j in v1 v2; do
	jexec $j ifconfig vlan5 create vlandev wire vlan 5 vlanproto 802.1ad up
	jexec $j ifconfig vlan6 create vlandev vlan5 vlan 6 vlanproto 802.1ad up
	jexec $j ifconfig vlan6.42 create inet 10.6.42.${j#v}/24 up
done
ask 10.6.42.1
one ifconfig vlan6
one ifconfig vlan6.42
one ifconfig vlan5 destroy
one ifconfig vlan6.42 promisc
one ifconfig wire
one ifconfig vlan6.42 -promisc
one ifconfig wire

# What cannot be.
one ifconfig vlan create vlandev wire vlan 42
one ifconfig vlan create vlandev wire vlan 4095
one ifconfig vlan create vlandev wire vlan 0
one ifconfig vlan create vlandev nonesuch0 vlan 9
one ifconfig vlan create vlandev lo0 vlan 9
one ifconfig nonesuch0.9 create
one ifconfig wire.9 create vlandev vlan0 vlan 9
one ifconfig vlan0 vlan 7
one ifconfig vlan0 vlan 9 vlandev vlan5
one ifconfig vlan0 mtu 1501
one ifconfig vlan0 vlanpcp 8
one ifconfig wire vlan 9

# Priority, MTU, link state and address.
one ifconfig vlan0 vlanpcp 5
one ifconfig vlan0
ask 10.0.0.1
one ifconfig wire mtu 9000
one ifconfig vlan0 mtu 9000
one ifconfig wire ether 02:00:00:00:00:01
show jexec v1 ifconfig vlan0
show jexec v1 ifconfig vlan6.42
one ifconfig wire down
one ping -q -n -c 1 -W 500 10.0.0.2
one ifconfig wire up

# Without a parent, and with it gone.
one ifconfig vlan0 -vlandev
one ifconfig vlan0
one ifconfig vlan0 destroy
one ifconfig wire.7 destroy
jexec v2 ifconfig wire name other > /dev/null
two ifconfig vlan0
jexec v2 ifconfig other name wire > /dev/null

# On a bridge, one of whose members the far end's VLAN 8 is on.
two ifconfig bridge0 create addm wire up
two ifconfig vlan8 create vlandev bridge0 vlan 8 inet 10.0.8.2/24 up
one ifconfig vlan8 create vlandev wire vlan 8 inet 10.0.8.1/24 up
ask 10.0.8.1
two ifconfig bridge0 addm vlan8
two ifconfig vlan0 inet 10.0.0.2/24 -alias
two ifconfig bridge0 addm vlan0
two ifconfig vlan0
two ifconfig bridge0 destroy
two ifconfig vlan8

# What a listener sees: tags, and priorities.
cap() {
	jexec v2 timeout 10 tcpdump -n -e -c 1 -i wire "$1" 2> /dev/null | sed -E -e 's/^[0-9:.]+ //' -e 's/id [0-9]+, seq/id <n>, seq/' | masked
}
one ifconfig vlan9 create vlandev wire vlan 9 inet 10.0.9.1/24 up
one ifconfig vlan9 vlanpcp 3
two ifconfig vlan9 create vlandev wire vlan 9 inet 10.0.9.2/24 up
ask 10.0.9.1
{ sleep 1; jexec v1 ping -q -n -c 1 -W 500 10.0.9.2 > /dev/null; } &
cap 'vlan 9 and icmp'
wait
jexec v2 ifconfig wire destroy 2>&1 | masked
two ifconfig vlan9
# From the top down: a jail is not left with VLANs on VLANs.
for i in vlan6.42 vlan6 vlan5; do
	jexec v1 ifconfig $i destroy
	jexec v2 ifconfig $i destroy
done
jail -r v1 v2
