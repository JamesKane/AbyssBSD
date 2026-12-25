# pf(4) on Ethernet frames (docs/net/pf.md F5): ether rules by station, type, direction, host, table and tag, in anchors, with
# bridge-to, their counters and what pfctl shows of them; and packets filtered as they cross a bridge. Three VNET jails:
# two hosts, and the filter between, first as a host itself and then as a bridge.
kldload -n if_epair 2> /dev/null
kldload -n if_bridge 2> /dev/null
kldload pf
w=$PWD
for j in e1 ef e2; do
	jail -c name=$j host.hostname=$j path=/ vnet persist
	jexec $j ifconfig lo0 inet 127.0.0.1/8 up
done
i=$(ifconfig epair create)
o=$(ifconfig epair create)
ifconfig $i ether 02:00:00:00:00:01
ifconfig ${i%a}b ether 02:00:00:00:00:02
ifconfig $o ether 02:00:00:00:00:03
ifconfig ${o%a}b ether 02:00:00:00:00:04
ifconfig $i vnet e1
ifconfig ${i%a}b vnet ef
ifconfig $o vnet ef
ifconfig ${o%a}b vnet e2
jexec e1 ifconfig $i name in1 > /dev/null
jexec ef ifconfig ${i%a}b name in2 > /dev/null
jexec ef ifconfig $o name out1 > /dev/null
jexec e2 ifconfig ${o%a}b name out2 > /dev/null
jexec e1 ifconfig in1 inet 192.0.2.1/24 up
jexec ef ifconfig in2 inet 192.0.2.2/24 up
inf() {
	show jexec ef "$@"
}
load() {
	cat > $w/pf.conf
	inf pfctl -f $w/pf.conf
	jexec ef pfctl -s ether
}
# ask [ADDRESS]: whether an echo is answered, the way there looked for anew.
ask() {
	jexec e1 arp -q -d -a > /dev/null 2>&1
	jexec ef arp -q -d -a > /dev/null 2>&1
	echo "(${1:-192.0.2.2}: $(jexec e1 ping -q -n -c 1 -W 500 ${1:-192.0.2.2} | grep -o '[01] packets received'))"
}
counts() {
	jexec ef pfctl "$@" -s ether | sed -E '/Last Active/d'
}
inf pfctl -e
ask
load << END
ether block from 02:00:00:00:00:01
END
ask
load << END
ether block to 02:00:00:00:00:09
ether block out on in2 to { ! 02:00:00:00:00:01 }
ether block in on lo0
END
ask
load << END
ether block in on ! in2
ether block out on in2 to 02:00:00:00:09:09/32
END
ask
load << END
ether block out to 02:00:00:09:09:01&ff:ff:00:00:00:ff
END
ask
load << END
ether pass in quick proto 0x0806
ether block in proto 0x0806
ether pass out label "answers" ridentifier 7
END
jexec e1 ping -q -n -c 1 -W 500 192.0.2.2 > /dev/null
ask
load << END
ether block in proto 0x0806
END
ask
load << END
table <near> { 192.0.2.0/24, !192.0.2.1 }
ether block in l3 from <near>
ether block in l3 to 192.0.2.7
ether block in l3 from ! 192.0.2.0/24
END
ask
inf pfctl -t near -T delete 192.0.2.1
ask
load << END
ether pass in proto 0x0800 tag seen
ether block out tagged seen
block in quick inet proto icmp tagged seen
pass
END
ask
load << END
ether pass in tag first
ether block in tagged second
ether block in ! tagged first
ether anchor "a" in on in2 {
	ether pass quick from 02:00:00:00:00:01
	ether block
}
ether anchor "b/*" all
ether block in from ! 02:00:00:00:00:01
pass
END
ask
inf pfctl -a a -s ether
inf pfctl -s Anchors
echo 'ether block in quick' | jexec ef pfctl -a b/c -f -
ask
jexec ef pfctl -a 'b/*' -s ether
load << END
ether pass in on in2 bridge-to out1
END
ask
load << END
ether pass in proto 0x0800
ether pass quick
END
jexec e1 ping -q -n -c 2 -i 0.1 -W 500 192.0.2.2 > /dev/null
counts -v
counts -vv -z | head -4
inf pfctl -F ethernet
jexec ef pfctl -s ether
ask

# Across a bridge: the filter sees packets of its members, of the bridge, or neither.
jexec ef ifconfig in2 inet 192.0.2.2 delete
b=$(jexec ef ifconfig bridge create)
jexec ef ifconfig $b name br > /dev/null
jexec ef ifconfig out1 up
jexec ef ifconfig br addm in2 addm out1 up
jexec e2 ifconfig out2 inet 192.0.2.4/24 up
jexec ef sysctl net.link.bridge.pfil_member net.link.bridge.pfil_bridge net.link.bridge.pfil_onlyip \
    net.link.bridge.pfil_local_phys
across() {
	jexec ef sysctl -q net.link.bridge.pfil_member=$1 net.link.bridge.pfil_bridge=$2 > /dev/null
	echo "== $1 $2"
	ask 192.0.2.4
}
for r in "block in on in2 inet proto icmp" "block out on out1 inet proto icmp" "block on br inet proto icmp"; do
	load << END
pass
$r
END
	across 0 0
	across 1 0
	across 0 1
done
load << END
scrub all fragment reassemble
pass
END
across 1 0
echo "($(jexec e1 ping -q -n -c 1 -W 900 -s 3000 192.0.2.4 | grep -o '[01] packets received'))"
load << END
ether block in on in2 proto 0x0800
END
ask 192.0.2.4
load << END
pass
END
jexec ef ifconfig br inet 192.0.2.3/24
load << END
block in on in2 inet proto icmp
END
ask 192.0.2.3
jexec ef sysctl -q net.link.bridge.pfil_local_phys=1 > /dev/null
ask 192.0.2.3
jexec ef pfctl -q -d
jexec ef ifconfig br destroy
for n in e1:in1 ef:out1; do
	ifconfig ${n#*:} -vnet ${n%:*}
	ifconfig ${n#*:} destroy
done
for j in e1 ef e2; do
	jail -r $j
done
kldunload pf
echo "(kldunload $?)"
rm -f pf.conf
