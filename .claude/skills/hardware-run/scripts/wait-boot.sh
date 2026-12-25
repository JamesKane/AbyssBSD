#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Waits until a machine answers over ssh as the system wanted.
#
#   wait-boot.sh [--timeout SECONDS] [--after BOOTTIME] abyss|freebsd -- ssh [OPTIONS] USER@HOST
#
# What follows `--` is run with the remote command added, so a helper script that
# passes its arguments to ssh does too. `uname -v` tells the systems apart: both
# print FreeBSD for `uname -s`. --after takes the seconds of kern.boottime read
# before the restart, and refuses a system that has not restarted since.
# Exit: 0 it is up, 1 the time ran out (with what was last seen), 2 usage.

usage() {
	echo "usage: wait-boot.sh [--timeout S] [--after BOOTTIME] abyss|freebsd -- ssh [OPTIONS] USER@HOST" >&2
	exit 2
}

number() {
	case $1 in '' | *[!0-9]*) usage ;; esac
}

timeout=300
after=
while [ $# -gt 0 ]; do
	case $1 in
	--timeout) number "${2:-}"; timeout=$2; shift 2 ;;
	--after) number "${2:-}"; after=$2; shift 2 ;;
	*) break ;;
	esac
done
want=${1:-}
case $want in abyss | freebsd) ;; *) usage ;; esac
[ "${2:-}" = "--" ] || usage
shift 2
[ $# -gt 0 ] || usage

start=$(date +%s)
last="nothing yet"
while :; do
	# A connection that hangs must not outlast the wait.
	out=$(timeout 20 "$@" 'uname -v; sysctl -n kern.boottime' </dev/null 2>&1)
	version=$(printf '%s\n' "$out" | grep -a -E '^(FreeBSD|AbyssBSD)' | head -1)
	boot=$(printf '%s\n' "$out" | sed -n 's/.*{ sec = \([0-9]*\),.*/\1/p' | head -1)
	if [ -n "$version" ]; then
		case $version in *AbyssBSD*) is=abyss ;; *) is=freebsd ;; esac
		last="$is: $version (boot time ${boot:-unknown})"
		# The clock may be stepped after a boot, which moves the boot time a little.
		if [ "$is" = "$want" ]; then
			if [ -z "$after" ] || { [ -n "$boot" ] && [ "$boot" -gt $((after + 20)) ]; }; then
				echo "up after $(($(date +%s) - start)) s: $last"
				exit 0
			fi
			last="$last, not restarted since $after"
		fi
	elif [ -n "$out" ]; then
		last=$(printf '%s\n' "$out" | tail -1)
	else
		last="no answer"
	fi
	if [ $(($(date +%s) - start)) -ge "$timeout" ]; then
		echo "not $want after $timeout s; last seen: $last" >&2
		exit 1
	fi
	sleep 5
done
