#!/bin/bash
# The checkout of the job goes with it.
set -u
shopt -s dotglob nullglob
if [ -n "${GITHUB_WORKSPACE:-}" ] && [ -d "$GITHUB_WORKSPACE" ]; then
  rm -rf -- "${GITHUB_WORKSPACE:?}"/*
fi
exit 0
