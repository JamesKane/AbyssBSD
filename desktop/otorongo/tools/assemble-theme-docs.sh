#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Regenerate Themes/Aqua/PARTS.md and Themes/Aqua/METRICS.md from the
# per-group files in refcheck/ (parts-*.md, metrics-*.md).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
exec python3 -I "$ROOT/tools/assemble-theme-docs.py" "$ROOT"
