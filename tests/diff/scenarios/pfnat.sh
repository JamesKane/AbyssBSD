# pf(4) translating (docs/net/pf.md F3): nat, rdr and binat rules, nat-to and rdr-to, their pools, and the errors about what
# was translated. Three VNET jails: one inside, the filter between, and one outside that knows no way to the inside.
kldload -n if_epair 2> /dev/null
kldload pf
i=$(ifconfig epair create)
o=$(ifconfig epair create)
jail -c name=pn1 host.hostname=pn1 path=/ vnet persist vnet.interface=$i
jail -c name=pnr host.hostname=pnr path=/ vnet persist vnet.interface=${i%a}b vnet.interface=$o
jail -c name=pn2 host.hostname=pn2 path=/ vnet persist vnet.interface=${o%a}b
jexec pn1 ifconfig $i name in1 > /dev/null
jexec pnr ifconfig ${i%a}b name in2 > /dev/null
jexec pnr ifconfig $o name out1 > /dev/null
jexec pn2 ifconfig ${o%a}b name out2 > /dev/null
jexec pn1 ifconfig in1 inet 10.90.0.2/24 up
jexec pn1 ifconfig in1 inet 10.90.0.3/32 alias
jexec pnr ifconfig lo0 inet 127.0.0.1/8 up
jexec pnr ifconfig in2 inet 10.90.0.1/24 up
jexec pnr ifconfig out1 inet 192.0.2.1/24 up
for n in 11 12 13 14; do
	jexec pnr ifconfig out1 inet 192.0.2.$n/32 alias
done
jexec pn2 ifconfig out2 inet 192.0.2.2/24 up
jexec pn2 ifconfig out2 inet 192.0.2.3/32 alias
jexec pn1 ifconfig in1 inet6 fd90::2/64 no_dad
jexec pnr ifconfig in2 inet6 fd90::1/64 no_dad
jexec pnr ifconfig out1 inet6 2001:db8:90::1/64 no_dad
jexec pn2 ifconfig out2 inet6 2001:db8:90::2/64 no_dad
jexec pnr sysctl -q net.inet.ip.forwarding=1 net.inet6.ip6.forwarding=1 > /dev/null
jexec pn1 route -q add default 10.90.0.1
jexec pn1 route -q -6 add default fd90::1
w=$PWD
own=0
inr() {
	show jexec pnr "$@"
}
load() {
	cat > $w/pf.conf
	jexec pnr pfctl -q -F states
	inr pfctl -f $w/pf.conf
	jexec pnr pfctl -s nat
	jexec pnr pfctl -s rules
}
states() {
	jexec pnr pfctl "$@" -s states 2> /dev/null |
	    sed -E -e 's/([:[])(5[0-9]|6[0-9])[0-9]{3}/\1<port>/g' -e '/icmp/s/:[0-9]{2,5}/:<port>/g' \
	    -e 's/age [0-9:]+, expires in [0-9:]+/age <t>, expires in <t>/' \
	    -e 's/id: [0-9a-f]+/id: <id>/' -e 's/creatorid: [0-9a-f]+/creatorid: <id>/' -e 's/\[[0-9]+ \+ [0-9]+\]/[<seq>]/g' | grep -v ipv6-icmp | sort
}
# tcp FROM TO ADDRESS PORT PORT-THERE [ARGUMENT...]: a line from jail FROM, by a port of its own if none is given, who
# it came from there, and the answer.
tcp() {
	from=$1 to=$2 addr=$3 port=$4 there=$5
	shift 5
	own=$((own + 1))
	rm -f got
	echo "answer" | jexec $to timeout 4 nc -v -n -N -l $there > got 2>&1 &
	sleep 0.5
	back=$(echo "hello" | jexec $from timeout 3 nc -n -N -w 2 -p $((4100 + own)) "$@" $addr $port 2> /dev/null)
	wait
	echo "($from to $addr $port: $(sed -E -e 's/^Connection from ([^ ]+) .*/from \1/' -e /Listening/d got | tr '\n' ' ')back: $back)"
}
ping1() {
	from=$1
	shift
	jexec $from ping -q -n -c 1 -W 500 "$@" > /dev/null 2>&1
	echo "(ping $from $*: $?)"
}
# The address each of four connections from the inside comes from.
four() {
	for n in 1 2 3 4; do
		tcp pn1 pn2 192.0.2.2 800$n 800$n "$@" | sed 's/^(pn1 to 192.0.2.2 //'
	done
}
inr pfctl -e
ping1 pn1 192.0.2.2

