# pf(4) between the IP versions (docs/net/pf.md F3): af-to both ways, the errors about what went across, and what a state
# of two versions looks like. Three VNET jails: one that has only IPv6, the filter between, and one that has only IPv4.
kldload -n if_epair 2> /dev/null
kldload pf
i=$(ifconfig epair create)
o=$(ifconfig epair create)
jail -c name=pa6 host.hostname=pa6 path=/ vnet persist vnet.interface=$i
jail -c name=par host.hostname=par path=/ vnet persist vnet.interface=${i%a}b vnet.interface=$o
jail -c name=pa4 host.hostname=pa4 path=/ vnet persist vnet.interface=${o%a}b
jexec pa6 ifconfig $i name in1 > /dev/null
jexec par ifconfig ${i%a}b name in2 > /dev/null
jexec par ifconfig $o name out1 > /dev/null
jexec pa4 ifconfig ${o%a}b name out2 > /dev/null
jexec pa6 ifconfig in1 inet6 2001:db8::2/64 up no_dad -ifdisabled
jexec par ifconfig in2 inet6 2001:db8::1/64 up no_dad -ifdisabled
jexec par ifconfig out1 inet 192.0.2.1/24 up
jexec pa4 ifconfig out2 inet 192.0.2.2/24 up
jexec pa6 route -q -6 add default 2001:db8::1
jexec pa4 route -q add default 192.0.2.1
jexec par sysctl -q net.inet.ip.forwarding=1 net.inet6.ip6.forwarding=1 > /dev/null
w=$PWD
own=0
inr() {
	show jexec par "$@"
}
load() {
	cat > $w/pf.conf
	jexec par pfctl -q -F states
	inr pfctl -f $w/pf.conf
	jexec par pfctl -s rules
}
states() {
	jexec par pfctl "$@" -s states 2> /dev/null |
	    sed -E -e 's/([:[])(5[0-9]|6[0-9])[0-9]{3}/\1<port>/g' -e '/icmp/s/:[0-9]{1,5} /:<id> /g' \
	    -e '/icmp/s/\[[0-9]+\]/[<id>]/g' \
	    -e 's/age [0-9:]+, expires in [0-9:]+/age <t>, expires in <t>/' \
	    -e 's/id: [0-9a-f]+/id: <id>/' -e 's/creatorid: [0-9a-f]+/creatorid: <id>/' -e 's/\[[0-9]+ \+ [0-9]+\]/[<seq>]/g' |
	    grep -v -e fe80 -e ff02 | sort
}
# tcp FROM TO ADDRESS PORT PORT-THERE: a line from jail FROM, who it came from there, and the answer.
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
inr pfctl -e
ping1 pa6 2001:db8::1
ping1 pa4 192.0.2.1

# In, from IPv6.
load << END
block
pass inet6 proto icmp6 icmp6-type { neighbrsol, neighbradv }
pass in on in2 inet6 from any to 64:ff9b::/96 af-to inet from (out1)
END
ping1 pa6 64:ff9b::192.0.2.2
ping1 pa6 64:ff9b::192.0.2.1
tcp pa6 pa4 64:ff9b::192.0.2.2 7001 7001
states
states -vv | grep -v -E "^(No|all|in2|out1)" | sort | uniq -c
jexec par pfctl -v -s rules | sed -E '/Inserted/d; s/Evaluations: [0-9]+ +//; s/Packets: [1-9][0-9]* +Bytes: [0-9]+/<n>/'
# Nobody listens there; and the router's own word about one that has gone too far.
jexec pa6 sh -c 'echo x | nc -u -n -w 1 -p 4100 64:ff9b::192.0.2.2 9'; echo "(udp: $?)"
jexec pa6 nc -z -n -w 1 64:ff9b::192.0.2.2 9; echo "(tcp: $?)"
jexec pa6 traceroute6 -n -q 1 -w 1 -m 3 64:ff9b::192.0.2.2 2> /dev/null | awk '{ print $1, $2 }'
jexec pa4 netstat -s -p ip | grep -E "bad header checksums"
jexec pa4 netstat -s -p tcp | grep -E "discarded for bad checksum"
jexec pa4 netstat -s -p udp | grep -E "bad checksum"
jexec pa6 netstat -s -p tcp | grep -E "discarded for bad checksum"
jexec pa6 netstat -s -p icmp6 | grep -E "bad checksum"

# To one address, by interface, and bound to it.
load << END
set state-policy if-bound
block
pass inet6 proto icmp6 icmp6-type { neighbrsol, neighbradv }
pass in on in2 inet6 proto tcp from any to 2001:db8:1::/64 port 80 af-to inet from 192.0.2.1 to 192.0.2.2 port 8080
END
tcp pa6 pa4 2001:db8:1::99 80 8080
states -v

# In, from IPv4.
load << END
block
pass inet6 proto icmp6 icmp6-type { neighbrsol, neighbradv }
pass in on out1 inet proto { tcp icmp } from any to 192.0.2.1 af-to inet6 from 2001:db8::1 to 2001:db8::2
END
tcp pa4 pa6 192.0.2.1 7001 7001
states
jexec pa6 netstat -s -p tcp | grep -E "discarded for bad checksum"

# What cannot be.
for rule in 'pass in inet6 from any to any af-to inet6 from ::1' 'pass in inet from any to any af-to inet from 127.0.0.1' \
    'pass in inet6 from any to any af-to inet' 'match in on in2 inet6 af-to inet from 192.0.2.1' \
    'block in on in2 inet6 af-to inet from 192.0.2.1' 'pass in on in2 inet6 af-to inet from 192.0.2.1 no state'; do
	echo "$rule" | show jexec par pfctl -f -
done
jexec par pfctl -s rules
inr pfctl -d
home pa6 in1
home par in2 out1
home pa4 out2
jail -r pa6
jail -r par
jail -r pa4
for n in in1 out1; do
	ifconfig $n destroy 2> /dev/null
done
kldunload pf
echo "(kldunload $?)"
