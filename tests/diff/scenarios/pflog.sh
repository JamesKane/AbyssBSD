# pf(4) logs to pflog(4) (docs/net/pf.md F5): what tcpdump(1) reads there of rules with log, log (all), log (matches), log (to)
# and log (user), of anchors and translations, of packets that are dropped after all, and the interfaces themselves.
kldload pf
kldload pflog
echo "(kldload $?)"
kldstat -q -m pflog
echo "(kldstat $?)"
show ifconfig pflog0
ifconfig -C | tr ' ' '\n' | grep pflog
show ifconfig pflog0 destroy
show ifconfig pflog create
show ifconfig pflog create
show ifconfig pflog7 create
ifconfig -g pflog
show ifconfig pflog1 destroy
show ifconfig pflog create
show ifconfig pflog1 up
ifconfig pflog1
show ifconfig pflog1 destroy
show ifconfig pflog2 destroy
show ifconfig pflog7 destroy
kldload -n if_epair 2> /dev/null
for j in lc lf; do
	jail -c name=$j host.hostname=$j path=/ vnet persist
	jexec $j ifconfig lo0 inet 127.0.0.1/8 up
	jexec $j ifconfig -l
done
i=$(ifconfig epair create)
ifconfig $i vnet lc
ifconfig ${i%a}b vnet lf
jexec lc ifconfig $i name in1 > /dev/null
jexec lf ifconfig ${i%a}b name in2 > /dev/null
jexec lc ifconfig in1 inet 192.0.2.2/24 up
jexec lf ifconfig in2 inet 192.0.2.1/24 up
jexec lf ifconfig pflog0 up
jexec lf ifconfig pflog1 create
jexec lf ifconfig pflog1 up
jexec lf pfctl -q -e
echo "daytime stream tcp nowait root /bin/echo echo hello" > conf
jexec lf inetd -p $PWD/pid $PWD/conf
sleep 1
jexec lc ping -q -n -c 1 192.0.2.1 > /dev/null
# try COMMAND...: with the rules read, what COMMAND makes them log.
try() {
	jexec lf pfctl -q -F states
	echo "== $*"
	grep -v '^$' rules
	show jexec lf pfctl -f $PWD/rules
	for n in 0 1; do
		jexec lf tcpdump -n -e -t --immediate-mode -l -U -s 200 -i pflog$n > log$n 2> /dev/null &
	done
	sleep 1
	"$@"
	sleep 0.5
	kill $(jobs -p)
	wait 2> /dev/null
	for n in 0 1; do
		sed -E -e "s/^/$n: /" -e 's/192\.0\.2\.2\.[0-9]{4,5}/192.0.2.2.<port>/g' -e 's/ id [0-9]+/ id <id>/' \
		    -e 's/seq [0-9:]+/seq <seq>/; s/ack [0-9]+/ack <ack>/; s/, options \[.*\]//; s/win [0-9]+/win <win>/' log$n
	done
}
one() {
	jexec lc ping -q -n -c ${1:-1} -i 0.1 -W 300 ${2:-192.0.2.1} | grep "packets tr"
}
two() {
	one
	one
}
connect() {
	jexec lc timeout 0.7 nc -n -N -w 1 ${1:-192.0.2.1} ${2:-13} < /dev/null
}
rules() {
	{ echo 'set skip on lo0'; cat; } > rules
}
rules << END
pass log inet
END
try one 2
rules << END
pass log (all) inet
END
try one 2
rules << END
pass log (all) inet no state
END
try one
rules << END
block log inet
END
try one
rules << END
block log (all) inet
END
try one
rules << END
block return log inet proto tcp
pass
END
try connect
rules << END
match log (matches) inet proto icmp
match log (matches) inet from 192.0.2.2
match inet to 192.0.2.1
pass
END
try one
rules << END
match log (matches, to pflog1) inet proto icmp
match log inet from 192.0.2.2
pass log (to pflog0)
END
try one
rules << END
pass log inet keep state (max 1)
END
try two
rules << END
pass log inet all label "a" ridentifier 42
anchor "outer" {
	anchor "inner" {
		pass log inet proto icmp
	}
	pass log inet proto tcp
}
END
try one
try connect
rules << END
rdr log on in2 inet proto tcp to 192.0.2.99 port 13 -> 192.0.2.1
pass log inet proto tcp
END
jexec lc route -q add 192.0.2.99/32 192.0.2.1
try connect 192.0.2.99
rules << END
rdr pass log on in2 inet proto tcp to 192.0.2.99 port 13 -> 192.0.2.1
block log
END
try connect 192.0.2.99
rules << END
pass log (all) inet proto tcp to port 14 rdr-to 192.0.2.1 port 13
END
try connect 192.0.2.1 14
rules << END
pass log (user) inet proto tcp
END
try connect
rules << END
pass in log inet proto tcp to port 13 synproxy state
END
try connect
rules << END
block log (to pflog9)
END
try one
jexec lf pfctl -s rules
ifconfig pflog0 | grep -c UP
jexec lf netstat -I pflog0 -n -b | awk '{print NF, $1, $2}'
kill $(cat pid)
jexec lf ifconfig in2 -vnet lf 2> /dev/null
ifconfig in2 -vnet lf
ifconfig in2 destroy
jail -r lc
jail -r lf
kldunload pflog
echo "(kldunload $?)"
show ifconfig pflog0
ifconfig -C | tr ' ' '\n' | grep pflog
kldunload pf
rm -f rules conf log0 log1 pid
