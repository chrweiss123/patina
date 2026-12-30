#!/bin/bash
# The checkout and the job folder of the job go with it.
set -u
shopt -s dotglob nullglob
if [ -n "${GITHUB_WORKSPACE:-}" ] && [ -d "$GITHUB_WORKSPACE" ]; then
  rm -rf -- "${GITHUB_WORKSPACE:?}"/*
fi
rm -rf -- /work/job /work/home 2>/dev/null
exit 0
