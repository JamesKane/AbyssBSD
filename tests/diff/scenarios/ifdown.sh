# What goes and comes back as an interface goes down and up (in_ifnet_event, sys/netinet/in.c): the routes of its IPv4
# addresses, those through a gateway there unless they are static, and what ARP learnt; and whose turn it is when another
# interface has the same network.
kldload -n if_epair 2> /dev/null
for j in d1 d2; do jail -c name=$j host.hostname=$j path=/ vnet persist; done
for i in 0 1; do
	e=$(ifconfig epair create)
	ifconfig $e vnet d1
	ifconfig ${e%a}b vnet d2
	jexec d1 ifconfig $e name d$i > /dev/null
	jexec d2 ifconfig ${e%a}b name d$i > /dev/null
done
one() {
	show jexec d1 "$@" 2>&1 | sed -E -e 's/([0-9a-f]{2}:){5}[0-9a-f]{2}/<mac>/g' -e 's/expires in [0-9]+/expires in <n>/'
}
# table: the IPv4 routes, without the use of each and the like.
table() {
	echo "routes:"
	jexec d1 netstat -rn -f inet | awk 'NR > 3 { print $1, $2, $3, $4 }' | sed -E 's/link#[0-9]+/link#<n>/' | sort
}
jexec d1 ifconfig lo0 inet 127.0.0.1/8 up
jexec d1 ifconfig d0 inet 10.2.0.1/24 up
jexec d1 ifconfig d0 inet 10.3.0.1/24 alias
jexec d2 ifconfig d0 inet 10.2.0.2/24 up
one route add -net 10.4.0.0/16 10.2.0.2
one arp -s 10.2.0.9 02:00:00:00:00:09
one ping -q -n -c 1 -t 2 10.2.0.2 | grep -v round-trip
table
one arp -an | sort
one ifconfig d0 down
table
one arp -an | sort
one ping -q -n -c 1 -t 1 10.2.0.2
one ping -q -n -c 1 -t 1 10.2.0.1 | grep -v round-trip
one ifconfig d0 up
table
one ping -q -n -c 1 -t 2 10.2.0.2 | grep -v round-trip

# Another with the same network.
one ifconfig d1 inet 10.2.0.3/24 up
table
one ifconfig d0 down
table
one ifconfig d0 up
table
one ifconfig d1 down
table
one ifconfig d0 down
one ifconfig d1 up
table
one ifconfig d0 inet 10.3.0.1 delete
one ifconfig d0 up
table

# Loopback.
one ifconfig lo0 down
table
one ifconfig lo0 up
table
for i in 0 1; do jexec d1 ifconfig d$i destroy; done
jail -r d1 d2
