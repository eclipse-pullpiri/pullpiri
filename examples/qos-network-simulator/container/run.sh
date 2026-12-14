#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
# Usage: run.sh {up|down|restart|logs|status|shell|lab-setup|lab-cleanup}
# The control container needs root podman (host netns/tc/podman socket).
set -euo pipefail
NAME=pullpiri-qos-sim
IMAGE=${IMAGE:-localhost/pullpiri-qos-sim:v1}
LISTEN_URL=${LISTEN_URL:-http://localhost:11832}
SETTINGS=${SETTINGS:-/etc/pullpiri/settings.yaml}
SOCKET=${PODMAN_SOCKET:-/run/podman/podman.sock}
P=podman; [[ $EUID -eq 0 ]] || P="sudo podman"

node_name() {
  if [[ -n "${PULLPIRI_WORKLOAD_NODE:-}" ]]; then echo "$PULLPIRI_WORKLOAD_NODE"; return; fi
  awk '/^[[:space:]]*name:/ {print $2; exit}' "$SETTINGS"
}

up() {
  local node; node=$(node_name)
  [[ -n "$node" ]] || { echo "Set PULLPIRI_WORKLOAD_NODE (settings.yaml host.name)" >&2; exit 1; }
  $P rm -f "$NAME" >/dev/null 2>&1 || true
  $P run -d --name "$NAME" --restart=on-failure:3 \
    --privileged --network=host --pid=host \
    --security-opt label=disable --security-opt apparmor=unconfined \
    -e PULLPIRI_QOS_SIM_CONTAINER="$NAME" \
    -e PULLPIRI_WORKLOAD_NODE="$node" \
    -e LISTEN_URL="$LISTEN_URL" \
    -e PPQ_AUTO_SETUP="${PPQ_AUTO_SETUP:-1}" \
    -e PULLPIRI_WORKER_IMAGE="${PULLPIRI_WORKER_IMAGE:-localhost/pullpiri-qos-worker:v1}" \
    -e PULLPIRI_VEHICLE_IMAGE="${PULLPIRI_VEHICLE_IMAGE:-localhost/pullpiri-qos-vehicle-dds:v1}" \
    -v "$SOCKET":/run/podman/podman.sock \
    -v /run/netns:/run/netns:rshared \
    -v /run/pullpiri-qos:/run/pullpiri-qos \
    -v "$SETTINGS":/etc/pullpiri/settings.yaml:ro \
    -v /var/log/journal:/var/log/journal:ro \
    -v /run/log/journal:/run/log/journal:ro \
    -v /etc/machine-id:/etc/machine-id:ro \
    "$IMAGE"
  echo "Started $NAME. Open $LISTEN_URL"
}

case "${1:-}" in
  up)          $P pull --quiet "$IMAGE" >/dev/null 2>&1 || true; mkdir -p /run/pullpiri-qos/network 2>/dev/null || sudo mkdir -p /run/pullpiri-qos/network; up ;;
  down)        $P rm -f "$NAME" ;;
  restart)     "$0" down; "$0" up ;;
  logs)        $P logs -f "$NAME" ;;
  status)      $P ps -a --filter name="$NAME"; (curl -fsS "$LISTEN_URL/api/state" >/dev/null && echo "web: OK") || echo "web: not reachable" ;;
  shell)       $P exec -it "$NAME" bash ;;
  lab-setup)   $P run --rm --privileged --network=host --pid=host -v /run/netns:/run/netns:rshared --entrypoint python3 "$IMAGE" /opt/qos-sim/network_lab.py setup ;;
  lab-cleanup) $P run --rm --privileged --network=host --pid=host -v /run/netns:/run/netns:rshared --entrypoint python3 "$IMAGE" /opt/qos-sim/network_lab.py cleanup ;;
  *) echo "Usage: $0 {up|down|restart|logs|status|shell|lab-setup|lab-cleanup}" >&2; exit 2 ;;
esac
