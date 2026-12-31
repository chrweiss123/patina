#!/bin/bash
# Starts the runner. The first start registers it (RUNNER_TOKEN, RUNNER_URL, RUNNER_NAME and
# RUNNER_LABELS are given by setup.sh for that one start only); the credentials stay in /work.
set -euo pipefail
mkdir -p /work/home /work/job/tmp
if [ ! -x /work/runner/run.sh ]; then cp -a /opt/runner /work/runner; fi
cd /work/runner
# What a job could have left for the next start of the runner: settings files it reads (.env
# and .path set the environment of every job, hooks included) and the downloaded actions.
rm -rf -- /work/runner/.env /work/runner/.path /work/_work/_actions 2>/dev/null || true
if [ ! -f .runner ]; then
  : "${RUNNER_TOKEN:?no runner token and not registered}"
  ./config.sh --unattended --url "$RUNNER_URL" --token "$RUNNER_TOKEN" --name "$RUNNER_NAME" \
    --labels "$RUNNER_LABELS" --work /work/_work --replace
fi
unset RUNNER_TOKEN
exec ./run.sh
