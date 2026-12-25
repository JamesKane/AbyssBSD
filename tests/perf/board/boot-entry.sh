# SPDX-License-Identifier: BSD-2-Clause
# Sourced by the Orange Pi's perf scripts. The board is shared, and the
# numbers of its EFI boot entries change hands: 0007 was AbyssBSD's and then
# another project's. So the entry is found by its name before each boot.
ABYSS_ENTRY_NAME="AbyssBSD (Samsung)"

# The number of the entry named $1 in `efibootmgr -v`'s output (stdin); a
# line for each, if there are several. The name ends the line, or a device
# path follows it.
entry_number() {
	awk -v name="$1" '{
		sub(/^[+ ]*/, "")
		if ($0 !~ /^Boot[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][* ] /) next
		num = substr($0, 5, 4)
		rest = substr($0, 11)
		if (index(rest, name) != 1) next
		after = substr(rest, length(name) + 1)
		if (after ~ /^[ \t\r]*$/ || after ~ /^[ \t]+[A-Za-z]+\(/) print num
	}'
}

# Sets ENTRY to AbyssBSD's entry, asked of the running system through $1 (fb
# or ab). Fails, with the reason on stderr, unless there is exactly one.
abyss_entry() {
	local out i
	ENTRY=
	for i in 1 2 3; do
		out=$($1 'efibootmgr -v') && [ -n "$out" ] && break
		out=
		sleep 5
	done
	[ -n "$out" ] || { echo "$0: cannot read the board's boot entries" >&2; return 1; }
	ENTRY=$(printf '%s\n' "$out" | entry_number "$ABYSS_ENTRY_NAME")
	case $ENTRY in
	????) return 0 ;;
	"") echo "$0: the board has no boot entry named \"$ABYSS_ENTRY_NAME\"" >&2 ;;
	*) echo "$0: several boot entries are named \"$ABYSS_ENTRY_NAME\":" $ENTRY >&2 ;;
	esac
	ENTRY=
	return 1
}
