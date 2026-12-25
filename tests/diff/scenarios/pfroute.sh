# pf(4) sends packets another way (docs/net/pf.md F4): route-to, reply-to and dup-to; what is remembered of where
# connections come from: max-src-*, overload, sticky-address; and os. Four VNET jails: a client, the filter, and two
# servers that have the same address behind the filter, to which its routes know the way by the first only.
kldload -n if_epair 2> /dev/null
kldload pf
w=$PWD
for j in rc rf r1 r2; do
	jail -c name=$j host.hostname=$j path=/ vnet persist
	jexec $j ifconfig lo0 inet 127.0.0.1/8 up
done
# link JAIL NAME ADDRESS JAIL NAME ADDRESS
link() {
	i=$(ifconfig epair create)
	ifconfig $i vnet $1
	ifconfig ${i%a}b vnet $4
	jexec $1 ifconfig $i name $2 > /dev/null
	jexec $4 ifconfig ${i%a}b name $5 > /dev/null
	jexec $1 ifconfig $2 inet $3/24 up
	jexec $4 ifconfig $5 inet $6/24 up
}
link rc in1 192.0.2.2 rf in2 192.0.2.1
link rf one1 198.51.100.1 r1 one2 198.51.100.2
link rf two1 203.0.113.1 r2 two2 203.0.113.2
jexec rc ifconfig in1 inet 192.0.2.3/32 alias
jexec rc route -q add default 192.0.2.1
jexec r1 ifconfig lo0 inet 10.9.9.9/32 alias
jexec r2 ifconfig lo0 inet 10.9.9.9/32 alias
jexec r1 route -q add default 198.51.100.1
jexec r2 route -q add default 203.0.113.1
jexec rf route -q add 10.9.9.9/32 198.51.100.2
jexec rf sysctl -q net.inet.ip.forwarding=1 > /dev/null
for j in r1 r2; do
	jexec $j sh -c "echo $j > $w/$j.name"
	echo "daytime stream tcp nowait root /bin/cat cat $w/$j.name" > $w/$j.conf
	jexec $j inetd -p $w/$j.pid $w/$j.conf
done
inr() {
	show jexec rf "$@"
}
load() {
	cat > $w/pf.conf
	jexec rf pfctl -q -F states -F Sources
	inr pfctl -f $w/pf.conf
	jexec rf pfctl -s rules
}
states() {
	jexec rf pfctl "$@" -s states 2> /dev/null |
	    sed -E -e 's/\[[0-9]+ \+ [0-9]+\]/[<seq>]/g' -e 's/:[0-9]{4,5} /:<port> /g' -e 's/:[0-9]{4,5}$/:<port>/' \
	    -e 's/age [0-9:]+, expires in [0-9:]+/age <t>, expires in <t>/' \
	    -e 's/id: [0-9a-f]+/id: <id>/' -e 's/creatorid: [0-9a-f]+/creatorid: <id>/' \
	    -e 's/wscale [0-9]+/wscale <n>/g' -e 's/, [0-9:]+ pkts, [0-9:]+ bytes/, <n>/' |
	    grep -v -e fe80 -e ff02 | sort | uniq -c
}
sources() {
	jexec rf pfctl "$@" -s Sources | sed -E -e 's/age [0-9:]+/age <t>/' -e 's/expires in [0-9:]+/expires in <t>/' \
	    -e 's/, [0-9]+ pkts, [0-9]+ bytes/, <n>/' -e 's|rate [0-9.]+/|rate <r>/|' | sort
}
ask() {
	echo "($*: $(jexec rc timeout 3 nc -n -N -w 2 "$@" 10.9.9.9 13 < /dev/null 2> /dev/null))"
}
sleep 1
inr pfctl -e
load << END
pass
END
ask

# Another way than the routes', and the answers.
load << END
pass in on in2 route-to (two1 203.0.113.2) inet proto tcp from any to 10.9.9.9 port 13
pass out
END
ask
states
states -vv
jexec rf pfctl -v -s rules | sed -E '/Inserted/d; s/Evaluations: [0-9]+ +//; s/Packets: [1-9][0-9]* +Bytes: [0-9]+/<n>/'
show jexec rc ping -q -n -c 1 -W 500 10.9.9.9 | grep packets

# As it goes out, and one that is bound to its interface.
load << END
set state-policy if-bound
pass in
pass out on one1 route-to (two1 203.0.113.2) inet proto tcp from any to 10.9.9.9
END
ask
states

# The routers of a pool in turn; the same for the same source.
load << END
pass in on in2 route-to { (one1 198.51.100.2), (two1 203.0.113.2) } round-robin inet proto tcp to 10.9.9.9
pass out
END
ask; ask; ask; ask
sources
load << END
pass in on in2 route-to { (one1 198.51.100.2), (two1 203.0.113.2) } round-robin sticky-address \\
    inet proto tcp to 10.9.9.9
pass out
END
ask; ask; ask
ask -s 192.0.2.3; ask -s 192.0.2.3
sources
sources -vv
inr pfctl -K 192.0.2.2
sources
inr pfctl -F Sources
sources

