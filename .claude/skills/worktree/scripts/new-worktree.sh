#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Adds .claude/worktrees/NAME on a new branch NAME, ready for boot cases.
#
#   new-worktree.sh NAME [BASE]      BASE: local main unless given
set -eu

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
	echo "usage: new-worktree.sh NAME [BASE]" >&2
	exit 2
fi
name=$1
base=${2:-main}
case $name in '' | -* | *[!A-Za-z0-9._-]*)
	echo "new-worktree: a name is letters, digits, dots, underscores and dashes" >&2
	exit 2
	;;
esac

main=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
trees=$main/.claude/worktrees
mkdir -p "$trees"
git -C "$main" worktree add -b "$name" "$trees/$name" "$base"

# Some tools look for the FreeBSD source beside the checkout.
src=$(dirname "$main")/freebsd-src
if [ ! -e "$trees/freebsd-src" ]; then
	if [ -d "$src" ]; then
		ln -s "$src" "$trees/freebsd-src"
	else
		echo "new-worktree: no $src: test programs built from it will be missing" >&2
	fi
fi

# The desktop is a submodule (Otorongo); installer/ and tools/swift-cross build from it.
# While this checkout's configuration names a local copy of it, git needs leave to clone from a path.
git -C "$trees/$name" -c protocol.file.allow=always submodule update --init --quiet ||
	echo "new-worktree: desktop/otorongo is not checked out: run \`git -c protocol.file.allow=always submodule update --init\` there" >&2

# The memory disk is not in git. Where the file system can, the copy shares blocks.
if [ -d "$main/build/dist" ]; then
	mkdir -p "$trees/$name/build"
	cp -a --reflink=auto "$main/build/dist" "$trees/$name/build/dist"
else
	echo "new-worktree: no $main/build/dist: run \`cargo xtask fetch-base\` before a boot case" >&2
fi

echo "$trees/$name"
