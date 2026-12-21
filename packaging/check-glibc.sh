#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Aborts if the binary requires a newer glibc version than allowed.
#
# Usage: packaging/check-glibc.sh <binary> <highest allowed version, e.g. 2.34>
set -eu

bin=${1:?Usage: check-glibc.sh <binary> <version>}
max=${2:?}
highest=$(objdump -T "$bin" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -n 1)
echo "Highest required glibc version: $highest (allowed: $max)"
newest=$(printf '%s\n%s\n' "$highest" "$max" | sort -V | tail -n 1)
if [ "$newest" != "$max" ]; then
    echo "Error: the binary needs glibc $highest, at most $max is allowed." >&2
    exit 1
fi
