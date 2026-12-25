# What rules of pf(4) ask of a packet besides its headers (docs/net/pf.md F2): the addresses interfaces have now, routes,
# tags, whose socket it is, how many there were; and what an interface counts. Two VNET jails, the filter in the second.
kldload -n if_epair 2> /dev/null
kldload pf
a=$(ifconfig epair create)
b=${a%a}b
jail -c name=pm1 host.hostname=pm1 path=/ vnet persist vnet.interface=$a
jail -c name=pm2 host.hostname=pm2 path=/ vnet persist vnet.interface=$b
jexec pm1 ifconfig $a name ext5 > /dev/null
jexec pm2 ifconfig $b name ext6 > /dev/null
jexec pm2 ifconfig lo0 inet 127.0.0.1/8 up
jexec pm1 ifconfig ext5 inet 10.95.0.1/24 up
jexec pm2 ifconfig ext6 inet 10.95.0.2/24 up
jexec pm2 ifconfig ext6 inet 10.95.1.2/24 alias
jexec pm1 ifconfig ext5 inet6 fd95::1/64 no_dad
jexec pm2 ifconfig ext6 inet6 fd95::2/64 no_dad
jexec pm1 route -q add default 10.95.0.2
w=$PWD
in2() {
	show jexec pm2 "$@"
}
load() {
	cat > $w/pf.conf
	in2 pfctl -f $w/pf.conf
	jexec pm2 pfctl -s rules
}
ping1() {
	jexec pm1 ping -q -n -c 2 -i 0.1 -W 300 "$@" > /dev/null 2>&1
	echo "(ping $*: $?)"
}
ping1 fd95::2
ping1 10.95.0.2
in2 pfctl -e

# An interface's addresses, as they are when the packet comes.
load << EOF
block in
pass in inet proto icmp to (ext6) no state
pass in inet6 proto icmp6 to (ext6) no state
pass in inet6 proto icmp6 all icmp6-type { neighbrsol, neighbradv } no state
pass out no state
EOF
ping1 10.95.0.2
ping1 10.95.1.2
ping1 10.95.2.2
ping1 fd95::2
jexec pm2 ifconfig ext6 inet 10.95.2.2/24 alias
ping1 10.95.2.2
jexec pm2 pfctl -vv -s rules | grep -v "Evaluations\|Inserted"
jexec pm2 ifconfig ext6 inet 10.95.2.2 -alias

for what in '(ext6:0)' '(ext6:network)' '(ext6:broadcast)' '! (ext6)' '(self)' '(epair)' '(nosuch0)' '(lo0)' '(ext6:network:0)' '(ext6)/24'; do
	load << EOF
block in
pass in inet proto icmp to $what no state
pass out no state
EOF
	ping1 10.95.0.2
	ping1 10.95.1.2
done

# A route.
load << EOF
pass no state
block in quick inet from no-route
block in quick inet from urpf-failed
EOF
jexec pm1 ifconfig ext5 inet 10.94.0.1/32 alias
jexec pm1 ifconfig ext5 inet 10.95.1.7/32 alias
ping1 -S 10.94.0.1 10.95.0.2
ping1 -S 10.95.1.7 10.95.0.2
jexec pm2 route -q add 10.94.0.1/32 127.0.0.1
ping1 -S 10.94.0.1 10.95.0.2
jexec pm2 route -q delete 10.94.0.1/32
jexec pm2 route -q add 10.94.0.1/32 10.95.0.1
ping1 -S 10.94.0.1 10.95.0.2
jexec pm2 pfctl -v -s rules | grep Packets

# Tags, on one interface and across states.
load << EOF
block
match in proto icmp to 10.95.0.2 tag LAN
pass in proto icmp tagged LAN keep state tag SEEN
pass in proto icmp to 10.95.1.2 no state
pass out proto icmp ! tagged SEEN no state
EOF
ping1 10.95.0.2
ping1 10.95.1.2

# Whose socket.
load << EOF
block return in proto { tcp udp }
pass in proto tcp to port 7000 user root no state
pass in proto tcp to port 7001 user nobody no state
pass in proto tcp to port 7002 group { nobody operator } no state
pass in proto tcp to port 7003 user unknown no state
pass in proto tcp to port 7004 user != unknown no state
pass in proto tcp to port 7005 user >= 60000 no state
pass out no state
EOF
for port in 7000 7001 7002 7003 7004 7005; do
	jexec -U nobody pm2 nc -l $port < /dev/null > $w/got.$port 2>&1 &
done
sleep 1
for port in 7000 7001 7002 7003 7004 7005; do
	echo "to $port" | jexec pm1 nc -N -w 2 10.95.0.2 $port > /dev/null 2>&1
	echo "($port: $?)"
done
jexec pm2 pkill -x nc
wait
head -n 1 $w/got.*

# A rate.
load << EOF
block in
pass in proto icmp max-pkt-rate 5/100 no state
pass out no state
EOF
jexec pm1 ping -n -c 9 -i 0.1 -W 300 10.95.0.2 | grep received

# Priorities.
load << EOF
pass in no state set prio 3
pass out no state set prio (2, 5)
block in proto icmp prio 4
EOF
ping1 10.95.0.2
load << EOF
pass set prio 9
EOF

# What an interface counts. (FreeBSD has as its references rules replaced up to twenty seconds ago, too.)
load << EOF
set loginterface ext6
set skip on lo0
pass no state
block in proto icmp to 10.95.1.2
EOF
in2 pfctl -F info
ping1 10.95.0.2
ping1 10.95.1.2
ping1 fd95::2
jexec pm2 pfctl -s info | sed -n '/^Interface/,/^$/p'
jexec pm2 pfctl -vv -s Interfaces -i ext6 | grep -v "Cleared\|References"
jexec pm2 pfctl -vv -s Interfaces -i lo0 | grep -v "Cleared\|References"
jexec pm2 pfctl -s Interfaces | grep -v nosuch
in2 pfctl -F info
jexec pm2 pfctl -s info | sed -n '/^Interface/,/^$/p'
home pm1 ext5 2> /dev/null
jail -r pm1
jail -r pm2
ifconfig ext5 destroy 2> /dev/null || ifconfig $a destroy
kldunload pf
echo "(kldunload $?)"
