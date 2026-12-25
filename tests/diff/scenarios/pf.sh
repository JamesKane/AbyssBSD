# pf(4) through pfctl(8), as far as it needs no rules (docs/net/pf.md F1): the module loaded and
# unloaded, started and stopped, its settings read and changed, and one of its own in a VNET jail.
masked() {
	sed -E -e 's/for [0-9]+ days [0-9:]+ */for <time> /' \
	    -e 's/^(Hostid: +)0x[0-9a-f]+/\1<id>/' \
	    -e 's/ [0-9.]+\/s$//' -e 's/ +$//'
}
status() {
	"$@" pfctl -vv -s info 2>&1 | masked
}

show kldstat -q -m pf
echo "(before: $?)"
show pfctl -s info
kldload pf
echo "(kldload $?)"
kldstat -q -m pf
echo "(loaded: $?)"
ls -l /dev/pf | awk '{ print $1, $3, $4, $NF }'
show status
show pfctl -s timeouts
show pfctl -s memory
show pfctl -s Running
# Started once and stopped once.
show pfctl -e
show pfctl -e
show pfctl -s Running
show pfctl -x loud
show status
show pfctl -F info
show pfctl -x none
show pfctl -d
show pfctl -d
# Another network stack's is its own.
jail -c name=pf1 host.hostname=pf1 path=/ vnet persist
show jexec pf1 pfctl -e
show jexec pf1 pfctl -s Running
show pfctl -s Running
show jexec pf1 pfctl -x misc
show jexec pf1 pfctl -s info -q
status jexec pf1 | grep Debug
status | grep Debug
jail -r pf1
# Unloaded while it runs, with loopback traffic through it before and after.
ifconfig lo0 inet 127.0.0.1/8 up
show pfctl -e
ping -q -c 1 127.0.0.1 > /dev/null
echo "(ping $?)"
ping -q -c 1 ::1 > /dev/null
echo "(ping6 $?)"
kldunload pf
echo "(kldunload $?)"
ls /dev/pf
ping -q -c 1 127.0.0.1 > /dev/null
echo "(ping $?)"
# And once more, as new.
kldload pf
echo "(kldload $?)"
show pfctl -s Running
kldunload pf
echo "(kldunload $?)"
