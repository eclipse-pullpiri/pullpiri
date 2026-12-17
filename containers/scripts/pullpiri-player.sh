#!/bin/bash
# SPDX-FileCopyrightText: Copyright 2024 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0

if [ -n "${1:-}" ]; then
	MASTER_IP="$1"
else
	MASTER_IP="$(hostname -I | awk '{print $1}')"
fi

INSTALL_MODE="${INSTALL_MODE:-prod}"

# If PULLPIRI_IMAGE is set, it takes precedence over mode-based defaults.
if [[ -n "${PULLPIRI_IMAGE:-}" ]]; then
  CONTAINER_IMAGE="${PULLPIRI_IMAGE}"
elif [[ "${INSTALL_MODE}" == "dev" ]]; then
  CONTAINER_IMAGE="localhost/pullpiri:latest"
else
  VERSION="latest"
  CONTAINER_IMAGE="ghcr.io/eclipse-pullpiri/pullpiri:${VERSION}"
fi
echo "Running player with image: ${CONTAINER_IMAGE}"

# Create a pod with host networking
podman pod create \
  --name pullpiri-player \
  --network host \
  --pid host

# Run filtergateway container
podman run -d \
  --pod pullpiri-player \
  --name pullpiri-filtergateway \
  -e ROCKSDB_SERVICE_URL="http://${MASTER_IP}:47007" \
  -v /etc/pullpiri/settings.yaml:/etc/pullpiri/settings.yaml:Z \
  -v /run/pullpirilog/:/run/pullpirilog/ \
  ${CONTAINER_IMAGE} \
  /pullpiri/filtergateway

# Run actioncontroller container
podman run -d \
  --pod pullpiri-player \
  --name pullpiri-actioncontroller \
  -e ROCKSDB_SERVICE_URL="http://${MASTER_IP}:47007" \
  -v /etc/pullpiri/settings.yaml:/etc/pullpiri/settings.yaml:Z \
  -v /run/pullpirilog/:/run/pullpirilog/ \
  ${CONTAINER_IMAGE} \
  /pullpiri/actioncontroller

# Run statemanager container
podman run -d \
  --pod pullpiri-player \
  --name pullpiri-statemanager \
  -e ROCKSDB_SERVICE_URL="http://${MASTER_IP}:47007" \
  -v /etc/pullpiri/settings.yaml:/etc/pullpiri/settings.yaml:Z \
  -v /run/pullpirilog/:/run/pullpirilog/ \
  ${CONTAINER_IMAGE} \
  /pullpiri/statemanager

# Optional: WAN QoS Manager (off by default). Enable with: PULLPIRI_QOS=on ./install-pullpiri.sh
# It needs the Podman socket and host network administration (tc, iptables, Model network namespaces).
# --pid host is set on the container itself: a pod-level --pid host does not reach containers started with podman run.
if [[ "${PULLPIRI_QOS:-off}" == "on" ]]; then
  # Must equal host.name in settings.yaml: ActionController registers Models with that node name.
  QOS_NODE="${PULLPIRI_QOS_NODE:-$(awk '/^[[:space:]]*name:/ {print $2; exit}' /etc/pullpiri/settings.yaml)}"
  mkdir -p /run/pullpiri-qos/network
  # CAP_BPF only if the image's qos-network-manager was built with the eBPF classifiers
  # (nightly + bpf-linker at build time). Otherwise it uses tc/iptables and needs no BPF capability.
  QOS_EXTRA_CAPS=()
  if podman run --rm --entrypoint grep "${CONTAINER_IMAGE}" -q -a downlink_egress /pullpiri/qos-network-manager >/dev/null 2>&1; then
    QOS_EXTRA_CAPS=(--cap-add BPF)
    echo "QoS Manager image contains the eBPF classifiers: adding CAP_BPF"
  else
    echo "QoS Manager image has no eBPF classifiers: using tc/iptables without CAP_BPF"
  fi
  podman run -d \
    --pod pullpiri-player \
    --name pullpiri-qosnetworkmanager \
    --pid host \
    --cap-add NET_ADMIN --cap-add SYS_ADMIN --cap-add SYS_PTRACE "${QOS_EXTRA_CAPS[@]}" \
    --security-opt label=disable --security-opt apparmor=unconfined \
    -e PULLPIRI_QOS_NODE="${QOS_NODE}" \
    -e PULLPIRI_QOS_CAPACITY_FILE=/observations/capacity.json \
    -e PULLPIRI_QOS_PODMAN_SOCKET=/run/podman/podman.sock \
    -v /etc/pullpiri/settings.yaml:/etc/pullpiri/settings.yaml:Z \
    -v /run/pullpiri-qos/network:/observations:ro \
    -v /run/podman/podman.sock:/run/podman/podman.sock \
    ${CONTAINER_IMAGE} \
    /pullpiri/qos-network-manager
fi
