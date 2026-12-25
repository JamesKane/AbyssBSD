# wg(4) (docs/NET-INTERFACES.md): tunnels between two VNET jails joined by an epair, over IPv4 and IPv6; what wg(8) sets
# and shows; allowed addresses, and what is refused; down, up, moved and destroyed. Keys are fixed. Times, amounts and
# ports that the kernel chose are not shown.
kldload -n if_epair 2> /dev/null
kldload -n if_wg 2> /dev/null
ifconfig -C | tr ' ' '\n' | grep wg
jail -c name=w1 host.hostname=w1 path=/ vnet persist
jail -c name=w2 host.hostname=w2 path=/ vnet persist
e=$(ifconfig epair create)
ifconfig $e vnet w1
ifconfig ${e%a}b vnet w2
jexec w1 ifconfig $e name wire > /dev/null
jexec w2 ifconfig ${e%a}b name wire > /dev/null
d=$(mktemp -d)
masked() {
	sed -E -e 's/([0-9a-f]{2}:){5}[0-9a-f]{2}/<mac>/g' -e 's/fe80::[0-9a-f:]+/fe80::<iid>/g' \
	    -e 's/scopeid 0x[0-9a-f]+/scopeid <n>/' -e 's/^(ifconfig: .*: [A-Za-z ]+) \(.*\)$/\1/' \
	    -e 's/(latest handshake:).*/\1 <time>/' -e 's/(transfer:).*/\1 <amounts>/' \
	    -e "s,$d/,,g" -e 's/^( *4  5  00 [0-9a-f]+) [0-9a-f]+(.*) [0-9a-f]{4} (10\..*)/\1 <id>\2 <sum> \3/'
}
one() {
	show jexec w1 "$@" 2>&1 | masked
}
two() {
	show jexec w2 "$@" 2>&1 | masked
}
# ask ADDRESS: whether w2 has an answer from w1.
ask() {
	echo "($1: $(jexec w2 ping -q -n -c 1 -t 5 $1 2>&1 | grep -o '[01] packets received'))"
}
k1=AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=
k2=AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=
k3=AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=
p1=$(echo $k1 | wg pubkey)
p2=$(echo $k2 | wg pubkey)
p3=$(echo $k3 | wg pubkey)
echo $p1 $p2 $p3

echo $k1 > $d/k1
echo $k2 > $d/k2
echo $k3 > $d/psk
echo AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= > $d/none
for j in 1 2; do
	jexec w$j ifconfig lo0 inet 127.0.0.1/8 up
	jexec w$j ifconfig wire inet 192.0.2.$j/24 up
	jexec w$j ifconfig wire inet6 2001:db8::$j/64 no_dad
done

# New, given a key and a port, and peers.
one ifconfig wg create
one ifconfig wg0
one wg show wg0
one wg show wg0 dump
one wg set wg0 listen-port 1001 private-key $d/k1
one wg show wg0
one ifconfig wg0 inet 10.0.0.1/24
one ifconfig wg0
one ifconfig wg0 up
one ifconfig wg0
two ifconfig wg0 create
two wg set wg0 listen-port 1002 private-key $d/k2 peer $p1 endpoint 192.0.2.1:1001 allowed-ips 10.0.0.1/32,fd00::1/128
two ifconfig wg0 inet 10.0.0.2/24 up
two ifconfig wg0 inet6 fd00::2/64 up
one ifconfig wg0 inet6 fd00::1/64 up
ask 10.0.0.1
one wg set wg0 peer $p2 allowed-ips 10.0.0.2/32
one ping -q -n -c 1 -t 1 10.0.0.2
one ping -q -n -c 1 -t 1 10.0.0.3
ask 10.0.0.1
ask fd00::1
one wg set wg0 peer $p2 allowed-ips 10.0.0.2/32,fd00::2/128
ask fd00::1
one wg show wg0
two wg show wg0
one wg show all endpoints
one wg showconf wg0
jexec w2 ping -q -n -c 1 -s 1392 -D -t 5 10.0.0.1 | grep received
jexec w2 ping -q -n -c 1 -s 1393 -D -t 5 10.0.0.1 2>&1
jexec w2 ping -q -n -c 1 -s 8000 -t 5 10.0.0.1 | grep received

# Over IPv6, with a key of both.
two wg set wg0 peer $p1 endpoint '[2001:db8::1]:1001' preshared-key $d/psk
one wg set wg0 peer $p2 preshared-key $d/psk persistent-keepalive 25
two ifconfig wg0 down
two ifconfig wg0
two ifconfig wg0 up
ask 10.0.0.1
one wg show wg0
one wg show wg0 preshared-keys

# Allowed addresses: moved to another peer, replaced, and gone with it.
one wg set wg0 peer $p3 allowed-ips 10.0.0.2/32,10.9.0.0/16,10.9.7.0/24,0.0.0.0/0,::/0
one wg show wg0 allowed-ips
ask 10.0.0.1
one ping -q -n -c 1 -t 1 10.0.0.2
one wg set wg0 peer $p2 allowed-ips +10.0.0.2/32
one wg show wg0 allowed-ips
one wg set wg0 peer $p2 allowed-ips -10.9.0.0/16
one wg set wg0 peer $p3 allowed-ips -10.9.0.0/16
one wg show wg0 allowed-ips
ask 10.0.0.1
one wg set wg0 peer $p3 remove
one wg set wg0 peer $p3 remove
one wg set wg0 peer $p1 allowed-ips 10.0.0.1/32
one wg show wg0 peers

# What cannot be, and the rest that is set.
one wg set wg9 listen-port 5
one wg show wire
one ifconfig wg0 create
one ifconfig wg0 mtu 65456
one ifconfig wg0 mtu 65455
one ifconfig wg0 mtu 1420
one ifconfig wg0 tunnelfib 0
one ifconfig wg0 tunnelfib 99
one ifconfig wg0 ether 02:00:00:00:00:01
one ifconfig wg0 promisc
one ifconfig wg0
one ifconfig wg0 -promisc
one ifconfig -g wg
jexec w1 timeout 20 nc -u -l 192.0.2.1 1005 > /dev/null &
sleep 1
one wg set wg0 listen-port 1005
one wg show wg0 listen-port
one wg set wg0 listen-port 1006
one wg show wg0 listen-port
jexec w1 sockstat -46 -l -P udp | awk 'NR > 1 { print $5, $6, $7 }' | sort

# What a listener sees.
{ sleep 1; jexec w2 ping -q -n -c 1 -t 2 10.0.0.1 > /dev/null; } &
two wg set wg0 peer $p1 endpoint 192.0.2.1:1006
jexec w1 timeout 10 tcpdump -n -c 1 -i wg0 icmp 2> /dev/null | sed -E -e 's/^[0-9:.]+ //' -e 's/id [0-9]+, seq/id <n>, seq/'

# Another key ends what there was; so does none, and one that is a peer's.
one wg set wg0 private-key $d/none
ask 10.0.0.1
one wg set wg0 private-key $d/k2
one wg show wg0
one wg set wg0 private-key $d/k1 peer $p2 allowed-ips 10.0.0.2/32
one wg show wg0
ask 10.0.0.1

# In another jail than its sockets.
jail -c name=w3 host.hostname=w3 path=/ vnet persist
ifconfig wg7 create
ifconfig wg7 vnet w3
show jexec w3 ifconfig wg7
one ifconfig wg0 destroy
two ifconfig wg0 destroy
two wg show interfaces
jail -r w1 w2 w3
rm -r $d
