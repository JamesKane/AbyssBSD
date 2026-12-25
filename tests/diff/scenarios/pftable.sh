# pf(4) tables (docs/net/pf.md F2): from pf.conf, a file and pfctl -T; what packets make of them, what they count, anchors,
# limits, and what a securelevel leaves allowed. Two VNET jails, the filter in the second.
kldload -n if_epair 2> /dev/null
kldload pf
a=$(ifconfig epair create)
b=${a%a}b
jail -c name=pt1 host.hostname=pt1 path=/ vnet persist vnet.interface=$a
jail -c name=pt2 host.hostname=pt2 path=/ vnet persist vnet.interface=$b
jexec pt1 ifconfig $a name ext3 > /dev/null
jexec pt2 ifconfig $b name ext4 > /dev/null
jexec pt1 ifconfig ext3 inet 10.96.0.1/24 up
jexec pt1 ifconfig ext3 inet 10.96.0.3/32 alias
jexec pt2 ifconfig ext4 inet 10.96.0.2/24 up
jexec pt1 ifconfig ext3 inet6 fd96::1/64 no_dad
jexec pt2 ifconfig ext4 inet6 fd96::2/64 no_dad
w=$PWD
in2() {
	show jexec pt2 "$@"
}
load() {
	cat > $w/pf.conf
	in2 pfctl -f $w/pf.conf
}
# As shown, but for the time of day.
told() {
	jexec pt2 pfctl "$@" 2>&1 | sed -E 's/(Cleared:[[:space:]]+).*/\1<time>/'
}
ping1() {
	jexec pt1 ping -q -n -c 2 -i 0.1 -W 300 "$@" > /dev/null 2>&1
	echo "(ping $*: $?)"
}
# What the table $1 counted. (FreeBSD's `pfctl` shows as its addresses the rules that name it; it also counts rules
# replaced up to twenty seconds ago, so only a table of the rules in force is the same each time.)
counted() {
	told -vv -s Tables | sed -n "/[[:space:]]$1\$/,/Out\/XPass/p"
}
# Neighbors first, so that no solicitation is counted.
ping1 fd96::2
in2 pfctl -e

cat > $w/list << EOF
# Those in a file.
10.96.0.3	# a host
!10.96.1.0/24
fd96::/64
EOF
load << EOF
table <bad> persist counters { 10.0.0.0/8, !10.96.0.0/24, 10.96.0.1 }
table <listed> persist file "$w/list"
table <fixed> const { 192.0.2.1, 192.0.2.0/24 }
table <unused> { 192.0.2.7 }
pass all no state
block drop in inet from <bad>
pass in quick inet proto udp from ! <fixed> to any port 9 no state
EOF
in2 pfctl -s Tables
told -vv -s Tables
in2 pfctl -t bad -T show
in2 pfctl -t listed -T show
jexec pt2 pfctl -v -s rules 2>&1 | grep '<'
ping1 10.96.0.2
ping1 -S 10.96.0.3 10.96.0.2
told -vv -t bad -T show
told -vv -s Tables

# Changed by pfctl -T: in force at once.
in2 pfctl -t bad -T delete 10.96.0.1
ping1 10.96.0.2
in2 pfctl -t bad -T add 10.96.0.1 10.96.0.3 10.96.0.3 172.16.0.0/12
in2 pfctl -t bad -T add 10.96.0.1
in2 pfctl -vv -t bad -T add '!10.96.0.1' 10.96.0.9 10.96.0.9 fd96::1
ping1 -S 10.96.0.3 10.96.0.2
in2 pfctl -t bad -T test 10.96.0.1 10.96.0.8 10.1.1.1
in2 pfctl -vv -t bad -T test 10.96.0.1 10.96.0.8 10.1.1.1
in2 pfctl -n -t bad -T delete 10.0.0.0/8
in2 pfctl -vv -t bad -T replace 10.96.0.3 '!10.96.0.1' 10.96.2.0/24
in2 pfctl -t bad -T show
in2 pfctl -t bad -T zero 10.96.0.3
in2 pfctl -t bad -T zero
counted bad
in2 pfctl -t bad -T flush
in2 pfctl -t bad -T show
in2 pfctl -t fixed -T add 192.0.2.9
in2 pfctl -t none -T show
in2 pfctl -t none -T delete 192.0.2.9
in2 pfctl -t new -T add 192.0.2.9 0.0.0.0/0 ::/0 fd96::5 fd96::/32
in2 pfctl -t new -T show
in2 pfctl -t new -T kill
in2 pfctl -s Tables

