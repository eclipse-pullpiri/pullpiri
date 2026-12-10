# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
FROM docker.io/library/debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends iproute2 ca-certificates && rm -rf /var/lib/apt/lists/*
COPY src/target/debug/apiserver src/target/debug/actioncontroller src/target/debug/filtergateway src/target/debug/qos-network-manager src/target/debug/qos-podman-gateway /pullpiri/
