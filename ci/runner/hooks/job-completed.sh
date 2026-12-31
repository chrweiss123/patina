#!/bin/bash
# The checkout and the job folder of the job go with it (see job-started.sh: the next job
# checks again, this only keeps the job's files from lying around). The downloaded actions go
# too: a job must not leave a changed action for the next one.
set -u
shopt -s dotglob nullglob
work=${GHCI_WORK:-/work}
if [ -n "${GITHUB_WORKSPACE:-}" ] && [ -d "$GITHUB_WORKSPACE" ]; then
  chmod -R u+rwX -- "$GITHUB_WORKSPACE" 2>/dev/null || true
  rm -rf -- "${GITHUB_WORKSPACE:?}"/* || true
fi
for dir in "$work/job" "$work/home" "$work/_work/_actions"; do
  chmod -R u+rwX -- "$dir" 2>/dev/null || true
  rm -rf -- "$dir" 2>/dev/null || true
done
exit 0
