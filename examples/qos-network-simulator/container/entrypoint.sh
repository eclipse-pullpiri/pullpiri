#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
# Starts SimulatorControl (background) and the Web server (foreground).
# Environment:
#   PPQ_AUTO_SETUP=1  create the lab namespaces when missing (needs shared /run/netns)
#   LISTEN_URL        Web origin, default http://localhost:11832 (no authentication!)
set -euo pipefail
cd /opt/qos-sim

: "${PULLPIRI_WORKLOAD_NODE:?Set PULLPIRI_WORKLOAD_NODE to settings.yaml host.name}"
export PULLPIRI_WORKLOAD_NODE
export LISTEN_URL="${LISTEN_URL:-http://localhost:11832}"
mkdir -p "$PULLPIRI_RECEIVER_DIR"

if ! ip netns list | grep -q '^ppq-wireless'; then
  if [[ "${PPQ_AUTO_SETUP:-0}" == "1" ]]; then
    echo "[qos-sim] lab namespaces missing: running network_lab.py setup"
    python3 network_lab.py setup
  else
    echo "[qos-sim] WARNING: lab namespaces (ppq-*) not found. Run './run.sh lab-setup' or set PPQ_AUTO_SETUP=1." >&2
  fi
fi

python3 simulator_control.py &
sim_pid=$!
node server.js &
web_pid=$!

stop() {
  kill "$web_pid" "$sim_pid" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap stop TERM INT

# Exit as soon as either process ends so the container restarts/fails visibly.
wait -n "$sim_pid" "$web_pid" || true
stop
exit 1
