#!/bin/bash
# Every job starts from nothing: an empty job folder (TMPDIR, RUSTUP_HOME, CARGO_HOME and the
# tool cache are in it) and an empty home. No toolchain, crate, tool or file of an earlier job.
# A job may leave folders it cannot read or write behind (mode 000, mode 500): they are made
# removable first, and a job folder that is still not empty stops the job here (exit 1) instead
# of running on what an earlier job left. GHCI_WORK is for the test of this script (ci/).
set -u
shopt -s dotglob nullglob
work=${GHCI_WORK:-/work}
tmp=${GHCI_TMP:-/tmp}
for dir in "$work/job" "$work/home"; do
  [ -e "$dir" ] || [ -L "$dir" ] || continue
  chmod -R u+rwX -- "$dir" 2>/dev/null
  rm -rf -- "$dir" 2>/dev/null
  if [ -e "$dir" ] || [ -L "$dir" ]; then
    echo "job-started: $dir could not be emptied; the job does not start on it" >&2
    exit 1
  fi
done
chmod -R u+rwX -- "$tmp" 2>/dev/null
rm -rf -- "${tmp:?}"/* 2>/dev/null
mkdir -p -m 700 "$work/job" "$work/job/tmp" "$work/job/tool" "$work/home" || exit 1
exit 0
