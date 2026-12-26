#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# pkg-repo(8)'s signing command with an RSA key in a file: the catalogue's SHA-256 comes in as text, the signature and
# the public key go out. A key on another machine, or on a token, needs a command of the same form.
# usage: pkg repo DIR signing_command: sh sign.sh KEY
set -e
read -r sum
[ -n "$sum" ]
echo SIGNATURE
printf %s "$sum" | openssl dgst -sha256 -sign "$1" -binary
echo
echo CERT
openssl rsa -in "$1" -pubout 2> /dev/null
echo END
