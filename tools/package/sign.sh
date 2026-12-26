#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Signs the catalogue of a repository that pkg-repo(8) made (docs/designs/pkgbase.md §3.4), as FreeBSD signs its own:
# the RSA signature of the catalogue's SHA-256, written as text, and the public key go into the archive with it.
# It needs openssl, tar and zstd and no pkg, so the key can stay on a machine of its own.
#
#   sign.sh [-f] DIR KEY    KEY: the private key; its password is asked for once if it has one
#                           -f: sign although the AbyssBSD-repository in DIR names another key (the last catalogue
#                               before a change of keys)
set -eu
force=
[ "${1:-}" != -f ] || { force=1; shift; }
[ $# = 2 ] || { echo "usage: sign.sh [-f] DIR KEY" >&2; exit 2; }
dir=$(cd "$1" && pwd)
key=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
work=$(mktemp -d "$dir/.sign.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
cd "$work"

PASSWORD=
if grep -q ENCRYPTED "$key"; then
	printf 'Password of %s: ' "${key##*/}" >&2
	trap 'stty echo; exit 1' HUP INT TERM
	stty -echo
	IFS= read -r PASSWORD
	stty echo
	trap 'exit 1' HUP INT TERM
	echo >&2
fi
export PASSWORD
openssl rsa -in "$key" -passin env:PASSWORD -pubout -out pub 2> /dev/null ||
	{ echo "sign: cannot read the key" >&2; exit 1; }

sum=$(sha256sum pub | cut -d' ' -f1)
for p in "$dir"/AbyssBSD-repository-*.pkg; do
	[ -f "$p" ] && [ -z "$force" ] || continue
	tar -xOf "$p" /usr/share/keys/abyssbsd/trusted/packages 2> /dev/null | grep -q "\"$sum\"" ||
		{ echo "sign: ${p##*/} names another key" >&2; exit 1; }
done

# The archive says nothing of who made it.
case $(tar --version) in
*GNU*) owner="--owner=root:0 --group=root:0" ;;
*) owner="--uid 0 --gid 0 --uname root --gname wheel" ;;
esac
for f in data:data packagesite:packagesite.yaml; do
	archive=${f%%:*}.pkg
	name=${f#*:}
	tar -xf "$dir/$archive" "$name"
	printf %s "$(sha256sum "$name" | cut -d' ' -f1)" > sum
	openssl dgst -sha256 -sign "$key" -passin env:PASSWORD -out "$name.sig" sum
	cp pub "$name.pub"
	openssl dgst -sha256 -verify pub -signature "$name.sig" sum > /dev/null
	# shellcheck disable=SC2086
	tar --format=ustar $owner -cf - "$name.sig" "$name.pub" "$name" | zstd -q -19 -f -o "new-$archive"
	chmod 644 "new-$archive"
done
mv new-data.pkg "$dir/data.pkg"
mv new-packagesite.pkg "$dir/packagesite.pkg"
echo "signed: $dir"
