#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
D=${VM_DIR:-$(cd "$(dirname "$0")" && pwd)}
exec ssh -i "$D/id_ed25519" -p 2224 -o StrictHostKeyChecking=no -o UserKnownHostsFile="$D/known_hosts-amd64" -o ConnectTimeout=10 jkane@127.0.0.1 "$@"
