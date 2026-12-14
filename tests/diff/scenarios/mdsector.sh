# Memory disks whose sector is no power of two (3 KiB, which only a vnode
# disk takes) and as large as a sector may be (1 MiB, maxphys): each is
# written and read back in one request larger than a disk transfer, so that
# the pieces it is split into must be whole sectors; read in requests past
# maxphys; then trimmed whole, after which it reads as zeros.

sector() {
	u=$1 ss=$2 n=$3
	all=$((ss * n))
	yes 0123456789abcde | head -c $all > in.$u
	show diskinfo md$u
	show sh -c "dd if=in.$u of=/dev/md$u bs=$all 2> /dev/null && echo written"
	show sh -c "dd if=/dev/md$u bs=$all 2> /dev/null | cmp - in.$u && echo read back"
	# Past maxphys, which a 3 KiB sector does not divide.
	show sh -c "dd if=/dev/md$u of=/dev/null bs=2m 2>&1 | head -1"
	show sh -c "trim -f /dev/md$u > /dev/null && echo trimmed"
	show sh -c "dd if=/dev/md$u bs=$all 2> /dev/null | tr -d '\\000' | wc -c"
	show mdconfig -d -u $u
}

show mdconfig -a -t malloc -s 600k -S 3072 -u 10
truncate -s 600k md10.file
show mdconfig -a -t vnode -f md10.file -S 3072 -u 10
sector 10 3072 200
show mdconfig -a -t malloc -s 3m -S 1048576 -u 11
sector 11 1048576 3
