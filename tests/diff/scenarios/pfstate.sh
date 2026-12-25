# pf(4) keeping state (docs/net/pf.md F2): connections one side may begin and the other only answer, how pfctl(8) shows,
# counts and kills them, limits, and what is left when rules go. Two VNET jails, the filter in the second.
kldload -n if_epair 2> /dev/null
kldload pf
a=$(ifconfig epair create)
b=${a%a}b
jail -c name=ps1 host.hostname=ps1 path=/ vnet persist vnet.interface=$a
jail -c name=ps2 host.hostname=ps2 path=/ vnet persist vnet.interface=$b
jexec ps1 ifconfig $a name ext1 > /dev/null
jexec ps2 ifconfig $b name ext2 > /dev/null
jexec ps1 ifconfig ext1 inet 10.97.0.1/24 up
jexec ps2 ifconfig ext2 inet 10.97.0.2/24 up
w=$PWD
in2() {
	show jexec ps2 "$@"
}
load() {
	cat > $w/pf.conf
	in2 pfctl -f $w/pf.conf
}
states() {
	jexec ps2 pfctl "$@" -s states 2>/dev/null |
	    sed -E -e 's/age [0-9:]+, expires in [0-9:]+/age <t>, expires in <t>/' -e 's/id: [0-9a-f]+/id: <id>/' \
	    -e 's/creatorid: [0-9a-f]+/creatorid: <id>/' -e 's/\[[0-9]+ \+ [0-9]+\]/[<seq>]/g' | sort
}
# tcp FROM TO ADDRESS PORT SOURCE-PORT: a line from jail FROM to jail TO; what arrived there.
tcp() {
	rm -f got
	jexec $2 timeout 4 nc -N -l $4 > got 2> /dev/null < /dev/null &
	sleep 0.5
	echo "hello $4" | jexec $1 timeout 3 nc -N -p $5 -w 2 $3 $4 > /dev/null 2>&1
	wait
	echo "(tcp $1 $4: $(cat got))"
}
ping1() {
	jexec $1 ping -q -n -c 2 -i 0.1 -W 500 $2 > /dev/null 2>&1
	echo "(ping $1: $?)"
}
in2 pfctl -e

load << EOF
block drop in all
pass out all
EOF
in2 pfctl -s rules
tcp ps2 ps1 10.97.0.1 7001 4001
tcp ps1 ps2 10.97.0.2 7002 4002
ping1 ps2 10.97.0.1
ping1 ps1 10.97.0.2
states | sed -E 's/:[0-9]+ (->|<-) (.*) 0:0/:<id> \1 \2 0:0/'
jexec ps2 pfctl -s info | awk '/current|inserts|state-/ { print $1, $2 }'
in2 pfctl -F states
states

load << EOF
# FreeBSD keeps free ones for each CPU, which a small limit would count.
set limit states 50000
set timeout tcp.closed 100
block drop all
pass in proto tcp to port 7003 keep state (max 1, tcp.finwait 100) label "web"
pass in proto tcp to port 7004 flags any keep state (sloppy)
pass in on ext2 proto udp to port 7005 keep state (if-bound)
pass in proto tcp to port 7006 no state
pass out proto icmp allow-opts
EOF
in2 pfctl -s rules
tcp ps1 ps2 10.97.0.2 7003 4003
tcp ps1 ps2 10.97.0.2 7003 4013
tcp ps1 ps2 10.97.0.2 7004 4004
tcp ps1 ps2 10.97.0.2 7006 4006
ping1 ps2 10.97.0.1
states | grep -v icmp
# How many packets a TCP connection takes depends on when each end acknowledges; the ping's are certain.
states -v | grep -E 'age' | sed -E '/allow-opts/!s/[0-9]+:[0-9]+ pkts, [0-9]+:[0-9]+ bytes/<n>/' | sort -u
jexec ps2 pfctl -s info | awk '/state-/ { print $1, $2 }'
jexec ps2 pfctl -v -s rules | awk '/Evaluations|Creations/ { print $(NF - 2), $(NF - 1) }'
in2 pfctl -k label -k web
in2 pfctl -k 10.97.0.1 -k 10.97.0.2
states | grep -v icmp
in2 pfctl -k 0.0.0.0/0

# A connection goes on when its rule is gone, and ends with its state.
load << EOF
block drop in all
pass in proto tcp to port 7007
EOF
jexec ps2 timeout 6 nc -l 7007 > got 2> /dev/null < /dev/null &
sleep 0.5
{ echo one; sleep 1; echo two; sleep 1.5; echo three; sleep 1; } |
    jexec ps1 timeout 5 nc -p 4007 10.97.0.2 7007 > /dev/null 2>&1 &
sleep 0.8
states
jexec ps2 pfctl -F rules > /dev/null 2>&1
echo "block drop all" | jexec ps2 pfctl -f - 2> /dev/null
sleep 1.2
cat got
in2 pfctl -F states
wait
cat got
in2 pfctl -d
home ps1 ext1
home ps2 ext2
jail -r ps1
jail -r ps2
ifconfig ext1 destroy 2> /dev/null || ifconfig $a destroy
kldunload pf
echo "(kldunload $?)"