load << EOF
nat on out1 inet from 10.90.0.0/24 to any -> 192.0.2.1
pass
EOF
ping1 pn1 192.0.2.2
tcp pn1 pn2 192.0.2.2 7001 7001
tcp pn1 pn2 192.0.2.2 7001 7001 -s 10.90.0.3
states
jexec pnr pfctl -v -s nat | sed -E '/Inserted/d; s/Evaluations: [0-9]+ +//; s/Packets: [1-9][0-9]* +Bytes: [0-9]+/<n>/'
# An error from the outside about it: nobody listens there.
jexec pn1 sh -c 'echo x | nc -u -n -w 1 -p 4100 192.0.2.2 9' ; echo "(udp: $?)"
jexec pn1 traceroute -n -q 1 -w 1 -m 3 192.0.2.2 2> /dev/null | awk '{ print $1, $2 }'

# Ports: the same, one, and some.
load << EOF
nat on out1 inet proto tcp from any to port 7001 -> (out1:0) static-port
nat on out1 inet proto tcp from any to port 7002 -> 192.0.2.11 port 6000
nat on out1 inet proto tcp from any to port 7003 -> 192.0.2.12 port 6000:6001
no nat on out1 inet proto tcp from any to port 7004
nat pass on out1 inet from any to any -> 192.0.2.13
block in on out1
pass on in2
EOF
for port in 7001 7002 7003 7004 7005; do
	tcp pn1 pn2 192.0.2.2 $port $port -p 4001 | sed -E 's/600[01]/<6000 or 6001>/'
done
states | sed -E 's/600[01]/<6000 or 6001>/'

# To the inside, and to this host's own loopback.
load << EOF
nat on out1 inet from 10.90.0.0/24 to any -> (out1:0)
rdr on out1 inet proto tcp from any to 192.0.2.1 port 80 -> 10.90.0.2 port 8080
rdr on out1 inet proto tcp from any to 192.0.2.1 port 9000:9009 -> 10.90.0.3 port 7000:*
rdr pass on out1 inet proto tcp from any to 192.0.2.1 port 81 -> 127.0.0.1 port 8081
no rdr on out1 inet proto tcp from any to 192.0.2.1 port 82
rdr on out1 inet proto tcp from any to 192.0.2.1 port 82:83 -> 10.90.0.2
block in on out1
pass in on out1 inet proto tcp from any to 10.90.0.0/24 port { 8080, 7004 }
pass out
pass on in2
EOF
tcp pn2 pn1 192.0.2.1 80 8080 -p 5001
tcp pn2 pn1 192.0.2.1 9004 7004 -p 5002
tcp pn2 pnr 192.0.2.1 81 8081 -p 5003
tcp pn2 pn1 192.0.2.1 82 82 -p 5004
tcp pn2 pn1 192.0.2.1 83 83 -p 5005
states
jexec pnr pfctl -v -s nat | sed -E '/Inserted/d; s/Evaluations: [0-9]+ +//; s/Packets: [1-9][0-9]* +Bytes: [0-9]+/<n>/'

# One for one.
load << EOF
binat on out1 inet from 10.90.0.2 to any -> 192.0.2.12
binat on out1 inet from 10.90.0.3 to 192.0.2.3 -> 192.0.2.13
pass
EOF
tcp pn1 pn2 192.0.2.2 7001 7001 -p 4001
tcp pn2 pn1 192.0.2.12 7002 7002 -p 5001
tcp pn1 pn2 192.0.2.3 7001 7001 -p 4001 -s 10.90.0.3
tcp pn2 pn1 192.0.2.13 7002 7002 -p 5001
tcp pn2 pn1 192.0.2.13 7002 7002 -p 5001 -s 192.0.2.3
ping1 pn2 192.0.2.12
states

