# pf(4) cleaning packets (docs/net/pf.md F4): fragments put together and, of IPv6, cut again; scrub rules, and what the
# others' scrub options do. Three VNET jails: two hosts and the filter between.
kldload -n if_epair 2> /dev/null
kldload pf
i=$(ifconfig epair create)
o=$(ifconfig epair create)
jail -c name=ps1 host.hostname=ps1 path=/ vnet persist vnet.interface=$i
jail -c name=psr host.hostname=psr path=/ vnet persist vnet.interface=${i%a}b vnet.interface=$o
jail -c name=ps2 host.hostname=ps2 path=/ vnet persist vnet.interface=${o%a}b
jexec ps1 ifconfig $i name in1 > /dev/null
jexec psr ifconfig ${i%a}b name in2 > /dev/null
jexec psr ifconfig $o name out1 > /dev/null
jexec ps2 ifconfig ${o%a}b name out2 > /dev/null
jexec ps1 ifconfig in1 inet 10.91.0.2/24 up
jexec psr ifconfig in2 inet 10.91.0.1/24 up
jexec psr ifconfig out1 inet 192.0.2.1/24 up
jexec ps2 ifconfig out2 inet 192.0.2.2/24 up
jexec ps1 ifconfig in1 inet6 fd91::2/64 no_dad -ifdisabled
jexec psr ifconfig in2 inet6 fd91::1/64 no_dad -ifdisabled
jexec psr ifconfig out1 inet6 2001:db8:91::1/64 no_dad -ifdisabled
jexec ps2 ifconfig out2 inet6 2001:db8:91::2/64 no_dad -ifdisabled
jexec psr sysctl -q net.inet.ip.forwarding=1 net.inet6.ip6.forwarding=1 > /dev/null
jexec ps1 route -q add default 10.91.0.1
jexec ps1 route -q -6 add default fd91::1
jexec ps2 route -q add default 192.0.2.1
jexec ps2 route -q -6 add default 2001:db8:91::1
w=$PWD
inr() {
	show jexec psr "$@"
}
load() {
	cat > $w/pf.conf
	jexec psr pfctl -q -F states
	inr pfctl -f $w/pf.conf
	jexec psr pfctl -s rules
	for j in ps1 ps2; do
		jexec $j netstat -z -s -p ip > /dev/null
		jexec $j netstat -z -s -p ip6 > /dev/null
	done
}
# ping1 ADDRESS ARGUMENT...: whether it is answered, and the hop limit of the answer. FreeBSD 15.2 counts a hop twice for
# an IPv6 packet it cuts again (mended since: fragmentation_pass:v6_refrag_hlim).
ping1() {
	echo "(ping $*: $(jexec ps1 ping -n -c 1 -W 1000 "$@" 2>&1 | grep -E -o "(ttl|hlim)=[0-9]+|[0-9]+ packets received" | sed 's/hlim=62/hlim=63/' | tr '\n' ' '))"
}
# What came to each host.
pieces() {
	for j in ps1 ps2; do
		for p in ip ip6; do
			jexec $j netstat -s -p $p | grep -E "fragments received|reassembled ok" | sed "s/^[[:space:]]*/$j $p: /"
		done
	done
}
reasons() {
	jexec psr pfctl -v -s info | grep -E "^  (match|bad-offset|fragment|short|normalize|memory) " | awk '{ print $1, $2 }' | grep -v ^match
}
# FreeBSD counts no bytes for scrub rules about IPv4. What the hosts say of themselves comes when it will.
quiet='pass quick inet6 proto icmp6 icmp6-type { neighbrsol, neighbradv, 131, 132, 143 } allow-opts no state'
rules() {
	jexec psr pfctl -v -s rules | sed -E '/Inserted/d; s/Evaluations: [0-9]+ +//' |
	    awk '/^[a-z]/ { scrub = /scrub in|scrub on/; quick = / quick / } quick { next } scrub { sub(/Bytes: [0-9]+/, "Bytes: <n>") } { print }'
}
inr pfctl -e

# Without any reassembly IPv4's pieces have no ports; IPv6's are put together whatever is set.
load << END
pass in on in2 inet proto icmp icmp-type echoreq
block in on in2 inet proto icmp fragment
pass
END
ping1 -s 3000 192.0.2.2
ping1 -s 3000 2001:db8:91::2
pieces
load << END
set reassemble yes
$quiet
block in on in2 inet proto icmp fragment
pass
END
jexec psr pfctl -v -s info | grep -i reassemble
ping1 -s 3000 192.0.2.2
ping1 -s 1000 192.0.2.2
ping1 -s 3000 2001:db8:91::2
ping1 -s 20000 2001:db8:91::2
ping1 -s 20000 192.0.2.2
pieces
rules

# A smaller link behind.
jexec psr ifconfig out1 mtu 1300
jexec ps2 ifconfig out2 mtu 1300
ping1 -s 3000 192.0.2.2
ping1 -D -s 1400 192.0.2.2
ping1 -s 3000 2001:db8:91::2
load << END
set reassemble yes no-df
pass
END
ping1 -D -s 1400 192.0.2.2
pieces
jexec psr ifconfig out1 mtu 1500
jexec ps2 ifconfig out2 mtu 1500

# Scrub rules.
load << END
scrub in on in2 inet proto icmp all no-df fragment reassemble
no scrub on out1 inet6
scrub on out1 all random-id min-ttl 20 set-tos 0x10
$quiet
pass
END
ping1 -s 3000 192.0.2.2
ping1 -m 5 192.0.2.2
ping1 -m 5 2001:db8:91::2
ping1 -s 3000 2001:db8:91::2
pieces
rules
load << END
scrub in on in2 fragment no reassemble
$quiet
block in on in2 inet proto icmp fragment
pass
END
ping1 -s 3000 192.0.2.2
ping1 -s 3000 2001:db8:91::2
pieces
rules

# The other rules' options.
load << END
match in on in2 scrub (min-ttl 100 no-df)
match in on in2 inet6 scrub (max-mss 1000)
pass out on out1 scrub (random-id set-tos lowdelay max-mss 1200)
pass in on in2
END
ping1 -m 3 192.0.2.2
ping1 -m 3 2001:db8:91::2
for a in 192.0.2.2 2001:db8:91::2; do
	echo "answer" | jexec ps2 timeout 4 nc -n -N -l $a 7001 > got 2>&1 &
	sleep 0.5
	echo "(tcp $a: $(echo "hello" | jexec ps1 timeout 3 nc -n -N -w 2 $a 7001) $(wait; cat got))"
done
for p in tcp ip ip6; do
	jexec ps2 netstat -s -p $p | grep -E "bad.*checksum"
done
reasons

# What cannot be, and what is forgotten.
for rule in 'scrub in max-mss 70000' 'block in scrub (min-ttl 3)' 'scrub in min-ttl 0' 'anchor x { scrub in }'; do
	echo "$rule" | show jexec psr pfctl -f -
done
jexec psr pfctl -s rules
inr pfctl -d
home ps1 in1
home psr in2 out1
home ps2 out2
jail -r ps1
jail -r psr
jail -r ps2
for n in in1 out1; do
	ifconfig $n destroy 2> /dev/null
done
kldunload pf
echo "(kldunload $?)"