# States count for whoever began them, both ways.
load << EOF
table <who> persist counters { 10.96.0.1 10.96.0.2 }
block drop in all
pass in inet proto icmp from <who> to <who> keep state
EOF
ping1 10.96.0.2
told -vv -t who -T show
counted who

# IPv6, and an anchor's own table before the main one of its name.
load << EOF
table <six> persist { fd96::1 }
block drop in inet6 proto icmp6 from <six> icmp6-type echoreq
anchor "in"
EOF
ping1 fd96::2
in2 pfctl -t six -T delete fd96::1
ping1 fd96::2
echo 'block drop in inet proto icmp from <six>' | jexec pt2 pfctl -a in -f -
ping1 10.96.0.2
in2 pfctl -t six -T add 10.96.0.1
ping1 10.96.0.2
in2 pfctl -a in -t six -T add 192.0.2.1
ping1 10.96.0.2
told -a in -vv -s Tables | sed 's/NoMatch: [0-9]*/NoMatch: <n>/' # with neighbor discovery's
counted six | sed 's/NoMatch: [0-9]*/NoMatch: <n>/'
in2 pfctl -a in -F Tables
ping1 10.96.0.2
in2 pfctl -a in -F rules
in2 pfctl -s Anchors

# Loaded again: what stays goes on counting; what no rule names goes.
load << EOF
table <stays> counters { 10.96.0.1 10.96.0.8 }
block drop in inet from <stays>
EOF
ping1 10.96.0.2
load << EOF
table <stays> counters { 10.96.0.1 10.96.0.9 }
block drop in inet from <stays>
EOF
told -vv -t stays -T show
echo 'pass all no state' | load
# Until FreeBSD has let go of the old rules.
sleep 22
in2 pfctl -s Tables
show sysctl net.pf.request_maxcount
show sysctl net.pf.request_maxcount=700

# Many at once.
jot -w '10.%d' 3 0 | while read n; do jot -w "$n.%d" 250 0 | sed 's|$|.0/24|'; done > $w/many
in2 pfctl -t many -T add -f $w/many
in2 pfctl -t many -T replace -f $w/many
jexec pt2 pfctl -t many -T show | md5
in2 pfctl -t many -T test 10.2.249.9
in2 pfctl -t many -T test 10.3.0.9
in2 pfctl -t many -T delete -f $w/many
show sysctl net.pf.request_maxcount=65535
in2 pfctl -t many -T replace -f $w/many
in2 pfctl -F Tables

# Several at once: each change is there, and no load of the rules waits for ever.
cat > $w/pf.conf << EOF
table <many> persist file "$w/many"
pass all no state
EOF
for i in 1 2 3; do
	jot 40 | while read n; do
		jexec pt2 pfctl -q -t busy -T add 10.$i.0.$n || echo "(add $i.$n: $?)"
	done &
done
jot 10 | while read n; do
	jexec pt2 pfctl -q -f $w/pf.conf || echo "(load $n: $?)"
done
wait
echo "(busy: $(jexec pt2 pfctl -t busy -T show | wc -l | tr -d ' '))"
echo "(many: $(jexec pt2 pfctl -t many -T show | wc -l | tr -d ' '))"

jexec pt2 sysctl kern.securelevel=3 > /dev/null
in2 pfctl -t late -T add 192.0.2.1
in2 pfctl -F rules
in2 pfctl -d
in2 pfctl -s rules
home pt1 ext3 2> /dev/null
jail -r pt1
jail -r pt2
ifconfig ext3 destroy 2> /dev/null || ifconfig $a destroy
kldunload pf
echo "(kldunload $?)"