# Answers go back by where the question came from.
load << END
pass in on two1 reply-to (two1 203.0.113.2) inet proto tcp to 192.0.2.2 keep state
pass
END
jexec rf route -q add 172.16.0.0/16 198.51.100.2
jexec r2 ifconfig lo0 inet 172.16.0.1/32 alias
jexec r1 ifconfig lo0 inet 172.16.0.1/32 alias
jexec rc sh -c "echo from the client | timeout 4 nc -n -N -l 7003 > $w/got" &
sleep 0.5
echo "(back: $(echo from two | jexec r2 timeout 3 nc -n -N -w 2 -s 172.16.0.1 192.0.2.2 7003))"
wait
cat got
states

# A copy to the second, which answers nothing as it asks for another address there.
load << END
pass in on in2 dup-to (two1 203.0.113.2) inet proto icmp to 198.51.100.2
pass out
END
jexec r2 netstat -s -p ip | grep "forwarded\$\|not forwardable" | sed 's/[0-9]* packets* /n packets /' | sort > a
show jexec rc ping -q -n -c 2 -i 0.2 -W 500 198.51.100.2 | grep packets
jexec r2 netstat -s -p ip | grep -E "[1-9][0-9]* packets* not forwardable"

# So many from each, and who had more.
load << END
table <bad> persist
block in quick from <bad>
pass in on in2 inet proto tcp to 10.9.9.9 port 13 flags S/SA keep state \\
    (source-track rule, max-src-conn-rate 2/100, overload <bad> flush global)
pass out
END
ask; ask; ask
sleep 1
inr pfctl -t bad -T show
ask
ask -s 192.0.2.3
sources
sources -vv
jexec rf pfctl -vv -s info | sed -n '/^Source/,/^Counters/p; /^Limit/,\$p' | sed -E 's/(searches +)[0-9]+/\1<n>/; s/[0-9.]+\/s/<r>/'
load << END
pass in on in2 inet proto tcp to 10.9.9.9 port 13 flags S/SA keep state (source-track rule, max-src-nodes 1)
pass out
block in on in2 inet proto tcp to 10.9.9.9 port 9
END
ask; ask -s 192.0.2.3
jexec rf pfctl -vv -s info | grep max-src-nodes | sed -E 's/[0-9.]+\/s/<r>/'
load << END
set timeout src.track 60
pass in on in2 inet proto tcp to 10.9.9.9 port 13 flags S/SA keep state (source-track global, max-src-states 1)
pass out
END
ask; ask
sources -v

# By what the first segment looks like.
load << END
set fingerprints "/etc/pf.os"
pass
block in on in2 inet proto tcp from any os "Windows" to any port 13
END
ask
load << END
pass
block in on in2 inet proto tcp from any os unknown to any port 13
END
ask

# Pieces that are too big for that way: what their sender is told, and that they are cut as it says.
for l in "rc in1 2001:db8:a::2" "rf in2 2001:db8:a::1" "rf two1 2001:db8:c::1" "r2 two2 2001:db8:c::2"; do
	set -- $l
	jexec $1 ifconfig $2 inet6 -ifdisabled
	jexec $1 ifconfig $2 inet6 $3/64 no_dad
done
jexec rc route -q add -inet6 default 2001:db8:a::1
jexec r2 route -q add -inet6 default 2001:db8:c::1
jexec r2 ifconfig lo0 inet6 2001:db8:9::9/128 alias
jexec rf sysctl -q net.inet6.ip6.forwarding=1 > /dev/null
jexec rf ifconfig two1 mtu 1300
load << END
scrub fragment reassemble
pass
pass in on in2 route-to (two1 2001:db8:c::2) inet6 proto icmp6 from 2001:db8:a::2 to 2001:db8:9::/64
END
jexec rc ping -6 -q -n -c 2 -W 1000 2001:db8:9::9 | grep "packets rec"
jexec rc ifconfig in1 mtu 1320
jexec rc tcpdump -n -t --immediate-mode -l -U -s 0 -vv -x -i in1 "icmp6 and ip6[40] == 2" > got 2> /dev/null &
sleep 1
jexec rc ping -6 -q -uu -n -c 1 -s 3000 -W 1000 2001:db8:9::9 | grep "packets rec"
sleep 0.5
kill $!
wait
# Of what they are about, the hop limit is as it came here, and one less on FreeBSD.
sed -nE '/^IP6/p; s/^[[:space:]]+0x(0000|0010|0020|0030|0040|0050):/\1/p' got |
    sed -E -e 's/^(0020 +.* 0200) [0-9a-f]{4} /\1 (sum) /' -e 's/^(0050 .*) [0-9a-f]{4} [0-9a-f]{4}$/\1 (id)/' \
    -e 's/^(0030 .* 2c)(3f|40) /\1(hops) /' -e 's/^([0-9]{4}) +/quoted \1 /'

for j in r1 r2; do
	kill $(cat $j.pid)
done
jexec rf pfctl -q -d
for n in rc:in1 rf:one1 rf:two1; do
	ifconfig ${n#*:} -vnet ${n%:*}
	ifconfig ${n#*:} destroy
done
for j in rc rf r1 r2; do
	jail -r $j
done
kldunload pf
echo "(kldunload $?)"
rm -f got a pf.conf r1.* r2.*