# By filter rules.
load << EOF
block log (user)
EOF
# Not IPv6: a multicast listener report may come at any moment, and would be counted.
load << EOF
block
pass in on in2 inet
match out on out1 inet proto tcp from 10.90.0.3 to any nat-to 192.0.2.14 static-port
pass out on out1 inet proto { tcp icmp } from 10.90.0.2 to any nat-to (out1:0)
pass out on out1 inet proto tcp from 192.0.2.14
pass in on out1 inet proto tcp from any to 192.0.2.1 port 80 rdr-to 10.90.0.2 port 8080
pass out on in2 inet
EOF
ping1 pn1 192.0.2.2
ping1 pn1 -S 10.90.0.3 192.0.2.2
tcp pn1 pn2 192.0.2.2 7001 7001
tcp pn1 pn2 192.0.2.2 7001 7001 -p 4001 -s 10.90.0.3
tcp pn2 pn1 192.0.2.1 80 8080 -p 5001
states
states -vv | grep rule | sort | uniq -c
jexec pnr pfctl -v -s rules | sed -E '/Inserted/d; s/Evaluations: [0-9]+ +//; s/Packets: [1-9][0-9]* +Bytes: [0-9]+/<n>/'

# Pools.
for pool in '{ 192.0.2.11, 192.0.2.12, 192.0.2.13 }' '192.0.2.12/31 round-robin' '<out> round-robin' '(out1) round-robin' \
    '192.0.2.8/29 bitmask' '<out> source-hash 0x0123456789abcdef0123456789abcdef' '192.0.2.12/31 source-hash secret'; do
	load << EOF
table <out> { 192.0.2.11 192.0.2.14 }
nat on out1 inet from any to any -> $pool
pass
EOF
	four | sed -E 's/:[0-9]+ /:<port> /'
	four -s 10.90.0.3 | sed -E 's/:[0-9]+ /:<port> /'
done
echo "nat on out1 inet from any to any -> { 192.0.2.11, 192.0.2.12 } random" | show jexec pnr pfctl -f -
jexec pnr pfctl -s nat
echo "nat on out1 inet from any to any -> <nosuch>" | show jexec pnr pfctl -f -
tcp pn1 pn2 192.0.2.2 7001 7001
jexec pnr pfctl -s info | grep -E 'map-failed|translate'

# IPv6.
load << EOF
nat on out1 inet6 from fd90::/64 to any -> 2001:db8:90::1
rdr on out1 inet6 proto tcp from any to 2001:db8:90::1 port 80 -> fd90::2 port 8080
pass
EOF
ping1 pn1 2001:db8:90::2
tcp pn1 pn2 2001:db8:90::2 7001 7001
tcp pn2 pn1 2001:db8:90::1 80 8080
states | grep -v icmp

# In an anchor; and what a state is found and killed by.
load << EOF
nat-anchor "a"
rdr-anchor "b/*"
pass
EOF
echo "nat on out1 inet from any to any -> 192.0.2.11" | inr pfctl -a a -f -
echo "rdr on out1 inet proto tcp from any to any port 80 -> 10.90.0.2 port 8080" | inr pfctl -a b/c -f -
tcp pn1 pn2 192.0.2.2 7001 7001
tcp pn2 pn1 192.0.2.1 80 8080
inr pfctl -a a -s nat
inr pfctl -k nat -k 192.0.2.11
states
inr pfctl -M -k 192.0.2.2
states
inr pfctl -d
home pn1 in1
home pnr in2 out1
home pn2 out2
jail -r pn1
jail -r pnr
jail -r pn2
for n in in1 out1; do
	ifconfig $n destroy 2> /dev/null
done
kldunload pf
echo "(kldunload $?)"
