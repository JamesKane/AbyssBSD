# Routes through a gateway elsewhere, through an address of this host's, and
# to nowhere, by route(8) (netlink) and by routing socket (rtreq), whose
# rules differ: two VNET jails joined by an epair, as in net.sh.
kldload -n if_epair 2> /dev/null
a=$(ifconfig epair create)
b=${a%a}b
jail -c name=r1 host.hostname=r1 path=/ vnet persist vnet.interface=$a
jail -c name=r2 host.hostname=r2 path=/ vnet persist vnet.interface=$b
jexec r1 ifconfig lo0 inet 127.0.0.1/8 up
jexec r1 ifconfig $a inet 10.99.0.1/24 up
jexec r2 ifconfig $b inet 10.99.0.2/24 up
jexec r2 ifconfig $b inet 10.50.0.5/32 alias
rtreq=/usr/tests/diff/bin/rtreq
links() {
	sed -E 's/link#[0-9]+/link#<n>/g'
}

# By route(8): any gateway makes a gateway route.
show jexec r1 route -n add -net 10.10.0.0/16 10.99.0.2
show jexec r1 route -n add -net 10.11.0.0/16 10.99.0.1
show jexec r1 route -n add -net 10.12.0.0/16 127.0.0.1
show jexec r1 route -n add -net 10.13.0.0/16 10.99.0.2 -blackhole
show jexec r1 route -n add -net 10.14.0.0/16 127.0.0.1 -reject
show jexec r1 route -n add -inet6 2001:db8:1::/48 ::1
show jexec r1 route -n add -inet6 2001:db8:2::/48 ::1 -reject
# By routing socket: not through an address of this host's.
show jexec r1 $rtreq add -g 10.20.0.0/16 10.99.0.2
show jexec r1 $rtreq add -g 10.21.0.0/16 10.99.0.1
show jexec r1 $rtreq add -g 10.22.0.0/16 127.0.0.1
show jexec r1 $rtreq add 10.23.0.0/16 10.99.0.2
show jexec r1 $rtreq add -g -b 10.24.0.0/16 10.99.0.2
show jexec r1 $rtreq add -g -r 10.25.0.0/16 10.99.0.2
show jexec r1 $rtreq add -g -b -r 10.26.0.0/16 10.99.0.2
# Only gateway routes share a prefix.
show jexec r1 $rtreq add -g 10.21.0.0/16 10.99.0.2
show jexec r1 $rtreq add -g 10.20.0.0/16 10.99.0.1
show jexec r1 $rtreq add -g 10.20.0.0/16 10.99.0.3
# A change to a gateway out of reach: refused for a gateway route alone.
show jexec r1 $rtreq add -g 10.27.0.0/16 10.99.0.2
show jexec r1 $rtreq change -g 10.27.0.0/16 172.16.0.1
show jexec r1 $rtreq change -g 10.27.0.0/16 10.99.0.1
show jexec r1 $rtreq change -g 10.27.0.0/16 172.16.0.1

show jexec r1 netstat -rn -f inet | links
show jexec r1 netstat -rn -f inet6 | links | grep 2001
show jexec r1 route -n get 10.11.0.1
show jexec r1 route -n get 10.21.0.1
show jexec r1 route -n get 10.24.0.1

# The interface is the one whose network has the gateway, else the one a
# route to it leaves through, but not the default route. A deletion takes
# the paths through the gateway or interface named, and without one all.
paths() {
	show jexec r1 netstat -rn -f inet | links | grep -E '^(default|10.3)'
}
show jexec r1 route -n add -net 10.30.0.0/16 203.0.113.1
show jexec r1 route -n add default 10.99.0.2
show jexec r1 route -n add -net 10.30.0.0/16 203.0.113.1
show jexec r1 route -n add -net 203.0.113.0/24 10.99.0.7
show jexec r1 route -n add -net 10.30.0.0/16 203.0.113.1
show jexec r1 route -n add default 10.99.0.3
show jexec r1 route -n add default 127.0.0.2
paths
show jexec r1 route -n delete default 10.99.0.77
show jexec r1 route -n delete default 10.99.0.3
paths
show jexec r1 route -n delete default 127.0.0.2
paths
show jexec r1 route -n add default 10.99.0.3
show jexec r1 route -n delete default
show jexec r1 route -n delete -net 10.30.0.0/16 10.99.0.7
paths
show jexec r1 route -n add -net 10.31.0.0/16 -interface $a
show jexec r1 route -n delete -net 10.31.0.0/16 -interface lo0
show jexec r1 route -n delete -net 10.31.0.0/16 -interface $a
for g in 10.99.0.2 10.99.0.3; do
	show jexec r1 $rtreq add -g 10.32.0.0/16 $g
done
show jexec r1 $rtreq delete -g 10.32.0.0/16 10.99.0.9
show jexec r1 $rtreq delete 10.32.0.0/16 none
show jexec r1 $rtreq delete -g 10.32.0.0/16 10.99.0.2
paths
show jexec r1 $rtreq delete 10.32.0.0/16 none

# Through an address of this host's, packets go straight to their
# destination on that interface: here one the other jail answers for.
jexec r1 $rtreq add -g 10.50.0.0/16 10.99.0.1 > /dev/null
show jexec r1 ping -q -c 1 -t 5 10.50.0.5 | grep transmitted

home r1 $a
home r2 $b
jail -r r1 r2
ifconfig $a destroy
