#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Egress rules of the runner's Docker network (br-ghci), idempotent. The container reaches the
# internet on ports 80 and 443 only, and DNS at Quad9; no private address, no host service.
set -euo pipefail
br=br-ghci
ipt() { iptables -w "$@"; }
ipt -N GHCI-EGRESS 2>/dev/null || ipt -F GHCI-EGRESS
for dns in 9.9.9.9 149.112.112.112; do
  ipt -A GHCI-EGRESS -p udp -d "$dns" --dport 53 -j ACCEPT
  ipt -A GHCI-EGRESS -p tcp -d "$dns" --dport 53 -j ACCEPT
done
for net in 0.0.0.0/8 10.0.0.0/8 100.64.0.0/10 127.0.0.0/8 169.254.0.0/16 172.16.0.0/12 \
           192.0.0.0/24 192.168.0.0/16 198.18.0.0/15 224.0.0.0/3; do
  ipt -A GHCI-EGRESS -d "$net" -j REJECT
done
ipt -A GHCI-EGRESS -p tcp -m multiport --dports 80,443 -j ACCEPT
ipt -A GHCI-EGRESS -j REJECT
# From the container: the egress rules first (DOCKER-USER runs before Docker's own rules)...
ipt -C DOCKER-USER -i "$br" -j GHCI-EGRESS 2>/dev/null || ipt -I DOCKER-USER 1 -i "$br" -j GHCI-EGRESS
# ...and nothing to the host itself (ssh, the panel, databases).
ipt -C INPUT -i "$br" -j DROP 2>/dev/null || ipt -I INPUT 1 -i "$br" -j DROP
if command -v ip6tables >/dev/null; then
  ip6tables -w -C INPUT -i "$br" -j DROP 2>/dev/null || ip6tables -w -I INPUT 1 -i "$br" -j DROP
  ip6tables -w -C FORWARD -i "$br" -j DROP 2>/dev/null || ip6tables -w -I FORWARD 1 -i "$br" -j DROP
fi
