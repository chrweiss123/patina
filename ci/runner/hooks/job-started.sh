#!/bin/bash
# Every job starts from nothing but the downloaded crates (checked against Cargo.lock's hashes
# by cargo): no toolchain, tool, cache or file of an earlier job.
set -u
shopt -s dotglob nullglob
for p in /work/home/* /work/_tool/*; do
  case "$p" in /work/home/.cargo) ;; *) rm -rf -- "$p" ;; esac
done
for p in /work/home/.cargo/*; do
  case "$p" in /work/home/.cargo/registry) ;; *) rm -rf -- "$p" ;; esac
done
rm -rf -- /tmp/* 2>/dev/null
exit 0
