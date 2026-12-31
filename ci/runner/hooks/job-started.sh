#!/bin/bash
# Every job starts from nothing: an empty job folder (TMPDIR, RUSTUP_HOME, CARGO_HOME and the
# tool cache are in it) and an empty home. No toolchain, crate, tool or file of an earlier job.
set -u
shopt -s dotglob nullglob
rm -rf -- /work/job /work/home /tmp/* 2>/dev/null
mkdir -p -m 700 /work/job /work/job/tmp /work/job/tool /work/home
exit 0
