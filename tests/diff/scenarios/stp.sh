# The bridges' spanning tree (docs/net/networking.md): two bridges in VNET jails with two epairs between them, and one epair
# to a host with no bridge: who is the root, which port carries nothing, what is taken when a way is cut, and what each
# setting does. Interface indexes, which port numbers are, and generated addresses vary.
kldload -n if_bridge 2> /dev/null
kldload -n if_epair 2> /dev/null
kldload -n if_gif 2> /dev/null
masked() {
	sed -E -e 's/port [1-9][0-9]*/port <n>/' -e 's/58:9c:fc(:[0-9a-f]{2}){3}/<mac>/g' \
	    -e 's/^(ifconfig: .*: [A-Za-z ]+) \(.*\)$/\1/'
}
for j in b1 b2 h1; do jail -c name=$j host.hostname=$j path=/ vnet persist; done
for i in 0 1; do
	e=$(ifconfig epair create)
	ifconfig $e vnet b1
	ifconfig ${e%a}b vnet b2
	jexec b1 ifconfig $e name w$i > /dev/null
	jexec b2 ifconfig ${e%a}b name w$i > /dev/null
	jexec b1 ifconfig w$i ether 02:00:00:00:01:0$i up
	jexec b2 ifconfig w$i ether 02:00:00:00:02:0$i up
done
e=$(ifconfig epair create)
ifconfig $e vnet b2
ifconfig ${e%a}b vnet h1
jexec b2 ifconfig $e name h > /dev/null
jexec h1 ifconfig ${e%a}b name h > /dev/null
jexec b2 ifconfig h ether 02:00:00:00:02:09 up
jexec h1 ifconfig h ether 02:00:00:00:03:09
jexec h1 ifconfig h inet 10.2.0.3/24 up
one() {
	show jexec b1 "$@" 2>&1 | masked
}
two() {
	show jexec b2 "$@" 2>&1 | masked
}
# tree JAIL: what its bridge says of the spanning tree.
tree() {
	echo "($1:)"
	jexec $1 ifconfig bridge0 | grep -E '^	(id|maxage|root|member|  )' | masked
}
ask() {
	echo "($1 to $2: $(jexec $1 ping -q -n -c 3 -i 0.2 -W 500 $2 2>&1 | grep -o '[0-9]* packets received'))"
}

# Members that are not in the tree, and what is refused.
one ifconfig bridge0 create
one ifconfig bridge0 addm w0 addm w1
tree b1
one ifconfig bridge0 stp nonesuch0
one ifconfig gif0 create
one ifconfig bridge0 addm gif0
one ifconfig bridge0 stp gif0
one ifconfig bridge0 deletem gif0
one ifconfig gif0 destroy
one ifconfig bridge0 hellotime 1
one ifconfig bridge0 fwddelay 3
one ifconfig bridge0 fwddelay 31
one ifconfig bridge0 maxage 5
one ifconfig bridge0 maxage 41
one ifconfig bridge0 holdcnt 11
one ifconfig bridge0 priority 61441
one ifconfig bridge0 ifpriority w0 241
one ifconfig bridge0 ifpathcost w0 200000001
one ifconfig bridge0 proto none

# In it, but the bridge not up; then up, with the loop.
one ifconfig bridge0 stp w0 stp w1
tree b1
two ifconfig bridge0 create
two ifconfig bridge0 addm w0 stp w0 addm w1 stp w1 addm h stp h
one ifconfig bridge0 inet 10.2.0.1/24 up
two ifconfig bridge0 inet 10.2.0.2/24 up
sleep 45
tree b1
tree b2
ask b1 10.2.0.2
ask h1 10.2.0.1

# What they say: legacy and rapid.
heard() {
	jexec b2 timeout 10 tcpdump -n -e -vvv -t -c 1 -i w0 ether dst 01:80:c2:00:00:00 and ether src 02:00:00:00:01:00 \
	    2> /dev/null | sed -E 's/(bridge-id [0-9a-f.:]*)\.[0-9a-f]{4}/\1.<port>/'
}
heard

# The way in use is cut, and comes back.
one ifconfig w0 down
sleep 25
tree b1
tree b2
ask h1 10.2.0.1
one ifconfig w0 up
sleep 25
tree b1
tree b2
ask h1 10.2.0.1

# Another root, by priority; another way to it, by cost, then by the other end's port priority.
two ifconfig bridge0 priority 4097
sleep 30
tree b1
tree b2
one ifconfig bridge0 ifpathcost w0 5000
sleep 30
tree b1
one ifconfig bridge0 ifpathcost w0 0
two ifconfig bridge0 ifpriority w1 16
sleep 30
tree b1
tree b2
# What was said of the old root goes round until it is too old.
two ifconfig bridge0 ifpriority w1 128 priority 32768
sleep 70
tree b1

# Links as they are said to be.
two ifconfig bridge0 -autoedge h -edge h
two ifconfig bridge0 -autoptp h -ptp h
tree b2
two ifconfig bridge0 edge h ptp h
two ifconfig bridge0 autoedge h autoptp h
sleep 5
tree b2
two ifconfig bridge0 -stp h
tree b2
ask h1 10.2.0.1
two ifconfig bridge0 -edge h stp h

# The old protocol: of one, to which the other changes; then of both.
one ifconfig bridge0 proto stp hellotime 1 fwddelay 4 maxage 6 holdcnt 3
sleep 40
tree b1
tree b2
heard
ask h1 10.2.0.1
two ifconfig bridge0 proto stp
sleep 45
tree b2
ask h1 10.2.0.1
one ifconfig bridge0 proto rstp
two ifconfig bridge0 proto rstp
sleep 40
tree b1
tree b2

# The root goes, and ports leave the tree and the bridge.
one ifconfig bridge0 down
tree b1
sleep 30
# Which of its ports then finds nobody there before it carries frames is of how the two bridges' seconds lie.
tree b2 | sed -E 's/flags=1[ce]7<(.*,STP),(EDGE,)?/flags=<\1,/'
one ifconfig bridge0 up
sleep 15
one ifconfig bridge0 -stp w1
two ifconfig bridge0 -stp w1
one ifconfig bridge0 deletem w1
sleep 30
tree b1
tree b2
one ifconfig bridge0 -stp w0
tree b1
one ifconfig bridge0 destroy
two ifconfig bridge0 destroy
for i in 0 1; do jexec b1 ifconfig w$i destroy; done
jexec h1 ifconfig h destroy
jail -r b1 b2 h1
