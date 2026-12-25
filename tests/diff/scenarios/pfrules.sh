# pf(4) rules without states (docs/net/pf.md F2): what passes between two VNET jails, how pfctl(8) shows the rules, what
# they counted, and anchors.
kldload -n if_epair 2> /dev/null
kldload pf
a=$(ifconfig epair create)
b=${a%a}b
jail -c name=pr1 host.hostname=pr1 path=/ vnet persist vnet.interface=$a
jail -c name=pr2 host.hostname=pr2 path=/ vnet persist vnet.interface=$b
jexec pr1 ifconfig $a name ext0 > /dev/null
jexec pr2 ifconfig $b name ext0 > /dev/null
jexec pr1 ifconfig ext0 inet 10.98.0.1/24 up
jexec pr1 ifconfig ext0 inet 10.98.0.3/32 alias
jexec pr2 ifconfig ext0 inet 10.98.0.2/24 up
w=$PWD
in2() {
	show jexec pr2 "$@"
}
load() {
	cat > $w/pf.conf
	in2 pfctl -f $w/pf.conf
}
rules() {
	jexec pr2 pfctl "$@" -s rules 2>&1 |
	    sed -E -e 's/pid [0-9]+/pid <pid>/' -e 's/(Last Active Time:) [^]N]*/\1 <time> /'
}
ping1() {
	jexec pr1 ping -q -n -c 2 -i 0.1 -W 300 "$@" > /dev/null 2>&1
	echo "(ping $*: $?)"
}
# Sends a line to a port of pr2's; what arrived there.
udp() {
	rm -f got
	jexec pr2 timeout 2 nc -u -l $1 > got &
	sleep 0.5
	echo "to $1" | jexec pr1 nc -u -w 1 10.98.0.2 $1
	wait
	echo "(udp $1: $(cat got))"
}

ping1 10.98.0.2
in2 pfctl -e
ping1 10.98.0.2

load << EOF
block drop in all
EOF
ping1 10.98.0.2
rules -vv

load << EOF
block drop in all
pass in inet proto icmp from 10.98.0.1 to any icmp-type echoreq no state
pass in quick inet proto udp from any to any port 5000:5001 no state
block drop in log quick inet proto udp from any port 1:65535 to any port 5000 label "never"
EOF
ping1 10.98.0.2
ping1 -S 10.98.0.3 10.98.0.2
udp 5001
udp 5002
rules -v
in2 pfctl -s labels
rules -vz | grep -c Evaluations
rules -v | grep Evaluations

# Not, ranges, options of a rule, an interface, a direction.
load << EOF
set skip on lo
pass in on ! lo0 inet from ! 10.98.0.3 to { 10.98.0.2, 10.98.0.9 } no state
block drop in on ext0 inet from 10.98.0.2 - 10.98.0.5 to any
block drop out on ext0 inet proto tcp all flags S/SA
pass out on ext0 inet proto tcp from any to any port != 22 flags any no state allow-opts
pass in proto tcp from any port < 1024 to any port >= 1024 no state
block drop in inet proto icmp all icmp-type unreach code needfrag
block drop in inet proto udp all tos 0x10 probability 100%
EOF
rules
ping1 10.98.0.2
ping1 -S 10.98.0.3 10.98.0.2

# Anchors: called, loaded apart, by a wildcard, in braces.
load << EOF
block drop in all
anchor "ping" inet proto icmp
anchor "set/*"
anchor {
	pass in proto udp to port 5003 no state
}
EOF
ping1 10.98.0.2
echo "pass in from 10.98.0.1 no state" | jexec pr2 pfctl -a ping -f -
echo "pass in proto udp to port 5004 no state" | jexec pr2 pfctl -a set/one -f -
ping1 10.98.0.2
ping1 -S 10.98.0.3 10.98.0.2
udp 5003
udp 5004
rules -a '*'
in2 pfctl -s Anchors
in2 pfctl -vs Anchors
in2 pfctl -a ping -F rules
ping1 10.98.0.2

jexec pr2 pfctl -s info | awk '/match|ip-option/ { print $1, $2 }'
in2 pfctl -F rules
in2 pfctl -d
ping1 10.98.0.2
home pr1 ext0 2> /dev/null
jail -r pr1
jail -r pr2
ifconfig ext0 destroy 2> /dev/null || ifconfig $a destroy
kldunload pf
echo "(kldunload $?)"
