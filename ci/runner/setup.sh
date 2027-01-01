#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Sets up the CI runner on the build VM (run as root from this folder; see README.md).
# The registration token (gh api -X POST repos/OWNER/REPO/actions/runners/registration-token)
# is read from the standard input and is used once. Idempotent.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=${REPO:?REPO=owner/name}
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
read -r token
# Three runners of 6 cores and 16 GiB each (ghci-runner@.service): the 18 cores of the VM.
runners=3
install -d -m 755 /srv/ghci
install -m 755 "$here/firewall.sh" /srv/ghci/firewall.sh
for u in ghci-firewall.service ghci-runner@.service ghci-restart.service ghci-restart.timer; do
  install -m 644 "$here/$u" "/etc/systemd/system/$u"
done
docker network inspect ghci-net >/dev/null 2>&1 || docker network create --driver bridge \
  --subnet 172.30.77.0/24 -o com.docker.network.bridge.name=br-ghci \
  -o com.docker.network.bridge.enable_icc=false ghci-net >/dev/null
docker build -q -t patina-gh-runner:1 "$here" >/dev/null
systemctl daemon-reload
systemctl enable --now ghci-firewall.service
for n in $(seq "$runners"); do
  install -d -m 755 "/srv/ghci/work$n"
  if [ ! -f "/srv/ghci/work$n.img" ]; then
    truncate -s 30G "/srv/ghci/work$n.img"
    mkfs.ext4 -q -F -L "ghci-work$n" "/srv/ghci/work$n.img"
  fi
  sed "s/@N@/$n/g" "$here/srv-ghci-work.mount.in" > "/etc/systemd/system/srv-ghci-work$n.mount"
  systemctl daemon-reload
  systemctl enable --now "srv-ghci-work$n.mount"
  chown 2001:2001 "/srv/ghci/work$n" && chmod 700 "/srv/ghci/work$n"
  umask 077
  { echo "RUNNER_URL=https://github.com/$repo"; echo "RUNNER_NAME=thw-mp-ghci-$n"
    echo "RUNNER_LABELS=patina-ci"
    if [ ! -f "/srv/ghci/work$n/runner/.runner" ]; then echo "RUNNER_TOKEN=$token"; fi
  } > "/srv/ghci/runner$n.env"
  umask 022
  systemctl enable --now "ghci-runner@$n.service"
done
for n in $(seq "$runners"); do
  for _ in $(seq 90); do [ -f "/srv/ghci/work$n/runner/.runner" ] && break; sleep 2; done
  [ -f "/srv/ghci/work$n/runner/.runner" ] || { echo "runner $n did not register" >&2; docker logs "ghci-runner-$n" 2>&1 | tail -20; exit 1; }
  # The token is spent: it does not stay on the disk.
  sed -i '/^RUNNER_TOKEN=/d' "/srv/ghci/runner$n.env"
done
# A runner beyond the count (the VM had four of 11 GiB): stopped and off; it is removed on
# GitHub by hand (README.md), its work file system stays until it is deleted by hand.
for unit in /etc/systemd/system/srv-ghci-work*.mount; do
  n=${unit##*srv-ghci-work}; n=${n%.mount}
  [ "$n" -gt "$runners" ] 2>/dev/null || continue
  systemctl disable --now "ghci-runner@$n.service" "srv-ghci-work$n.mount" 2>/dev/null || true
  rm -f -- "$unit" "/srv/ghci/runner$n.env"
done
systemctl daemon-reload
systemctl enable --now ghci-restart.timer
echo "ci-runner: set up"
