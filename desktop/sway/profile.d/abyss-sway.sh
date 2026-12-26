# SPDX-License-Identifier: BSD-2-Clause
# A login on the first console becomes a Sway session (docs/designs/sway.md §4). /etc/profile reads this file.
abyss_sway_login()
{
	[ "$(tty)" = /dev/ttyv0 ] || return 0
	[ -z "$WAYLAND_DISPLAY$DISPLAY" ] || return 0
	[ "$(id -u)" -ne 0 ] || return 0
	id -Gn | grep -qw video || return 0
	case $(sysrc -n sway_login_enable 2>/dev/null) in
	[Yy][Ee][Ss]) ;;
	*) return 0 ;;
	esac
	# What the replaced shell would have read next.
	[ -f "$HOME/.profile" ] && . "$HOME/.profile"
	_start=$(date +%s)
	/usr/local/bin/abyss-sway && exit 0
	[ $(($(date +%s) - _start)) -lt 10 ] || exit 1
	echo "Sway did not start. The end of its log, ~/.local/state/abyss-sway.log:"
	tail -n 15 "${XDG_STATE_HOME:-$HOME/.local/state}/abyss-sway.log" 2>/dev/null
}
abyss_sway_login
unset -f abyss_sway_login
