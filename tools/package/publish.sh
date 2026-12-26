#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Puts a signed repository (cargo xtask package --key) on GitHub, as the files of one release
# (docs/designs/pkgbase.md §3.4). It changes what every installed system gets.
#
#   publish.sh [-n] [-d] DIR TAG    -n: only say what would be done
#                                   -d: then delete packages the catalogue no longer has
#
# The packages go first and the catalogue last, so that a system never reads of a package that is not there. A name
# that is taken by other contents is refused: a package that changed needs a new version.
set -eu
repo=${ABYSS_PACKAGES_REPO:-JamesKane/AbyssBSD}
dry= delete=
while getopts nd o; do
	case $o in n) dry=1 ;; d) delete=1 ;; *) exit 2 ;; esac
done
shift $((OPTIND - 1))
[ $# = 2 ] || { echo "usage: publish.sh [-n] [-d] DIR TAG" >&2; exit 2; }
dir=$1 tag=$2
catalogue="data.pkg packagesite.pkg meta meta.conf"
is_catalogue() { case " $catalogue " in *" $1 "*) ;; *) return 1 ;; esac; }
run() { if [ -n "$dry" ]; then echo "would: $*"; else "$@"; fi; }

for f in $catalogue; do
	[ -f "$dir/$f" ] || { echo "publish: $dir has no $f" >&2; exit 1; }
done
tar -tf "$dir/data.pkg" | grep -q '\.sig$' || { echo "publish: the catalogue in $dir is not signed" >&2; exit 1; }
for f in "$dir"/*; do
	case ${f##*/} in
	*[!A-Za-z0-9._-]*) echo "publish: GitHub would rename ${f##*/}" >&2; exit 1 ;;
	esac
done

if there=$(gh release view "$tag" -R "$repo" --json assets -q '.assets[] | .name + " " + .digest'); then
	:
else
	there=
	run gh release create "$tag" -R "$repo" --latest=false --title "Packages: $tag" \
		--notes "A pkg(8) repository. Its files change with each update."
fi
new=
for f in "$dir"/*.pkg; do
	n=${f##*/}
	is_catalogue "$n" && continue
	sum=$(sha256sum "$f" | cut -d' ' -f1)
	old=$(printf '%s\n' "$there" | awk -v n="$n" '$1 == n { print $2 }')
	case $old in
	'') new="$new $n" ;;
	"sha256:$sum") ;;
	*) echo "publish: $n is there with other contents: it needs a new version" >&2; exit 1 ;;
	esac
done
for n in $new; do
	run gh release upload "$tag" -R "$repo" "$dir/$n"
done
for n in $catalogue; do
	run gh release upload "$tag" -R "$repo" --clobber "$dir/$n"
done
[ -n "$delete" ] || exit 0
printf '%s\n' "$there" | while read -r n _; do
	if [ -n "$n" ] && ! is_catalogue "$n" && [ ! -f "$dir/$n" ]; then
		run gh release delete-asset "$tag" "$n" -R "$repo" --yes
	fi
done
