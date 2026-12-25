# SPDX-License-Identifier: BSD-2-Clause
# Sourced by the X870E's perf scripts, after they define fb, ab, log and S.
# The numbers of the machine's EFI boot entries change (0004 has been the
# bench entry and the USB stick) and the firmware names some itself, so an
# entry is known by what it starts, as in `cargo xtask deploy`: the GPT UUID
# of its partition on the media NVMe, and the loader's file.
#
#	abyss	anything on `abyssefi`
#	stock	anything on `fbsdefi` but the bench loader
#	bench	\EFI\ABYSS\LOADER.EFI on `fbsdefi`, which bench_setup makes
MEDIA=nda1	# the callers have checked its serial number
BENCH_FILE='\efi\abyss\loader.efi'
# The boot order to put back, kept until it is: a run that was cut off
# leaves it for the next one with the same WORKDIR.
ORDER_FILE=$S/bootorder

# Reads the partitions and the boot entries through $1 (fb or ab) into BOOTVARS.
read_boot() {
	local i
	for i in 1 2 3; do
		BOOTVARS=$($1 "gpart list $MEDIA && efibootmgr -v") && [ -n "$BOOTVARS" ] && return 0
		sleep 5
	done
	BOOTVARS=
	return 1
}

# The numbers in BOOTVARS of the entries of kind $1, one a line.
entries_of() {
	printf '%s\n' "$BOOTVARS" | awk -v kind="$1" -v bench="$(printf %s "$BENCH_FILE" | sed 's/\\/\//g')" '
	$2 == "Name:" { uuid = "" }
	$1 == "rawuuid:" { uuid = tolower($2) }
	$1 == "label:" { esp[$2] = uuid }
	{
		line = $0
		sub(/^[+ ]*/, "", line)
		if (line ~ /^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][* ] /) num = substr(line, 5, 4)
		if (num == "" || num in done) next
		want = esp[kind == "abyss" ? "abyssefi" : "fbsdefi"]
		line = tolower(line)
		if (want == "" || !index(line, "gpt," want ",")) next
		done[num] = 1
		file = ""
		if ((at = index(line, "file(")) > 0) {
			file = substr(line, at + 5)
			sub(/\).*/, "", file)
			gsub(/\\/, "/", file)
		}
		if (kind == "abyss" || (kind == "bench") == (file == bench)) print num
	}'
}

# Sets ENTRY to the one entry of kind $2, asked through $1 (fb or ab).
# Fails, with the reason logged, when there is not exactly one.
find_entry() {
	ENTRY=
	read_boot "$1" || { log "cannot read the machine's boot entries"; return 1; }
	ENTRY=$(entries_of "$2")
	case $ENTRY in
	????) return 0 ;;
	"") log "the machine has no boot entry for $2" ;;
	*) log "the machine has several boot entries for $2:" $ENTRY ;;
	esac
	ENTRY=
	return 1
}

# BOOTVARS' boot order, as 0002,0001; nothing if it has none.
boot_order() { printf '%s\n' "$BOOTVARS" | sed -n 's/^BootOrder *: *//p' | tr -d ' \r'; }

# The numbers in $1 and then $2 (comma-separated) without repeats, without
# those in $3 (space-separated), and only entries the machine has.
merge_order() {
	local n out=
	for n in $(echo "$1,$2" | tr ',' ' '); do
		case " $3 " in *" $n "*) continue ;; esac
		case ",$out," in *",$n,"*) continue ;; esac
		printf '%s\n' "$BOOTVARS" | grep -q "^[+ ]*Boot$n[* ] " || continue
		out=$out${out:+,}$n
	done
	echo "$out"
}

# From stock: makes the bench entry if it is not there, sets the order for a
# bench boot, and leaves the entry's number in ENTRY. After a suite AbyssBSD
# resets, so its own entry comes first. The firmware drops an entry that is
# not in BootOrder, so the bench entry and all the others stay in it.
bench_setup() {
	local abyss order
	find_entry fb abyss || return 1
	abyss=$ENTRY
	if [ ! -s "$ORDER_FILE" ]; then
		order=$(merge_order "$(boot_order)" "" "$(entries_of bench | tr '\n' ' ')")
		[ -n "$order" ] || { log "the machine has no boot order"; return 1; }
		echo "$order" > "$ORDER_FILE" || return 1
	fi
	if [ -z "$(entries_of bench)" ]; then
		fb "mount -t msdosfs /dev/gpt/fbsdefi /mnt && efibootmgr -c -a -L 'AbyssBSD bench' -l /mnt/EFI/ABYSS/LOADER.EFI >/dev/null; r=\$?; umount /mnt; exit \$r" ||
			{ log "could not make the bench boot entry"; return 1; }
	fi
	find_entry fb bench || return 1
	fb "efibootmgr -o $(merge_order "$abyss,$ENTRY" "$(boot_order)" "") >/dev/null"
}

# Through $1 (fb or ab): deletes the bench entry and puts the boot order
# back. Entries that have come since (a stick) go last.
restore_order() {
	local bench n order
	[ -s "$ORDER_FILE" ] || return 0
	read_boot "$1" || { order_warning; return 1; }
	bench=$(entries_of bench | tr '\n' ' ')
	order=$(merge_order "$(cat "$ORDER_FILE")" "$(boot_order)" "$bench")
	[ -n "$order" ] || { order_warning; return 1; }
	for n in $bench; do $1 "efibootmgr -B -b $n >/dev/null 2>&1"; done
	$1 "efibootmgr -o $order >/dev/null" && read_boot "$1" && [ "$(boot_order)" = "$order" ] ||
		{ order_warning; return 1; }
	rm -f "$ORDER_FILE"
	log "boot order put back: $order"
}
order_warning() {
	[ ! -s "$ORDER_FILE" ] ||
		log "WARNING: the boot order was not put back: efibootmgr -o $(cat "$ORDER_FILE"), or run this again with the same WORKDIR"
}
