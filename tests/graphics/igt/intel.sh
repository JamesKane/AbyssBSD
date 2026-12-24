#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Runs igt-gpu-tools' programs for the requests of an Intel GPU, printing one
# "program/subtest RESULT seconds" line for each. Usage: intel.sh [program...]
#
# igt writes to files of a debugfs, which it looks for by the device's number.
# FreeBSD's lindebugfs has them by the card's. So plain files in a tmpfs at
# /debug have to do, and what needs the real ones fails or is skipped.

LIMIT=${LIMIT:-20}
ALL="gem_basic gem_bad_reloc gem_busy gem_caching gem_close gem_close_race gem_create
gem_ctx_bad_destroy gem_ctx_create gem_ctx_engines gem_ctx_exec gem_ctx_param
gem_ctx_persistence gem_ctx_shared gem_evict_alignment gem_exec_alignment gem_exec_async
gem_exec_await gem_exec_basic gem_exec_create gem_exec_fence gem_exec_lut_handle
gem_exec_params gem_exec_store gem_exec_schedule gem_linear_blits gem_lut_handle gem_madvise
gem_mmap_offset gem_ppgtt gem_pread gem_pwrite gem_readwrite gem_reg_read gem_render_copy
gem_request_retire gem_softpin gem_spin_batch gem_tiled_blits gem_unref_active_buffers
gem_vm_create gem_wait gem_watchdog gem_workarounds i915_getparams_basic i915_query
i915_hangman gem_exec_parallel gem_sync gem_ringfill gem_exec_flush gem_exec_reloc
gem_exec_nop gem_reset_stats gem_exec_whisper"

mkdir -p /debug
if ! mount | grep -q ' /debug '; then
	mount -t tmpfs tmpfs /debug
	# As minor() has them; and as it takes numbers from 64 on for render nodes,
	# whose card it looks for among the lower ones, 0.
	for c in 0 $(stat -L -f %r /dev/dri/card* /dev/dri/renderD*); do
		d=/debug/dri/$((c & 0xffff00ff))
		mkdir -p "$d"
		echo "i915 dev=0000:00:02.0 unique=0000:00:02.0" > "$d/name"
		for f in i915_gem_drop_caches i915_wedged; do
			echo 0 > "$d/$f"
		done
		mkdir -p "$d/i915_params"
		for f in reset enable_hangcheck; do
			echo 1 > "$d/i915_params/$f"
		done
	done
fi
cc -shared -fPIC -o "${LOGS:-/var/tmp}/reopen.so" "$(dirname "$0")/reopen.c" || exit 1
PRELOAD=$(realpath "${LOGS:-/var/tmp}/reopen.so")
cd "${IGT:-/usr/local/libexec/igt-gpu-tools}" || exit 1
for t in ${*:-$ALL}; do
	subs=$("./$t" --list-subtests 2> /dev/null)
	# Of the programs with hundreds, what they call basic.
	[ "$(echo "$subs" | wc -l)" -le 60 ] || subs=$(echo "$subs" | grep basic)
	for sub in ${subs:--}; do
		log=${LOGS:-/var/tmp}/igt.log
		start=$(date +%s)
		if [ "$sub" = - ]; then set -- "./$t"; else set -- "./$t" --run-subtest "$sub"; fi
		timeout -k 5 "$LIMIT" env LD_PRELOAD="$PRELOAD" "$@" > "$log" 2>&1
		case $? in
		0) r=SUCCESS ;;
		77) r=SKIP ;;
		124 | 137) r=TIMEOUT ;;
		*) r=FAIL ;;
		esac
		echo "$t/$sub $r $(($(date +%s) - start))"
		[ $r != FAIL ] || grep -E 'CRITICAL|Failed assert|Test assert' "$log" | head -3 | sed 's/^/    /'
	done
done
