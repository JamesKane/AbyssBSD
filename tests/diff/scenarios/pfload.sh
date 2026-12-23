# pfctl(8) loading files without rules, and flushing (docs/PF.md F1): options, anchors, fingerprints, set skip, a file
# that is wrong, and rc.d/pf. In a VNET jail, whose interfaces have known names.
kldload -n if_epair 2> /dev/null
kldload pf
a=$(ifconfig epair create)
b=${a%a}b
jail -c name=pf1 host.hostname=pf1 path=/ vnet persist vnet.interface=$a
jexec pf1 ifconfig $a name ext0 > /dev/null
# jexec starts in /.
w=$PWD
in1() {
	show jexec pf1 "$@"
}

: > empty.conf
in1 pfctl -f $w/empty.conf
in1 pfctl -vf $w/empty.conf
in1 pfctl -s rules
in1 pfctl -s nat
in1 pfctl -s ether
in1 pfctl -vvs Anchors
in1 pfctl -s states
in1 pfctl -s Anchors
in1 pfctl -s Interfaces
jexec pf1 pfctl -s osfp > osfp 2>&1
echo "(osfp $?, $(wc -l < osfp) lines)"
head -20 osfp
# Options.
cat > options.conf << EOF
set limit { states 5000, frags 100 }
set timeout { tcp.established 600, interval 3 }
set timeout interval 0
set loginterface ext0
set debug misc
set hostid 0x1234
set reassemble yes no-df
set syncookies adaptive (start 20%, end 10%)
set skip on { lo, wlan9 }
EOF
in1 pfctl -nvf $w/options.conf
in1 pfctl -f $w/options.conf
in1 pfctl -s memory
in1 pfctl -s timeouts
jexec pf1 pfctl -vvs info 2>&1 | sed -n -E -e 's/for [0-9]+ days [0-9:]+ */for <time> /' \
    -e '/^Status|^Hostid|^Interface|^mode|highwater|lowwater|Reassemble/p'
in1 pfctl -vs Interfaces
in1 pfctl -vs Interfaces -i lo
# Loaded again without: what it does not name is as at first.
in1 pfctl -f $w/empty.conf
in1 pfctl -vs Interfaces
in1 pfctl -s memory
# Wrong: nothing changes.
echo 'set limit states 77' > wrong.conf
echo 'set limit nonsense 3' >> wrong.conf
in1 pfctl -f $w/wrong.conf
in1 pfctl -s memory
# Anchors.
in1 pfctl -a one/two -f $w/empty.conf
in1 pfctl -s Anchors
in1 pfctl -a one -s rules
in1 pfctl -a one -F rules
in1 pfctl -a "$(jot -b x -s '' 70)" -f $w/empty.conf
# Flushes.
for f in rules nat ethernet states Sources info osfp Tables Reset all; do
	in1 pfctl -F $f
done
jexec pf1 pfctl -s osfp > osfp 2>&1
echo "(osfp $?, $(wc -l < osfp) lines)"
in1 pfctl -a '*' -F all
in1 pfctl -e -f $w/empty.conf
in1 pfctl -d -F all
ifconfig ext0 -vnet pf1 > /dev/null 2>&1
jail -r pf1
ifconfig ext0 destroy 2> /dev/null || ifconfig $a destroy
kldunload pf
echo "(kldunload $?)"
# As rc starts it, module and all: first with no file.
show service pf onestart
mkdir -p /etc/rc.conf.d
echo "pf_rules=$PWD/empty.conf" > /etc/rc.conf.d/pf
show service pf onestart
show service pf onecheck
show service pf onereload
show service pf onestatus > status
grep -E '^\$|^Status|exit' status | sed -E 's/for [0-9]+ days [0-9:]+ */for <time> /'
show service pf onestop
show pfctl -s Running
rm -f /etc/rc.conf.d/pf
kldunload pf
echo "(kldunload $?)"
