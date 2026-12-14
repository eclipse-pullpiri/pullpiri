#!/usr/bin/env bash
# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
# Build every image of the example into the ROOT podman storage
# (the host podman socket used by NodeAgent/QoS Manager is root's).
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
sim=$(cd -- "$here/.." && pwd)
repo=$(cd -- "$sim/../.." && pwd)
P=podman; [[ $EUID -eq 0 ]] || P="sudo podman"

cd "$repo"
CF="$sim/container/Containerfile"
$P build --target control     -t localhost/pullpiri-qos-sim:v1        -f "$CF" .
$P build --target qos-manager -t localhost/pullpiri:qos-tbf           -f "$CF" .
$P build --target vehicle-dds -t localhost/pullpiri-qos-vehicle-dds:v1 -f "$CF" .
$P build -t localhost/pullpiri-qos-worker:v1 -f "$sim/worker-image/Dockerfile" "$sim"
echo "Built: pullpiri-qos-sim:v1, pullpiri:qos-tbf, pullpiri-qos-vehicle-dds:v1, pullpiri-qos-worker:v1"
