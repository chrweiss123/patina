#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Bricht ab, wenn das Binary eine neuere glibc-Version verlangt als erlaubt.
#
# Aufruf: packaging/check-glibc.sh <Binary> <höchste erlaubte Version, z. B. 2.34>
set -eu

bin=${1:?Aufruf: check-glibc.sh <Binary> <Version>}
max=${2:?}
highest=$(objdump -T "$bin" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -n 1)
echo "Höchste benötigte glibc-Version: $highest (erlaubt: $max)"
newest=$(printf '%s\n%s\n' "$highest" "$max" | sort -V | tail -n 1)
if [ "$newest" != "$max" ]; then
    echo "Fehler: Das Binary braucht glibc $highest, erlaubt ist höchstens $max." >&2
    exit 1
fi
